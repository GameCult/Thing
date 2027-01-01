# Thing Onboarding Guide

These four guides explain how Thing 3 works and walk through building both a **Provider** (which publishes surfaces, streams state updates, and handles commands) and a **Host** (which embeds the layout and rendering engine and connects to providers).

## Prerequisites

- **Rust examples and native host:** A current Rust toolchain (`cargo` and `rustc` supporting Rust edition 2024 as configured in [`crates/thing-contract/Cargo.toml`](../../crates/thing-contract/Cargo.toml)), plus `cmake` and a C/C++ compiler on your `PATH` to build `thing-hbgpu`, `thing-ffi`, and `thing-native`.
- **Running `thing-ffi`'s C99 ABI parity test:** A C99 compiler named `cc` on your `PATH`.
- **Browser host (`@gamecult/thing-web` + WASM `ThingWeb`):** `wasm-pack` and the `wasm32-unknown-unknown` Rust target (`rustup target add wasm32-unknown-unknown`).
- **C# providers (optional):** .NET SDK (`netstandard2.1` target for [`GameCult.Thing.Contract`](../../packages/GameCult.Thing.Contract), `net10.0` for tests) and `CultLib` checked out adjacent to `Thing` (`..\CultLib`).
- **TypeScript providers and `@gamecult/thing-web` (optional):** Node.js 24+ and `CultLib` checked out adjacent to `Thing` (`..\..\..\CultLib\packages\cultcache-ts` relative to `packages/thing-contract`).

See [Dependencies and CultLib](../../README.md#dependencies-and-cultlib) for `Cargo.toml`, `.csproj`, and `package.json` configuration in external projects.

## Run the demo first

Launch the offline `winit` + `wgpu` showcase in `thing-native`:

```sh
cargo run -p thing-native
```

Try hovering buttons to trigger 450 ms tooltips and `:hover` styles, clicking controls to see `:active` feedback, tabbing with `Tab`/`Shift+Tab` to move focus, and dragging sliders or scrollbars.

To launch the multi-widget desktop launcher (`ansuz`) in offline demo mode:

```sh
cargo run -p thing-native --bin ansuz -- --demo
```

## Reading order

1. **[Mental Model](01-mental-model.md)** — the Provider -> WebSocket binary frame -> `thing-state` + `thing-core` -> Renderer loop, why `SurfaceDocument` is sent once, and what the renderer owns locally at 0 ms.
2. **[Build a Provider](02-build-a-provider.md)** — step-by-step reactive widget providers in Rust, C#, and TypeScript, plus `WidgetManifest` (`/ws?mode=widgets`) for multi-provider bento grids.
3. **[Build a Host](03-build-a-host.md)** — embedding Thing via `thing-ffi` (C99 ABI v7), `@gamecult/thing-web` (`mountThingWeb` + WASM `ThingWeb` IR v3), and `thing-native` / Rust `thing-core`.
4. **[Glossary and Gotchas](04-glossary-and-gotchas.md)** — term definitions and common traps when authoring surfaces or integrating a host.
