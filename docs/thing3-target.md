# Thing 3 Target Specification & Model Page

> **Status:** Active foundation target on `feat/thing3` (branched from `main` @ `2b4cca4`).
> **Decision record:** Meta ruled clean-break **Thing 3** teardown + **Option A** (go straight to `contracts/thing3/thing.cult.ron` on `CultLib/tools/cultgen`, `gamecult.thing3.*.v1` namespace, slimmed `#[derive(Fields)]`).

---

## 1. Rationale & Design Truths

Thing 2.1 solved cross-runtime wire validation and interactive pointer/wheel/shortcut routing, but carried four structural faults exposed by an adoption audit:

1. **Hand-synced 3-language contract drift (~12k LOC)** across Rust, C#, and TypeScript.
   - **Thing 3 truth:** `contracts/thing3/thing.cult.ron` (+ `thing.lock`) is the single schema owner. `CultLib/tools/cultgen` generates Rust (`crates/thing-contract/src/gen/`), C# `netstandard2.1` (`packages/GameCult.Thing.Contract/Gen/`), TypeScript (`packages/thing-contract/src/gen/`), and parity manifests (`type-names.txt`, `catalog-members.tsv`). `cultgen check` fails CI on 1-byte drift.
2. **Static layout, paint, and vector properties** forced whole-`SurfaceDocument` rebuilds and `SurfaceSlot` shims for data telemetry.
   - **Thing 3 truth:** Reactive `Val<T>` slots (`Const | Bind | Param`), `DimensionVal` (binding plain `f64` telemetry into `Px`/`Percent`/`Fr`), `ColorVal` (strict `#RRGGBB[AA]` or 4-byte `Rgba`), `BoxStyle.inset` (`InsetVal` — single layout-positioning owner for drag ghosts and 3D world-projected markers), `PathArc.end_rad: ValFiniteF64`, and simultaneous `PathNode` `fill` + `stroke_paint` (lowered identically in `thing-hbgpu` and `thing-web` via `expand_stroke`).
3. **Zero 0ms renderer-owned local visual state.**
   - **Thing 3 truth:** `thing-core::input::Input` owns 0ms `:hover`, `:active`, `:focus`, `:disabled`, and `:drag_over` (paint/compositor-only `StyleOverride` — zero provider round-trip, zero Taffy relayout), 12-variant `CursorIcon` propagated via `HostHints` (`thing-ffi` ABI v4, `thing-native`, `thing-web`), and native 450ms delayed non-hit-tested `tooltip` overlays driven by `FrameOutput.next_wake`.
4. **Heavy, divergent provider authoring across Rust, C#, and TypeScript (~12.7k LOC).**
   - **Thing 3 truth:** Slim, uniform typed authoring (~550–650 LOC per language) with seamless `Val<T>` / `Bind` / `Param` conversions and one-liner `serve_widget` / `ThingProvider.ServeAsync` / `serveWidget` publishing `0x02` once per structural surface change and byte-diffing `0x03 AdmitState` on telemetry ticks.

---

## 2. Standing Invariants

