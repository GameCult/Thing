# Thing

Thing is a user-interface contract and runtime engine that lets a service, tool, or game describe a screen once and render it across terminals, desktop apps, and game engines. One shared engine handles layout, text shaping, focus, keyboard and pointer routing, text editing, and command tracking, while each host draws simple rectangles, text runs, and images using its own graphics backend.

If you are deciding whether to adopt Thing for a project, start with [Should You Use Thing?](docs/why-thing.md). If you want to build with it right away, go straight to the [Onboarding Guide](docs/onboarding/README.md).

## Run the interactive terminal demo

You can see Thing running in your terminal right now using the built-in TUI host and fixture data (requires a current Rust toolchain):

```sh
cargo run -p thing-tui --example fixture -- f01-swarm-dashboard
```

Try a few other built-in sample screens too:

- `cargo run -p thing-tui --example fixture -- f04-form` (toggles, sliders, dropdowns, and numeric input)
- `cargo run -p thing-tui --example fixture -- f05-modal-overlay` (modal dialog and focus trapping)
- `cargo run -p thing-tui --example fixture -- f07-plot` (line, bar, and area charts)

Use `Tab` and `Shift+Tab` to move focus, arrow keys or `Space`/`Enter` to interact with controls, mouse clicks or scroll wheels if your terminal supports them, and `Ctrl+Q` to exit (or `Ctrl+C` when no text selection is active).

## Repository layout

The repository's live workspace implements Thing across seven Rust crates and two language contract packages.

### Rust crates (`Cargo.toml`)

| Crate | Path | What it does |
| --- | --- | --- |
| `thing-contract` | [`crates/thing-contract`](crates/thing-contract) | Wire types (`SurfaceDocument`, `CompositionDocument`, `CommandInvocation`, `CommandResult`, `AssetCatalog`), domain checks, key helpers, the typed provider authoring API (`authoring`, `wire`), and golden binary test fixtures. |
| `thing-contract-derive` | [`crates/thing-contract-derive`](crates/thing-contract-derive) | Procedural macros (`ThingFields` and `ThingChoice`) that generate typed field references, inspector metadata, and closed choice enums for Rust providers. |
| `thing-core` | [`crates/thing-core`](crates/thing-core) | Pure frame engine: composition expansion, data binding, Flexbox/Grid layout via Taffy, pixel text shaping via Parley, terminal cell text breaking, input/IME/editing state, command lifecycle, and a 9-variant `RenderCommand` output list. |
| `thing-state` | [`crates/thing-state`](crates/thing-state) | MessagePack decoder (`decode`) that maps positional provider records by schema member rows into `StateValue` trees, plus `RecordStore`, an in-memory `StatePort`. |
| `thing-ffi` | [`crates/thing-ffi`](crates/thing-ffi) | C99 shared (dynamic) library (`cdylib`, [`crates/thing-ffi/include/thing_ffi.h`](crates/thing-ffi/include/thing_ffi.h)) exposing isolated `ThingHost` instances with zero global mutable state. |
| `thing-tui` | [`crates/thing-tui`](crates/thing-tui) | Thin terminal renderer built with `crossterm` that paints `RenderCommand`s onto a cell grid and translates terminal events into `InputEvent`s. |
| `thing-testkit` | [`crates/thing-testkit`](crates/thing-testkit) | Test builders, 12 committed `.surface.cc` fixtures, in-memory `MemState`, deterministic IDs, and golden comparison helpers. |

### Cross-language contract packages

Providers (the programs that publish screens and handle commands) can be written in Rust, C#, or TypeScript while sharing identical binary wire encoding:

- **C# (`netstandard2.1`):** [`packages/GameCult.Thing.Contract`](packages/GameCult.Thing.Contract) (wire types plus `GameCult.Thing.Contract.Authoring`; tests in [`tests/GameCult.Thing.Contract.Tests`](tests/GameCult.Thing.Contract.Tests))
- **TypeScript:** [`packages/thing-contract`](packages/thing-contract) (`@gamecult/thing-contract` and `@gamecult/thing-contract/authoring`)
- **Cross-runtime parity fixtures:** [`tests/thing-contract-parity`](tests/thing-contract-parity) stores `.cc` files (single-file MessagePack database archives) written by each language and read back by the other two.

### Other directories in this repository

