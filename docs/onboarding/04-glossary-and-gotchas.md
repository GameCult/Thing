# 4. Glossary and Gotchas

## Glossary

| Term | Meaning |
| --- | --- |
| **AssetCatalog** | Contract document (schema name `gamecult.thing3.asset_catalog`, version `gamecult.thing3.asset_catalog.v1`) mapping asset IDs to image URIs, media types, and dimensions for `ImageNode`. |
| **Bind** | Link from a node property (`Val<T>`, `DimensionVal`, `ColorVal`) to a member path in a state record (`StateRef`) or `Repeat` item (`StateSource::Item`), optionally paired with a `Format`. |
| **BoxStyle.inset** | Dynamic layout offset (`InsetVal { top, right, bottom, left }` of `Option<DimensionVal>`) used for CSS-style absolute layout positioning and overlays. |
| **CommandDecl** | Command declaration inside `SurfaceDocument` naming its `id`, `payload_schema`, `captures`, and optional `confirm` prompt. |
| **CommandInvocation** | Request (schema name `gamecult.thing3.command_invocation`, version `gamecult.thing3.command_invocation.v1`) emitted in `FrameOutput.outbound` and sent over `0x10` when a user activates a control or shortcut (carrying optional `Button.arg` in `invocation.arg`). |
| **CommandResult** | Provider reply (schema name `gamecult.thing3.command_result`, version `gamecult.thing3.command_result.v1`) built via `Pending`, `Completed`, `Denied`, or `Failed` factory constructors with `Seq >= 1`. |
| **CompositionDocument** | Reusable parameterized subtree (schema name `gamecult.thing3.composition`, version `gamecult.thing3.composition.v1`) expanded by `UseNode` and `SlotNode`. |
| **Core (`thing-core`)** | Pure frame engine running composition expansion, binding, `ValueTransform`, Taffy layout, text measurement, local visual state, editing, and `RenderIr` emission. |
| **CultCache / CultLib** | Binary MessagePack serialization, schema catalog, and depth-validation library (`cultcache-rs`, `GameCult.Caching`, `@gamecult/cultcache-ts`). |
| **`cultgen`** | Schema compiler in `CultLib` generating Rust, C#, and TypeScript wire types from [`contracts/thing3/thing.cult.ron`](../../contracts/thing3/thing.cult.ron). |
| **Diagnostic** | Closed error/warning record (`0..=28`) emitted in `FrameOutput.diagnostics` naming the fault code, surface key, optional node ID, and detail string. |
| **Draft (`Drafts`)** | Uncommitted local edit held by `Core` per `(surface_key, node_id)` for `TextInput`, `Toggle`, `Slider`, and `Select`. |
| **DragConfig / DragEventPayload** | Pointer drag configuration (`payload`, `hide_off_surface`, `threshold_px`, `ghost_opacity`, `on_drag_start`, `on_drop`, `on_cancel`) emitting `DragEventPayload` (`gamecult.thing3.drag_event.v1`) commands and driving `:dragging`, `:drag_over`, and client-owned 0 ms ghost rendering. |
| **Embed (`EmbedNode`)** | Leaf node reserving a layout rectangle (`slot_kind`, `slot_id`, `width`, `height`) and emitting `RenderOp::Embed` in paint order for host-drawn 3D scenes or canvases. |
| **Host** | Application embedding `thing-core`, `thing-ffi`, or `ThingWeb` that owns the OS window/canvas, clock, WebSocket client, fonts, and GPU/Canvas 2D renderer. |
| **HostEffect** | Side-effect instruction emitted by `Completed` results: `OpenSurface` or `OpenExternal` (with a `Resume` token). |
| **HostHints** | Per-frame input routing hints (`wants_pointer`, `wants_wheel`, `wants_pointer_handler`, `over_surface`, `wants_keyboard`, `cursor_shape`, `dragging`, `drag_over_surface`). |
| **Lane::LiveValue** | Coalesced continuous command stream for `TextInput.on_change` and `Slider.on_scrub` that avoids setting `:disabled` busy locks or clearing local drafts on completion. |
| **PathNode** | Vector shape node supporting simultaneous `fill` and `stroke` + `stroke_paint`, `PathOp::Line` with `StrokeCap::Round` single-contour bitangent capsules, and reactive `PathArc.end_rad` and `PathRoundedRect` radii. |
| **PlotNode** | Chart node supporting `Line`, `Bar`, and 2-op gradient `Area` marks, `extra_series`, guides, glow, and peak markers. |
| **Provider** | Service, daemon, or game module publishing `SurfaceDocument`s and `StateRecord`s and answering `0x10 CommandInvocation` frames. |
| **RecordStore** | In-memory `StatePort` implementation in `thing-state` decoding contract documents and positional MessagePack state records with checked schema/record admission. |
| **RenderIr** | Flat Y-down render command stream (`14` `RenderOp` variants and `8` typed side tables) emitted by `Core::frame`. |
| **StyleClass / StyleOverride** | Named reusable `StyleClass` bundles (`SurfaceDocument.styles`) and static paint/compositor/cursor overrides (`StyleOverride`) for `:focus`, `:hover`, `:selected`, `:active`, `:dragging`, `:drag_over`, and `:disabled` (`class.base < inline < class.state < inline.state`). |
| **SurfaceDocument** | Screen definition (schema name `gamecult.thing3.surface`, version `gamecult.thing3.surface.v1`) published under `thing:surface:<provider_id>.<label>`. |
| **TextSpan** | Inline rich-text run inside `TextNode.spans` (`rich_text` / `RichText` / `richText`) carrying `text`, optional `style_token`, `color`, `bold`, `italic`, and `underline` with cross-span BiDi, wrapping, and ellipsis. |
| **ThingWeb** | `#[wasm_bindgen]` host wrapper in `crates/thing-web` (`RENDER_IR_VERSION = 3` with `text_meta`) paired with `@gamecult/thing-web`. |
| **`TranslateVal` / `z_order`** | Post-Taffy 2D translation (`translate`) and sibling paint sort key (`z_order`) evaluated during render lowering with zero Taffy relayout (also overridable at 60–120 FPS via `thing_host_set_node_transforms` / `setNodeTransforms`). |
| **`Val<T>`** | Reactive value slot (`Const`, `Bind`, or `Param`) generated for strings, booleans, finite floats, and opacities. |
| **`ValueTransform`** | Host-side reactive bind transformation (`LinearMap`, `ThresholdColor`, `CompareBool`, `StringEq`) evaluated during frame binding. |
| **WidgetManifest** | Provider card catalog (`gamecult.thing3.widget_manifest.v1` for both schema name and version) published as `0x03 AdmitState` at key `"thing:widgets"` for multi-provider bento hosts. |
| **WsFrame** | Binary WebSocket transport envelope (`0x01..0x05`, `0x10`, capped at `16 MiB`). |

