# Thing 3 Substrate Map

> **Baseline:** `feat/thing3` @ `b9f89c2` (Thing 3 Loud Rebuild: Phase 0a purge, Phase 0b shaping/stroke/atlas, Cuts 1–5a).
> **Target specification & model page:** [`docs/thing3-target.md`](thing3-target.md).

---

## 1. Substrate Overview & Workspace Layout

`contracts/thing3/thing.cult.ron` (locked by `contracts/thing3/thing.lock`) is the single schema source of truth for the `gamecult.thing3.*` wire contract, compiled by `CultLib/tools/cultgen` across Rust, C#, and TypeScript.

- **External dependency pin:** `GameCult/CultLib` rev `a24b1492d143876e34268ae70cf8c563592b42a4` (`a24b1492`) in root `Cargo.toml` (`cultcache-rs`, `default-features = false` at workspace root); `cultgen` (codegen + parity gate); `CultPayloadDepth.Check` (`GameCult.Caching.MessagePack`) and `check_payload_depth` (`cultcache-rs`). C# and TS resolve sibling `..\CultLib` by default (`-p:CultLibRoot=...` in MSBuild).

### Rust Workspace Crates (`crates/`, 12 members)

| Crate | Kind | Substrate Role |
|---|---|---|
| `thing-contract` | `rlib` | Generated `gamecult.thing3.*` wire types (`src/gen/`), domain newtypes, `keys.rs`, slim `authoring` (`Ui`, `StateRef<S>`, `FieldRef`, `ProviderSurface`), `wire` (`wire::ws` `0x01..=0x05, 0x10`, `WidgetManifest` helpers), and feature-gated `serve` (`serve_widget`). |
| `thing-contract-derive` | `proc-macro` | `#[derive(Fields)]` (and `#[derive(ThingFields)]` alias) emitting compile-time `FieldRef` constants and `StateSchema`/`StateRecord` metadata. |
| `thing-core` | `rlib` | Pure frame engine (`Core::frame`): composition expansion (`resolve`), reactive binding (`bind`), Flexbox/Grid layout via `taffy 0.16` (`layout`), focus/editing/IME/drafts/0ms local visual state/hit-testing (`input`), command lifecycle (`command`), and flat Y-down `RenderIr` + `expand_stroke` (`render`). |
| `thing-text` | `rlib` | Shared Unicode bidi (`unicode-bidi`), UAX #24 script resolution (`icu_properties`), fallback chains, 7-stage HarfBuzz-compatible shaping, and UAX #14 line breaking (`icu_segmenter`, `unicode-segmentation`). |
| `thing-state` | `rlib` | Positional MessagePack decoder (`decode`) mapping provider arrays by `SchemaCatalogMember` rows into `StateValue` trees, plus `RecordStore` (`StatePort` store, `TYPE == SCHEMA_NAME`, optional `store` feature). |
| `thing-hbgpu` | `rlib` | HarfBuzz GPU glyph/path encoder (`HbGpuEncoder`), persistent/dynamic ring atlas (`HbGpuAtlas`), `HbGpuMeasure`, `GpuFrameCompiler` (`CompiledFrame`/`GpuFrame`), and GLSL/HLSL/MSL shader sources. |
| `thing-ffi` | `cdylib`+`rlib` | C99/C11 shared library (`include/thing_ffi.h`, `THING_FFI_ABI_VERSION = 4`) owning isolated `ThingHost` instances (`Core`, `RecordStore`, `HbGpuEncoder`, `HbGpuAtlas`, `GpuFrameCompiler`). |
| `thing-native` | `rlib` + 2 bins | Desktop `winit 0.30.13` + `wgpu 30.0.0` host (`thing-native`, `ansuz`), multi-provider `AnsuzHost` bento mosaic (`mosaic.rs`), `hbgpu_wgpu.rs`, `ws_client.rs` (`tungstenite`), and Windows Acrylic backdrop. |
| `thing-web` | `cdylib`+`rlib` | Rust/WASM (`wasm-bindgen`, `wasm32-unknown-unknown`) host (`ThingWeb`), `WebMeasure` (`harfrust` + `thing-text`), and `skrifa` `SvgPen` `GlyphCache`. |
| `thing-starfire-dash` | `rlib` + bin | Loopback (`127.0.0.1:18891`) local Starfire telemetry provider (`starfire-dash`, `StarfireWidgetProvider`, Antigravity/jobs/host collectors). |
| `thing-yggdrasil-dash` | `rlib` + bin | Private WireGuard (`10.77.0.1:18890`) telemetry provider (`yggdrasil-dash`, `DashboardProvider`/`WidgetModeProvider`, nginx/optional `geoip`/anubis/systemd/cultcache/mind telemetry collectors). |
| `thing-testkit` | `rlib` (dev-only) | Shared fixture loaders, `MemState`, `SeqIds`, test builders, and golden helpers (`THING_BLESS=1`). |