1. **Single wire authority:** Generated directories are derived-only and never hand-edited (`cultgen check` gate).
2. **Single depth-walker authority:** `WsFrame.cs` and `WidgetManifest.cs` delegate depth & trailing-byte verification to public `CultPayloadDepth.Check` from `GameCult.Caching.MessagePack` (deleting `WsFrame.cs:612-758`).
3. **Exact 3-language document identity (`CultCache` canonical convention):** Across Rust, C#, and TypeScript, `TYPE == DocumentType == SchemaName == type == schemaName == doc.type_id` (`gamecult.thing3.<kind>`, matching `cultcache-rs` persisted catalog `schema_name` and `swarm-documents.ts`) and `SCHEMA_VERSION == SchemaVersion == schemaVersion == doc.version` (`gamecult.thing3.<kind>.v1`). In `contracts/thing3/thing.cult.ron`, set `schema == type_id` on the 5 contract documents so Rust `T::SCHEMA_NAME` matches `DocumentType`/`SchemaName` 1:1 with zero drift; `WidgetManifest` uses `gamecult.thing3.widget_manifest.v1` for all three (`type_id == schema == version`) and rides `0x03 AdmitState` at `"thing:widgets"` (never entering `thing-state` `is_contract`).
4. **Static-atlas poison protection:** `thing-core::render::lower_path` emits `Code::StyleValueInvalid("cache_key")` and forces `cache_key = None` whenever a `PathNode` contains any reactive `Val::Bind` or `Val::Param` inside `ops`.
5. **Zero-relayout local visual state:** `StyleOverride` carries strictly static paint/compositor/cursor fields (no `Val<T>`, no layout fields). Active precedence (lowest → highest): `base < :focus < :hover < :active < :drag_over < :disabled`. `:drag_over` activates iff `buttons & 1 != 0 && matches!(press, None | Some(Press::Pointer { .. }))` (`thing-native` tracks `mouse_buttons` via `winit` `MouseInput` and clears on `Focused(false)`/`CursorLeft`; external OS drags entering without a prior `MouseInput::Pressed` are a known `winit` limit). Effective `opacity == 0.0` skips drawing the node and its descendants while `hit.rs` still hits it (CSS semantics; use `visible: false` to exclude from layout and hit-testing).
6. **Zero-spin native tooltips:** `tooltip.is_some()` claims hit surface; tooltip ops emit last outside open `ClipPush`es with zero `Placed` entries; `tooltip_wake` returns `None` once `now >= hover_since + 450` and guards `now < hover_since`.
7. **Single layout offset owner:** `BoxStyle.inset` (`InsetVal`) is the sole dynamic positioning slot (no duplicate `NodeCommon.offset`).
8. **Simultaneous vector fill + stroke:** `PathNode` carries `fill`, `stroke`, and `stroke_paint` (`stroke.is_some() && stroke_paint.is_none()` emits `Code::StyleValueInvalid`); both `thing-hbgpu` and `thing-web` emit two draw ops (raw fill + `expand_stroke` stroke) with zero hardcoded fallback colors.
9. **Wire-parity & ABI hygiene:** `thing-ffi` bumps cleanly to `THING_FFI_ABI_VERSION = 4` (`THING_INPUT_CURSOR_LEFT = 9`, `ThingInput.buttons`, `THING_CURSOR_*` `5..=11`); `thing-web` `RENDER_IR_VERSION` stays `2` (two `OP_PATH` ops fit 8-slot `opData`).

---

## 3. Identity, Lifecycle & Authority Model Page