## Gotchas and debugging traps

### 1. Setting `cache_key` on a reactive `PathNode` emits `Code::StyleValueInvalid("cache_key")`
Static vector paths can pass `cache_key` so backends cache tessellated geometry; `thing-core` scopes `cache_key` automatically per `surface_key` (`scope_path_cache_key`) so separate surfaces never collide in the GPU atlas. If any `PathOp` inside `PathNode.ops` uses `Val::Param` (checked during composition expansion in [`crates/thing-core/src/resolve/expand.rs`](../../crates/thing-core/src/resolve/expand.rs)) or `Val::Bind` (checked during lowering in `thing-core::render`), `thing-core` forces `cache_key = None` and emits `Code::StyleValueInvalid("cache_key")` so changing telemetry cannot poison the static atlas. Leave `cache_key` as `None` on reactive paths.

### 2. Setting `PathNode.stroke` without `stroke_paint` drops the stroke
`PathNode` separates stroke geometry (`stroke: Option<StrokeStyle>`) from stroke paint (`stroke_paint: Option<FillPaint>`). If `stroke` is present while `stroke_paint` is `None`, `thing-core` emits `Code::StyleValueInvalid("stroke_paint")` and omits the stroke. Always set both (builder helpers like `.stroke(width, paint)` populate both together).

