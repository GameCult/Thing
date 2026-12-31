# 1. Mental Model

This guide traces how data, layout, input, and drawing move through Thing 3.

## Foundational concepts

- **Retained UI tree plus separate state records:** A **Provider** publishes a persistent node tree (`SurfaceDocument`) once when a connection opens. Live telemetry and application values travel separately in typed **State records** (`StateRecord`), and nodes link to fields inside those records via `Bind`.
- **Positional MessagePack (`CultCache`):** Wire records encode struct fields into numbered array slots (`[24.5, "healthy"]`) matching a published schema catalog (`SchemaCatalogMember[]`) to avoid repeating field names on every update.
- **Logical pixels vs. device pixels:** Surfaces specify layout dimensions in logical pixels. Hosts pass the display scale factor (`scale`) into `Core::frame`, and `thing-core` aligns geometry to the physical pixel grid before emitting render coordinates.

## End-to-end architecture

```text
  Provider (Rust / C# / TS)
     │  WebSocket binary frames (0x01..0x05, 0x10)
     ▼
  Host WebSocket Client
     ├── 0x01 SchemaCatalog  ──▶ registers field slot names for state schemas
     ├── 0x02 AdmitContract  ──▶ SurfaceDocument, CompositionDocument, AssetCatalog, CommandResult
     ├── 0x03 AdmitState     ──▶ WidgetManifest ("thing:widgets") & live telemetry StateRecords
     ├── 0x04 RemoveRecord   ──▶ removes deleted records on disconnect or purge
     └── 0x05 MountSurface   ──▶ tells single-surface hosts which surface key to display
     ▼
  thing-state::RecordStore (StatePort)
     ▼
  thing-core::Core::frame(FrameInput, Ports)
     ├── 1. Route InputEvent + 0 ms local visual state (:hover, :active, :focus, :disabled, :drag_over)
     ├── 2. Drain StatePort changes
     ├── 3. Resolve UseNode compositions & evaluate Val<T> bindings
     ├── 4. Solve Flexbox/Grid layout (Taffy) & shape text (thing-text)
     └── 5. Emit FrameOutput (RenderIr, outbound CommandInvocations, HostEffects, IME, clipboard, next_wake)
     ▼
  Host Renderer (thing-hbgpu + wgpu, Canvas 2D in thing-web, or thing-ffi GPU/C host)
```

### Binary WebSocket frame protocol

Every WebSocket message between a provider and a host is a binary frame capped at `16 MiB` (summarized by role below; [`crates/thing-contract/src/wire/ws.rs`](../../crates/thing-contract/src/wire/ws.rs) defines the exact big-endian `u32` length-prefixed wire layout):

| Tag | Frame | Direction | Purpose |
| --- | --- | --- | --- |
| `0x01` | `SchemaCatalog` | Provider -> Host | Publishes `schema_name` and MessagePack-encoded `SchemaCatalogMember` rows before state bytes arrive. |
| `0x02` | `AdmitContract` | Provider -> Host | Delivers a `SurfaceDocument`, `CompositionDocument`, `AssetCatalog`, or `CommandResult`. |
| `0x03` | `AdmitState` | Provider -> Host | Delivers a `WidgetManifest` (`"thing:widgets"`) or a provider `StateRecord`. |
| `0x04` | `RemoveRecord` | Provider -> Host | Deletes a contract or state record by `(provider_id, schema_name, record_key)`. |
| `0x05` | `MountSurface` | Provider -> Host | Selects the initial `surface_key` to show on a single-surface host. |
| `0x10` | `CommandInvocation` | Host -> Provider | Sends a user-triggered `CommandInvocation` payload to `provider_id`. |

### Why `SurfaceDocument` is sent once and telemetry sends only `0x03 AdmitState`

On connect, a provider sends its `0x01 SchemaCatalog` frames, its `0x02 AdmitContract` documents (`SurfaceDocument` and any `AssetCatalog` or `CompositionDocument`), and its initial `0x03 AdmitState` records once.

On every subsequent telemetry tick, the provider re-encodes only the updated state struct, compares the encoded bytes against the last payload sent for `(schema_name, record_key)`, and transmits a `0x03 AdmitState` frame only if the bytes changed. Unchanged ticks emit zero frames, and `SurfaceDocument` stays untouched unless the node structure or declared commands actually change (in which case the provider publishes a new `SurfaceDocument` with an incremented `version`).

Reactive properties bind to state fields through three generated value forms:

- **`Val<T>` slots (`Const`, `Bind`, or `Param`):** Generated as `ValString`, `ValBool`, `ValFiniteF64`, and `ValOpacity` for text, visibility, flags, opacity, border widths, corner radii, shadows, and `PathArc.end_rad`.
- **`DimensionVal` (`Px`, `Percent`, `Fr`, `Auto`, `Content`):** `Px`, `Percent`, and `Fr` wrap `ValFiniteF64`, letting box widths, heights, padding, gaps, and `BoxStyle.inset` (`top`, `right`, `bottom`, `left`) read numeric fields directly.
- **`ColorVal` (`Token`, `Rgba`, `Bind`, `Param`):** Binds `#RRGGBB` / `#RRGGBBAA` hex strings or RGBA colors into fills, borders, shadows, and vector paths.

### What the renderer owns locally at 0 ms

Round-tripping pointer hover or press feedback to a remote provider adds network lag and churns layout trees. `thing-core::input` owns local interaction state directly inside the host at 0 ms latency:

- **Five pseudo-states (`InteractionStyles` / `StyleOverride`):** Each node can attach `hover`, `active`, `focus`, `disabled`, and `drag_over` overrides. `StyleOverride` holds strictly static paint, compositor, and cursor fields (`background`, `border`, `radii`, `shadow`, `opacity`, `text_color`, `path_fill`, `path_stroke_paint`, `cursor`), so state transitions skip Taffy relayout and emit zero provider traffic. Active precedence from lowest to highest is:
  `base < :focus < :hover < :active < :drag_over < :disabled`.
  `:drag_over` activates on `HitMode::DropTarget` nodes when the primary mouse button is held (`buttons & 1 != 0`).
- **Twelve cursor shapes (`CursorIcon` / `CursorShape` `0..=11`):** `Default`, `Pointer`, `Text`, `EwResize`, `NsResize`, `Grab`, `Grabbing`, `Move`, `NotAllowed`, `Crosshair`, `NeswResize`, and `NwseResize`. `Core::host_hints` reports the active cursor shape on every frame.
- **450 ms delayed native tooltips:** Setting `tooltip` on a node causes `thing-core` to start a 450 ms hover timer (`TOOLTIP_DELAY_MS = 450`) and return the deadline in `FrameOutput.next_wake`. Once elapsed, `thing-core` emits the tooltip overlay at the end of `RenderIr` outside open clip regions, without intercepting hit-testing.
- **Local `Drafts`, editing, and overlays:** Uncommitted edits in `TextInput`, `Toggle`, `Slider`, and `Select` live inside `Core`'s `Drafts` table. Typing, caret movement, selection, undo/redo, IME preedit, slider dragging, dropdown menus, and scroll offsets happen locally in `Core::frame`.

## Walkthrough: interactive command round-trip

Imagine a service control card with a `TextInput` (`id: "label-input"`, bound to `StatusLabel`), a `Button` (`id: "apply-btn"`, `on_activate: "set_label"`), and a `CommandDecl` for `"set_label"` with `captures: ["label-input"]`:

1. **Connect:** The provider sends `0x01 SchemaCatalog`, `0x02 AdmitContract` (`SurfaceDocument`), and `0x03 AdmitState` (`StatusLabel = "healthy"`). The host feeds them into `RecordStore` and calls `Core::frame`, which renders `"healthy"` inside `"label-input"`.
2. **Edit locally:** The user clicks `"label-input"`, deletes `"healthy"`, and types `"draining"`. `Core` holds `"draining"` in `Drafts` for `"label-input"` and draws `"draining"` immediately while `RecordStore` still holds `"healthy"`.
3. **Click `"Apply"`:** `Core` reads `"draining"` from `Drafts`, mints a `CommandInvocation` with a fresh `invocation_id`, marks `"apply-btn"` busy (`:disabled` style while in flight), and places the invocation bytes into `FrameOutput.outbound`.
4. **Provider replies:** The host sends `0x10 CommandInvocation` over WebSocket. The provider validates `"draining"`, updates its state record, emits `0x03 AdmitState` (`StatusLabel = "draining"`), and replies with `0x02 AdmitContract` carrying a `Completed` `CommandResult` (`seq: 1`, `source_version` updated, `clear_drafts: true`, `effect: None`).
5. **Reconcile:** `Core` admits the `CommandResult`, clears the busy flag on `"apply-btn"`, removes the matching draft for `"label-input"` (preserving any newer keystrokes if the user kept typing while the command was in flight), and renders the updated state. If the provider instead replied with a `Denied` result (`reason: "Invalid label"`, `node: "label-input"`), `Core` keeps the user's draft intact and outlines `"label-input"` with the `thing.error` color.
