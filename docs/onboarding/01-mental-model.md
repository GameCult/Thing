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
     ├── 1. Route InputEvent + 0 ms local visual state (:focus, :hover, :selected, :active, :dragging, :drag_over, :disabled)
     ├── 2. Drain StatePort changes
     ├── 3. Resolve UseNode compositions & evaluate Val<T> bindings + ValueTransform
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

Reactive properties bind to state fields through three generated value forms and optional host-side transforms:

- **`Val<T>` slots (`Const`, `Bind`, or `Param`):** Generated as `ValString`, `ValBool`, `ValFiniteF64`, and `ValOpacity` for text, visibility, flags, selection (`selected`), opacity, border widths, corner radii, shadows, `Button.arg`, `TranslateVal` (`translate`), `z_order`, and `PathArc.end_rad`.
- **`ValueTransform` (`LinearMap`, `ThresholdColor`, `CompareBool`, `StringEq`):** Attached to a `Bind` (`map_range`, `threshold_color`, `gt`/`eq_str`) to map numeric ranges, pick threshold colors, or derive booleans directly in `thing-core` without publishing extra derived fields on the provider.
- **`DimensionVal` (`Px`, `Percent`, `Fr`, `Auto`, `Content`):** `Px`, `Percent`, and `Fr` wrap `ValFiniteF64`, letting box widths, heights, padding, gaps, and `BoxStyle.inset` (`top`, `right`, `bottom`, `left`) read numeric fields directly.
- **`ColorVal` (`Token`, `Rgba`, `Bind`, `Param`):** Binds `#RRGGBB` / `#RRGGBBAA` hex strings or RGBA colors into solid fills, gradient stops (which default to normalized `ObjectBoundingBox` `[0..1]` coordinates unless `UserSpace` is chosen), borders, shadows, and vector paths.
- **`PlotNode` & `TextNode` (`spans`, `ellipsis`):** `PlotNode` lowers `Area` series into two `RenderOp::Path` ops (gradient-filled closed polygon and open crest stroke) with optional `extra_series`, guides, glow, and peak markers. `TextNode` supports both plain `content` and inline multi-span `spans` (`TextSpan` with per-span `style_token`, `color`, `bold`, `italic`, `underline`, full cross-span BiDi + wrapping), while `ellipsis(true)` defaults to 1-line ellipsis when `max_lines` is omitted (or clamps at `max_lines(n)`).

### Post-Taffy `translate`, `z_order`, and host `set_node_transforms`

Setting `translate(x, y)` and `z_order` on `NodeCommon` moves a node visually and sorts siblings by `(z_order, laid_index)` during render lowering without triggering a Taffy relayout. For 60–120 FPS world-projected 3D markers and HUD callouts driven directly by a native or browser host, `thing_host_set_node_transforms` / `setNodeTransforms` overrides `tx`, `ty`, `z_order`, and `visible` post-Taffy with zero MessagePack encoding and zero relayout (hiding a node also suppresses its descendants, anchored overlays, and active focus/IME), while `BoxStyle.inset` remains available for CSS-style absolute layout.

### What the renderer owns locally at 0 ms

Round-tripping pointer hover or press feedback to a remote provider adds network lag and churns layout trees. `thing-core::input` owns local interaction state directly inside the host at 0 ms latency:

- **Seven pseudo-states and reusable `StyleClass` bundles:** Each node can attach `focus`, `hover`, `selected` (driven by `NodeCommon.selected`), `active`, `dragging`, `drag_over`, and `disabled` overrides (`StyleOverride`), or reference a surface-level `StyleClass` (`SurfaceDocument.styles`). `StyleOverride` holds strictly static paint, compositor, and cursor fields (`background`, `border`, `radii`, `shadow`, `opacity`, `text_color`, `path_fill`, `path_stroke_paint`, `cursor`), so state transitions skip Taffy relayout and emit zero provider traffic. Base and state resolution follows `class.base < inline < class.state < inline.state`, with active state priority from lowest to highest:
  `focus < hover < selected < active < dragging < drag_over < disabled`.
  `:drag_over` activates on `HitMode::DropTarget` nodes when the primary mouse button is held (`buttons & 1 != 0`).