### 3. `opacity: 0.0` still participates in layout and hit-testing; `visible: false` removes both
Following CSS semantics, setting `opacity` to `0.0` skips drawing the node and its descendants while [`crates/thing-core/src/input/hit.rs`](../../crates/thing-core/src/input/hit.rs) still hit-tests the node's box (useful for invisible drag handles or fade targets). To exclude a node from layout and hit-testing completely, set `visible` to `false`.

### 4. Use `translate` + `z_order` for HUD motion; use `BoxStyle.inset` for CSS layout
Use `NodeCommon.translate` (`TranslateVal`) paired with `z_order` for 3D world-projected markers, drag-following visuals, and animated HUD offsets because `translate` and `z_order` shift and sort nodes after Taffy layout with zero relayout cost. Use `BoxStyle.inset` (`top`, `right`, `bottom`, `left` of `Option<DimensionVal>`) with `Position::Absolute` when a node needs percentage or edge-anchored layout positioning.

### 5. `IntoEdges` 2-tuples in Rust are `(vertical, horizontal)`
Passing a 2-tuple to `.padding((a, b))` or `.margin((a, b))` in `thing_contract::authoring` follows CSS shorthand order: `(vertical, horizontal)`—matching C# `Padding(vertical, horizontal)` and TypeScript `[vertical, horizontal]`. A 4-tuple is `(top, right, bottom, left)`.

### 6. Never hand-edit `gen/` or `Gen/` directories
`crates/thing-contract/src/gen/`, `packages/GameCult.Thing.Contract/Gen/`, and `packages/thing-contract/src/gen/` are generated from [`contracts/thing3/thing.cult.ron`](../../contracts/thing3/thing.cult.ron). Manual edits are rejected by `cultgen check`. Modify `thing.cult.ron`, regenerate via `cultgen`, and run `cultgen check`.

### 7. `WidgetManifest` rides `0x03 AdmitState`, never `0x02 AdmitContract`
`WidgetManifest` (`gamecult.thing3.widget_manifest.v1`) is admitted as provider state (`0x01 SchemaCatalog` + `0x03 AdmitState` at record key `"thing:widgets"`). Sending a `WidgetManifest` over `0x02 AdmitContract` is rejected because `thing-state` reserves `0x02` for the five contract document types defined in [`crates/thing-contract/src/gen/documents.rs`](../../crates/thing-contract/src/gen/documents.rs): `SurfaceDocument`, `CompositionDocument`, `CommandInvocation`, `CommandResult`, and `AssetCatalog`.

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
Rust's `#[derive(DatabaseEntry)]` writes `snake_case` field names to the schema catalog in `PascalCase` (`cpu_pct` becomes `"CpuPct"`). Use `#[derive(Fields)]` (`HostMetrics::CPU_PCT`) for compile-time field references, and set `#[cultcache(type = "...", schema = "...")]` to identical strings: omitting `schema` causes both `#[derive(Fields)]` and `#[derive(DatabaseEntry)]` to default `SCHEMA_NAME` to the Rust struct name (`"HostMetrics"`), ignoring `type`, which mismatches when `type` is a namespaced string like `"my.metrics.v1"`.

### 12. Numeric `Text` bindings require `Format`; derived styling uses `ValueTransform`
Thing never coerces numbers or booleans into strings automatically. Attach a formatter when binding non-string fields to `TextNode`:
- **Rust:** `.number_format(precision, percent, unit)`, `.duration()`, `.timestamp()`, or `.affix(prefix, suffix)` on `FieldBind<T>`.
- **C#:** `stateRef.Bind(x => x.Value, precision, percent, unit)`, `.FormatNumber(precision, percent, unit)`, `.Duration()`, `.Timestamp()`, or `.Affix(prefix, suffix)` on typed `Bind<T>`.
- **TypeScript:** `formatNumber(bind(ref, key), precision, percent, unit)`, `formatDuration(...)`, `formatTimestamp(...)`, or `formatAffix(...)` on `TypedBind<T>`.