### Cross-Language Packages & Contracts

| Surface | Path | Runtime / Deps | Substrate Role |
|---|---|---|---|
| `@gamecult/thing-contract` | `packages/thing-contract/` | TypeScript/Node; `@gamecult/cultcache-ts` | Generated codecs (`src/gen/`), `keys.ts`, `wire.ts`, `ws.ts`, and `./authoring` (`src/authoring/`: `ui`, `bind`, `serveWidget`). |
| `@gamecult/thing-web` | `packages/thing-web/` | TypeScript ESM; zero runtime npm deps | Browser host (`mountThingWeb`, Canvas 2D `paintFrame`, hidden `<textarea>` `ImeBridge`, DPR resize, `ThingWsClient`). |
| `GameCult.Thing.Contract` | `packages/GameCult.Thing.Contract/` | C# `netstandard2.1`; `GameCult.Caching`, `GameCult.Caching.MessagePack`, `System.Collections.Immutable` | Generated wire types (`Gen/`), `ThingKeys` (`Keys.cs`), `ThingWsFrame` (`WsFrame.cs`), `WidgetManifest` (`WidgetManifest.cs`), `Authoring/` (`Ui`, `StateRef<T>`, `ThingProvider`, `ValConversions`). Tests in `tests/GameCult.Thing.Contract.Tests/`. |
| Thing 3 contract & vectors | `contracts/thing3/` | RON + JSON lock + binary MessagePack | `thing.cult.ron`, `thing.lock`, `parity/{type-names.txt,catalog-members.tsv}`, `vectors/*.msgpack`. |

---

## 2. Authority & Ownership Map

