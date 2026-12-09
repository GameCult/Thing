# Thing 2.0 map

Campaign `thing2` in the eureka mind. Target `thing2:target:r1` (`docs/thing2-target.md`).
Updated against landed `origin/main` at `8c06d1f18d5089b701340f7035f4ba1311039ed0`
(Cuts 0, 1a/1b/1x, 2–8b, 9a, 9b-0..9b-5, 12a, `thing-ffi`, and the three typed
provider authoring surfaces `authoring-ts`, `authoring-cs`, and `authoring-rs` /
`thing-contract-derive`). Rulings in force and
cited by id: `thing:ruling:thing2-one-solver-taffy`, `thing:ruling:thing2-thing-owns-text`,
`thing:ruling:wire-rename-freeze-fold`, `thing:ruling:operator-compat-rebuild`,
`thing:ruling:operator-dsl-thing-script`, `thing:ruling:operator-member-names-keep`,
`thing:ruling:operator-aetheria-eve-rename`, and the six `thing2:ruling:*` of
2026-10-10 (`code-home`, `thing-script-form`, `advertisement-owner`, `port-cutover`,
`campaign-repo-limit`, `retired-repo-names`).

This page holds body facts, the model page, the consumer contract at the level
consumers need, the live workspace/authority map, the cut order at the level of
deliverables, and rationale. The questions it raises are documents in the mind
(`thing2:question:*`); it does not restate their options. Research for the forks:
`docs/research/thing2-contract-forks-prior-art.md`. Evidence it builds on:
`docs/research/thing2-consumer-census.md` (census, cited as C§n, BD1-BD9),
`docs/research/thing2-foundation-prior-art.md`,
`docs/research/thing2-text-input-a11y-prior-art.md`, and `docs/thing-campaign.md`
(rename table T, edges E1-E7, body facts B1-B28).

## Body facts

Probes P1-P16 ran 2026-10-10, P17-P22 2026-10-12, against `origin/<default>` after `git fetch`
unless a local path is named. Scripts are in the session scratchpad `imagination-thing2-contract/`.

**P1. The Thing 1 contract is 38 schemas, most of them process machinery.**
`p1_schemas.py` over Eve `schemas/` at `a758787`: 38 files. Eleven describe
conformance, hand-off, split-target, release, capture and witness bookkeeping
(`conformance_*`, `*_handoff`, `runtime_*`, `capability_matrix`,
`provider_scenario`); five describe one renderer's output (`unity_*`,
`electron_shell_projection`, `web_layout_probe`, `tui_grid`); seven describe the
plugin system (`plugin*`). Every schema but `command_invocation`,
`command_result`, `entity_soa_view`, `input_*` and `asset_catalog` sets
`additionalProperties: true`.

**P2. Commands travel in four overlapping envelopes, and the result is hand-built
JSON.** `command.v1` (descriptor, open), `command_invocation.v1` (closed),
`command_receipt.v1` (open, `state` enum `accepted|denied|pending|reconciled`)
and `command_result.v1` (closed: exactly `schema, receipt, transientProjection,
pluginPayload, draftDirective`). Ghostlight `crates/ghostlight-dungeon/src/eve.rs`
at `327cbe3`: `validate_invocation` (`:665-700`) re-checks the envelope by string
comparison; `command_result` (`:734-`) takes `state: &str` and builds the receipt
with `json!`; its own log filter names a state `"completed"` that the receipt
enum does not admit (`:746`). Today it passes only `accepted` and `denied`
(tally of call sites). The browser rejects a flat result whole through `ajv`
(`web/package.json` depends on `ajv`; `eve.rs:723-731` comment). Nothing but
convention stands between a provider and a result the viewer refuses.

**P3. One surface kind has two schemas and is stored as an untyped blob.**
`surface.v1` declares `type: const "surface-state"`; `surface_state.v1` exists
only as code: CultLib `packages/cultcache-ts/src/swarm-documents.ts:82-96`
(members `providerId, title, version, updatedAt, surface: object`) and Odin
`crates/odin-core/src/documents.rs` (`EveSurfaceStateRecord { surface: Value }`;
advertisement and interface binding are `{ value: Value }`). The load-bearing
shape is JSON inside CultCache.

**P4. `interface_binding.v1` is not a binding.** weksa
`scripts/weksa-daemon.mjs:321-341` writes routes (`endpoints`, `routes`,
`cultMeshAddress`) and the whole operator surface into it; its document type
parses anything (`schema: { parse: (value) => value }`, `:418`). It is a third
copy of the advertisement's routes and the surface.

**P5. The text DSL lets the renderer write state.** `web/eve-dsl.js:103-155`:
`var`, `collection`, `derive` (`count`, `latest`) live in a renderer-local mesh,
and `applyAction` appends or sets values there on a button press
(`web/fixtures/reactive-composition.eve`: `button "Append Event" append
swarm.events ...`).

