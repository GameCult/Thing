# Thing 3 Target Specification & Model Page

> **Status:** Active foundation target on `main` @ `f73d4b8` (`CultLib` `a24b1492`, including Cuts H1, H2a–H2c, and H3a–H3d).
> **Schema:** [`contracts/thing3/thing.cult.ron`](../contracts/thing3/thing.cult.ron) (`gamecult.thing3.*.v1`, generated via `CultLib/tools/cultgen`).

---

## 1. Rationale & Design Truths

Thing 3 replaces hand-synced multi-language wire code and static surface trees with a single generated contract and reactive runtime:

1. **Single schema owner across Rust, C#, and TypeScript:**
   `contracts/thing3/thing.cult.ron` (+ `thing.lock`) is the single schema owner. `CultLib/tools/cultgen` generates Rust (`crates/thing-contract/src/gen/`), C# `netstandard2.1` (`packages/GameCult.Thing.Contract/Gen/`), TypeScript (`packages/thing-contract/src/gen/`), and parity manifests (`type-names.txt`, `catalog-members.tsv`). `cultgen check` fails CI on 1-byte drift.
2. **Reactive layout, transforms, and charts without structural rebuilds:**
   Reactive `Val<T>` slots (`Const | Bind | Param`), `ValueTransform` (`LinearMap`, `ThresholdColor`, `CompareBool`, `StringEq`), `DimensionVal` (binding plain `f64` telemetry into `Px`/`Percent`/`Fr`), `ColorVal` (strict `#RRGGBB[AA]` or 4-byte `Rgba`), `BoxStyle.inset` (`InsetVal`), post-Taffy `NodeCommon.translate` (`TranslateVal`) and `z_order` (zero Taffy relayout), `ButtonNode.arg`, `PlotNode` (2-op gradient area charts with `extra_series`, guides, glow, and peak markers), `GradientUnits::ObjectBoundingBox` `[0..1]` default gradients, `PathArc.end_rad: ValFiniteF64`, and simultaneous `PathNode` `fill` + `stroke_paint` (lowered identically in `thing-hbgpu` and `thing-web` via `expand_stroke`) keep telemetry updates in `0x03 AdmitState` without republishing `SurfaceDocument`.
3. **0 ms renderer-owned local visual state and interactive drag/live input:**
   `thing-core::input` owns 0 ms `:focus`, `:hover`, `:selected`, `:active`, `:dragging`, `:drag_over`, and `:disabled` (`StyleOverride` and surface-level `StyleClass` bundles), 12-variant `CursorIcon` propagated via `HostHints` (`thing-ffi` ABI v5, `thing-native`, `thing-web`), client-owned drag ghosts (`DragConfig` with `hide_off_surface` and `DRAG_EVENT_SCHEMA`), coalesced `Lane::LiveValue` streams (`TextInput.on_change` and `Slider.on_scrub`), native 450 ms delayed text or rich `tooltip_node` overlays driven by `FrameOutput.next_wake`, and native `TextNode.ellipsis` truncation.