| Kind | What names it (Identity) | What happens to it over time (Lifecycle) | Who decides (Authority) |
|---|---|---|---|
| `SurfaceDocument` | `thing:surface:{provider_id}.{label}` (`type_id`/`schema`: `gamecult.thing3.surface`, `version`: `gamecult.thing3.surface.v1`) | Published once on connect via `0x02 AdmitContract`; replaced monotonically only on structural changes (`version: Version`). Telemetry updates never republish it. Removed via `0x04` or disconnect. | **Provider** authors structure/commands/shortcuts/`Val<T>`; **Core** validates/resolves and ignores stale versions. |
| `CompositionDocument` | `thing:composition:{publisher}.{name}.v{version}` (`type_id`/`schema`: `gamecult.thing3.composition`, `version`: `gamecult.thing3.composition.v1`) | Immutable once published at `(publisher, name, version)`. Never owns commands. | **Publisher** defines params & body; **Core** expands `UseNode`. |
| `CommandInvocation` | `thing:invocation:{invocation_id}` (`type_id`/`schema`: `gamecult.thing3.command_invocation`, `version`: `gamecult.thing3.command_invocation.v1`) | Minted by `Core::frame` → host `0x10`; 0..N `Pending` then 1 terminal or timeout (15s / 500ms stream). | **Core** mints & tracks; **Host** injects/verifies `client`; **Provider** decides outcome. |
| `CommandResult` | `thing:result:{invocation_id}.{seq}` (`Seq >= 1`; `type_id`/`schema`: `gamecult.thing3.command_result`, `version`: `gamecult.thing3.command_result.v1`) | `FactoryOnly` constructors only; strictly increasing `seq`; post-terminal or unknown invocations refused. | **Provider** authors outcome & effect; **Core** binds results to issued invocations. |
| `AssetCatalog` | `thing:asset_catalog:{provider_id}.{catalog_id}` (`type_id`/`schema`: `gamecult.thing3.asset_catalog`, `version`: `gamecult.thing3.asset_catalog.v1`) | Published via `0x02`; replaced monotonically by `version`. | **Provider** owns entries; **Host** fetches/caches; **Core** resolves `ImageNode`. |
| `StateRecord` | `(provider_id, schema_name, record_key)` (`schema_name == TYPE`) | Registered via `0x01 SchemaCatalog`, updated via `0x03 AdmitState` (byte-diffed on provider), removed via `0x04` or disconnect. | **Provider** owns schema/values; **`thing-state::RecordStore`** owns decode/admission/interests; **Core** reads via `StatePort`. |
| `WidgetManifest` | `(provider_id, "gamecult.thing3.widget_manifest.v1", "thing:widgets")` (`type_id == schema == version`) | Published once on `/ws?mode=widgets` via `0x01` + `0x03`; declares ordered `WidgetDescriptor` cards (`WidgetSpan` 1..=6 × 1..=6) & `allowed_modal_keys`. | **Provider** declares widgets; **Host** validates ownership and lays out bento grid. |
| `WsFrame` | Binary tag (`0x01..0x05, 0x10`), cap `16 MiB` | Ephemeral transport envelope; depth-checked via `check_payload_depth` / `CultPayloadDepth.Check`. | Shared frame codec owns framing; **Host** routes by authenticated `provider_id`. |
| `ThingContractSchema` / `thing.lock` | `contracts/thing3/thing.cult.ron` + `contracts/thing3/thing.lock` | Versioned in git; `cultgen lock --update` records committed ordinals & reserved tombstones; `cultgen check` gates 1-byte drift. | Schema file is sole wire owner; generated files are derived-only. |
| `LocalVisualState` | `(surface_key, NodeId)` inside `Core::input` (never serialized) | Ephemeral `hovered`, `drag_over`, `tooltip` (`hover_since`); `pressed`/`focused`/`disabled` derived from existing owners. Cleared on `CursorLeft`/`Focus(false)`/surface swap. | **`thing-core::input::Input`** exclusively. |
| `HostHints` | Derived value from `Core::host_hints(pointer_at)` | `{ wants_pointer, wants_wheel, wants_pointer_handler, wants_keyboard, cursor_shape: CursorIcon (0..=11), over_surface }`. | **`thing-core::input::hints`** exclusively. |

**Auxiliary payload schemas:** `gamecult.thing3.empty.v1`, `gamecult.thing3.pointer_event.v1`, `gamecult.thing3.wheel_event.v1`.

---

## 4. Explicitly Retired Surfaces

- Thing 1 `Eve` (`parked/thing1-eve` @ `70f40d0`) and `thing-tui` + `Metrics::Cells` (`parked/thing-tui` @ `70f40d0`) — already purged on `main` (`7d1ffa5`).
- Thing 2.1 wire formats (`v1`/`v2`/`v3`), hand-written Rust/C#/TS contract wire codecs (~8.3k LOC), `VersionGate.{cs,ts}`, and historical `v1`/`v2`/`v3` goldens.
- Hand-rolled C# depth checker `WsFrame.cs:612-758`.
- Legacy Thing 2.1 authoring layers (~12.7k LOC across Rust, C#, TS) — replaced by ~550–650 LOC/lang.
- `SurfaceVectorState` / `HostVectorState` data-telemetry rebuild tracking in dashboards (retaining only a minimal ~20-line `StructuralSurface` forwarder for `vector_sparkline` polylines & `Hide`/`Show` structural swaps until `PlotNode` supports gradient/glow area styling).
- Hardcoded `"rgb(255, 255, 255)"` stroke fallback in `packages/thing-web/src/paint.ts:836`.
- Non-consumers: Unity overlay workarounds (Unity is marked for death; Thing 3 owns tooltips, cursors, hover/active/drag_over, and dynamic `inset` positioning natively).
