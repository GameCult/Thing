# Thing Onboarding Guide

Welcome to Thing. These four guides explain how Thing works from first principles and walk you through building both sides of a Thing application: a **Provider** (which publishes screens and handles actions) and a **Host** (which embeds the layout engine and draws to a terminal, desktop window, or game engine).

You do not need prior knowledge of GameCult internals or specialized UI engines to follow these pages. Every new term is defined where it first appears.

## Prerequisites

- **Required to run the demo and Rust examples:** A current Rust toolchain (`cargo` and `rustc`, supporting Rust edition 2024 as configured in each crate's `Cargo.toml`, such as [`crates/thing-contract/Cargo.toml`](../../crates/thing-contract/Cargo.toml)).
- **Required if building `thing-ffi`'s ABI test:** A C99 compiler named `cc` on your `PATH`.
- **Optional (C# providers):** .NET SDK (`netstandard2.1` target for [`GameCult.Thing.Contract`](../../packages/GameCult.Thing.Contract), `net10.0` for tests) and a sibling `CultLib` checkout at `..\CultLib`.
- **Optional (TypeScript providers):** Node.js 24+ and a sibling `CultLib` checkout at `..\..\..\CultLib\packages\cultcache-ts` relative to `packages/thing-contract`.

See [Dependencies and CultLib](../../README.md#dependencies-and-cultlib) for exact `Cargo.toml`, `.csproj`, and `package.json` references when adding Thing to a separate project.

## See Thing work first

Before reading code, run one of the sample screens in your terminal using `thing-tui`:

```sh
cargo run -p thing-tui --example fixture -- f01-swarm-dashboard
```

This command launches [`crates/thing-tui/examples/fixture.rs`](../../crates/thing-tui/examples/fixture.rs), which loads a pre-built surface and sample records from [`crates/thing-testkit/fixtures/`](../../crates/thing-testkit/fixtures/) and runs `thing-core` in terminal cell mode.

Try interacting with the screen:

- Press `Tab` and `Shift+Tab` to move focus between controls.
- Press `Space` or `Enter` on a button (notice the confirmation prompt or state behavior depending on the fixture).
- Run `cargo run -p thing-tui --example fixture -- f04-form` to test a toggle, a slider (Left/Right keys or mouse drag), a `Select` dropdown (`Enter`/`Space` to open, Up/Down to highlight, `Enter` to choose), and a numeric `TextInput`.
- Run `cargo run -p thing-tui --example fixture -- f05-modal-overlay` to see a modal dialog trap keyboard focus (`Escape` dismisses it).
- Press `Ctrl+Q` to quit (or `Ctrl+C` when no text is selected).

## Reading order

1. **[Mental Model](01-mental-model.md)** — plain definitions of Provider, Surface, State record, Host, Core, Draft, CommandInvocation, and CommandResult, traced through a complete form interaction.
2. **[Build a Provider](02-build-a-provider.md)** — how to define state records, build typed UI surfaces and auto-inspectors (`Inspect`), handle captured commands with `ProviderSurface`, and encode wire payloads with `ThingWire` in C#, Rust, and TypeScript.
3. **[Build a Host](03-build-a-host.md)** — how to embed `thing-core` directly in Rust or call `thing-ffi` from C/C++/C#/game engines, draw all 9 `RenderCommand` shapes, forward input, and handle `Embed` rectangles.
4. **[Glossary and Gotchas](04-glossary-and-gotchas.md)** — quick reference for every Thing term and explanations for common surprises when debugging your first integration.
