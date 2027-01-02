# Thing

Thing is a user-interface contract and runtime engine. A service, tool, or game backend (**Provider**) publishes a declarative UI tree (`SurfaceDocument`) and typed data records (`StateRecord`) over a binary WebSocket protocol. Native desktop apps, game engines, and web browsers (**Hosts**) run the shared Rust layout, text-shaping, and interaction engine (`thing-core`) and paint the resulting render commands onto a GPU framebuffer or Canvas 2D.

If you are deciding whether to adopt Thing, read [Should You Use Thing?](docs/why-thing.md). If you are ready to build a provider or embed a host, start with the [Onboarding Guide](docs/onboarding/README.md).

## Run the native demo

Run the built-in `winit` + `wgpu` desktop showcase (requires a current Rust toolchain, `cmake`, and a C/C++ compiler for `thing-hbgpu`):

```sh
cargo run -p thing-native
```

You can also run the multi-widget desktop launcher (`ansuz`) in offline demo mode or point either binary at a live WebSocket provider:

```sh
cargo run -p thing-native --bin ansuz -- --demo
cargo run -p thing-native -- --url ws://127.0.0.1:18890/ws
```

`thing-native` and `ansuz` support both `ws://` (loopback/WireGuard) and `wss://` (TLS-terminated reverse proxies like Caddy/nginx), while the built-in minimal servers (`serve_widget`, `ThingProvider`, `serveWidget`) speak plain `ws://` by default (terminate TLS at your reverse proxy or WireGuard).

Use `Tab` and `Shift+Tab` to move keyboard focus, click controls or drag sliders with the mouse, hover controls for 450 ms to see native tooltips, and press `Escape` to dismiss overlays.

## Repository layout

A single schema file at [`contracts/thing3/thing.cult.ron`](contracts/thing3/thing.cult.ron) (pinned by [`contracts/thing3/thing.lock`](contracts/thing3/thing.lock)) generates the wire types and codecs for Rust, C#, and TypeScript via `cultgen`.

### Rust crates (`Cargo.toml`)

| Crate | Path | Purpose |
| --- | --- | --- |
| `thing-contract` | [`crates/thing-contract`](crates/thing-contract) | Generated `gamecult.thing3.*` wire types (`gen/`), domain types, canonical key helpers, typed authoring builders (`authoring` with `FieldBind<T>`, `ValueTransform`, `StyleClass`, `PlotBuilder`, `DragBuilder`, `tooltip_node`, `ButtonBuilder::arg`, `TextBuilder::ellipsis`, `TextSpan` / `rich_text`), `WidgetManifest`, and the loopback WebSocket provider server (`feature = "serve"`, `serve_widget` / `serve_widget_with_state` + `StateHandle`). |
| `thing-contract-derive` | [`crates/thing-contract-derive`](crates/thing-contract-derive) | Procedural derive macro `#[derive(Fields)]` generating compile-time `FieldRef` constants and `StateRecord` metadata for Rust state structs. |
| `thing-core` | [`crates/thing-core`](crates/thing-core) | Pure frame engine (`Core::frame`): composition expansion, state binding and `ValueTransform` evaluation, Flexbox/Grid layout via Taffy, focus/IME/text editing/drafts, `Lane::LiveValue` coalesced streaming (`on_change`/`on_scrub`), 0 ms local visual state (`:focus`, `:hover`, `:selected`, `:active`, `:dragging`, `:drag_over`, `:disabled`, `StyleClass` precedence, cursors, text and rich `tooltip_node` overlays with cursor-X anchoring, client-owned drag ghosts, post-Taffy `translate`, `z_order`, and host `set_node_transforms` / `scroll_to`), `PlotNode` 2-op gradient area charts, `PathOp::Line` with `StrokeCap::Round`, command lifecycle, and flat `RenderIr`. |
| `thing-text` | [`crates/thing-text`](crates/thing-text) | Unicode bidirectional reordering, script resolution, fallback chains, HarfBuzz-compatible shaping, cross-span rich text (`TextSpan`) shaping + UAX #14 line breaking with native ellipsis truncation, and shared `COLR`/`CPAL` + `CBDT`/`CBLC`/`sbix` emoji extraction. |
| `thing-state` | [`crates/thing-state`](crates/thing-state) | Positional MessagePack decoder (`decode`) mapping provider arrays by schema catalog member rows into `StateValue` trees, plus `RecordStore`, an in-memory `StatePort` with checked schema/contract/state admission. |
| `thing-hbgpu` | [`crates/thing-hbgpu`](crates/thing-hbgpu) | HarfBuzz GPU glyph/path encoder with multi-face fallback, `COLR`/`CPAL` (default palette `0`), `CBDT`/`CBLC`/`sbix` bitmap emoji (`GpuBatchKind::BitmapGlyph`), static/synthesized bold & italic (`+0.2125` shear, `GPU_INSTANCE_FLAG_FAUX_BOLD`), persistent/dynamic atlas (`HbGpuAtlas`), `HbGpuMeasure`, `GpuFrameCompiler`, and single-source [`shaders/hbgpu.wgsl`](crates/thing-hbgpu/shaders/hbgpu.wgsl). |
| `thing-ffi` | [`crates/thing-ffi`](crates/thing-ffi) | C99/C11 shared library (`cdylib`, ABI v7, [`crates/thing-ffi/include/thing_ffi.h`](crates/thing-ffi/include/thing_ffi.h)) exposing isolated `ThingHost` handles, `ThingHostHints`, `ThingActiveDrag`, `thing_ffi_ui_shader_source` (naga-transpiled WGSL/HLSL SM 5.0/MSL 2.3/GLSL 430), `thing_host_set_node_transforms`, `thing_host_would_start_pointer_press`, `thing_host_scroll_to`, `thing_host_register_font_variant`, `thing_host_reset_atlas`, and `THING_BATCH_BITMAP_GLYPH` uploads. |
| `thing-native` | [`crates/thing-native`](crates/thing-native) | Desktop `winit` + `wgpu` host (`thing-native` and the multi-widget desktop launcher `ansuz`) supporting single-provider `--url` sessions and multi-provider `--config` bento grids (`/ws?mode=widgets`). |
| `thing-web` | [`crates/thing-web`](crates/thing-web) | Rust/WebAssembly (`wasm-bindgen`) host (`ThingWeb`) emitting `RENDER_IR_VERSION = 3` (with `text_meta` `palette`/`synth`), `harfrust` (`WebMeasure`), `skrifa` glyph outlines, `COLR`/`CPAL` & `CBDT`/`CBLC`/`sbix` emoji, `register_face`/`register_font_variant`, `set_node_transforms`/`scroll_to`, `host_hints_at`, and `active_drag_payload`. |
| `thing-testkit` | [`crates/thing-testkit`](crates/thing-testkit) | Test builders, fixtures, `MemState`, and golden comparison helpers. |
| `thing-starfire-dash`, `thing-yggdrasil-dash` | [`crates/thing-starfire-dash`](crates/thing-starfire-dash), [`crates/thing-yggdrasil-dash`](crates/thing-yggdrasil-dash) | Reference live telemetry providers. |