- **Twelve cursor shapes (`CursorIcon` / `CursorShape` `0..=11`):** `Default`, `Pointer`, `Text`, `EwResize`, `NsResize`, `Grab`, `Grabbing`, `Move`, `NotAllowed`, `Crosshair`, `NeswResize`, and `NwseResize`. `Core::host_hints` reports the active cursor shape on every frame.
- **Client-owned drag ghosts (`DragConfig`):** Attaching `DragConfig` (`payload`, `on_drop`, optional `on_drag_start`, `on_cancel`, `threshold_px`, `ghost_opacity`, and `hide_off_surface`) lets `thing-core` track pointer drags locally, render a post-overlay ghost clone at 0 ms, apply `:dragging` and `:drag_over` styles, and emit `DragEventPayload` (`DRAG_EVENT_SCHEMA`) commands on start, drop, and cancel. Setting `hide_off_surface: true` hides the 2D ghost whenever the cursor leaves the UI (`drag_over_surface == false`), allowing a 3D engine host to draw a world-space preview from `ActiveDrag`.
- **450 ms delayed text and rich tooltips:** Setting `tooltip` (plain text) or `tooltip_node` (a rich node subtree on `Box`, `Image`, `Button`, or `Path`) causes `thing-core` to start a 450 ms hover timer (`TOOLTIP_DELAY_MS = 450`) and return the deadline in `FrameOutput.next_wake`. Once elapsed, `thing-core` renders the tooltip after overlays outside open clip regions (anchoring near the pre-dwell cursor X on wide hosts and freezing the anchor once open), without intercepting hit-testing.
- **Local `Drafts`, `Lane::LiveValue`, editing, and overlays:** Uncommitted edits in `TextInput`, `Toggle`, `Slider`, and `Select` live inside `Core`'s `Drafts` table. Typing, caret movement, selection, undo/redo, IME preedit, slider dragging, dropdown menus, and scroll offsets happen locally in `Core::frame`. Attaching `TextInput.on_change` or `Slider.on_scrub` runs a coalesced `Lane::LiveValue` stream so live updates reach the provider immediately without locking the control as `:disabled` or clearing the user's draft when replies arrive.

## Walkthrough: interactive command round-trip

Imagine a service control card with a `TextInput` (`id: "label-input"`, bound to `StatusLabel`), a `Button` (`id: "apply-btn"`, `on_activate: "set_label"`), and a `CommandDecl` for `"set_label"` with `captures: ["label-input"]`:

1. **Connect:** The provider sends `0x01 SchemaCatalog`, `0x02 AdmitContract` (`SurfaceDocument`), and `0x03 AdmitState` (`StatusLabel = "healthy"`). The host feeds them into `RecordStore` and calls `Core::frame`, which renders `"healthy"` inside `"label-input"`.
2. **Edit locally:** The user clicks `"label-input"`, deletes `"healthy"`, and types `"draining"`. `Core` holds `"draining"` in `Drafts` for `"label-input"` and draws `"draining"` immediately while `RecordStore` still holds `"healthy"`.
3. **Click `"Apply"`:** `Core` reads `"draining"` from `Drafts`, mints a `CommandInvocation` with a fresh `invocation_id`, marks `"apply-btn"` busy (`:disabled` style while in flight), and places the invocation bytes into `FrameOutput.outbound`.
4. **Provider replies:** The host sends `0x10 CommandInvocation` over WebSocket. The provider validates `"draining"`, updates its state record, emits `0x03 AdmitState` (`StatusLabel = "draining"`), and replies with `0x02 AdmitContract` carrying a `Completed` `CommandResult` (`seq: 1`, `source_version` updated, `clear_drafts: true`, `effect: None`). All three provider servers guarantee causal FIFO ordering so any `0x03 AdmitState` pushed inside `on_command` arrives before `0x02 AdmitContract(CommandResult)`, preventing a stale-draft revert flash when `clear_drafts: true` clears the local draft.
5. **Reconcile:** `Core` admits the `CommandResult`, clears the busy flag on `"apply-btn"`, removes the matching draft for `"label-input"` (preserving any newer keystrokes if the user kept typing while the command was in flight), and renders the updated state. If the provider instead replied with a `Denied` result (`reason: "Invalid label"`, `node: "label-input"`), `Core` keeps the user's draft intact and outlines `"label-input"` with the `thing.error` color.
