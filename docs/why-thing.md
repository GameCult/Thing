# Should You Use Thing?

## Why Thing exists

When a server daemon, developer tool, or game backend needs an operator UI across multiple environments—a native desktop window, an in-engine HUD, or a web browser—each client often ends up duplicating layout math, text shaping, focus rules, input editing, dropdowns, and form submission logic. Keeping those copies aligned across languages creates subtle behavioral drift every time a screen changes.

Thing separates screen declaration from rendering and transport:

- A **Provider** (written in Rust, C#, or TypeScript) publishes a declarative `SurfaceDocument` once on connect, streams compact binary `StateRecord` updates as values change, and handles `CommandInvocation` requests.
- A **Host** (desktop `thing-native`, browser `thing-web`, or your own app embedding `thing-core` or `thing-ffi`) feeds those records into `thing-state`, runs `thing-core` each frame, and draws the resulting `RenderIr` operations.

Because every host runs the same Rust layout, text-shaping, and interaction engine (`thing-core`), layout geometry, interaction rules, focus/editing, and command semantics stay identical across desktop, game engines, and browsers, while final glyph rasterization and blending belong to each backend (`wgpu` / HarfBuzz GPU or Canvas 2D).

## How Thing is built

1. **Single schema and generated wire contracts (`contracts/thing3/thing.cult.ron` + `cultgen`):**
   [`contracts/thing3/thing.cult.ron`](../contracts/thing3/thing.cult.ron) is the sole source of truth for the `gamecult.thing3.*` wire protocol. `cultgen` generates matching MessagePack codecs and domain-checked constructors for Rust (`crates/thing-contract/src/gen/`), C# `netstandard2.1` (`packages/GameCult.Thing.Contract/Gen/`), and TypeScript (`packages/thing-contract/src/gen/`), plus `cultgen check` to reject schema drift in CI or pre-commit.
   Each contract document carries both a schema name (`SCHEMA_NAME`) and a versioned identifier (`SCHEMA_VERSION` ending in `.v1`):
   - `SurfaceDocument` (`gamecult.thing3.surface`, version `gamecult.thing3.surface.v1`): retained node tree, reactive `Val<T>` slots, declared commands (`CommandDecl`), and keyboard shortcuts (`ShortcutDecl`).
   - `CompositionDocument` (`gamecult.thing3.composition`, version `gamecult.thing3.composition.v1`): reusable parameterized subtrees expanded by `UseNode`.
   - `CommandInvocation` (`gamecult.thing3.command_invocation`, version `gamecult.thing3.command_invocation.v1`): an action emitted by `Core` with captured input values and context item keys.
   - `CommandResult` (`gamecult.thing3.command_result`, version `gamecult.thing3.command_result.v1`): a provider reply (`Pending`, `Completed`, `Denied`, or `Failed`) built through factory constructors with `Seq >= 1`.
   - `AssetCatalog` (`gamecult.thing3.asset_catalog`, version `gamecult.thing3.asset_catalog.v1`): image URIs, media types, and dimensions referenced by `ImageNode`.
   - `WidgetManifest` (`gamecult.thing3.widget_manifest.v1` for both schema name and version): ordered dashboard cards (`WidgetSpan` 1..=6 by 1..=6) and allowed modal keys published as provider state for multi-provider hosts.

2. **Typed provider authoring and binary WebSocket framing:**
   Each language package provides a slim authoring layer (`thing_contract::authoring` with `#[derive(Fields)]` and `FieldBind<T>` in Rust, `GameCult.Thing.Contract.Authoring` with `Bind<T>` and `BindExtensions` in C#, and `@gamecult/thing-contract/authoring` with `TypedBind<T>` and explicit `FieldType` descriptors in TypeScript) alongside a shared binary WebSocket frame envelope (`0x01..0x05`, `0x10`, capped at 16 MiB). On telemetry ticks, `serve_widget` / `serve_widget_with_state`, `ThingProvider`, and `serveWidget` byte-diff encoded state payloads and emit `0x03 AdmitState` frames only when bytes actually change.

3. **`thing-state`, `thing-core`, and `thing-text`:**
   `thing-state::RecordStore` decodes positional MessagePack state arrays using published `SchemaCatalogMember` metadata and implements `StatePort`. `thing-core::Core::frame` runs a pure, deterministic pipeline: it resolves `UseNode` compositions, evaluates `Val<T>` bindings and `ValueTransform` chains (`LinearMap`, `ThresholdColor`, `CompareBool`, `StringEq`), solves Flexbox and Grid layout via Taffy, and shapes text with optional ellipsis truncation via `thing-text`. It also tracks focus, IME, drafts, coalesced `Lane::LiveValue` streams (`TextInput.on_change`, `Slider.on_scrub`), command timeouts, post-Taffy `translate` and `z_order` shifts, client-owned drag ghosts (`DragConfig` with `hide_off_surface` and `DRAG_EVENT_SCHEMA`), `PlotNode` 2-op gradient area charts, and 0 ms local visual state (`:focus`, `:hover`, `:selected`, `:active`, `:dragging`, `:drag_over`, `:disabled`, `StyleClass` cascading, 12 cursors, and 450 ms text or rich `tooltip_node` overlays) before emitting a flat `RenderIr` draw list.

4. **Rendering backends and C ABI (`thing-hbgpu`, `thing-native`, `thing-web`, `thing-ffi`):**
   - `thing-hbgpu` encodes HarfBuzz GPU glyph and vector path data (with multi-face fallback glyph encoding) into an atlas (`HbGpuAtlas`) and emits GLSL, HLSL, and MSL shaders.
   - `thing-native` renders single-provider windows (`thing-native`) or multi-provider bento widget grids (`ansuz`, the multi-widget desktop launcher) using `winit` and `wgpu`.
   - `thing-web` compiles `thing-core` + `harfrust` + `skrifa` to WebAssembly (`ThingWeb`), paired with `@gamecult/thing-web` for Canvas 2D rendering, `readHostHintsAt` / `active_drag_payload` probes, hidden `<textarea>` IME bridging, and binary WebSockets.
   - `thing-ffi` exposes a C99/C11 shared library (ABI v5, [`crates/thing-ffi/include/thing_ffi.h`](../crates/thing-ffi/include/thing_ffi.h)) wrapping `Core`, `RecordStore`, and `GpuFrameCompiler` behind an isolated `ThingHost*` handle, adding `ThingHostHints` (`dragging`, `drag_over_surface`) and `ThingActiveDrag` (`thing_host_active_drag`).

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

- **Reactive layout, transforms, and paint without structural rebuilds:**
  `DimensionVal`, `ColorVal`, `ValFiniteF64`, `ValOpacity`, `ValBool`, `ValString`, `BoxStyle.inset`, `TranslateVal` (`translate`), `z_order`, `Button.arg`, `PlotNode`, and `PathArc.end_rad` bind directly to live state record fields, with `ValueTransform` (`LinearMap`, `ThresholdColor`, `CompareBool`, `StringEq`) computing derived visuals and booleans in the host without extra provider fields. Updating telemetry refreshes bars, colors, positions, charts, and vector arcs through `0x03 AdmitState` diffs while the `SurfaceDocument` stays unchanged.

- **Zero-round-trip local interaction state:**
  `thing-core` handles `:focus`, `:hover`, `:selected`, `:active`, `:dragging`, `:drag_over`, and `:disabled` (`StyleOverride` and `StyleClass`), post-Taffy `translate` and `z_order` updates, client-owned drag ghosts (`DragConfig` with `hide_off_surface`), 12 cursor shapes (`HostHints.cursor_shape`), 450 ms delayed text or rich `tooltip_node` overlays (`next_wake`), coalesced `on_change`/`on_scrub` live input, text selection, undo/redo, IME composition, slider snapping, dropdown overlays, and scroll clamping inside the host at 0 ms network latency.

- **Bounded, isolated execution:**
  `thing-core` contains zero sockets, threads, or system clock calls. Payloads deeper than 256 containers are rejected before decoding, composition expansion stops at depth 32 (tree depth 256, 65,536 nodes total), and non-finite or out-of-range coordinates (`> 2,097,152.0` device units) report as closed `Diagnostic` codes (`0..=28`). In `thing-ffi`, every `ThingHost` owns isolated state and catches Rust panics at the C boundary (`THING_ERR_PANIC`).

## What Thing excludes and adoption costs

Thing focuses on declarative, state-driven operator screens and omits several capabilities by design:

- **Web pages, scripting, and imperative provider trees:** Surfaces have no HTML parser, CSS cascade, DOM scripting, or embedded JS/Lua execution, and providers emit declarative `SurfaceDocument` values alongside plain `StateRecord` data (no imperative `.setText()` widget objects). Use an embedded browser view for arbitrary web content or a direct immediate-mode GUI for local-only debug overlays.
- **Animation, client-side state, and platform accessibility trees:** `Core` holds uncommitted edits in local `Drafts` while the provider owns accepted state; animated 3D scenes belong in an `EmbedNode`; and `a11y_label` / `BoxNode.role` are resolved in the contract while platform accessibility tree output (such as AccessKit) is left for future host work.
- **Network discovery and TLS:** `thing-core` and `thing-ffi` expose explicit `admit_*` and outbound frame APIs. `serve_widget`, `ThingProvider.ServeAsync`, and `serveWidget` refuse non-loopback binds by default, and `thing-native` accepts `ws://` endpoints only (use an external TLS proxy or custom host transport for `wss://` and authentication).

Before adopting Thing 3, weigh these concrete setup requirements:

- **Sibling `CultLib` and source dependencies:** Packages are consumed from git/local paths (`../CultLib` checked out adjacent to `Thing`) and are not published to crates.io, npm, or NuGet yet.
- **Native build prerequisites:** Building `thing-hbgpu`, `thing-ffi`, and `thing-native` requires `cmake` and a C/C++ compiler on `PATH`.
- **Manual font bundling:** Hosts never scan OS font directories; every host must register TTF or OTF font bytes before stepping frames.
- **FFI threading:** `thing-ffi` targets 64-bit platforms (`LP64` / `LLP64`) and requires external synchronization or single-threaded access per `ThingHost*` handle.
