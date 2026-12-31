# 4. Glossary and Gotchas

## Glossary

| Term | Meaning |
| --- | --- |
| **AssetCatalog** | Contract document (`gamecult.thing3.asset_catalog`) mapping asset IDs to image URIs, media types, and dimensions for `ImageNode`. |
| **Bind** | Link from a node property (`Val<T>`, `DimensionVal`, `ColorVal`) to a member path in a state record (`StateRef`) or `Repeat` item (`StateSource::Item`), optionally paired with a `Format`. |
| **BoxStyle.inset** | Dynamic layout offset (`InsetVal { top, right, bottom, left }` of `Option<DimensionVal>`) used for drag ghosts, overlays, and positioned elements. |
| **CommandDecl** | Command declaration inside `SurfaceDocument` naming its `id`, `payload_schema`, `captures`, and optional `confirm` prompt. |
| **CommandInvocation** | Request (`gamecult.thing3.command_invocation`) emitted in `FrameOutput.outbound` and sent over `0x10` when a user activates a control or shortcut. |
| **CommandResult** | Provider reply (`gamecult.thing3.command_result`) built via `Pending`, `Completed`, `Denied`, or `Failed` factory constructors with `Seq >= 1`. |
| **CompositionDocument** | Reusable parameterized subtree (`gamecult.thing3.composition`) expanded by `UseNode` and `SlotNode`. |
| **Core (`thing-core`)** | Pure frame engine running composition expansion, binding, Taffy layout, text measurement, local visual state, editing, and `RenderIr` emission. |
| **CultCache / CultLib** | Binary MessagePack serialization, schema catalog, and depth-validation library (`cultcache-rs`, `GameCult.Caching`, `@gamecult/cultcache-ts`). |
| **`cultgen`** | Schema compiler in `CultLib` generating Rust, C#, and TypeScript wire types from [`contracts/thing3/thing.cult.ron`](../../contracts/thing3/thing.cult.ron). |
| **Diagnostic** | Closed error/warning record (`0..=28`) emitted in `FrameOutput.diagnostics` naming the fault code, surface key, optional node ID, and detail string. |
| **Draft (`Drafts`)** | Uncommitted local edit held by `Core` per `(surface_key, node_id)` for `TextInput`, `Toggle`, `Slider`, and `Select`. |
| **Embed (`EmbedNode`)** | Leaf node reserving a layout rectangle (`slot_kind`, `slot_id`, `width`, `height`) and emitting `RenderOp::Embed` in paint order for host-drawn 3D scenes or canvases. |
| **Host** | Application embedding `thing-core`, `thing-ffi`, or `ThingWeb` that owns the OS window/canvas, clock, WebSocket client, fonts, and GPU/Canvas 2D renderer. |
| **HostEffect** | Side-effect instruction emitted by `Completed` results: `OpenSurface` or `OpenExternal` (with a `Resume` token). |
| **HostHints** | Per-frame input routing hints (`wants_pointer`, `wants_wheel`, `wants_pointer_handler`, `over_surface`, `wants_keyboard`, `cursor_shape`). |
| **PathNode** | Vector shape node supporting simultaneous `fill` and `stroke` + `stroke_paint`, plus reactive `PathArc.end_rad` and `PathRoundedRect` radii. |
| **Provider** | Service, daemon, or game module publishing `SurfaceDocument`s and `StateRecord`s and answering `0x10 CommandInvocation` frames. |
| **RecordStore** | In-memory `StatePort` implementation in `thing-state` decoding contract documents and positional MessagePack state records. |
| **RenderIr** | Flat Y-down render command stream (`14` `RenderOp` variants and `8` typed side tables) emitted by `Core::frame`. |
| **StyleOverride** | Static paint, compositor, and cursor overrides for `:hover`, `:active`, `:focus`, `:disabled`, and `:drag_over`. |
| **SurfaceDocument** | Screen definition (`gamecult.thing3.surface`) published under `thing:surface:<provider_id>.<label>`. |
| **ThingWeb** | `#[wasm_bindgen]` host wrapper in `crates/thing-web` paired with `@gamecult/thing-web`. |
| **`Val<T>`** | Reactive value slot (`Const`, `Bind`, or `Param`) generated for strings, booleans, finite floats, and opacities. |
| **WidgetManifest** | Provider card catalog (`gamecult.thing3.widget_manifest.v1`) published as `0x03 AdmitState` at key `"thing:widgets"` for multi-provider bento hosts. |
| **WsFrame** | Binary WebSocket transport envelope (`0x01..0x05`, `0x10`, capped at `16 MiB`). |

## Gotchas and debugging traps

### 1. Setting `cache_key` on a reactive `PathNode` emits `Code::StyleValueInvalid("cache_key")`
Static vector paths can pass `cache_key` so backends cache tessellated geometry. If any `PathOp` inside `PathNode.ops` uses `Val::Bind` or `Val::Param` (for example a reactive `PathArc.end_rad` or reactive `PathRoundedRect` radii), `thing-core::render` forces `cache_key = None` and emits `Code::StyleValueInvalid("cache_key")` so changing telemetry cannot poison the static atlas. Leave `cache_key` as `None` on reactive paths.