For derived colors, progress widths, or visibility flags (`ThresholdColor`, `LinearMap`, `CompareBool`, `StringEq`), chain `ValueTransform` helpers (`threshold_color` / `ThresholdColor` / `thresholdColor`, `map_range` / `MapRange` / `mapRange`, `gt` / `Gt` / `gt`, `eq_str` / `EqStr` / `eqStr`) directly onto typed bindings. A `Bind` cannot carry both a `Format` and a `ValueTransform`.

### 13. Hosts never scan OS fonts
`HbGpuMeasure`, `WebMeasure`, and `thing-ffi` disable OS font discovery so text shaping stays identical across platforms. Register at least one TTF or OTF font file before stepping frames, or text measures zero width and renders zero glyphs.

### 14. `thing-ffi` view pointers expire on the next `thing_host_*` call
Pointers inside `ThingFrameView`, `ThingGpuFrameView`, `ThingAtlasDelta`, `thing_host_last_error`, and `thing_host_confirming` borrow internal per-host arenas and become invalid on the very next `thing_host_*` call on that `ThingHost`. Copy any `outbound` MessagePack payloads or `resume_bytes` slices before calling `thing_host_compile_gpu` or `thing_host_step`.

### 15. `thing_host_compile_gpu` requires monotonic `frame_id >= 1` and handles `ResetPending`
`frame_id == 0` is reserved as the none-completed sentinel (`completed_frame_id == 0` on Frame 1), so every call to `thing_host_compile_gpu` must pass `frame_id >= 1` and advance `frame_id` strictly even after `THING_ERR_COMPILE`. When `ThingCompileError.kind` is `THING_COMPILE_ERR_RESET_PENDING` (`12u`, from `AtlasError::ResetPending`) or `THING_COMPILE_ERR_PERSISTENT_FULL` (`13u`, from `AtlasError::PersistentAtlasFull`), drain pending GPU frames up to `wait_for_frame_id` and pass the updated `completed_frame_id` on the next `frame_id`.

### 16. `DragConfig` cannot sit under `HitMode::Ignore`, and HUD root containers stay `HitMode::Auto`
`thing-core` rejects `DragConfig` placed on or inside a `HitMode::Ignore` subtree (or inside `tooltip_node`) and rejects `DragConfig` combined with `on_pointer` on the same node (`Code::InvalidInteraction`). For a full-viewport game HUD overlay, keep the root HUD `Box` as `HitMode::Auto` with no background or border so empty space leaves `HostHints.over_surface` as `false` (passing clicks through to the 3D scene) while child panels and draggable slots remain interactive.

### 17. Gradients default to `ObjectBoundingBox` `[0..1]` coordinates
`LinearGradient` and `RadialGradient` default to `GradientUnits::ObjectBoundingBox`, where `(0.0, 0.0) -> (1.0, 1.0)` spans the node's own bounding box (matching CSS/SVG `objectBoundingBox`). Use `user_space()` (Rust), `GradientUnits.UserSpace` / `Ui.LinearUserSpace(...)` (C#), or `{ units: "userSpace" }` (TypeScript) only when pixel-space coordinates are intentional.

### 18. `ellipsis(true)` clamps to 1 line unless `max_lines` is set
`TextNode.ellipsis(true)` defaults to 1-line ellipsis clamping even though `wrap` defaults to `true`. Set `.max_lines(n)` / `.MaxLines(n)` / `maxLines: n` whenever multi-line ellipsis clamping is wanted.

### 19. Browser `OP_IMAGE` blocks `data:image/svg+xml` and protocol-relative `//` or `/\` URIs
`@gamecult/thing-web` only loads `https://`, `http://`, `blob:`, `asset://`, validated same-origin `/` paths (rejecting `//` and `/\`), and raster `data:image/*` (`png`, `jpeg`, `jpg`, `webp`, `gif`, `avif`, `bmp`). Blocked URIs and load failures invoke `onImageError` and paint a non-blank placeholder instead of throwing.