**P6. A domain-looking kind is layout plus a server-side command.** Muninn
`crates/sleipnir-daemon/src/main.rs:1374-1415`: `binding.target` is a labelled
target with `x, y, anchorX, anchorY` over a controller image; "listening" is the
daemon's `pending_learn` state. Absolute positioning (Taffy `position:
absolute` with insets), a button and a bound label compose it.

**P7. Login needs a host effect, not a plugin payload.** Ghostlight
`web/src/heimdall-access-adapter.ts:48-66`: a `pluginPayload` of schema
`heimdall.auth_navigation_receipt.v1` makes the client call
`window.location.assign(url)`; on return it reads the URL and resumes
(`:82`, `:134`).

**P8. Two live viewers render surfaces.** Ghostlight's web client vendors
`@gamecult/eve-browser-lowering` and `eve-contracts` from `vendor/eve`
(`web/package.json`). gamecult-ops `scripts/idunn/idunn-deployment-targets.ps1:262-272`
at `9aed01f`: `nightwing-eve-browser-reference`, `Repo = "Eve"`,
`Status = "runtime-enforced"`, `Deploy = $null`. Odin aggregates and renders
nothing.

**P9. CultCache-rs members are serde types.** CultLib
`packages/cultcache-rs/src/lib.rs:5501-5520`: a `DatabaseEntry` whose member is a
struct holding an enum round-trips through the MessagePack store.

**P10. `.voidbot` lines were removed from Thing main.** `0235484`: `.gitignore`
and `scripts/stage-to-eve.ps1` contain no `.voidbot` lines.

**P11. The campaign's repo list has room for the early cuts only.** Mind,
`thing2:campaign:self`: repos `GameCult/Eve`, `GameCult/gamecult-ops`.
`eureka-substrate:cut_spec:cut-campaign-repos.r1` (target-revision repo sets, up
to 16) is in force; both its questions are answered
(`eureka-substrate:ruling:campaign-repo-set-home`, `:campaign-repo-removal`).

**P12. Rust CultCache writes a union as serde's external tag; the C# reference
writes `[key, fields]`.** Probe pass `imagination-thing2-contract-cut`,
2026-10-10, against CultLib `6bdc23c9`: CultLib added `CultUnion` / union parity
on CultLib main by `b3bd8dd5` (pinned at `4c9af401` in `Cargo.toml`) so Rust,
C#, and TypeScript read and write `[key, [fields]]`.

**P13. TypeScript CultCache runs codecs per slot.** `cultcache-ts` at `b3bd8dd5`
(0.14.0) provides `slots`, `union`, `list`, `lazy`, `unit`, `decodeDocumentPayload`,
and `encodeDocumentPayload` with a 256-container payload bound.

**P14. Nothing live builds from the six retired family repos.** `git grep` at
`origin/HEAD` of Ghostlight `327cbe3`, Odin `8e1de66`, VoidBot `46d891b`,
Heimdall `7904e17`, Muninn `1d0ea0b`, weksa `d16cff5`, Stonks `3f6e91c`, Vili
`8773c15`, Gjallar `6a92976`, StreamPixels `8d40541`, CultLib, Idunn `6667f0f`,
gamecult-site `8169ee5` and Ymir `f8c0e39` for `EveUnity|EveFlutter|EveElectron|
EveTui|EvePlugins|EveConformance` outside `*.md`: no match. gamecult-ops `9aed01f`
matches only `docs/repo-census-2026-09/synthesis.html`; Eve matches a local
smoke script (`scripts/run-aetheria-conformance-consumer-smoke.ps1:35`) and a
spec; parked Mimir names them in one configuration file.

**P15. Ghostlight's deploy compares its Eve clone's origin by exact string.**
gamecult-ops `9aed01f` `scripts/deploy-ghostlight-yggdrasil.sh:20`
(`eve_origin=https://github.com/GameCult/Eve.git`) and `:871-876`
(`require_idunn_repo` refuses "a foreign origin" when `git remote get-url
origin` differs), called at `:883`; the binding template carries the same URL
(`idunn/yggdrasil/bindings/ghostlight.toml.in:14`). Editing either URL without
re-pointing Yggdrasil's Idunn-owned clone stops the next Ghostlight deploy;
leaving both on the old name keeps working through GitHub's rename redirect.
The `Repo = "Eve"` targets (`idunn-deployment-targets.ps1:223`, `:236`,
`:262`) are Thing 1 targets (iPad, Android, Nightwing browser reference) paired
with `LocalPath = "$projectsRoot\Eve"`.

**P16. gamecult-site carries a generated Thing 1 surface.**
`scripts/generate-vn-eve-surface.mjs` writes
`GameCult/static/interactive/gamecult-compound/gamecult-compound.eve-gui.json`
(`gamecult.eve.*` ids), referenced by `GameCult/Pitch.md:15`
(`data-eve-gui=`). The census (C) does not list the site as a consumer.