### 2. Setting `PathNode.stroke` without `stroke_paint` drops the stroke
`PathNode` separates stroke geometry (`stroke: Option<StrokeStyle>`) from stroke paint (`stroke_paint: Option<FillPaint>`). If `stroke` is present while `stroke_paint` is `None`, `thing-core` emits `Code::StyleValueInvalid("stroke_paint")` and omits the stroke. Always set both (builder helpers like `.stroke(width, paint)` populate both together).

### 3. `opacity: 0.0` still participates in layout and hit-testing; `visible: false` removes both
Following CSS semantics, setting `opacity` to `0.0` skips drawing the node and its descendants while `hit.rs` still hit-tests the node's box (useful for invisible drag handles or fade targets). To exclude a node from layout and hit-testing completely, set `visible` to `false`.

### 4. Use `BoxStyle.inset` for dynamic positioning
`BoxStyle.inset` (`top`, `right`, `bottom`, `left` of `Option<DimensionVal>`, supporting `Px` and `Percent`) is the single layout offset slot for drag ghosts, 3D-projected markers, and positioned overlays. Pair it with `Position::Absolute` when positioning relative to a parent container.

### 5. `IntoEdges` 2-tuples in Rust are `(vertical, horizontal)`
Passing a 2-tuple to `.padding((a, b))` or `.margin((a, b))` in `thing_contract::authoring` follows CSS shorthand order: `(vertical, horizontal)`—matching C# `Padding(vertical, horizontal)` and TypeScript `[vertical, horizontal]`. A 4-tuple is `(top, right, bottom, left)`.

### 6. Never hand-edit `gen/` or `Gen/` directories
`crates/thing-contract/src/gen/`, `packages/GameCult.Thing.Contract/Gen/`, and `packages/thing-contract/src/gen/` are generated from [`contracts/thing3/thing.cult.ron`](../../contracts/thing3/thing.cult.ron). Manual edits are rejected by `cultgen check`. Modify `thing.cult.ron`, regenerate via `cultgen`, and run `cultgen check`.

### 7. `WidgetManifest` rides `0x03 AdmitState`, never `0x02 AdmitContract`
`WidgetManifest` (`gamecult.thing3.widget_manifest.v1`) is admitted as provider state (`0x01 SchemaCatalog` + `0x03 AdmitState` at record key `"thing:widgets"`). Sending a `WidgetManifest` over `0x02 AdmitContract` is rejected because `thing-state` reserves `0x02` for the five contract document types.

### 8. `serve_widget`, `ThingProvider.ServeAsync`, and `serveWidget` are loopback-only by default
Binding `0.0.0.0` or a non-loopback interface fails by default in all three runtimes:
- Rust `serve_widget` requires an explicit `.with_guard(|peer| ...)` on `ServeConfig`.
- TypeScript `serveWidget` requires `allowNonLoopback: true`.
- C# `ThingProvider.ServeAsync(string httpPrefix)` permits only loopback `HttpListener` prefixes (use the `ServeAsync(WebSocket, CancellationToken)` overload behind your own listener/auth middleware).

### 9. Clicking a button turns it grey (`:disabled`) until a terminal `CommandResult` arrives
While a command invocation is `Issued` or `Pending`, `Core` marks the source node busy (`NodeState::busy = true`), applies the `:disabled` override (or `thing.control.disabled`), and ignores repeat clicks. Ensure your provider replies with `Completed`, `Denied`, or `Failed` under `thing:result:<invocation_id>.<seq>`, and ensure your host advances `now_ms` and honors `next_wake` so timed-out invocations clear after `invocation_timeout_ms` (default `15000` ms).

### 10. `Drafts` override bound state until `clear_drafts: true` matches what was captured
Uncommitted edits in `TextInput`, `Toggle`, `Slider`, and `Select` remain visible on screen even after new `0x03 AdmitState` updates arrive, until a `CommandResult::Completed` arrives with `clear_drafts: true` and the draft still equals the captured value. Replying with `Denied`, `Failed`, or `clear_drafts: false` preserves the user's draft.

### 11. Rust `#[derive(DatabaseEntry, Fields)]` exports `PascalCase` names and requires `type == schema`
Rust's `#[derive(DatabaseEntry)]` writes `snake_case` field names to the schema catalog in `PascalCase` (`cpu_pct` becomes `"CpuPct"`). Use `#[derive(Fields)]` (`HostMetrics::CPU_PCT`) for compile-time field references, and set `#[cultcache(type = "...", schema = "...")]` to identical strings so `StateRef<T>` matches `RecordStore`.

### 12. Numeric `Text` bindings require `Format`, and `thing-core` never scans OS fonts
Thing never coerces numbers or booleans into strings automatically; attach `.number_format(...)`, `.duration()`, `.timestamp()`, or `.affix(...)` when binding non-string values to `TextNode`. On the host side, `HbGpuMeasure`, `WebMeasure`, and `thing-ffi` never scan OS font directories; register at least one TTF/OTF font before stepping frames.

### 13. `thing-ffi` view pointers expire on the next `thing_host_*` call and `frame_id` starts at `1`
Pointers inside `ThingFrameView` and `ThingGpuFrameView` borrow internal per-host arenas and become invalid on the very next `thing_host_*` call on that `ThingHost`. Copy any `outbound` or `resume_bytes` slices before calling `thing_host_compile_gpu` or `thing_host_step`. When calling `thing_host_compile_gpu`, always pass `frame_id >= 1` and advance `frame_id` monotonically even after `THING_ERR_COMPILE`.