| Decision | Single Authoritative Owner | Key Inputs | Key Outputs |
|---|---|---|---|
| Wire schema & ordinals | `contracts/thing3/thing.cult.ron` + `thing.lock` | Schema edits + `cultgen lock --update` | Canonical types, slots, domains, tombstones |
| Generated wire code | `CultLib/tools/cultgen` | `thing.cult.ron`, `thing.lock` | `gen/` (Rust/TS), `Gen/` (C#), `contracts/thing3/parity/` |
| Payload depth & trailing-byte check | `cultcache_rs::check_payload_depth` (Rust), `CultPayloadDepth.Check` (C# `WsFrame.cs`/`WidgetManifest.cs`/`ThingProvider.cs`), `@gamecult/cultcache-ts` (TS) | Raw MessagePack slice + direction | Ok or depth/malformed refusal (256-container cap) |
| State admission & queries | `thing-state::RecordStore` (`crates/thing-state/src/store.rs`) + `decode` | `0x01 SchemaCatalog`, `0x02 AdmitContract`, `0x03 AdmitState`, `0x04 RemoveRecord` | `StatePort` reads/subscriptions; enforces `TYPE == SCHEMA_NAME` (`WidgetManifest` rides `0x03` at `"thing:widgets"`) |
| Layout, binding, render IR & commands | `thing-core::Core` (`crates/thing-core`) | `FrameInput`, `Ports { state, ids }`, `Box<dyn Measure>`, `Theme` | `FrameOutput { ir: RenderIr, diagnostics, next_wake, outbound, effects, ime, clipboard }`; `BoxStyle.inset` (`InsetVal`) is sole dynamic layout offset |
| Local visual state & `HostHints` | `thing-core::input::Input` + `hit` | `InputEvent`s (incl. `buttons`, `CursorLeft`), `Rendered`/`LaidTree`, `now` | Ephemeral `:hover`, `:active`, `:focus`, `:disabled`, `:drag_over` (`StyleOverride` precedence `base < :focus < :hover < :active < :drag_over < :disabled`, zero relayout), 450 ms `TOOLTIP_DELAY_MS` (`next_wake`), `CursorShape` (`0..=11`), `HostHints` |
| Text shaping & line breaking | `thing-text::TextEngine` (`crates/thing-text`) | `TextRequest`, `FontBackend` (`HbGpuMeasure` or `WebMeasure`) | Bidi runs, UAX #24 script resolution, fallback chains, shaped glyphs, UAX #14 line breaks |
| Vector stroke expansion | `thing-core::render::stroke::expand_stroke` | `PathOp` contours + `StrokeStyle` | Wound filled `PathOp` contours; shared by `thing-hbgpu` and `thing-web` for simultaneous `PathNode` `fill` + `stroke`/`stroke_paint` |
| GPU atlas & batch compilation | `thing-hbgpu` (`HbGpuAtlas`, `HbGpuEncoder`, `HbGpuMeasure`, `GpuFrameCompiler`) | `RenderIr`, registered TTF/OTF fonts, frame IDs | `CompiledFrame` / `GpuFrame` batches, `AtlasDelta`, GLSL/HLSL/MSL shaders |
| C ABI host bridge | `thing-ffi` (`THING_FFI_ABI_VERSION = 4`, `include/thing_ffi.h`) | C caller `ThingInput` (incl. `buttons`, `THING_INPUT_CURSOR_LEFT = 9`), records, fonts | Arena-borrowed `ThingFrameView`, `ThingGpuFrameView`, `ThingAtlasDelta`, `ThingHostHints` |
| Native desktop / mosaic host | `thing-native` (`thing-native`, `ansuz`, `AnsuzHost`, `mosaic.rs`, `hbgpu_wgpu.rs`, `ws_client.rs`) | `providers.toml` / `--url` / `--demo`, `winit` events, `0x01..=0x05` WS frames | `wgpu` surface rendering, bento tile mosaic (`/ws?mode=widgets`), `0x10` outbound frames |
| Web / WASM host | `crates/thing-web` (`ThingWeb`, `WebMeasure`, `GlyphCache`) + `packages/thing-web` (`mountThingWeb`, `paintFrame`, `ImeBridge`, `ThingWsClient`) | `0x01..=0x05` WS bytes, DOM pointer/key/IME/wheel/`pointerleave` events | `RENDER_IR_VERSION = 2` flat typed buffers, Canvas 2D draw, CSS cursor (`0..=11`), `0x10` outbound frames |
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
  - Reactive `PathNode` setting `cache_key` when `ops` contain `Val::Bind` or `Val::Param` (`resolve::expand` and `lower_path` force `cache_key = None` and emit `Code::StyleValueInvalid("cache_key")`).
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

### Retired Thing 1 / Thing 2.1 Surfaces

| Retired Surface | Disposition |
|---|---|
| `parked/thing1-eve` (`70f40d0`) | Purged on `main` (`7d1ffa5`). |
| `parked/thing-tui` + `Metrics::Cells` (`70f40d0`) | Purged on `main` (`7d1ffa5`). |
| Thing 2.1 `v1`/`v2`/`v3` hand-written codecs & `VersionGate.{cs,ts}` | Replaced by `cultgen`-generated `gamecult.thing3.*` types and `thing.lock`. |
| `SurfaceSlot` shims | Replaced by reactive `Val<T>`, `DimensionVal`, `ColorVal`, and `BoxStyle.inset` (`InsetVal`). |
| `SurfaceVectorState` / `HostVectorState` telemetry rebuilds | Replaced by reactive bindings + `0x03 AdmitState` byte-diffs (retaining only a minimal `StructuralSurface` forwarder in `thing-yggdrasil-dash` for `vector_sparkline` / structural swaps). |
| Legacy `ThingChoice` / `ThingInspect` authoring (~12.7k LOC) | Replaced by slim `authoring` modules (`#[derive(Fields)]`, `Ui`, `StateRef<T>`, `serve_widget` / `ThingProvider.ServeAsync` / `serveWidget`). |
| Hand-rolled `WsFrame.cs` depth walker (`612-758`) | Replaced by `CultPayloadDepth.Check`. |
| Hardcoded `"rgb(255, 255, 255)"` stroke fallback (`paint.ts:836`) | Replaced by explicit `PathNode.stroke_paint` + `expand_stroke`. |

### Superseded Historical Docs

Historical Thing 1 (`docs/eve-*`, `docs/surface-contract-v1.md`, `docs/cultmesh-streaming-ui-framework.md`, `docs/world-state-lowering.md`, etc.) and Thing 2 (`docs/thing2-map.md`, `docs/thing2-target.md`, `docs/thing2-build-spec.md`, `docs/thing-campaign.md`, `docs/thing-cut-*.spec.json`, `docs/research/thing2-*.md`) documents remain in `docs/` as historical archive only; live architecture is owned by `docs/thing3-target.md` and this map.