**P17. The contract's integer leaves are signed because TS and Python have no
unsigned leaf; the C# reference has one.** CultLib `b3bd8dd5`:
`src/GameCult.Caching/CultSchemaTypeNames.cs` names any CLR type (so `UInt32`,
`UInt64` and `Byte` slots exist in the reference); `cultcache-ts`
`src/codec.ts` exports only `int32` and `int64` integer codecs and
`cultcache-py` `leaves.py:147-148` only `int32` and `int64`. A `u64` above
2^63 has no TS or Python reading, so versions stay `Int64` and counts `Int32`,
and the non-negative rule is the contract's, not the leaf's. `Rgba` keeps `u8`
(the reference's `Byte`); the TS and Python packages mirror its 0-255 range
from a refusal golden until CultLib gives them a byte leaf.

**P18. A domain newtype's own `Deserialize` holds its rule at every decode
door, and leaves the bytes unchanged.** `Seq`, `Version`, `Count`, and
`Segment` serialize the inner primitive and deserialize through `new`, so
`rmp_serde`, `cultcache_rs`, and in-memory deserialization enforce the same rule.
`DatabaseEntry` requires `DeserializeOwned`, so the public `Deserialize` of
every kind is the decode door.

**P19. Dotted provider ids are the Verse's norm; dotted local names are not
needed.** Verse provider ids (`voidbot.swarm`, `odin.allseer`, `stonks.market`,
`sleipnir.input-mirror.raven`, `heimdall`) contain dots; Thing 2.0 constrains
only the trailing local segment (`Segment` forbids `.`), so keys split at
their last dot(s).

**P20. In C#, the constructor MessagePack calls is the one door, and decode
recursion fits a default thread inside the 256 bound.** `GameCult.Thing.Contract`
uses `[MessagePackObject(AllowPrivate = true)]` with `[Key]` get-only
properties and constructor validation via `ThingDomain`, decoded through
`CultDocumentMessagePackSerialization` (`CultUnionGuard` refuses unknown arms).

**P21. In TypeScript, `cultcache-ts` runs a document's codec and schema on both
doors.** `@gamecult/thing-contract` validates domain constraints in slot codecs
and enforces a `#brand` private field on `CommandResult` inside `schema.parse`.

**P22. Packaging around the Thing 2 contract packages (`8c06d1f1`).**
`.gitignore` ignores `packages/*` with explicit `!` pairs for
`packages/thing-contract/` and `packages/GameCult.Thing.Contract/` alongside
Thing 1 packages; global `obj/` is excluded. `packages/thing-contract/package.json`
exports `.` and `./authoring` (`@gamecult/thing-contract/authoring`), consumes
`@gamecult/cultcache-ts` via `file:../../../CultLib/packages/cultcache-ts`, and
`packages/GameCult.Thing.Contract/GameCult.Thing.Contract.csproj` reads CultLib
from `CultLibRoot` (`..\..\..\CultLib`), matching the sibling checkout until
CultLib publishes `cultcache-ts`, and includes the additive
`GameCult.Thing.Contract.Authoring` namespace under `Authoring/`.

**P23. Live Rust workspace crates (`Cargo.toml` at `8c06d1f1`).** Seven
workspace members exist under `crates/`: `thing-contract`,
`thing-contract-derive` (proc-macro crate), `thing-core`, `thing-state`,
`thing-tui`, `thing-ffi`, and `thing-testkit` (dev-dependency only). Zero
external crates were added to `Cargo.lock` for `thing-contract-derive`
(`proc-macro2`, `quote`, and `syn` were already present). `Cargo.toml` pins
`cultcache-rs` at CultLib rev `4c9af401`, `taffy = "0.16"`,
`parley = "0.13.0"`, `unicode-width = "=0.2.3"`,
`unicode-segmentation = "=1.13.3"`, and `unicode-linebreak = "=0.1.5"`.

## The model page

Every persistent kind Thing 2.0 has. Ids follow rename table T: schema
`gamecult.thing.<x>.v<n>`, mesh key `thing:<family>:<id>`. No row keeps a
compatible eve id (`operator-compat-rebuild`).

| Kind | What names it | What happens to it over time | Who decides (one writer) |
| --- | --- | --- | --- |
| Thing Script document (a published surface) | schema `gamecult.thing.surface.v1`; key `thing:surface:<providerId>.<label>`, where `label` is one segment (non-empty, no `.`), so the key splits at its last dot and is injective while provider ids stay dotted (P19); `version` is an `Int64` at least 0 in the record (P17) | Republished whole when its structure changes, `version + 1`; core ignores a version at or below the one it holds. Live values never cause a republish (they arrive through bindings). Retired when the provider deletes the record. A contract revision is a new `v<n>`; stores holding the old one are deleted and rebuilt by their daemon | The publishing provider. Core and viewers only read |
| Composition | schema `gamecult.thing.composition.v1`; key `thing:composition:<publisher>.<name>.v<n>`, `name` one segment (no `.`), `n` an `Int64` at least 0 | Immutable once published: a change is a new `v<n>` under a new key; references pin the version. The standard library (`thing.std.*`, currently `stat` and `card` compiled into `thing-core`) ships in core and is also published by the Thing repo's release | The publisher (a provider, or the Thing repo for `thing.std`). Core resolves and expands; nothing else writes |
| Binding | not a document: a field of a node in a Thing Script document or composition (`Bind`) | Lives and dies with the document that holds it | Declared by the document's writer; resolved only by core |
| Bound state record | the provider's own schema and key (e.g. `voidbot.swarm_control_state.v1`), registered with `TYPE == SCHEMA_NAME` and decoded by member rows in `thing-state` | The provider's lifecycle | The provider. Core never writes typed state; a change goes through a command |
| Viewer session state (focus, scroll offsets, `Drafts` values, `TextInput` `Edit` selection/composition/view/undo-redo `History`, open `SessionOverlay`) | the core instance; `(surface, laid NodeId)` | Not persisted and never published; dies with the session or surface switch/deletion. A draft that must outlive the session is state, and state belongs to a provider | Thing core (`Input`, `Drafts`, `ScrollOffsets`) |
| Command declaration | not a document: an entry of the Thing Script document (`CommandDecl`, id local to the document) | With its document | The document's writer |
| Command invocation | schema `gamecult.thing.command_invocation.v1`; key `thing:invocation:<invocationId>` (a UUID minted by core per user action, also the idempotency key) | Written once, never edited; retained by the provider's command boundary until its final result, then the provider's retention | Thing core, on behalf of the viewer (`FrameOutput.outbound`); the transport sets the caller identity |
| Command result | schema `gamecult.thing.command_result.v1`; key `thing:result:<invocationId>.<seq>` (`seq` an `Int32` from 1, refused below 1 on construction and decode; the key is injective because `seq` is the last dot segment and never holds a dot; a pending result may be followed by a final one) | Written once per `seq`; the final outcome ends the invocation | The provider that handles the command, through the contract's constructors only; core validates on receipt |
| Asset catalog | schema `gamecult.thing.asset_catalog.v1`; key `thing:asset_catalog:<providerId>.<catalogId>`, `catalogId` one segment (no `.`); `version` an `Int64` at least 0; asset width and height `Int32` at least 0 | Republished whole, `version + 1`; image nodes reference `catalogId` + asset id | The provider |
| Theme | currently in-process `thing_core::theme::Theme` (`Theme::std()` default, `Core::set_theme` / `thing_host_set_theme`); persisted record contract is `thing2:follow_up:theme-record-contract` | Documents reference tokens, never a theme | The host application that embeds Thing; `Theme::std()` default in core |
| Provider discovery (today `gamecult.eve.provider_advertisement.v1`) | Not a Thing kind (`thing2:ruling:advertisement-owner`): owned by the Verse discovery owner and renamed once there (`thing2:follow_up:discovery-owner-campaign`) | Until its owner lands, the eve advertisement is read through the discovery port | The discovery owner; the provider writes, Odin aggregates |
| Accessibility tree | planned (cut 10): not persisted; derived by core per frame from the resolved document and layout (AccessKit tree updates) | Rebuilt on every change | Thing core; backends bridge to the platform |
| Render-command list | not persisted and never published: in-process from core to backend (`FrameOutput.commands`) | Per frame | Thing core |
| Geometry, wire, and screen goldens | test fixtures in the Thing repo (`crates/thing-contract/tests/goldens/`, `crates/thing-core/tests/goldens/`, `crates/thing-tui/tests/goldens/`) | Regenerated only by a reviewed change (`THING_BLESS=1`); a backend never writes core goldens | The Thing repo's tests |

## The consumer contract

Consumers see four things (target, "The consumer contract"). Each is a set of
types in the contract crate and its language packages; nothing in core is
visible to them (`narrow-consumer-contract`). Each language package also ships
an additive, strongly-typed provider authoring layer (`thing_contract::authoring`
+ `wire` with `#[derive(ThingFields, ThingChoice)]`,
`@gamecult/thing-contract/authoring`, `GameCult.Thing.Contract.Authoring`) that
compiles typed state bindings, inspector trees, layouts, and command handlers
down to the frozen wire contract with zero wire breaks.

### 1. Thing Script

**The node set is closed.** A document's node (`Node` union, arm keys 0..=13) is
exactly one of:

| Node | Carries | Covers today's kinds (census C§7) |
| --- | --- | --- |
| `Box` (0) | layout style (Taffy: display flex, grid or block; direction, wrap, gap, padding, margin; size, min, max in px, %, fr, auto, content; position relative or absolute with insets; overflow visible, clip or scroll), paint (background, border, radius as theme tokens or literal colours), accessibility role from a closed set (group, region, list, list item, heading, dialog, toolbar), label, children | `pane`, `card`, `panel`, `dashboard`, `cockpit`, `rail`, `row`, `grid`, `list`, `partition`, `surface`, `form`, `interface`, `binding.target` layout |
| `Text` (1) | content (literal or `Bind`), text style token, wrap, max lines, selectable | `text`, `stat`, label parts of `metric` |
| `Image` (2) | asset reference (catalog + id), fit (`Contain`, `Cover`, `Fill`, `Unscaled`), alt text | `image.*`, `avatar` |
| `Button` (3) | content children, `on_activate: CommandRef`, enabled (literal or `Bind`) | `control.button`, `command` (Vili) |
| `Toggle` (4) | checked (`Bind`), `on_change: CommandRef` | `control.toggle` |
| `Slider` (5) | min, max, step, value (`Bind`), commit command | `control.slider`, `control.range` |
| `TextInput` (6) | single or multi-line, value kind text or number, placeholder, initial value (`Bind`), submit command | `control.input.text`, `control.input.textarea`, `control.input.number`, `input.number` |
| `Select` (7) | options (literal or a bound collection), value (`Bind`), command | `input.select`, `control.select`, `control.choice-group` |
| `Repeat` (8) | a bound collection and a template subtree instantiated per item, keyed by item key; template bindings may read item members | `list ... bind <collection>` (BD5) |
| `Overlay` (9) | anchored to a node or the viewport, modal or not, dismiss command | `modal`, `control.popup`, tooltips |
| `Plot` (10) | a bound numeric series, closed marks (line, bar, area), axis ranges | `graph`; sparklines a dashboard consumer expects |
| `Embed` (11) | a host slot kind (string the host declares it supports) and slot id; laid out as a leaf of a given size; draws one opaque host command | `embed.norn`, `embed.tex`, `world.scene*`, `field.*`, `canvas.editor`, game viewports |
| `Use` (12) | a composition reference (`publisher.name.v<n>`) and typed arguments | `metric`, `inspector.kv`, `control.tabs`, `heimdall.access_gate`, `vn.stage`, every domain kind |
| `Slot` (13) | composition child-slot parameter (`ParamName`); legal only inside a `CompositionDocument` body (refused as `UnboundParam` outside) | composition children substitution |

Every node has an id (unique within its document after expansion), `visible`
(literal or `Bind`) and an optional accessibility label. A domain need is met by
a composition (`compose-not-kind`); a need no composition can meet is an `Embed`
slot drawn by the host, never a new node.

**Compositions are documents, resolved by core.** A composition declares typed
parameters (text, number, bool, `Bind`, `CommandRef`, child slots, collection)
and a body of nodes that reference them. Core expands `Use` by substitution
only: there is no expression language. Compositions never own commands; a
composition that needs an action takes a `CommandRef` parameter, and the command
is handled by the publisher of the document that uses it. `thing.std` currently
compiles `stat` and `card` into `thing-core`; shared dashboard compositions
(`metric`, `pane`, `dashboard`, `rail`, `key-value`) are added there rather than
re-implemented per consumer language.

**Text form.** Whether Thing Script also has a text syntax beside the typed
document, and which is the authority, is `thing2:question:thing-script-form`.
The node set, compositions and rules here hold under every option.

### 2. Binding (BD1-BD9 collapse to one path)

`Bind { source: StateSource, member: MemberPath, format: Option<Format> }`,
where `StateSource` is `Record(StateRef { provider: Option<ProviderId>, schema:
SchemaId, key: RecordKey })` (absent provider = the document's publisher) or
`Item` inside a `Repeat` template. A bound collection is `Records { provider,
schema, key_prefix }` (the records of one type) or `Member(Bind)` (a list member
of one record). `Format` is closed: `Number { precision, percent, unit }`,
`Duration`, `Timestamp`, and `Affix { prefix, suffix }`.

| Shape | Fate |
| --- | --- |
| BD1 `stateBindings` | Survives as `Bind`; `routeKind`, `routeDescription` and `sourceId` die (core routes through discovery, a document names no transport) |
| BD2 local drafts | Die as bindings: a draft is core's editing state of `TextInput`, `Slider`, `Toggle` or `Select` (`Drafts`) |
| BD3 `writeCommand`, `captureBindings`, `draftDirective` | Fold into commands: a `CommandDecl` lists the input nodes it captures; a completed result says whether captured drafts clear (`clear_drafts`) |
| BD4 world-root props | Leave the contract: an `Embed` slot whose host owns the world view |
| BD5 `var`, `collection`, `derive`, `bind` | `bind` and `collection` survive as `Bind` and `Repeat`; renderer-local `var` and `derive` die (P5): derived values are published by the state's owner |
| BD6 whole-document republish | Survives for structure only (`version + 1`); per-tick republish of values dies |
| BD7 `interface_binding` | Dies (P4): routes are discovery's, the surface is the document |
| BD8 embedded documents | `Embed` |
| BD9 reload and poll | Dies: core subscribes through `StatePort` |

### 3. Commands (one envelope)

- `CommandDecl { id, payload_schema: SchemaId, captures: [NodeId], confirm: Option<String> }`
  in the Thing Script document. A node may reference only a declared command.
- `CommandInvocation { invocation_id, surface_key, surface_version, command, payload: RecordPayload, captured: [CapturedInput], client, issued_at, delegation, source: NodeId, items: [String] }`.
  `payload` is a typed record of `payload_schema` (`schema`, MessagePack `bytes`).
  `source` is the activating node's declared id (`Repeat` template id); `items`
  are the enclosing `Repeat` item keys, outermost first. The caller's identity is
  set by the transport session and has no field a consumer can write.
- `CommandResult { invocation_id, seq, outcome }`, with `outcome` one of
  `Pending { message }`, `Completed { source_version, clear_drafts, effect }`,
  `Denied { reason, node }` and `Failed { reason }`. `effect` is closed:
  `OpenSurface(key)` or `OpenExternal { url, resume: CommandRef }` (P7). The
  receipt is the result: `command.v1`, `command_receipt.v1`,
  `transientProjection` and `pluginPayload` have no successor.
- Handlers in every language receive a decoded invocation and return an
  `Outcome`; the language package writes the result. No package takes a state
  as a string or converts a map into a result. In the additive authoring layers,
  `ProviderSurface` validates `surface_key`, `surface_version`, and `Repeat`
  `items` depth before invoking the typed handler and lowers `Reply` to
  `CommandResult` without mutating provider state or touching transport directly.
  Decoding is the one other door (every CultCache kind is deserializable, P18):
  it holds the same domain as the constructors because each field's type owns
  its rule. A decoded result can name any invocation; binding a result to an
  invocation core issued is core's validation (`thing:ruling:thing2-one-solver-taffy`),
  not the contract's.

### 4. Advertisement

What Thing needs from discovery is only "this provider exists and is reachable
here": its surfaces are its `gamecult.thing.surface` records and its commands are
declared inside them. Discovery leaves Thing (`thing2:ruling:advertisement-owner`);
the contract has no advertisement type, and core reads discovery through a port.

### Rules that must die under their own mutation

Each is a test or negative check in the cut that lands it; deleting the rule's
code fails it.

1. A result decodes only into `CommandResult`; a record with an extra or missing
   field is refused at decode in every language package (golden fixture with an
   extra field).
2. Core turns a result that fails to decode, or one for an unknown
   `invocation_id`, into a visible `Malformed` state for that invocation and a
   log/diagnostic (`MalformedResult`, `UnknownInvocation`); no invocation stays
   pending past its timeout without `InvocationTimedOut`.
3. `outcome` is an enum in every package; no API takes a state as a string.
4. A document with an unknown node kind, an undeclared `CommandRef`, or a
   duplicate node id after expansion is refused whole; nothing falls back along
   a kind path.
5. A `Use` that does not resolve renders a visible placeholder with a diagnostic;
   it is never dropped silently.
6. A `Bind` whose record has a different schema, or whose member is missing,
   renders a typed binding error; no value is coerced.
7. Core holds no API that writes typed state; its only outbound write is a
   `CommandInvocation` (negative check over `thing-core`).
8. No backend crate or package depends directly on `taffy`, `parley`, or the
   Unicode cell text tables (`unicode-width`, `unicode-segmentation`,
   `unicode-linebreak`): backends receive positioned commands and shaped/cell
   text runs.
9. A lower or equal `version` of a document is ignored (`StaleVersionIgnored`).
10. Geometry and render-command goldens for the fixture set are byte-identical
    across runs; a backend's parity test consumes core's list and asserts it
    drew every command it was given.

### Boundaries

- Consumers depend on the contract packages only (`thing-contract` — which
  re-exports `thing-contract-derive`'s `ThingFields` and `ThingChoice` —
  `@gamecult/thing-contract` including `@gamecult/thing-contract/authoring`, and
  `GameCult.Thing.Contract` including `GameCult.Thing.Contract.Authoring`).
  Core, state, FFI, backends and the standard library are internal.
- Core reaches state, ids, time and text/leaf measurement through narrow traits
  and frame inputs (`StatePort`, `IdSource`, `FrameInput.now`, `Measure: Send`),
  so tests run without a daemon or OS font discovery.
- Backends (`thing-tui`, `thing-ffi` hosts, planned `thing-web`) draw and
  bridge: `InputEvent`s in, `RenderCommand`s, `HostHints`, `ImeRequest`, and
  `clipboard` out (`FrameOutput`; AccessKit tree planned in cut 10).

## Thing 1 kinds and their fate

| Thing 1 id (`gamecult.eve.*`) | Fate |
| --- | --- |
| `surface.v1`, `surface_state.v1` (code only) | Collapse into `gamecult.thing.surface.v1` (P3) |
| `command.v1`, `command_invocation.v1`, `command_receipt.v1`, `command_result.v1`, `operation_payload.v1` | Collapse into `command_invocation.v1` and `command_result.v1` (P2) |
| `local_draft.v1`, `interface_binding.v1` | Die (BD2, P4) |
| `asset_catalog.v1` | Survives as `gamecult.thing.asset_catalog.v1` |
| `provider_advertisement.v1` | Per `thing2:ruling:advertisement-owner` |
| `plugin.v1`, `plugin_advertisement.v1`, `plugin_abi.request.v1`, `plugin_abi.response.v1`, `plugin_abi_fixture.v1`, `plugin_receipt.v1`, `plugin_witness.v1`, `plugin_handoff.v1` | Die: domain plugins become compositions or `Embed` slots |
| `conformance_*`, `capability_matrix.v1`, `provider_scenario.v1`, `provider_handoff.v1`, `runtime_*`, `local_provider_catalog.v1` | Die: parity is geometry goldens; discovery is not a fixture catalog |
| `unity_*`, `electron_shell_projection.v1`, `web_layout_probe.v1`, `tui_grid.v1` | Die: renderer outputs are not contract kinds |
| `entity_soa_view.v1`, `input_bindings.v1`, `input_capability.v1` | Die (no carrier outside the kernel, B25) |
| `mimir.eve_*`, `cultmesh.eve_surface.v0` | Mimir's own ids, renamed by Mimir's port when it is revived (Mimir is archived) |

## The live Body and authority map

### Workspace crates and packages (`8c06d1f1`)

| Crate / Package | Owner role | Key inputs / outputs | Verification layer |
| --- | --- | --- | --- |
| `crates/thing-contract` | Wire types (`SurfaceDocument`, `CompositionDocument`, `CommandInvocation`, `CommandResult`, `AssetCatalog`), domain newtypes, key builders, `ThingContract`; additive `authoring` (`ProviderSurface`, `Ui`, `StateHandle`, `FieldRef`, `Reply`, `InspectEmitter`) and `wire` (`encode_*`/`decode_*`, `encode_state`, `schema_members`) modules | Rust serde + CultCache `DatabaseEntry` structs/unions; authoring compiles typed state handles, fields, layouts, and handlers down to wire `SurfaceDocument` + stateless `CommandInvocation` -> `CommandResult` dispatch | `crates/thing-contract/tests/` (incl. `authoring.rs`) + wire goldens (`tests/goldens/`) + `compile_fail` doctests (`src/{lib,authoring}.rs`) + `cargo-mutants` (`.cargo/mutants.toml`) |
| `crates/thing-contract-derive` | Proc-macro crate (`#[derive(ThingFields)]`, `#[derive(ThingChoice)]`) re-exported by `thing-contract` | Emits typed `FieldRef` witnesses, `ThingInspect` metadata, and closed `ThingChoice` wire enums with compile-time range/step/shape checks; zero external crates added to `Cargo.lock` | `crates/thing-contract/tests/authoring.rs` + `compile_fail` doctests in `crates/thing-contract/src/lib.rs` |
| `packages/thing-contract` (`@gamecult/thing-contract`, `./authoring`) | TS contract codecs, `#brand` `CommandResult`, domain guards, plus additive `src/authoring/` (`ProviderSurface`, `UiBuilder`, `StateHandle`, `Reply`, `buildInspect`, `ThingWire` / `encode*`/`decode*`) | Reads `@gamecult/cultcache-ts` (sibling `file:` path); compiles typed state descriptors + UI builders to wire `SurfaceDocument` + `CommandInvocation` -> `CommandResult` dispatch | `tsc` (`tsconfig.json`, `tsconfig.test.json` incl. `test/authoring-types.ts` `@ts-expect-error` checks) + `node --test dist-test/test/*.test.js` (`test/authoring.test.ts` + Rust golden/wire round-trips) |
| `packages/GameCult.Thing.Contract` (`GameCult.Thing.Contract.Authoring`) | C# contract classes, private-ctor `CommandResult`, `ThingDomain`, plus additive `Authoring/` (`ProviderSurface`, `UiBuilder`, `StateHandle`, `Reply`, `InspectorBuilder`, `ThingWire`) | Reads `GameCult.Caching` via `CultLibRoot`; compiles `[CultDocument]` expression-tree bindings + UI builders to wire `SurfaceDocument` + `CommandInvocation` -> `CommandResult` dispatch | `dotnet test` (`tests/GameCult.Thing.Contract.Tests`, incl. `AuthoringSurfaceAndDispatchTests.cs`, `AuthoringBindingAndWireTests.cs`, `AuthoringInspectorTests.cs`) against Rust goldens / CultLib MessagePack wire |
| `tests/thing-contract-parity` | Cross-runtime parity check (`1x`) | Rust <-> TS <-> C# store round-trip | Parity suite over all three runtimes |
| `crates/thing-core` | Pure UI pipeline (`resolve`, `bind`, `layout`, `text`, `render`, `command`, `input`, `theme`, `diagnostic`, `port`, `frame`); zero `src/` changes in authoring cuts | In: `FrameInput { now, viewport, scale, events }`, `Ports { state, ids }`, `Box<dyn Measure>`, `Theme`. Out: `FrameOutput { commands, diagnostics, next_wake, outbound, effects, ime, clipboard }`, `HostHints`, `Confirming` | Unit tests + integration/golden tests in `crates/thing-core/tests/` (`goldens/`, plus `authoring.rs` running `ProviderSurface` + `wire` through `Core::frame`) |
| `crates/thing-state` | By-name provider state decoder (`decode`) and `RecordStore` (`StatePort` store) | In: raw MessagePack bytes + `SchemaCatalogMember` rows, `admit_contract`, `admit_state`, `refuse`, `remove`, `purge`. Out: `StatePort` reads/lists/changes | `crates/thing-state` unit tests |
| `crates/thing-tui` | Terminal backend (`Screen`, `paint`, `diff`, `translate`, `Terminal`) + `examples/fixture.rs` | In: `FrameOutput.{commands, ime, clipboard}`, `crossterm::Event`. Out: `Vec<InputEvent>`, synchronized ANSI updates, `set_cursor`, OSC 52 `copy` | `crates/thing-tui/tests/` + `crates/thing-tui/tests/goldens/` |
| `crates/thing-ffi` | Thin C99 `cdylib`+`rlib` host (`include/thing_ffi.h`, ABI v1) | In: fonts, theme, schemas, record bytes, `ThingInput`, `confirm`, `resume`, viewport/scale/now. Out: `ThingFrameView` (arena-backed commands, glyphs, points, bytes, MessagePack outbound invocations, effects, diagnostics, wake, clipboard, `HostHints`, `is_confirming`, `ThingIme`), `ThingConfirming` | `crates/thing-ffi` unit + C-ABI end-to-end tests |
| `crates/thing-testkit` | Dev-only fixture loader (`Fixture`), `build` helpers, `MemState` (over `RecordStore`), `SeqIds`, `golden` (`THING_BLESS=1`) | Shared test support across crates; never a shipped dependency | Tested via consumer crates |

### Authority, dataflow, and boundaries

- **Owner of geometry, text, focus, editing, binding resolution, session overlays,
  and result validation:** `thing-core` (`one-solver`, `core-owns-text`,
  `live-state-core`).
  - `Core::frame` judges all input events against `Core.last` (the frame the user
    saw, including any spliced `SessionOverlay` tree) before switching surfaces or
    draining `StatePort::drain()`.
  - `Measure: Send` (`layout/measure.rs`) is the single leaf-sizing and text-shaping
    seam: `PixelMeasure` (`text/pixels.rs`, Parley 0.13 over host-registered fonts
    and `(wght, wdth, slnt)` axes, `system_fonts: false`) for `Metrics::Pixels`;
    `CellMeasure` / `CellText` (`text/cells.rs`, `unicode-width`,
    `unicode-segmentation`, `unicode-linebreak`) for `Metrics::Cells`. `Device`
    adapter (`layout/measure.rs`) converts logical <-> device units (`CELL_PX =
    (8.0, 16.0)` in Cells) and rounds positive logical leaf sizes up via
    `ceil_device` clamped to `MAX_DEVICE` (`2_097_152.0`).
  - `RenderInput` -> `render()` (`render/mod.rs`, `render/leaf.rs`, `render/plot.rs`,
    `render/scroll.rs`) emits `RenderCommand`s and `Placed { id, rect, visible,
    content }`, sharing `border_stroke` with `hit::hints`.
  - `Input` (`input/pointer.rs`, `focus.rs`, `hit.rs`, `keys.rs`, `drafts.rs`,
    `edit.rs`, `caret.rs`, `session.rs`, `chooser.rs`) owns pointer press state,
    `Focus` (with modal trap stack from `hit::modal_floor`, scoped Tab order,
    `reveal_node`, and `FocusView { node, visible, window }`), `Drafts` (values
    plus `Edit` caret/selection/composition/view and bounded `History` of 100
    snapshots with coalescing), `edit::reconcile_views` (caret reveal, `Edit.view`
    clamping, `ImeRequest`/`ImeWindow` capped at `IME_WINDOW = 256` per side when
    `focus.window` and caret overlaps `placed.visible`), copy/cut clipboard output,
    and `SessionOverlay` (`SessionKind::Select` chooser spliced via
    `BoundTree::with_overlay`).
  - `Core::host_hints(pointer_at)` derives `HostHints { wants_pointer,
    wants_keyboard, cursor_shape }` from `Core.last` (returning default when
    `last_drawn` is false, e.g. after `LayoutError::Frame`), active press/session/focus,
    and `Commands` busyness. `Core::clear_surface()` sets `wanted = None`.
- **Owner of decoded provider state storage:** `thing-state` (`RecordStore` +
  `decode` enforcing `TYPE == SCHEMA_NAME`, `check_payload_depth`, and catalog
  member-row validation).
- **Owner of a surface's content and of its commands' outcomes:** the provider
  that publishes the document.
- **Owner of the contract types and additive authoring surfaces:** `crates/thing-contract`
  (plus `crates/thing-contract-derive` for proc-macros); `@gamecult/thing-contract`
  (plus `./authoring`) and `GameCult.Thing.Contract` (plus `Authoring`) are held
  to `crates/thing-contract/tests/goldens/`. The authoring layers are strictly
  additive over the frozen wire contract (zero wire breaks, zero `thing-core/src`
  changes, zero external crates added to `Cargo.lock`): they accept typed
  provider state types/descriptors and declarative UI callbacks and compile them
  down to wire-encoded `SurfaceDocument`s plus stateless `CommandInvocation` ->
  `CommandResult` dispatch (`ProviderSurface::handle_invocation` / `handleInvocation`
  / `HandleInvocation` and wire wrappers).
- **Derived:** `ResolvedTree`, `BoundTree`, `LaidTree`, `Rendered`, `NodeStates`,
  `HostHints`, `ImeRequest`, and all goldens. Viewer session state is core-owned
  and never published.
- **Demoted:** the browser is no longer the layout oracle; renderers/backends are
  no longer owners of kinds, drafts, pointer resolution, text shaping/wrapping,
  or result validation; the text DSL's local mesh is no longer a writer of state;
  `surface_state`, `interface_binding`, and the receipt are no longer documents.
- **Forbidden writers:** authoring surfaces mutating provider state, holding
  session/UI state, or talking to transport directly (all layout, binding, focus,
  and frame execution stays solely in `thing-core`); a backend computing layout or
  shaping/breaking text (`thing-tui` and `thing-ffi` never call `taffy`, `parley`,
  or Unicode text tables directly); a provider writing a result through anything
  but the package constructor or authoring `Reply`; core writing typed state or
  reading a clock/socket; a document naming a transport; any compatible eve id; a
  new node kind added for one domain.
- **Shared paths:** every native C-ABI host embeds `thing-ffi` (`ThingHost`,
  `ThingFrameView`, `thing_ffi.h`); terminal hosts embed `thing-tui` over
  `thing-core`; future web hosts embed `thing-core` via wasm; every consumer
  language builds surfaces and dispatches commands through its contract package
  (wire DTOs or additive `authoring` layer) held to the same goldens.
- **Cut / deletion line:** Thing 1's tree in the Thing repo (`web/`, `Sources/`,
  `android/`, `schemas/`, `packages/{eve-*,org.gamecult.eve.*}`), the six retired
  family repos (already archived), and every `gamecult.eve.*` reader and writer
  in ported consumers. Each port deletes its consumer's Thing 1 path in the same
  cut.

## Cut order (deliverables)

Per-piece contracts, build graph, tests, and prior-art citations are in
`docs/thing2-build-spec.md`; this list tracks deliverable status against `8c06d1f1`.

0. **`stale-voidbot-cleanup`** — **Landed.** `.voidbot` lines removed from
   `.gitignore` and `scripts/stage-to-eve.ps1`.
1. **Contract** (`1a` `@gamecult/thing-contract`, `1b` `GameCult.Thing.Contract`,
   `1x` cross-runtime store parity) and **Typed provider authoring**
   (`authoring-ts` `2fb721de`, `authoring-cs` `401bbb3b`, `authoring-rs` +
   `thing-contract-derive` `8c06d1f1`) — **Landed.** Rust
   (`crates/thing-contract` + `crates/thing-contract-derive`), TS
   (`packages/thing-contract` + `./authoring`), C# (`packages/GameCult.Thing.Contract`
   + `Authoring/`), and `tests/thing-contract-parity` all live on `main`, with
   CultLib pinned at `4c9af401`. Python and Kotlin packages follow as their own
   deliverables.
   Waiting:
   - Publication: when `cultlib-gaps:cut_spec:cut-union-parity-release.r3`
     publishes `cultcache-ts`, `packages/thing-contract` moves from its sibling
     `file:` path to the published version and both sibling packages get release
     lines.
   - Missing-slot golden: re-added only when
     `cultlib-gaps:follow_up:rust-missing-slot-vs-reference` settles the rule.