### Cross-language packages

- **C# (`netstandard2.1`) contract:** [`packages/GameCult.Thing.Contract`](packages/GameCult.Thing.Contract) — generated wire types (`Gen/`), `Authoring` (`Ui`, `StateRef<T>`, typed `Bind<T>`, `BindExtensions`, `ThingProvider`), `ThingWsFrame`, and `WidgetManifest` (`tests/` in [`tests/GameCult.Thing.Contract.Tests`](tests/GameCult.Thing.Contract.Tests)).
- **TypeScript contract:** [`packages/thing-contract`](packages/thing-contract) — `@gamecult/thing-contract` (generated codecs, keys, `encodeWsFrame`/`decodeWsFrame`) and `@gamecult/thing-contract/authoring` (`ui`, `TypedBind<T>`, explicit `FieldType` maps, `ValueTransform` helpers, and `serveWidget`).
- **TypeScript browser host:** [`packages/thing-web`](packages/thing-web) — `@gamecult/thing-web` (`mountThingWeb`, `passthrough: true` WebGL overlay mode, `readHostHintsAt`, Canvas 2D `RENDER_IR_VERSION = 3` painter with `COLR`/`CBDT`/`sbix` emoji and `OP_IMAGE` URI allowlist/LRU 512, hidden `<textarea>` IME bridge, `setNodeTransforms`/`scrollTo`/`clearImageCache`, and binary WebSocket client).
- **Schema & parity vectors:** [`contracts/thing3`](contracts/thing3) — `thing.cult.ron`, `thing.lock`, binary parity vectors, and `parity/` member manifests.

## Dependencies and CultLib

Thing's schema codegen and binary MessagePack archive format build on **CultLib / CultCache** (`cultcache-rs` in Rust, `GameCult.Caching` in C#, and `@gamecult/cultcache-ts` in TypeScript).

When building inside this repository, the C# and TypeScript packages expect `CultLib` checked out adjacent to `Thing` (`..\CultLib`, or override MSBuild with `-p:CultLibRoot=/path/to/CultLib`).

When adding Thing to a separate project:

- **Rust (`Cargo.toml`):** Providers depend on `thing-contract` (enable `features = ["serve"]` to use `serve_widget`), `cultcache-rs`, and `serde = "1"`. Native hosts add `thing-core`, `thing-state`, and `thing-hbgpu`:
  ```toml
  serde = { version = "1", features = ["derive"] }
  thing-contract = { git = "https://github.com/GameCult/Thing.git", branch = "main", features = ["serve"] }
  thing-core = { git = "https://github.com/GameCult/Thing.git", branch = "main" }    # for Rust hosts
  thing-state = { git = "https://github.com/GameCult/Thing.git", branch = "main" }   # for Rust hosts
  thing-hbgpu = { git = "https://github.com/GameCult/Thing.git", branch = "main" }   # for GPU hosts
  cultcache-rs = { git = "https://github.com/GameCult/CultLib.git", rev = "a24b1492d143876e34268ae70cf8c563592b42a4" }
  ```
- **C# (`.csproj`):** Reference `GameCult.Thing.Contract.csproj` alongside `GameCult.Caching.csproj` and `GameCult.Caching.MessagePack.csproj` from `CultLib`:
  ```xml
  <ProjectReference Include="path\to\Thing\packages\GameCult.Thing.Contract\GameCult.Thing.Contract.csproj" />
  <ProjectReference Include="path\to\CultLib\src\GameCult.Caching\GameCult.Caching.csproj" />
  <ProjectReference Include="path\to\CultLib\src\GameCult.Caching.MessagePack\GameCult.Caching.MessagePack.csproj" />
  ```
- **TypeScript (`package.json`):** Depend on `@gamecult/thing-contract` (and `@gamecult/thing-web` for browser hosts) alongside `@gamecult/cultcache-ts`:
  ```json
  "@gamecult/thing-contract": "file:path/to/Thing/packages/thing-contract",
  "@gamecult/thing-web": "file:path/to/Thing/packages/thing-web",
  "@gamecult/cultcache-ts": "file:path/to/CultLib/packages/cultcache-ts"
  ```

## Building and running tests

### Rust workspace and C ABI library

Building `thing-hbgpu`, `thing-ffi`, and `thing-native` requires `cmake` and a C/C++ compiler on your `PATH`.

Run the Rust test suite across the workspace:

```sh
cargo test --workspace --locked
```

Build the release C99 shared library (`thing_ffi.dll` on Windows, `libthing_ffi.so` on Linux, `libthing_ffi.dylib` on macOS) matching [`crates/thing-ffi/include/thing_ffi.h`](crates/thing-ffi/include/thing_ffi.h):

```sh
cargo build -p thing-ffi --release --locked
```

*(Running `thing-ffi`'s `abi_layout_and_c99_header_parity` test requires a C99 compiler named `cc` on your `PATH`. Without `cc`, run `cargo test --workspace --locked -- --skip abi_layout_and_c99_header_parity`.)*

### C#, TypeScript, and schema parity checks

Run the C# contract tests (requires a sibling `CultLib` checkout adjacent to `Thing`, or `-p:CultLibRoot=...`):

```sh
dotnet test tests/GameCult.Thing.Contract.Tests/GameCult.Thing.Contract.Tests.csproj
```

Run the TypeScript contract tests:

```sh
cd packages/thing-contract
npm ci
npm test
```

Run the TypeScript web host tests:

```sh
cd packages/thing-web
npm install
npm test
```

Verify zero drift between `contracts/thing3/thing.cult.ron` and the generated Rust, C#, and TypeScript wire files in CI or pre-commit using `cultgen` from `CultLib`:

```sh
cultgen check contracts/thing3/thing.cult.ron --lock contracts/thing3/thing.lock --rs crates/thing-contract/src/gen --cs packages/GameCult.Thing.Contract/Gen --ts packages/thing-contract/src/gen --parity contracts/thing3/parity
```

## Documentation

- [Should You Use Thing?](docs/why-thing.md) — architecture, guarantees, and boundaries.
- [Onboarding Guide](docs/onboarding/README.md) — standalone walkthroughs:
  1. [Mental Model](docs/onboarding/01-mental-model.md)
  2. [Build a Provider](docs/onboarding/02-build-a-provider.md)
  3. [Build a Host](docs/onboarding/03-build-a-host.md)
  4. [Glossary and Gotchas](docs/onboarding/04-glossary-and-gotchas.md)

Licensed under the [MIT License](LICENSE) across the Rust workspace, npm packages (`@gamecult/thing-contract`, `@gamecult/thing-web`), and NuGet (`GameCult.Thing.Contract`).
