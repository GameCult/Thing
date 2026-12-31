# Should You Use Thing?

## Why Thing exists

When a server daemon, developer tool, or game backend needs an operator UI across multiple environments—a native desktop window, an in-engine HUD, or a web browser—each client often ends up duplicating layout math, text shaping, focus rules, input editing, dropdowns, and form submission logic. Keeping those copies aligned across languages creates subtle behavioral drift every time a screen changes.

Thing separates screen declaration from rendering and transport:

- A **Provider** (written in Rust, C#, or TypeScript) publishes a declarative `SurfaceDocument` once on connect, streams compact binary `StateRecord` updates as values change, and handles `CommandInvocation` requests.
- A **Host** (desktop `thing-native`, browser `thing-web`, or your own app embedding `thing-core` or `thing-ffi`) feeds those records into `thing-state`, runs `thing-core` each frame, and draws the resulting `RenderIr` operations.

Because every host runs the same Rust layout, text-shaping, and interaction engine, screens render and behave identically on desktop, in a game engine, and in a browser.

## How Thing is built

1. **Single schema and generated wire contracts (`contracts/thing3/thing.cult.ron` + `cultgen`):**
   [`contracts/thing3/thing.cult.ron`](../contracts/thing3/thing.cult.ron) is the sole source of truth for the `gamecult.thing3.*` wire protocol. `cultgen` generates matching MessagePack codecs and domain-checked constructors for Rust (`crates/thing-contract/src/gen/`), C# `netstandard2.1` (`packages/GameCult.Thing.Contract/Gen/`), and TypeScript (`packages/thing-contract/src/gen/`), plus `cultgen check` to reject schema drift in CI.
   There are five contract document schemas (`gamecult.thing3.*.v1`) and one provider-state manifest schema (`gamecult.thing3.widget_manifest.v1`):
   - `SurfaceDocument` (`gamecult.thing3.surface`): retained node tree, reactive `Val<T>` slots, declared commands (`CommandDecl`), and keyboard shortcuts (`ShortcutDecl`).
   - `CompositionDocument` (`gamecult.thing3.composition`): reusable parameterized subtrees expanded by `UseNode`.
   - `CommandInvocation` (`gamecult.thing3.command_invocation`): an action emitted by `Core` with captured input values and context item keys.
   - `CommandResult` (`gamecult.thing3.command_result`): a provider reply (`Pending`, `Completed`, `Denied`, or `Failed`) built through factory constructors with `Seq >= 1`.
   - `AssetCatalog` (`gamecult.thing3.asset_catalog`): image URIs, media types, and dimensions referenced by `ImageNode`.
   - `WidgetManifest` (`gamecult.thing3.widget_manifest.v1`): ordered dashboard cards (`WidgetSpan` 1..=6 by 1..=6) and allowed modal keys for multi-provider hosts.

2. **Typed provider authoring and binary WebSocket framing:**
   Each language package provides a slim authoring layer (`thing_contract::authoring` with `#[derive(Fields)]` in Rust, `GameCult.Thing.Contract.Authoring` in C#, and `@gamecult/thing-contract/authoring` in TypeScript) alongside a shared binary WebSocket frame envelope (`0x01..0x05`, `0x10`, capped at 16 MiB). On telemetry ticks, `serve_widget`, `ThingProvider`, and `serveWidget` byte-diff encoded state payloads and emit `0x03 AdmitState` frames only when bytes actually change.

3. **`thing-state`, `thing-core`, and `thing-text`:**
   `thing-state::RecordStore` decodes positional MessagePack state arrays using published `SchemaCatalogMember` metadata and implements `StatePort`. `thing-core::Core::frame` runs a pure, deterministic pipeline—resolving compositions, binding `Val<T>` (`Const | Bind | Param`), solving Flexbox and Grid layout via Taffy, shaping text via `thing-text`, handling focus/IME/drafts/commands, applying 0 ms local visual state (`:hover`, `:active`, `:focus`, `:disabled`, `:drag_over`, 12 cursor shapes, 450 ms tooltips), and emitting flat Y-down `RenderIr` (`14` `RenderOp` variants across 8 side tables).

4. **Rendering backends and C ABI (`thing-hbgpu`, `thing-native`, `thing-web`, `thing-ffi`):**
   - `thing-hbgpu` encodes HarfBuzz GPU glyph and vector path data into an atlas (`HbGpuAtlas`) and emits GLSL, HLSL, and MSL shaders.
   - `thing-native` renders single-provider windows (`thing-native`) or multi-provider bento widget grids (`ansuz`) using `winit` and `wgpu`.
   - `thing-web` compiles `thing-core` + `harfrust` + `skrifa` to WebAssembly (`ThingWeb`), paired with `@gamecult/thing-web` for Canvas 2D rendering, hidden `<textarea>` IME bridging, and binary WebSockets.
   - `thing-ffi` exposes a C99/C11 shared library (ABI v4, [`crates/thing-ffi/include/thing_ffi.h`](../crates/thing-ffi/include/thing_ffi.h)) wrapping `Core`, `RecordStore`, and `GpuFrameCompiler` behind an isolated `ThingHost*` handle.

### One frame of data flow

```text
  Provider (Rust / C# / TS)
     │ connects: sends 0x01 SchemaCatalog + 0x02 AdmitContract (once) + 0x03 AdmitState
     │ ticks:    sends changed 0x03 AdmitState frames only (byte-diffed)
     ▼
  Host Transport ──(WS frames)──▶ thing-state::RecordStore
                                          │
  Host Clock, Viewport, Events ──▶ Core::frame(&mut self, FrameInput, Ports)
                                      ├── 1. Route input & 0 ms local visual state
                                      ├── 2. Drain StatePort changes
                                      ├── 3. Resolve compositions & Bind Val<T> slots
                                      ├── 4. Layout (Taffy) + shape text (thing-text)
                                      └── 5. Emit FrameOutput
                                              ├── ir:          RenderIr ──▶ thing-hbgpu / wgpu / Canvas 2D
                                              ├── outbound:    CommandInvocations ──▶ Host WS (0x10) ──▶ Provider
                                              ├── effects:     OpenSurface / OpenExternal
                                              ├── ime / clip:  IME caret & OS clipboard
                                              └── diagnostics / next_wake
```

## What Thing promises

- **Byte-exact cross-language wire parity:**
  Rust, C#, and TypeScript wire codecs are generated from `contracts/thing3/thing.cult.ron` and verified against committed binary parity vectors. Invalid domain values (`Seq < 1`, `Version < 0`, `Count < 0`, `Segment` containing `.`, non-finite `FiniteF64`, `Opacity` outside `[0.0, 1.0]`, unknown union tags, or `nil` in required slots) fail on both construction and decode.

- **Reactive layout and paint without structural rebuilds:**
  `DimensionVal`, `ColorVal`, `ValFiniteF64`, `ValOpacity`, `ValBool`, `ValString`, `BoxStyle.inset`, and `PathArc.end_rad` bind directly to live state record fields. Updating telemetry refreshes bars, colors, positions, and vector arcs through `0x03 AdmitState` diffs while the `SurfaceDocument` stays unchanged.

- **Zero-round-trip local interaction state:**
  `thing-core` handles `:hover`, `:active`, `:focus`, `:disabled`, and `:drag_over` (`StyleOverride`), 12 cursor shapes (`HostHints.cursor_shape`), 450 ms delayed tooltips (`next_wake`), text selection, undo/redo, IME composition, slider snapping, dropdown overlays, and scroll clamping inside the host at 0 ms network latency.

- **Bounded, isolated execution:**
  `thing-core` contains zero sockets, threads, or system clock calls. Payloads deeper than 256 containers are rejected before decoding, composition expansion stops at depth 32 (tree depth 256, 65,536 nodes total), and non-finite or out-of-range coordinates (`> 2,097,152.0` device units) surface as closed `Diagnostic` codes (`0..=28`). In `thing-ffi`, every `ThingHost` owns isolated state and catches Rust panics at the C boundary (`THING_ERR_PANIC`).

## What Thing explicitly does not promise

- **Not a browser replacement:** Thing has no HTML parser, CSS cascade, DOM scripting, or arbitrary JavaScript execution inside surfaces. If you need general web pages or third-party HTML documents, embed a browser web view.
- **No retained OOP widget hierarchy on the provider side:** Providers emit a declarative `SurfaceDocument` value and update plain `StateRecord` data. There is no server-side widget tree with imperative `.setText()` or `.addEventListener()` callbacks.
- **No client-side business state mutations:** `Core` holds uncommitted user edits in local `Drafts` and sends `CommandInvocation`s to the provider. The provider decides whether to accept, deny, or fail the command and emit updated state records.
- **No built-in animation or physics engine:** Positions, colors, and scroll offsets track state and input directly. Custom 3D viewports or continuously animated scenes belong in an `EmbedNode` owned by the host.
- **No built-in service discovery, TLS termination, or authentication:** `thing-core` and `thing-ffi` expose explicit `admit_*` and outbound frame APIs. The host owns WebSocket connections, authentication, and connection policy (while `serve_widget`, `ThingProvider.ServeAsync`, and `serveWidget` refuse non-loopback binds by default).
- **No platform accessibility tree in `FrameOutput` yet:** `NodeCommon.a11y_label` and `BoxNode.role` are part of the wire schema and `thing-core` resolves `a11y_label`, while emitting platform accessibility tree updates (such as AccessKit) is left for future host work.
