# Thing 3 Substrate Map

> **Baseline:** `main` @ `82e791f` (Thing 3 foundation + Cuts H1–H14; 11 blind adoption critic rounds).
> **Target specification & model page:** [`docs/thing3-target.md`](thing3-target.md).

---

## 1. Substrate Overview & Workspace Layout

`contracts/thing3/thing.cult.ron` (locked by `contracts/thing3/thing.lock`) is the single schema source of truth for the `gamecult.thing3.*` wire contract, compiled by `CultLib/tools/cultgen` across Rust, C#, and TypeScript.

- **External dependency pin:** `GameCult/CultLib` rev `a24b1492d143876e34268ae70cf8c563592b42a4` (`a24b1492`) in root `Cargo.toml` (`cultcache-rs`, `default-features = false` at workspace root); `cultgen` (codegen + parity gate); `CultPayloadDepth.Check` (`GameCult.Caching.MessagePack`) and `check_payload_depth` (`cultcache-rs`). C# and TS resolve sibling `..\CultLib` by default (`-p:CultLibRoot=...` in MSBuild).

### Rust Workspace Crates (`crates/`, 12 members)

| Crate | Kind | Substrate Role |
|---|---|---|
| `thing-contract` | `rlib` | Generated `gamecult.thing3.*` wire types (`src/gen/`), domain newtypes, `keys.rs`, slim `authoring` (`Ui`, `StateRef<S>`, `FieldRef`, `FieldBind<T>`, `ValueTransform`, `StyleClass`, `PlotBuilder`, `DragBuilder`, `tooltip_node`, `ButtonBuilder::arg`, `TextBuilder::ellipsis`, `TextSpan`/`rich_text`, `ProviderSurface`), `wire` (`wire::ws` `0x01..=0x05, 0x10`, `DRAG_EVENT_SCHEMA`, `WidgetManifest` helpers), and feature-gated `serve` (`serve_widget`, `serve_widget_with_state`, `StateHandle`, concurrent `Fn + Send + Sync` handler, causal FIFO, strict `Origin`, `ws_path`, `503`/`1008` backpressure). |
| `thing-contract-derive` | `proc-macro` | `#[derive(Fields)]` (and `#[derive(ThingFields)]` alias) emitting compile-time `FieldRef` constants and `StateSchema`/`StateRecord` metadata. |
| `thing-core` | `rlib` | Pure frame engine (`Core::frame`): composition expansion (`resolve`), reactive binding + `ValueTransform` (`bind`), Flexbox/Grid layout via `taffy 0.16` (`layout`), focus/editing/IME/drafts/0ms local visual state/client-owned drag ghosts/hit-testing (incl. `PathNode` alpha-0 fill/stroke & split pre-expanded stroke parity matching `BoxNode`)/`would_start_pointer_press`/`clear_focus` (`DragPhase::Cancel` + `PointerPhase::Cancel`) (`input`), `Lane::LiveValue` coalescing + `Button.arg` (`command`), and flat Y-down `RenderIr` (incl. `lower_path` split lowering when `stroke_styled` combines with pre-expanded `PathOp`s) + `expand_stroke` (`PathOp::Line` + `StrokeCap::Round` bitangent capsules) + `PlotNode` 2-op gradient area charts + post-Taffy `translate`/`z_order` & host `set_node_transforms`/`scroll_to` + `StyleClass` cascading + `ObjectBoundingBox` `[0..1]` gradients + rich `tooltip_node` with pre-dwell cursor-X anchoring (`render`). |
| `thing-text` | `rlib` | Shared Unicode bidi (`unicode-bidi`), UAX #24 script resolution (`icu_properties`), fallback chains, 7-stage HarfBuzz-compatible shaping, cross-span `TextSpan` shaping + UAX #14 line breaking with 1-line DWIM `ellipsis(true)` (`icu_segmenter`, `unicode-segmentation`), bounded 2048-entry LRU shaping cache (bypassing `> 4096` B strings), and shared `COLR`/`CPAL` + `CBDT`/`CBLC`/`sbix` emoji extraction (`emoji.rs`, `skrifa`, `png`). |
| `thing-state` | `rlib` | Positional MessagePack decoder (`decode`) mapping provider arrays by full `SchemaCatalogMember` rows into `StateValue` trees, plus `RecordStore` (`StatePort` store, `TYPE == SCHEMA_NAME`, checked `admit_contract_checked` / `admit_registered_state_checked` with stale-record eviction, optional `store` feature). |
| `thing-hbgpu` | `rlib` | HarfBuzz GPU glyph/path encoder (`HbGpuEncoder`) with multi-face fallback, `COLR`/`CPAL` (default palette `0`), `CBDT`/`CBLC`/`sbix` bitmap emoji (`GpuBatchKind::BitmapGlyph`, `bitmap_cache` bounded at `512` glyphs / `32 MiB`), static-variant or synthesized `+0.2125` italic / `GPU_INSTANCE_FLAG_FAUX_BOLD`, persistent/dynamic ring atlas (`HbGpuAtlas`), `HbGpuMeasure`, `GpuFrameCompiler` (`CompiledFrame`/`GpuFrame`), single-source `shaders/hbgpu.wgsl` + packed GPU structs, and HarfBuzz GLSL/HLSL/MSL shader sources. |
| `thing-ffi` | `cdylib`+`rlib` | C99/C11 shared library (`include/thing_ffi.h`, `THING_FFI_ABI_VERSION = 7`) owning isolated `ThingHost` instances (`Core`, `RecordStore`, `HbGpuEncoder`, `HbGpuAtlas`, `GpuFrameCompiler`), build-time `naga` (`=30.0.2`) transpiled UI shaders (`thing_ffi_ui_shader_source` requiring `THING_ATLAS_LAYOUT_LINEAR` + `THING_ATLAS_FORMAT_RGBA32I`, `TriangleStrip` 4-vert/instance, premultiplied alpha blending, no depth/culling (`cull_mode: None` for negative-scale parity), MSL 2.3 `buffer(5)` sizes array, and straight-alpha `RGBA8_UNORM` `fs_image` texture contract), `ThingHostConfig` (48B), `ThingFrameView` (176B), `ThingHostHints` (32B), `ThingActiveDrag` (40B), `ThingGpuFrameView` (176B), `ThingGpuGlobals` (32B), `ThingGpuClipRect` (64B), `ThingGpuInstance` (128B), `ThingGpuStop` (32B), `ThingBitmapGlyphUpload` (20B), `ThingStateMember` (64B), `ThingNodeTransform` (48B: `tx`/`ty`/`rotation_rad`/`scale_x`/`scale_y`/`z_order`/`visible`), `ThingStrSlice` (16B), and host seams (`set_node_transforms`/`clear_node_transforms`, `would_start_pointer_press`, `wants_wheel_delta`, `reset_store`, `scroll_to`, `register_font_variant`; `atlas_delta.full_reset != 0` requires dropping cached `bitmap_id` textures). |
| `thing-native` | `rlib` + 2 bins | Desktop `winit 0.30.13` + `wgpu 30.0.0` host (`thing-native`, `ansuz`), multi-provider `AnsuzHost` bento mosaic (`mosaic.rs`), `hbgpu_wgpu.rs` (bounded 100 ms atlas overflow drain), `commands.rs` (pure-Rust `image` PNG/JPEG/WebP/GIF/BMP `data:` & `--asset-dir` decoding with `into_dimensions` decompression-bomb guard), `ws_client.rs` (`tungstenite` + `rustls` `wss://` TLS with cached `ClientConfig`, IPv6 `ServerName` bracket stripping, nonblocking handshake poll, and bounded queues), and Windows Acrylic backdrop. |
| `thing-web` | `cdylib`+`rlib` | Rust/WASM (`wasm-bindgen`, `wasm32-unknown-unknown`) host (`ThingWeb`), `RENDER_IR_VERSION = 3` (`text_meta` `palette`/`synth`), bounded 512-entry FIFO `stroke_cache` (`expand_stroke` reuse), `WebMeasure` (`harfrust` + `thing-text`), `skrifa` `SvgPen` `GlyphCache`, `COLR`/`CPAL` + `CBDT`/`CBLC`/`sbix` emoji, `register_face`/`register_font_variant`, `set_node_transforms`/`scroll_to`, `clear_focus`, `reset_drafts`, `would_start_pointer_press`, `wants_wheel_delta`, `host_hints_at`, and `active_drag_payload`. |
| `thing-starfire-dash` | `rlib` + bin | Loopback (`127.0.0.1:18891`) local Starfire telemetry provider (`starfire-dash`, `StarfireWidgetProvider`, Antigravity/jobs/host collectors) using `PlotNode`, `StyleClass`, `:selected`, `ellipsis`, `ValueTransform`, and `Button.arg`. |
| `thing-yggdrasil-dash` | `rlib` + bin | Private WireGuard (`10.77.0.1:18890`) telemetry provider (`yggdrasil-dash`, `DashboardProvider`/`WidgetModeProvider`, nginx/optional `geoip`/anubis/systemd/cultcache/mind telemetry collectors) using `PlotNode`, `StyleClass`, `:selected`, `ellipsis`, `ValueTransform`, and `Button.arg` (shrunk derived fields and commands). |
| `thing-testkit` | `rlib` (dev-only) | Shared fixture loaders, `MemState`, `SeqIds`, test builders, and golden helpers (`THING_BLESS=1`). |

