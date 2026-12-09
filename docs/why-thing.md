# Should You Use Thing?

## Why we built it

Suppose you are writing a server daemon, an audio tool, or a multiplayer game backend, and operators need to inspect live status and trigger actions from several places: an SSH terminal, a native desktop window, or a game engine HUD.

If you build a traditional UI, every client ends up owning its own copy of layout, focus navigation, text editing, dropdown behavior, data formatting, and form submission logic. When one client implements scrolling or input validation differently from another, screens behave inconsistently, and adding a single new setting means updating separate codebases in separate languages.

Thing separates **what a screen contains and what actions it offers** from **how pixels or characters reach the screen**:

- A **Provider** (your service, backend, or game server) publishes a **retained UI tree**—a persistent hierarchy of UI elements stored in memory and updated when data changes (whereas immediate-mode UIs rebuild widgets inside every frame loop)—alongside plain data records.
- Every **Host** (your terminal app, game engine, or native window) embeds **Thing Core**, feeds those records in, forwards keyboard and mouse events, and draws a short list of positioned rectangles, glyph runs, images, clip regions, polylines, and custom host slots.

Because Thing Core runs the exact same layout solver, text shaper, focus rules, and command state machine in every host, a screen behaves identically everywhere without forcing every client to embed a full web browser.

## How it is built

Thing is organized into five layers, from wire bytes at the top to your drawing code at the bottom:

1. **`thing-contract` (Rust), `GameCult.Thing.Contract` (C#), and `@gamecult/thing-contract` (TypeScript):**
   These packages define the shared wire format encoded in **MessagePack**—a compact binary format similar in purpose to JSON that packs struct fields into numbered array positions—and include the typed provider authoring APIs (`thing_contract::authoring` with `thing-contract-derive`, `GameCult.Thing.Contract.Authoring`, and `@gamecult/thing-contract/authoring`) with `ProviderSurface`, `ThingWire`, typed field bindings, and auto-inspectors. There are five record schemas:
   - `SurfaceDocument` (`gamecult.thing.surface.v1`): the UI tree of boxes, text, images, interactive controls, lists, overlays, charts, reusable slots, and declared commands (`CommandDecl`).
   - `CompositionDocument` (`gamecult.thing.composition.v1`): reusable parameterized UI subtrees referenced by `Use` nodes.
   - `CommandInvocation` (`gamecult.thing.command_invocation.v1`): a user action sent from a host to a provider.
   - `CommandResult` (`gamecult.thing.command_result.v1`): a provider's answer (`Pending`, `Completed`, `Denied`, or `Failed`).
   - `AssetCatalog` (`gamecult.thing.asset_catalog.v1`): image metadata (`uri`, `width`, `height`, `media_type`) referenced by `Image` nodes.

2. **`thing-state`:**
   Provider data records (like a player profile or server metrics) use custom schemas defined by each provider. `thing-state` decodes those positional MessagePack arrays into named `StateValue` trees using the schema's published field-slot descriptors, and holds both contract documents and decoded provider state inside `RecordStore`.

3. **`thing-core`:**
   The heart of Thing is a pure frame function (`Core::frame`) with zero threads, sockets, or system clock reads. Given incoming state changes, input events, a viewport size, a display scale factor, and the current timestamp, one call to `Core::frame` runs the pipeline:
   - **Resolve** expands `Use` compositions (including built-in `thing.std` components) and checks node ID uniqueness and command declarations.
   - **Bind** evaluates data links (`Bind`), formats numbers, durations, timestamps, and prefixes/suffixes, and stamps out `Repeat` list items.
   - **Layout** solves Flexbox and Grid geometry and measures text or controls through a `Measure` trait (`PixelMeasure` for graphics, or `CellMeasure` for monospace terminals).
   - **Input & Command** routes pointer and keyboard events, maintains focus, text editing (including Input Method Editor (IME) composition for East Asian and accented characters), and undo history, and manages the in-flight command lifecycle and timeouts.
   - **Render** emits a flat, ordered list of 9 `RenderCommand` variants plus optional IME, clipboard, diagnostic, and host effect outputs.

4. **`thing-ffi`:**
   A C99 shared (dynamic) library (`cdylib`, `crates/thing-ffi/include/thing_ffi.h`) that bundles `Core` (configured in pixel mode with Parley text shaping), `RecordStore`, and sequential ID generation into an opaque `ThingHost*` handle. Languages such as C, C++, C#, Zig, or Rust game engines can embed Thing without writing Rust bindings for internal types.

5. **Thin hosts (`thing-tui` or your own app):**
   The host owns the OS window or terminal, reads the system clock, loads font files and image textures, fetches records over whatever storage or network layer it chooses, feeds those records into `StatePort` / `RecordStore` (or `thing_host_admit_*`), passes input events in, sends `outbound` `CommandInvocation`s to providers, and paints the resulting `RenderCommand`s.

### One frame of data flow

```text
  Provider (Rust / C# / TS)
     │ publishes SurfaceDocument, AssetCatalog, state records, CommandResult
     ▼
  Host Transport ──(bytes / records)──▶ StatePort / RecordStore
                                                │
  Host Clock, Size, Events ──▶ Core::frame(&mut self, FrameInput, Ports)
                                  ├── 1. Route input against last seen frame
                                  ├── 2. Drain StatePort changes
                                  ├── 3. Resolve compositions & Bind state
                                  ├── 4. Layout + text measurement
                                  └── 5. Emit FrameOutput
                                          ├── commands:    Vec<RenderCommand> ──▶ Host Renderer / GPU / TUI
                                          ├── outbound:    Vec<CommandInvocation> ──▶ Host Transport ──▶ Provider
                                          ├── effects:     OpenSurface / OpenExternal
                                          ├── ime / clip:  IME caret window & clipboard text
                                          └── diagnostics / next_wake
```

## What Thing promises

- **Cross-language wire compatibility verified by binary fixtures:**
  Rust (`thing-contract`), C# (`GameCult.Thing.Contract`), and TypeScript (`@gamecult/thing-contract`) are tested byte-for-byte against committed golden binary files (`crates/thing-contract/tests/goldens/`) and cross-runtime `.cc` stores (`tests/thing-contract-parity/`). Invalid domain values—such as `Seq < 1`, `Version < 0`, `Count < 0`, a record key segment containing `.`, out-of-range RGBA color channels, unknown union tags, or `nil` in required slots—are rejected both when constructed in code and when decoded from bytes.

- **Deterministic layout and text shaping:**
  `Core::frame` is a deterministic function of its inputs (`now`, `viewport`, `scale`, `events`, and `StatePort`). `PixelMeasure` shapes text using only the font bytes and variation axes (`wght`, `wdth`, `slnt`) you explicitly register, without scanning OS fonts. `CellMeasure` pins exact Unicode width and line-breaking tables so terminal layouts remain reproducible across operating systems.

- **Core-owned focus, editing, drafts, and interaction state:**
  Hosts never re-implement text caret math, multi-line selection, word-boundary cursor movement, undo/redo stacks, IME composition ranges, slider step snapping, dropdown chooser overlays, scroll clamping, or modal focus trapping. `thing-core` maintains uncommitted user edits in `Drafts`, tracks in-flight commands per control, and tells the host whether it wants keyboard or pointer focus (`HostHints`).

- **Host-private rendering and transport:**
  `thing-core` has zero dependency on networking, windowing, GPUs, or filesystem I/O. It emits resolved literal RGBA colors and positioned `RenderCommand`s (including OpenType glyph IDs and baseline-relative coordinates in pixel mode, or sanitized cell runs in cell mode), leaving your host free to render with Direct2D, Vulkan, Metal, WebGL, Skia, or a terminal.

- **Zero global state in `thing-ffi`:**
  Every `ThingHost` instance created via `thing_host_create` owns its own `Core`, `RecordStore`, `PixelMeasure`, and output buffers, implements `Send`, catches Rust panics at the FFI boundary (`THING_ERR_PANIC`), and records errors per host (`thing_host_last_error`).

- **Resource limits against malformed documents:**
  MessagePack payloads deeper than 256 containers are rejected before decoding. Composition expansion stops at depth 32 for nested compositions, depth 256 for node trees, and 65,536 nodes total. Layout rejects non-finite coordinates or extents beyond `2,097,152.0` device units, and bad bindings or missing assets surface as typed `Diagnostic` codes (`0..=26`) with visual error placeholders and zero silent type coercions.

## What Thing does not do (and when to pick something else)

- **No CSS cascade, selectors, or client-side scripting:**
  Styling uses explicit `BoxStyle` values, `Paint` borders/backgrounds/radii, and flat theme token names (`Theme`). There are no CSS stylesheets, media queries, or embedded JavaScript/Lua runtimes inside a `SurfaceDocument`. If you need arbitrary web layouts or third-party HTML content, embed a web view.

- **No built-in GPU rasterizer or OS window loop:**
  `thing-core` outputs 9 render command kinds, and `thing-tui` implements a terminal backend. Thing ships no Vulkan/OpenGL/Direct3D/Canvas rasterizer and no winit/SDL window loop. If you want an out-of-the-box desktop GUI framework with window creation and GPU drawing already wired, look at iced, egui, Slint, or Qt.

- **No immediate-mode `if button("Click")` loop:**
  Thing uses a retained UI tree driven by documents and state records. If you only need quick developer debug tools inside an existing game loop (`if ImGui::Button("Spawn") { ... }`) and never need remote providers or cross-host surface sharing, Dear ImGui or egui requires less setup.

- **No client-side business logic or direct state writes:**
  `Core` has no API to mutate provider state records. User edits sit in local `Drafts` until a command runs, and the provider decides whether to accept, deny, or fail the `CommandInvocation` and update its state records.

- **No animation or tweening engine:**
  Layout positions, colors, and scroll offsets update directly without built-in keyframe curves or spring physics. Custom animated scenes or 3D canvases should live in an `Embed` node drawn by your host.

- **No built-in network discovery or sync protocol inside `thing-core` or `thing-ffi`:**
  `StatePort` is a synchronous trait, and `thing-ffi` exposes explicit `thing_host_admit_contract` / `thing_host_admit_state` functions plus outbound byte spans. Your host supplies the transport (files, CultMesh (GameCult's distributed state-sync layer), WebSockets, gRPC, or direct in-process function calls).

- **No packaged browser or WebAssembly host yet:**
  `@gamecult/thing-contract` lets TypeScript services publish surfaces and handle commands, while a WebAssembly/Canvas host wrapper over `thing-core` is not shipped yet.

- **No accessibility tree output yet in `FrameOutput`:**
  `NodeCommon.a11y_label` and `BoxNode.role` are part of the wire contract and `thing-core` binds `a11y_label`, while emitting a structured platform accessibility tree (such as AccessKit updates) is planned for a future addition and is not present in `FrameOutput` yet.