Several Thing 1 (Eve) directories remain in the repository for existing consumers while they migrate: `packages/org.gamecult.eve.surface`, `packages/eve-contracts`, `packages/eve-browser-lowering`, `tests/GameCult.Eve.Surface.Serialization.Tests`, `web/`, `android/`, `Sources/` (iOS `EveCanvas`), `schemas/`, and `scripts/`. Internal architecture specs and research notes live in `docs/`.

## Dependencies and CultLib

Thing's wire format and archive format build on **CultLib / CultCache**, GameCult's shared binary MessagePack serialization and schema-catalog library (`cultcache-rs` in Rust, `GameCult.Caching` in C#, and `@gamecult/cultcache-ts` in TypeScript).

When building or testing inside this repository, the C# and TypeScript packages look for a sibling `CultLib` checkout at `..\CultLib` (next to your `Thing` folder) unless you override `CultLibRoot` for MSBuild.

If you depend on Thing from a separate project:

- **Rust (`Cargo.toml`):** Rust providers depend on `thing-contract` (plus `cultcache-rs` and `serde = "1"` for `#[derive(DatabaseEntry)]` and `#[derive(CultSlots)]`), while Rust hosts also depend on `thing-core` and `thing-state`:
  ```toml
  serde = "1"
  thing-contract = { git = "https://github.com/GameCult/Thing.git" }
  thing-core = { git = "https://github.com/GameCult/Thing.git" }   # for Rust hosts
  thing-state = { git = "https://github.com/GameCult/Thing.git" }  # for Rust hosts
  cultcache-rs = { git = "https://github.com/GameCult/CultLib.git", rev = "4c9af401ae33812d862dde4ff3131433fc73c7dc" }
  ```
- **C# (`.csproj`):** Reference both `GameCult.Thing.Contract.csproj` and `CultLib`'s `GameCult.Caching.MessagePack.csproj`:
  ```xml
  <ProjectReference Include="path\to\Thing\packages\GameCult.Thing.Contract\GameCult.Thing.Contract.csproj" />
  <ProjectReference Include="path\to\CultLib\src\GameCult.Caching.MessagePack\GameCult.Caching.MessagePack.csproj" />
  ```
- **TypeScript (`package.json`):** Depend on `@gamecult/thing-contract` alongside `@gamecult/cultcache-ts`:
  ```json
  "@gamecult/thing-contract": "file:path/to/Thing/packages/thing-contract",
  "@gamecult/cultcache-ts": "file:path/to/CultLib/packages/cultcache-ts"
  ```

## Building and running tests

### Rust workspace and C ABI library

Run the full Rust test suite across all seven crates:

```sh
cargo test --workspace --locked
```

Build the release C99 shared library (`thing_ffi.dll` on Windows, `libthing_ffi.so` on Linux, `libthing_ffi.dylib` on macOS) along with its header at `crates/thing-ffi/include/thing_ffi.h`:

```sh
cargo build -p thing-ffi --release --locked
```

*(Note: running `thing-ffi`'s `abi_layout_and_c99_header_parity` test requires a C99 compiler named `cc` on your `PATH`. Without `cc`, run `cargo test --workspace --locked -- --skip abi_layout_and_c99_header_parity`.)*

### C# and TypeScript contract tests

Both contract packages depend on a sibling checkout of `CultLib` next to this repository (`..\CultLib` by default).

Run the C# contract tests (covering wire parity, typed authoring, domain refusals, and cross-runtime `.cc` stores):

```sh
dotnet test tests/GameCult.Thing.Contract.Tests/GameCult.Thing.Contract.Tests.csproj
```

If your `CultLib` checkout is in a different location, pass `-p:CultLibRoot=/path/to/CultLib`.

Run the TypeScript contract tests:

```sh
cd packages/thing-contract
npm ci
npm test
```

## Documentation

- [Should You Use Thing?](docs/why-thing.md) — why Thing exists, how the five layers work together, concrete guarantees, and explicit limitations.
- [Onboarding Guide](docs/onboarding/README.md) — step-by-step standalone walkthroughs:
  1. [Mental Model](docs/onboarding/01-mental-model.md)
  2. [Build a Provider](docs/onboarding/02-build-a-provider.md)
  3. [Build a Host](docs/onboarding/03-build-a-host.md)
  4. [Glossary and Gotchas](docs/onboarding/04-glossary-and-gotchas.md)