2. **Testkit, ports, and state store** (cut 2 `thing-testkit` + `thing-core::port`,
   cut 12a `thing-state` `RecordStore` + `decode`) — **Landed.**
3. **Core pipeline, text, editing, and FFI host**:
   - Cuts 3 (`resolve` + `thing.std` `stat`/`card`), 4 (`bind`), 5 (`layout` +
     overlays + `Measure`), 6 (`render` + leaves + goldens), 7 (`commands` +
     `pointer`), 9a (`PixelMeasure` + `Measure: Send` + `ceil_device`),
     9b-0..9b-5 (`ActivationBlocked`, keyboard/focus, text geometry/caret,
     text edit/IME/compose, text view/scroll/IME window, pointer selection/drag,
     undo/redo history & clipboard, `SessionOverlay` & `Select` chooser,
     `Core::clear_surface`, `Core::host_hints`) — **Landed.**
   - `thing-ffi` (`crates/thing-ffi` `cdylib`+`rlib`, `include/thing_ffi.h`) —
     **Landed.**
   - Remaining Core cut: **AccessKit tree** (cut 10).
4. **TUI backend** (`crates/thing-tui`: cuts 8a/8b + `Terminal::set_cursor` +
   OSC 52 `Terminal::copy` + `examples/fixture.rs`) — **Landed.**