4. **Slim, type-checked provider authoring across Rust, C#, and TypeScript:**
   Each language provides typed authoring (`FieldBind<T>` + `serve_widget_with_state` / `StateHandle` in Rust, typed `Bind<T>` + `BindExtensions` in C#, and `TypedBind<T>` + explicit `FieldType` maps in TypeScript) with one-liner servers (`serve_widget`, `ThingProvider.ServeAsync`, `serveWidget`) publishing `0x02` once per structural surface change and byte-diffing `0x03 AdmitState` on telemetry ticks.

---

## 2. Standing Invariants

1. **Single wire authority:** Generated directories are derived-only and never hand-edited (`cultgen check` gate).
2. **Single depth-walker authority:** `WsFrame.cs` and `WidgetManifest.cs` delegate depth & trailing-byte verification to public `CultPayloadDepth.Check` from `GameCult.Caching.MessagePack`.
3. **Exact 3-language document identity (`CultCache` canonical convention):** Across Rust, C#, and TypeScript, `TYPE == DocumentType == SchemaName == type == schemaName == doc.type_id` (`gamecult.thing3.<kind>`, matching `cultcache-rs` persisted catalog `schema_name`) and `SCHEMA_VERSION == SchemaVersion == schemaVersion == doc.version` (`gamecult.thing3.<kind>.v1`). In `contracts/thing3/thing.cult.ron`, `schema == type_id` on the 5 contract documents so Rust `T::SCHEMA_NAME` matches `DocumentType`/`SchemaName` 1:1; `WidgetManifest` uses `gamecult.thing3.widget_manifest.v1` for all three (`type_id == schema == version`) and rides `0x03 AdmitState` at `"thing:widgets"`.
4. **Static-atlas poison protection & surface scoping:** `thing-core::render` scopes `PathNode.cache_key` per `surface_key` (`scope_path_cache_key`) so separate surfaces never collide in `HbGpuAtlas`, and emits `Code::StyleValueInvalid("cache_key")` while forcing `cache_key = None` whenever a `PathNode` contains any reactive `Val::Bind` or `Val::Param` inside `ops`.
5. **Zero-relayout local visual state & `StyleClass` precedence:** `StyleOverride` carries strictly static paint/compositor/cursor fields (no `Val<T>`, no layout fields). Effective resolution follows `class.base < inline < class.state < inline.state`, with active state priority (lowest → highest): `focus < hover < selected < active < dragging < drag_over < disabled`. `:drag_over` activates iff `buttons & 1 != 0 && matches!(press, None | Some(Press::Pointer { .. } | Press::ItemDrag { .. }))` (`thing-native` tracks `mouse_buttons` via `winit` `MouseInput` and clears on `Focused(false)`/`CursorLeft`). Effective `opacity == 0.0` skips drawing the node and its descendants while `hit.rs` still hits it (CSS semantics; use `visible: false` to exclude from layout and hit-testing).
6. **Zero-spin native tooltips:** `tooltip.is_some()` or `tooltip_node.is_some()` claims hit surface; tooltip ops emit last outside open `ClipPush`es with zero `Placed` entries; `tooltip_wake` returns `None` once `now >= hover_since + 450` and guards `now < hover_since`.
7. **Layout and compositor positioning:** `NodeCommon.translate` (`TranslateVal`) and `z_order` apply post-Taffy offsets and sibling sort order (`(z_order, laid_index)`) with zero Taffy relayout; `BoxStyle.inset` (`InsetVal`) owns CSS-style absolute layout offsets.
8. **Client-owned drag invariants:** `DragConfig` is permitted only on `Box`, `Image`, `Path`, and `Button`, may not share a node with `on_pointer`, may not sit on or inside `HitMode::Ignore` or `tooltip_node`, and requires `DRAG_EVENT_SCHEMA` (`confirm: None`) on `on_drag_start`, `on_drop`, and `on_cancel`.
9. **Simultaneous vector fill + stroke & normalized gradients:** `PathNode` carries `fill`, `stroke`, and `stroke_paint` (`stroke.is_some() && stroke_paint.is_none()` emits `Code::StyleValueInvalid`); both `thing-hbgpu` and `thing-web` emit two draw ops (raw fill + `expand_stroke` stroke) with zero hardcoded fallback colors. `LinearGradient` and `RadialGradient` default to `GradientUnits::ObjectBoundingBox` (`[0..1]`), with `GradientUnits::UserSpace` available explicitly.
10. **Wire-parity, ABI v5, & multi-face GPU fallback:** `thing-ffi` uses `THING_FFI_ABI_VERSION = 5` (`ThingFrameView` 176B, `ThingHostHints` 32B with `dragging`/`drag_over_surface`, `ThingActiveDrag` 40B + `thing_host_active_drag`, multi-face GPU glyph fallback encoding in `thing-hbgpu`); `thing-web` keeps `RENDER_IR_VERSION = 2` and exposes `WebHostHints.{dragging, drag_over_surface}`, `readHostHintsAt`, and `active_drag_payload`.

---

## 3. Identity, Lifecycle & Authority Model Page

| Kind | What names it (Identity) | What happens to it over time (Lifecycle) | Who decides (Authority) |
|---|---|---|---|
| `SurfaceDocument` | `thing:surface:{provider_id}.{label}` (`type_id`/`schema`: `gamecult.thing3.surface`, `version`: `gamecult.thing3.surface.v1`) | Published once on connect via `0x02 AdmitContract`; replaced monotonically only on structural changes (`version: Version`). Telemetry updates never republish it. Removed via `0x04` or disconnect. | **Provider** authors structure/commands/shortcuts/`styles`/`Val<T>`; **Core** validates/resolves and ignores stale versions. |
| `CompositionDocument` | `thing:composition:{publisher}.{name}.v{version}` (`type_id`/`schema`: `gamecult.thing3.composition`, `version`: `gamecult.thing3.composition.v1`) | Immutable once published at `(publisher, name, version)`. Never owns commands, shortcuts, or `StyleClass`es. | **Publisher** defines params & body; **Core** expands `UseNode`. |
| `CommandInvocation` | `thing:invocation:{invocation_id}` (`type_id`/`schema`: `gamecult.thing3.command_invocation`, `version`: `gamecult.thing3.command_invocation.v1`) | Minted by `Core::frame` → host `0x10`; 0..N `Pending` then 1 terminal or timeout (15s control / 500ms stream including `Lane::LiveValue`). | **Core** mints & tracks (carries optional `Button.arg`); **Host** injects/verifies `client`; **Provider** decides outcome. |
| `CommandResult` | `thing:result:{invocation_id}.{seq}` (`Seq >= 1`; `type_id`/`schema`: `gamecult.thing3.command_result`, `version`: `gamecult.thing3.command_result.v1`) | `FactoryOnly` constructors only; strictly increasing `seq`; post-terminal or unknown invocations refused. | **Provider** authors outcome & effect; **Core** binds results to issued invocations. |
| `AssetCatalog` | `thing:asset_catalog:{provider_id}.{catalog_id}` (`type_id`/`schema`: `gamecult.thing3.asset_catalog`, `version`: `gamecult.thing3.asset_catalog.v1`) | Published via `0x02`; replaced monotonically by `version`. | **Provider** owns entries; **Host** fetches/caches; **Core** resolves `ImageNode`. |
| `StateRecord` | `(provider_id, schema_name, record_key)` (`schema_name == TYPE`) | Registered via `0x01 SchemaCatalog`, updated via `0x03 AdmitState` (byte-diffed on provider), removed via `0x04` or disconnect. | **Provider** owns schema/values; **`thing-state::RecordStore`** owns decode/admission/interests; **Core** reads via `StatePort` & evaluates `ValueTransform`. |
| `WidgetManifest` | `(provider_id, "gamecult.thing3.widget_manifest.v1", "thing:widgets")` (`type_id == schema == version`) | Published once on `/ws?mode=widgets` via `0x01` + `0x03`; declares ordered `WidgetDescriptor` cards (`WidgetSpan` 1..=6 × 1..=6) & `allowed_modal_keys`. | **Provider** declares widgets; **Host** validates ownership and lays out bento grid. |
| `WsFrame` | Binary tag (`0x01..0x05, 0x10`), cap `16 MiB` | Ephemeral transport envelope; depth-checked via `check_payload_depth` / `CultPayloadDepth.Check`. | Shared frame codec owns framing; **Host** routes by authenticated `provider_id`. |
| `ThingContractSchema` / `thing.lock` | `contracts/thing3/thing.cult.ron` + `contracts/thing3/thing.lock` | Versioned in git; `cultgen lock --update` records committed ordinals & reserved tombstones; `cultgen check` gates 1-byte drift. | Schema file is sole wire owner; generated files are derived-only. |
| `LocalVisualState` | `(surface_key, NodeId)` inside `Core::input` (never serialized) | Ephemeral `hovered`, `drag_over`, `dragging` (`ActiveDrag` + ghost), `tooltip` (`hover_since`); `pressed`/`focused`/`disabled`/`selected` resolved each frame. Cleared on `CursorLeft`/`Focus(false)`/surface swap. | **`thing-core::input::Input`** exclusively. |
| `HostHints` | Derived value from `Core::host_hints(pointer_at)` | `{ wants_pointer, wants_wheel, wants_pointer_handler, wants_keyboard, cursor_shape: CursorIcon (0..=11), over_surface, dragging, drag_over_surface }`. | **`thing-core::input::hints`** exclusively. |

**Auxiliary payload schemas:** `gamecult.thing3.empty.v1`, `gamecult.thing3.pointer_event.v1`, `gamecult.thing3.wheel_event.v1`, `gamecult.thing3.drag_event.v1`.

---

## 4. Explicitly Retired Surfaces

- Legacy `Eve` and `thing-tui` + `Metrics::Cells` — purged on `main` (`7d1ffa5`).
- Legacy hand-written `v1`/`v2`/`v3` wire formats, `VersionGate.{cs,ts}`, and `SurfaceSlot` shims — replaced by `cultgen`-generated `gamecult.thing3.*` wire types and reactive `Val<T>` slots.
- Hand-rolled C# depth checker `WsFrame.cs:612-758` — replaced by `CultPayloadDepth.Check`.
- `SurfaceVectorState`, `HostVectorState`, `vector_sparkline`, and dashboard `StructuralSurface` sparkline rebuild workarounds — replaced by `PlotNode` (2-op gradient area charts + `extra_series`) and `[0..1]` `ObjectBoundingBox` gradients.
- TypeScript `inferTypeName` runtime sample sniffing (`ui.state` array `fields`) and C# untyped `Bind` implicit conversions — replaced by explicit `FieldType` + `TypedBind<T>` in TypeScript and typed `Bind<T>` + `BindExtensions` in C#.
- Redundant derived dashboard state fields and per-button filter commands — collapsed in `thing-yggdrasil-dash` and `thing-starfire-dash` via `ValueTransform`, `StyleClass` + `:selected`, `TextNode.ellipsis`, and `ButtonNode.arg`.
- Hardcoded `"rgb(255, 255, 255)"` stroke fallback in `packages/thing-web/src/paint.ts:836`.
