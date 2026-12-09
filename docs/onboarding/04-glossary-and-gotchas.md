# 4. Glossary and Gotchas

Use this reference to look up Thing terms and diagnose common issues when writing your first provider or host.

## Glossary

| Term | Meaning |
| --- | --- |
| **AssetCatalog** | A contract record (`gamecult.thing.asset_catalog.v1`) mapping asset IDs to image URIs, media types, and pixel dimensions so layout can size `Image` nodes before textures finish loading. |
| **Bind** | A reference attached to a node property pointing to a member path inside a provider's state record (`StateRef`) or inside the current `Repeat` item (`StateSource::Item`), optionally paired with a `Format`. |
| **CommandDecl** | A command declaration inside a `SurfaceDocument` listing its `id`, `payload_schema`, captured input node IDs (`captures`), and optional user confirmation prompt (`confirm`). |
| **CommandInvocation** | A typed request (`gamecult.thing.command_invocation.v1`) emitted in `FrameOutput.outbound` when a user activates a control. Carries a Core-minted UUID `invocation_id`, `command`, `captured` values, `source` node ID, and enclosing `Repeat` `items`. |
| **CommandResult** | A provider's typed answer (`gamecult.thing.command_result.v1`) to an invocation, built via `pending`, `completed`, `denied`, or `failed` (or the authoring `Reply` helpers) with a strictly positive `seq` (`>= 1`). |
| **Composition (`CompositionDocument`)** | A reusable UI subtree (`gamecult.thing.composition.v1`) taking typed `ParamDecl` parameters and optional `SlotNode` child placeholders, expanded by `UseNode`. Two built-in compositions live under publisher `"thing.std"` (`stat` and `card`, version `1`). |
| **Core (`thing-core`)** | The pure frame engine inside the host. Expands compositions, binds state, runs Taffy layout and Parley/cell text shaping, routes input, tracks drafts and invocations, and emits `RenderCommand`s. |
| **Diagnostic** | A typed warning or error emitted in `FrameOutput.diagnostics` carrying a closed `Code` (`0..=26` in FFI), surface key, optional node ID, and detail text (never echoing user or state values). |
| **Draft (`Drafts`)** | An uncommitted edit held by Core per `(surface_key, node_id)` for `TextInput`, `Toggle`, `Slider`, and `Select`. Drafts override bound state on screen until a `Completed` result arrives with `clear_drafts: true` (and the draft still matches what was captured). |
| **Embed (`EmbedNode`)** | A leaf node reserving a layout rectangle (`slot_kind`, `slot_id`, `width`, `height`) and emitting `RenderCommand::Embed` (`THING_CMD_EMBED`) so the host can draw its own 3D viewport, video feed, or custom canvas in paint order. |
| **Host** | Your application, terminal runner, or game engine wrapping `thing-core` or `thing-ffi`. Owns the main loop, clock, storage/network transport, font bytes, image textures, and drawing backend. |
| **HostEffect** | A closed side-effect instruction emitted when a `Completed` result asks the host to open another surface (`OpenSurface`) or open an external HTTP/HTTPS URL and later resume a command (`OpenExternal`). |
| **HostHints** | Per-frame flags from `Core::host_hints` (`wants_pointer`, `wants_keyboard`, `cursor_shape`) telling a host or game engine whether the UI wants pointer/keyboard events and which mouse cursor to display. |
| **Metrics** | Measurement mode passed in `Config`: `Metrics::Pixels` (Parley text shaping in logical pixels, scaled by `scale`) or `Metrics::Cells` (Unicode column widths in monospace terminal cells). |
| **Provider** | The service, daemon, or game module that publishes `SurfaceDocument`s and state records and answers `CommandInvocation`s with `CommandResult`s. |
| **ProviderSurface** | The typed authoring builder (`GameCult.Thing.Contract.Authoring.ProviderSurface`, `thing_contract::authoring::ProviderSurface`, `@gamecult/thing-contract/authoring` `ProviderSurface`) that assembles a `SurfaceDocument`, generates deterministic node IDs, checks `surface_key`, `surface_version`, and `Repeat` depth, and dispatches incoming invocations to typed command callbacks. |
| **RecordStore** | The in-memory `StatePort` implementation in `thing-state` (used directly or wrapped by `thing-ffi`) that decodes contract records and provider state records. |
| **RenderCommand** | One of the 9 drawing primitives emitted in paint order by `Core::frame`: `FillRect`, `StrokeRect`, `Text`, `Image`, `ClipPush`, `ClipPop`, `Polyline`, `Polygon`, `Embed`. |
| **StatePort** | The read-only trait Core uses to `read`, `list`, `subscribe`, `unsubscribe`, and `drain` state changes without knowing anything about sockets, disks, or threads. |
| **Surface (`SurfaceDocument`)** | A provider's screen definition (`gamecult.thing.surface.v1`) holding a root `Node` tree and its `CommandDecl` list under key `thing:surface:<providerId>.<label>`. |
| **ThingWire** | The provider wire helper (`ThingWire` in C# and TypeScript, `thing_contract::wire` in Rust) that wraps CultCache schema registration, state encoding, surface encoding, and depth-checked invocation/result codecs. |

## Troubleshooting: "If X happens, here is why"

### 1. Clicking a button turned it grey and stopped firing until a reply arrived
Every control that triggers a command enters a **busy** state (`NodeState::busy = true`) while its invocation is non-terminal (`Issued` or `Pending`). While busy, Core paints the button with `"thing.control.disabled"` and ignores repeat clicks to prevent duplicate actions.
- Make sure your provider sends a terminal `CommandResult` (`Completed`, `Denied`, or `Failed`) matching the `invocation_id` and stored under key `thing:result:<invocation_id>.<seq>`.
- If no result arrives before `invocation_timeout_ms` (default `15000` ms), Core marks the invocation `TimedOut`, clears busy state, and emits `Code::InvocationTimedOut`. Make sure your host passes advancing `now` timestamps and schedules wakeups using `next_wake`.

### 2. A `TextInput` (or `Toggle`, `Slider`, `Select`) still shows old text after the provider updated state
Core draws `Drafts` on top of bound state records. If a user edited `"name-input"`, that draft remains visible until:
1. A `CommandResult::Completed` arrives with `clear_drafts: true`, **and**
2. The current draft in Core still equals the value captured when that invocation ran (so keystrokes typed *after* clicking Save stay intact).
If your handler replied with `clear_drafts: false`, or replied with `Denied` / `Failed`, Core keeps the user's draft intact on purpose.

### 3. `wants_keyboard` stays `false` even after clicking a HUD button
In game engines and overlays, you normally want clicking an action button to leave WASD movement keys routed to the game. Clicking a `Button`, `Toggle`, `Slider`, or `Select` focuses that control silently (`focus.visible = false`), keeping `wants_keyboard == false`.
Core sets `wants_keyboard == true` only when:
- A `TextInput` is focused (by click or `Tab`),
- A `Select` dropdown chooser is currently open,
- A modal `Overlay` is open (`modal: true`), or
- The user pressed `Tab` / used keyboard navigation, turning the visible focus ring on (`focus.visible = true`).

### 4. Text in `Metrics::Pixels` mode measures 0 width and draws zero glyphs
`PixelMeasure::new()` disables operating-system font discovery so layouts stay reproducible across machines. Until you call `PixelMeasure::register_font(...)` (or `thing_host_register_font(...)`) with valid TTF or OTF font bytes, `PixelMeasure` falls back to 0-width empty glyph runs. Also check `Theme::std().text` if you use custom `style_token` names: `Theme::std().text` only defines `"title"`, `"body"`, `"thing.text"`, and `"thing.text.placeholder"` (while color tokens such as `"thing.surface"` and `"thing.control.disabled"` live separately in `Theme::std().colors`).

### 5. Glyphs appear shifted vertically when rendered
In `RenderCommand::Text` (`Run::Glyphs`) and `THING_CMD_TEXT`, `origin` `(x, y)` is the **top-left corner of the line**, while each `Glyph { id, x, y }` has `x` relative to `origin.0` and `y` measured **downward from `origin.1` to the font baseline**. Pass `(origin.0 + glyph.x, origin.1 + glyph.y)` as the baseline origin to your text rasterizer.

### 6. Reading `ThingFrameView` after another `thing_host_*` call reads corrupt data or crashes
`thing_host_frame` returns a pointer into internal vectors owned by `ThingHost`. Those arrays and every `ThingSpan` offset into `bytes_ptr` stay valid **only until the next mutating call on that `ThingHost`** (such as `thing_host_frame` or `thing_host_destroy`). Copy any `outbound` MessagePack bytes, `resume_bytes`, or diagnostic strings out before advancing to the next frame. (The same rule applies to `thing_host_confirming` pointers before calling `thing_host_confirm`.)

### 7. A bound `Text` node shows a red error outline (`Code::BindTypeMismatch`)
Thing never coerces integers, floats, or booleans into strings automatically. If a `Text` node binds to a numeric field (like `Level: i64` or `Load: f64`), attach a `Format` to its `Bind` (`Format::Number`, `Format::Duration`, or `Format::Timestamp`). The typed authoring APIs enforce this at compile time and reject unformatted numeric or boolean bindings on text sites.

### 8. State bindings fail with `BindMemberMissing` or `DecodeRefused` (`no member rows`)
Provider state records travel on the wire as positional MessagePack arrays. To map slot numbers back to field names:
- Call `thing_host_register_schema` (or pass `&[SchemaCatalogMember]` to `RecordStore::admit_state`) before admitting provider state bytes.
- Check exact casing on `MemberName`. Note that Rust's `#[derive(DatabaseEntry)]` publishes `snake_case` field names into the schema catalog in `PascalCase` (`pub user_name: String` becomes `"UserName"`). Using `#[derive(ThingFields)]` in Rust (`thing_contract::ThingFields`, re-exported from `thing-contract-derive`), `StateHandle.Bind` member expressions in C#, or `StateHandle.bind` in TypeScript resolves these catalog names and nested `MemberIndex` slots automatically.
- Verify your provider state type registers `TYPE == SCHEMA_NAME`.

### 9. `show` / `thing_host_show_surface` draws nothing at all
Check two common mistakes:
- `core.show` and `thing_host_show_surface` expect the **full surface record key** (`"thing:surface:game.chars.profile"`). Passing only the short label (`"profile"`) will match nothing.
- Your `provider_id` passed to `show` must match the `Address.provider` under which you admitted the `SurfaceDocument` into `RecordStore`.

### 10. Republishing an updated `SurfaceDocument` has no effect
`Resolver` compares `document.version` against the highest version already seen for that surface key and ignores any document whose version is less than or equal to the held version (`Code::StaleVersionIgnored`). Increment `version` (`version + 1`) whenever structure or declared commands change.