5. **Web backend and shell** (cut 11): core to wasm, thin JS host (canvas
   drawing, hidden-textarea IME, DOM accessibility mirror), discovery client, and
   the web shell replacing the Nightwing browser reference.
6. **Live CultMesh / discovery adapter** (cut 12b+ `thing-mesh`): wires CultMesh
   and discovery into `thing-state::RecordStore` and `CommandInvocation`
   outbound transport.
7. **Consumer ports** (cut 13), one cut per live consumer, each carrying its
   rename and deleting its Thing 1 path (`consumer-port-carries-rename`). Cutover
   shape per `thing2:question:port-cutover`. Proposed order: Odin (reads Thing 2
   kinds), VoidBot (richest binding, one command), Ghostlight with Heimdall
   (text inputs, the auth effect, the flat-result case; two cuts, Heimdall's
   access gate becomes a composition), Muninn and sleipnir, weksa, Stonks, Vili,
   Gjallar, StreamPixels, then gamecult-ops (the Nightwing target), then CultLib
   (its eve document definitions in `cultcache-ts` and `cultmesh-kotlin` are
   deleted, B26). These need more repos than the campaign lists:
   `thing2:question:campaign-repo-limit`.
8. **Retirement** (cut 14): delete Thing 1's tree from the Thing repo.