### Cross-Language Packages & Contracts

| Surface | Path | Runtime / Deps | Substrate Role |
|---|---|---|---|
| `@gamecult/thing-contract` | `packages/thing-contract/` | TypeScript/Node (MIT); `@gamecult/cultcache-ts` | Generated codecs (`src/gen/`), `keys.ts`, `wire.ts`, `ws.ts`, and `./authoring` (`src/authoring/`: `ui`, `richText`/`textSpan`, `TypedBind<T>`, explicit `FieldType`, `ValueTransform` helpers, `serveWidget` with causal FIFO, strict `Origin`, `ws_path`, `503`/`1008`, `removeState` manifest guard). |
| `@gamecult/thing-web` | `packages/thing-web/` | TypeScript ESM (MIT); zero runtime npm deps | Browser host (`mountThingWeb`, `passthrough: true` WebGL overlay mode with `container.style.pointerEvents = "none"` save/restore when `container !== eventTarget`, click-to-3D blur/`clear_focus`, unmodified `Tab` passthrough when `!wantsKeyboard`, 3D camera-drag hover bypass when `activePointer === null && buttons !== 0`, capture-phase `pointerup`/`pointercancel`/`mouseup`/`click` on `window`, off-surface `ItemDrag` `pointermove`/`pointerup`/`mouseup`/`click` passthrough, and boundary `wants_wheel_delta` zoom passthrough, synchronous `wantsKeyboard` refresh on `pointerdown`/`Escape`, `readHostHintsAt`, Canvas 2D `RENDER_IR_VERSION = 3` `paintFrame` with `COLR`/`CBDT`/`sbix` emoji + CCW `COLR_BRUSH_SWEEP` + `colrGlyphCache` LRU 2048, zero-double-alpha faux-bold, `OP_IMAGE` URI allowlist + LRU 512 + `clearImageCache`, `setNodeTransforms`/`scrollTo`, hidden `<textarea>` `ImeBridge`, DPR resize, `ThingWsClient`). |
| `GameCult.Thing.Contract` | `packages/GameCult.Thing.Contract/` | C# `netstandard2.1` (MIT); `GameCult.Caching`, `GameCult.Caching.MessagePack`, `System.Collections.Immutable` | Generated wire types (`Gen/`), `ThingKeys` (`Keys.cs`), `ThingWsFrame` (`WsFrame.cs`, `MaxFrameBytes` = 16 MiB), `WidgetManifest` (`WidgetManifest.cs`), `Authoring/` (`Ui`, `RichText`, `TextSpan.Of`/`Bind`, `StateRef<T>`, typed `Bind<T>`, `BindExtensions`, `ThingProvider` with causal FIFO, strict `Origin`, `wsPath`, `503`/`1008`, `MaxFrameBytes` fragment/frame limits, `RemoveStateAsync` manifest guard, `ValConversions`). Tests in `tests/GameCult.Thing.Contract.Tests/`. |
| Thing 3 contract & vectors | `contracts/thing3/` | RON + JSON lock + binary MessagePack | `thing.cult.ron`, `thing.lock`, `parity/{type-names.txt,catalog-members.tsv}`, `vectors/*.msgpack`. |