**Repos this map retires:** EveUnity, EveFlutter, EveElectron, EveTui, EvePlugins
and EveConformance (no Thing 2.0 role: no domain kinds, no per-renderer lowerers,
parity by goldens). Archived under their Eve names
(`thing2:ruling:retired-repo-names`); URLs in `gamecult-ops` stay on the
redirect until each owning port (P15). AetheriaEve stays under its rulings.

**Parked (dormant or blocked) consumers:** Bifrost, repixelizer, Mimir, Hermodr,
Loki, Sai, AquaSynth, Brokkr, Ymir. Their Thing 1 pins keep resolving at the
archived repos; each ports when it is next revived. Unity and Flutter backends
have no live consumer and are parked until one appears.

## Rationale

- **Why the contract before core.** Every later cut, and every consumer port,
  depends on the types; the cross-runtime decode of a recursive union (P9/P12)
  was the riskiest unknown and was cheapest to prove before core existed.
- **Why TUI before web.** It has no platform bridge, so the first end-to-end run
  exercised core (`CellMeasure`, `render`, `input`, `clipboard`, `ime` caret)
  without a host bridge; `thing-ffi` now exercises `PixelMeasure`, `HostHints`,
  and `ImeRequest` across a C ABI before the web host lands.
- **Why compositions are resolved by core, not expanded by each language's
  builder.** Builder-side expansion would put `metric`, `card` and every shared
  composition in each consumer language, which is Thing 1's per-renderer lowerer
  problem moved to the publishers. The additive authoring surfaces emit `Use`
  nodes and leave expansion to `thing-core`.
- **Why the typed provider authoring surfaces sit inside the contract packages
  as an additive layer over the frozen wire.** Providers need compile-time
  checked field paths/types, inspector generation, and `CommandResult` dispatch
  in TS, C#, and Rust, while keeping the wire contract, `thing-core`, and
  transport decoupled; lowering authoring builders to the existing wire DTOs
  buys ergonomic provider code with zero wire breaks and zero `thing-core/src`
  changes.
- **Why no expression language in documents.** P5 shows where it leads: the
  renderer becomes a second owner of derived state. Owners publish derived
  values; `Format` covers presentation.
- **Why Odin ports first.** It is the aggregator every viewer discovers
  through; under either cutover option it must read Thing 2 kinds before a
  provider publishes them.
- **Why the result has no free-form payload.** P2 and P7: the only live uses of
  `pluginPayload` and `transientProjection` were a navigation and a status,
  which are `effect` and `outcome`.
- **Why each integer's rule lives in its field type.** The decode door cannot be
  closed (P18), so a rule held only by a constructor is a rule the wire skips.
  A newtype per domain (`Seq`, `Version`, `Count`, `Segment`) is read by both
  paths, keeps the bytes, and gives the TS and C# packages one refusal golden
  each to mirror.
- **Why the key grammar constrains only the local segment.** Provider ids and
  publishers are owned by discovery (`thing2:ruling:advertisement-owner`) and
  are dotted in the Verse today (P19); the contract owns only `label`, `name`
  and `catalogId`. Refusing the separator there makes every key split at its
  last dots. Listing a provider's records filters on the record's provider
  field, not a key prefix, because a dotted provider is a prefix of a longer
  one.
- **Why each sibling holds its domains where its decoder constructs.** C# checks
  domains in the constructor MessagePack/STJ call (`ThingDomain`); TS checks
  domains in each slot codec and checks a `#brand` private field on
  `CommandResult` inside `schema.parse`.
- **Why the siblings read CultLib from a sibling checkout, not a submodule.**
  The C# package already reads CultLib that way (`CultLibRoot`), `cultcache-ts`
  is on no registry yet (P22), and the Rust crate pins the same commit (`4c9af401`)
  by Cargo rev. Publication replaces the `file:` path when CultLib ships.
- **Why `thing-state` sits outside `thing-core`.** `thing-core` stays free of
  CultCache/CultMesh transport and raw byte decoding (`StatePort` carries
  already-decoded `Record`s), while `thing-state` owns by-name state decoding
  and `RecordStore` for both `thing-ffi`, `thing-testkit::MemState`, and the
  future `thing-mesh` adapter.