---

## 2. Authority & Ownership Map

| Decision | Single Authoritative Owner | Key Inputs | Key Outputs |
|---|---|---|---|
| Wire schema & ordinals | `contracts/thing3/thing.cult.ron` + `thing.lock` | Schema edits + `cultgen lock --update` | Canonical types, slots, domains, tombstones |
| Generated wire code | `CultLib/tools/cultgen` | `thing.cult.ron`, `thing.lock` | `gen/` (Rust/TS), `Gen/` (C#), `contracts/thing3/parity/` |
| Payload depth & trailing-byte check | `cultcache_rs::check_payload_depth` (Rust), `CultPayloadDepth.Check` (C# `WsFrame.cs`/`WidgetManifest.cs`/`ThingProvider.cs`), `@gamecult/cultcache-ts` (TS) | Raw MessagePack slice + direction | Ok or depth/malformed refusal (256-container cap) |
| State admission & queries | `thing-state::RecordStore` (`crates/thing-state/src/store.rs`) + `decode` | `0x01 SchemaCatalog` (full `SchemaCatalogMember` metadata), `0x02 AdmitContract`, `0x03 AdmitState`, `0x04 RemoveRecord` | `StatePort` reads/subscriptions; checked admission (`admit_contract_checked`, `admit_registered_state_checked`) returning explicit decode/schema errors while evicting stale records; enforces `TYPE == SCHEMA_NAME` (`WidgetManifest` rides `0x03` at `"thing:widgets"`) |
| Layout, binding, render IR & commands | `thing-core::Core` (`crates/thing-core`) | `FrameInput`, `Ports { state, ids }`, `Box<dyn Measure>`, `Theme`, host `set_node_transforms`/`scroll_to`/`clear_focus` | `FrameOutput { ir: RenderIr, diagnostics, next_wake, outbound, effects, ime, clipboard }`; `ValueTransform` evaluation; `Lane::LiveValue` coalescing; `Button.arg`; `PlotNode` 2-op gradient lowering; `ObjectBoundingBox` `[0..1]` default gradients; post-Taffy `translate` & `z_order` + host `NodeTransformOverride` (`translate`, `rotation_rad`, `scale`, `z_order`, `visible`; zero relayout, inverse-affine hit/scroll/caret, `Anchor::Node` overlay transform parity, singular-scale modal skip, hides descendants/overlays/focus/IME); `BoxStyle.inset` (`InsetVal`); `clear_focus` drag cancel; `wants_wheel_delta` |
| Local visual state, drag & `HostHints` | `thing-core::input::Input` + `hit` | `InputEvent`s (incl. `buttons`, `CursorLeft`), `Rendered`/`LaidTree`, `now` | Ephemeral `:focus`, `:hover`, `:selected`, `:active`, `:dragging`, `:drag_over`, `:disabled` (`StyleClass` precedence `class.base < inline < class.state < inline.state`, zero relayout), 450 ms `TOOLTIP_DELAY_MS` (`tooltip` & rich `tooltip_node` via `next_wake`, pre-dwell cursor-X anchor), client-owned drag ghost (`DragConfig`, `hide_off_surface`, `DRAG_EVENT_SCHEMA`), `CursorShape` (`0..=11`), `HostHints` (`dragging`, `drag_over_surface`), `wants_wheel_delta`, `would_start_pointer_press`, `ActiveDrag` |
| Text shaping & line breaking | `thing-text::TextEngine` (`crates/thing-text`) + `emoji` | `TextRequest`, `FontBackend` (`HbGpuMeasure` or `WebMeasure`), `TextSpan` runs | Cross-span bidi runs, UAX #24 script resolution, fallback chains, 7-stage HarfBuzz-compatible shaping, bounded 2048-entry LRU shaping cache (`<= 4096` B strings), UAX #14 line breaks, 1-line DWIM `TextNode.ellipsis`, shared `COLR`/`CPAL` + `CBDT`/`CBLC`/`sbix` emoji extraction |
| Vector stroke expansion | `thing-core::render::stroke::expand_stroke` | `PathOp` contours (incl. `PathOp::Line` + `StrokeCap::Round` single-contour bitangent capsules) + `StrokeStyle` | Wound filled `PathOp` contours; shared by `thing-hbgpu` and `thing-web` for simultaneous `PathNode` `fill` + `stroke`/`stroke_paint` |
| GPU atlas & batch compilation | `thing-hbgpu` (`HbGpuAtlas`, `HbGpuEncoder`, `HbGpuMeasure`, `GpuFrameCompiler`) | `RenderIr`, registered TTF/OTF fonts + variants + fallback chain, frame IDs | `CompiledFrame` / `GpuFrame` batches (incl. `GpuBatchKind::BitmapGlyph` for `CBDT`/`CBLC`/`sbix` with `bitmap_cache` bounded at `512` glyphs / `32 MiB`, `COLR`/`CPAL` default palette `0`, static-variant or `+0.2125` / `GPU_INSTANCE_FLAG_FAUX_BOLD` synthesis), `AtlasDelta`, single-source `shaders/hbgpu.wgsl`, HarfBuzz GLSL/HLSL/MSL shaders |
| C ABI host bridge | `thing-ffi` (`THING_FFI_ABI_VERSION = 7`, `include/thing_ffi.h`) | C caller `ThingInput` (incl. `buttons`, `THING_INPUT_CURSOR_LEFT = 9`, `THING_INPUT_TEXT` clipboard paste), records, fonts/variants, `ThingNodeTransform` (48B) | Build-time `naga` (`=30.0.2`) transpiled UI shaders (`thing_ffi_ui_shader_source`: WGSL / drop-in HLSL SM 5.0 `ByteAddressBuffer` + `t0`/`s0` + `cbuffer _NagaConstants` / MSL 2.3 requiring runtime buffer-sizes array at `buffer(5)` / right-side-up GLSL 430 with `logical_pos` clipping; keep `cull_mode: None` for negative-scale parity; `fs_image` expects straight-alpha `RGBA8_UNORM` textures, never `RGBA8_UNORM_SRGB` or premultiplied), arena-borrowed `ThingFrameView` (176B), `ThingGpuFrameView` (176B), `ThingBitmapGlyphUpload` (20B), `ThingAtlasDelta` (48B; `full_reset != 0` or atlas recreation must drop cached `bitmap_id` textures), `ThingHostHints` (32B), `ThingActiveDrag` (40B), `thing_host_set_node_transforms`/`clear_node_transforms`, `thing_host_would_start_pointer_press`, `thing_host_wants_wheel_delta`, `thing_host_reset_store`, `thing_host_scroll_to`, `thing_host_register_font_variant` |
| Native desktop / mosaic host | `thing-native` (`thing-native`, `ansuz`, `AnsuzHost`, `mosaic.rs`, `hbgpu_wgpu.rs`, `ws_client.rs`) | `providers.toml` / `--url` / `--demo`, `winit` events, `0x01..=0x05` WS frames | `wgpu` surface rendering, bento tile mosaic (`/ws?mode=widgets`), `0x10` outbound frames |
| Web / WASM host | `crates/thing-web` (`ThingWeb`, `WebMeasure`, `GlyphCache`) + `packages/thing-web` (`mountThingWeb`, `readHostHintsAt`, `paintFrame`, `ImeBridge`, `ThingWsClient`) | `0x01..=0x05` WS bytes, DOM pointer/mouse/click/key/IME/wheel/`pointerleave` events (`passthrough: true` capture-phase `eventTarget`) | `RENDER_IR_VERSION = 3` flat typed buffers (`text_meta` `palette`/`synth`), Canvas 2D draw (`COLR`/`CPAL` offscreen layers + `colrGlyphCache` LRU 2048, `CBDT`/`sbix` emoji, zero-double-alpha faux-bold + `+0.2125` italic, `OP_IMAGE` allowlist + LRU 512), CSS cursor (`0..=11` + `eventTarget` restore), `WebHostHints`, `wants_wheel_delta`, `clear_focus`, `reset_drafts`, `would_start_pointer_press`, `active_drag_payload`, `fail_disconnected_invocation`, `setNodeTransforms` (`rotationRad`/`scaleX`/`scaleY`)/`scrollTo`/`clearImageCache`, `0x10` outbound frames |
| Live dashboard providers | `thing-yggdrasil-dash` (`DashboardProvider` / `WidgetModeProvider`), `thing-starfire-dash` (`StarfireWidgetProvider`) | Collectors (nginx/geoip/anubis/systemd/cultcache/mind; agy/jobs/host), `0x10 CommandInvocation` | `WidgetManifest`, `SurfaceDocument`s (`0x02` once per structural change), diff-only `0x03 AdmitState`, `CommandResult` replies |

---

## 3. Derived State & Forbidden Writers

- **Generated contract outputs (derived-only via `cultgen`, gated by `cultgen check`):**
  - `crates/thing-contract/src/gen/`
  - `packages/GameCult.Thing.Contract/Gen/`
  - `packages/thing-contract/src/gen/`
  - `contracts/thing3/parity/` (`type-names.txt`, `catalog-members.tsv`)
- **Build outputs (git-ignored, derived from `wasm-pack` / `wasm-bindgen` + `tsc`):**
  - `packages/thing-web/pkg/`
  - `packages/thing-web/dist/`, `packages/thing-web/dist-test/`
  - `packages/thing-contract/dist/`, `packages/thing-contract/dist-test/`
  - `target/`, `obj/`
- **Ephemeral runtime state (never persisted, never published):**
  - `RenderIr`, `GpuFrame` / `CompiledFrame` / `AtlasDelta`, `HbGpuAtlas` & `GlyphCache` caches
  - `Core` `LocalVisualState` (`hovered`, `drag_over`, `tooltip` in `Input`), `Drafts`, `Focus`, `ScrollOffsets`, `SessionOverlay`, `HostHints`
- **Forbidden writers:**
  - Hand-editing `gen/`, `Gen/`, or `contracts/thing3/parity/`.
  - Custom C# depth walkers (`WsFrame.cs` and `WidgetManifest.cs` must call `CultPayloadDepth.Check`).
  - `thing-core` writing typed provider state (`Core` emits only `CommandInvocation` in `FrameOutput.outbound`).
  - Dashboards/providers republishing `0x02 AdmitContract` on telemetry ticks (telemetry ticks emit diff-only `0x03 AdmitState`).
  - Reactive `PathNode` setting `cache_key` when `ops` contain `Val::Bind` or `Val::Param` (`resolve::expand` and `lower_path` force `cache_key = None` and emit `Code::StyleValueInvalid("cache_key")`; static paths have their `cache_key` scoped per `surface_key` automatically via `scope_path_cache_key`).
  - `DragConfig` placed on or inside a `HitMode::Ignore` subtree or `tooltip_node`, or combined with `on_pointer` on the same node (`resolve::validate` emits `Code::InvalidInteraction`).
  - Unguarded non-loopback/public binds in `serve_widget`, `serveWidget`, `ThingProvider.ServeAsync(httpPrefix)`, `starfire-dash`, or `yggdrasil-dash`.

---

## 4. Shared Paths, Ports & Live Deployment Surfaces

| Surface | Endpoint / Port | Bind Guard | Live Paths & Runtime Config |
|---|---|---|---|
| `yggdrasil-dash` (Yggdrasil WireGuard) | `10.77.0.1:18890` (`http://.../healthz`, `ws://.../ws`, `ws://.../ws?mode=widgets`) | `net_guard.rs` permits loopback, RFC 1918, and IPv6 ULA (`fc00::/7`); refuses `0.0.0.0`/`::`/public unless `--allow-non-private` | Binary: `/opt/gamecult/yggdrasil-dash/current/yggdrasil-dash` (built with `--features geoip`). Unit: `yggdrasil-dash.service` (`User=ygg-dash`). Web root: `/opt/gamecult/yggdrasil-dash/web/{pkg,dist,assets}` (requires `assets/font.ttf`). Read-only inputs: `/var/log/nginx/{access.log,forge-passed.log}`, `/var/lib/yggdrasil-dash/geoip/*.mmdb`, `/var/lib/mind-heartbeat/heartbeat.cc`, `/var/lib/gamecult/idunn-projection/incidents.cc`. |
| `starfire-dash` (Windows loopback) | `127.0.0.1:18891` (`http://.../healthz`, `ws://.../ws`, `ws://.../ws?mode=widgets`) | `net_guard.rs` permits loopback (`127.0.0.0/8`, `::1`) only unless `--allow-non-private` | Deployed alongside `ansuz.exe` under `%LOCALAPPDATA%\GameCult\Ansuz\starfire-dash.exe`. |
| `ansuz` (`thing-native` widget host) | Connects to `providers.toml`, `$ANSUZ_URL`, or default `ws://10.77.0.1:18890/ws` | `--asset-dir` path confinement for local `ImageNode` URIs | `%LOCALAPPDATA%\GameCult\Ansuz\{starfire-dash.exe,ansuz.exe,providers.toml}`. |

---

## 5. Verification Layers

| Layer | Exact Command | Notes |
|---|---|---|
| Rust workspace | `cargo test --workspace --locked` | If C99 `cc` is absent from `PATH`, append `-- --skip abi_layout_and_c99_header_parity`. |
| Yggdrasil GeoIP | `cargo test -p thing-yggdrasil-dash --features geoip --locked` | Release binary build: `cargo build --release -p thing-yggdrasil-dash --features geoip --locked`. |
| WASM target & bundle | `cargo check -p thing-web --target wasm32-unknown-unknown --locked` | Web package build: `wasm-pack build crates/thing-web --target web --out-dir ../../packages/thing-web/pkg` (or `cargo build --release -p thing-web --target wasm32-unknown-unknown` + `wasm-bindgen --target web`). |
| Schema & parity gate | `cultgen check contracts/thing3/thing.cult.ron --lock contracts/thing3/thing.lock --rs crates/thing-contract/src/gen --cs packages/GameCult.Thing.Contract/Gen --ts packages/thing-contract/src/gen --parity contracts/thing3/parity` | Fails on 1-byte drift in `gen/`, `Gen/`, or `contracts/thing3/parity/`. |
| C# contract suite | `dotnet test tests/GameCult.Thing.Contract.Tests/GameCult.Thing.Contract.Tests.csproj` | Requires sibling `CultLib` checkout or `-p:CultLibRoot=...`. |
| TS contract suite | `cd packages/thing-contract && npm ci && npm test` | Runs `tsc -p tsconfig.json && tsc -p tsconfig.test.json && node --test dist-test/test/*.test.js`. |
| TS web host suite | `cd packages/thing-web && npm install && npm test` | Runs `tsc -p tsconfig.json && tsc -p tsconfig.test.json && node --test dist-test/test/*.test.js`. |

---

## 6. Retired Surfaces & Superseded Docs

### Retired Legacy Surfaces

| Retired Surface | Disposition |
|---|---|
| `parked/thing1-eve` (`70f40d0`) | Purged on `main` (`7d1ffa5`). |
| `parked/thing-tui` + `Metrics::Cells` (`70f40d0`) | Purged on `main` (`7d1ffa5`). |
| Legacy `v1`/`v2`/`v3` hand-written codecs & `VersionGate.{cs,ts}` | Replaced by `cultgen`-generated `gamecult.thing3.*` types and `thing.lock`. |
| `SurfaceSlot` shims | Replaced by reactive `Val<T>`, `DimensionVal`, `ColorVal`, `TranslateVal`, and `BoxStyle.inset` (`InsetVal`). |
| `SurfaceVectorState` / `HostVectorState` / `vector_sparkline` telemetry rebuilds | Deleted; replaced by `PlotNode` (2-op gradient area charts + `extra_series`) and `[0..1]` `ObjectBoundingBox` gradients. |
| Legacy `ThingChoice` / `ThingInspect` authoring (~12.7k LOC) | Replaced by slim `authoring` modules (`#[derive(Fields)]`, `Ui`, `StateRef<T>`, `serve_widget` / `serve_widget_with_state` / `ThingProvider.ServeAsync` / `serveWidget`). |
| TypeScript `inferTypeName` & C# untyped `Bind` implicits | Replaced by explicit `FieldType` + `TypedBind<T>` in TypeScript and typed `Bind<T>` + `BindExtensions` in C#. |
| Derived dashboard state fields & per-button filter commands | Collapsed in `thing-yggdrasil-dash` and `thing-starfire-dash` via `ValueTransform`, `StyleClass`, `:selected`, `ellipsis`, and `ButtonNode.arg`. |
| Hand-rolled `WsFrame.cs` depth walker (`612-758`) | Replaced by `CultPayloadDepth.Check`. |
| Hardcoded `"rgb(255, 255, 255)"` stroke fallback (`paint.ts:836`) | Replaced by explicit `PathNode.stroke_paint` + `expand_stroke`. |

### Superseded Historical Docs

Archived earlier design and specification documents (`docs/eve-*`, `docs/surface-contract-v1.md`, `docs/cultmesh-streaming-ui-framework.md`, `docs/world-state-lowering.md`, `docs/thing2-*`, `docs/thing-campaign.md`, `docs/thing-cut-*.spec.json`, `docs/research/thing2-*.md`) remain in `docs/` as historical archive only; live architecture is owned by `docs/thing3-target.md` and this map.
