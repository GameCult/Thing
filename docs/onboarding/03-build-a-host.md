# 3. Build a Host

Thing runs inside your terminal, window, or game loop through a **Host** that feeds bytes into Thing, drives frames against your OS clock, forwards user input, and paints flat `RenderCommand`s onto the screen.

You can embed Thing in two ways:

- **Path A (Rust):** Depend directly on `thing-core` and `thing-state` (for graphical pixel hosts or monospace terminal cell hosts).
- **Path B (C / C++ / C# / Zig / game engines):** Link against the C99 shared (dynamic) library (`cdylib`) built from `thing-ffi` (`crates/thing-ffi/include/thing_ffi.h`).

## Path A: Rust host using `thing-core` and `thing-state`

### 1. Set up text measurement and `Core`

In graphical mode (`Metrics::Pixels`), `PixelMeasure` shapes text using Parley 0.13 and **disables operating-system font discovery**. Register at least one TTF or OTF font file before creating `Core`. In terminal mode (`Metrics::Cells`), pass `Box::new(CellMeasure)`.

```rust
use cultcache_rs::{DatabaseEntry, SchemaCatalogMember};
use thing_contract::{CommandResult, ProviderId, RecordKey, SchemaId, SurfaceDocument};
use thing_core::input::{InputEvent, Key, Modifiers, PointerButton};
use thing_core::layout::{Metrics, Run};
use thing_core::port::{Address, IdSource};
use thing_core::render::RenderCommand;
use thing_core::text::PixelMeasure;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_state::RecordStore;

struct DemoCounterIds {
    next: u128,
}

impl IdSource for DemoCounterIds {
    fn fill(&mut self, bytes: &mut [u8; 16]) {
        // Sequential IDs work for local demos; production hosts should fill from a CSPRNG.
        // Duplicate IDs collide on `thing:result:<id>.*` keys and break command tracking.
        self.next = self.next.wrapping_add(1);
        *bytes = self.next.to_le_bytes();
    }
}

pub fn create_pixel_core(font_bytes: Vec<u8>) -> anyhow::Result<Core> {
    let mut pixels = PixelMeasure::new();
    // Register your default font at FontId(0) with weight 400, width 100%, slant 0.
    pixels.register_font(font_bytes, 400.0, 100.0, 0.0)?;

    let config = Config::new(Metrics::Pixels, "my-desktop-host");
    let mut core = Core::new(config, Box::new(pixels));

    // Optional: replace Theme::std() with custom colors and text styles.
    // core.set_theme(my_theme);

    Ok(core)
}
```

### 2. Feed records into `RecordStore` and select a surface

`RecordStore` implements `StatePort`. To **admit** a record means passing raw bytes to `RecordStore` so it validates, decodes, and stores the record (or marks the address refused if decoding fails). Whenever a network fetch fails or access is blocked, call `store.refuse(address, detail)` so Core receives the error right away.

In `admit_contract`, `stored_at_rfc3339` sets the CultCache envelope timestamp (such as `"2026-01-01T00:00:00Z"`), and the fourth argument is a transport validation closure (`impl FnOnce(&Record) -> Result<(), String>`) run after decoding—passing `|_| Ok(())` accepts every record that validly decodes under the address's schema:

```rust
pub fn load_records(
    store: &mut RecordStore,
    provider: &ProviderId,
    surface_key: &str,
    surface_bytes: Vec<u8>,
    state_schema: &str,
    state_members: &[SchemaCatalogMember],
    state_key: &str,
    state_bytes: Vec<u8>,
    stored_at_rfc3339: &str,
) {
    // Contract records (SurfaceDocument, CompositionDocument, CommandResult, AssetCatalog):
    let surface_addr = Address {
        provider: provider.clone(),
        schema: SchemaId::new(SurfaceDocument::SCHEMA_NAME),
        key: RecordKey::new(surface_key),
    };
    store.admit_contract(surface_addr, surface_bytes, stored_at_rfc3339, |_| Ok(()));

    // Provider state records (decoded using the schema's catalog member rows):
    let state_addr = Address {
        provider: provider.clone(),
        schema: SchemaId::new(state_schema),
        key: RecordKey::new(state_key),
    };
    store.admit_state(state_addr, state_bytes, state_members);
}
```

Call `core.show(...)` with the **full surface record key** (for example `"thing:surface:game.chars.profile"`, returned by `SurfaceDocument::record_key()`):

```rust
core.show(ProviderId::new("game.chars"), RecordKey::new("thing:surface:game.chars.profile"));
```

To clear the screen later, call `core.clear_surface()`.

### 3. Run the frame loop

On each tick or whenever OS events arrive, build `InputEvent` values for user actions and pass `Timestamp(now_ms)` in **Unix epoch milliseconds** (matching the UTC clock used for `issued_at`):

```rust
pub fn sample_events() -> Vec<InputEvent> {
    vec![
        InputEvent::PointerDown {
            at: (120.0, 48.0),
            button: PointerButton::Primary,
            modifiers: Modifiers::default(),
        },
        InputEvent::PointerUp {
            at: (120.0, 48.0),
            button: PointerButton::Primary,
            modifiers: Modifiers::default(),
        },
        InputEvent::Key { key: Key::Char('a'), modifiers: Modifiers::default(), repeat: false },
        InputEvent::Text("a".into()),
    ]
}

pub fn step_frame(
    core: &mut Core,
    store: &mut RecordStore,
    ids: &mut DemoCounterIds,
    now_ms: i64,
    logical_viewport: (f32, f32),
    dpi_scale: f32,
    events: Vec<InputEvent>,
    stored_at_rfc3339: &str,
) {
    let output = core.frame(
        FrameInput {
            now: Timestamp(now_ms),
            viewport: logical_viewport,
            scale: dpi_scale,
            events,
        },
        Ports { state: store, ids },
    );

    // 1. Check whether Core needs confirmation UI (the host renders its own modal/dialog):
    if let Some(confirm) = core.confirming() {
        // Render `confirm.text` in your host UI, then submit the user's choice:
        // `core.confirm(accepted, Timestamp(now_ms), Ports { state: store, ids })`.
        let _ = &confirm.text;
    }

    // 2. Query pointer/keyboard capture hints (`None` reuses the latest pointer coordinates):
    let hints = core.host_hints(None);
    let _ = (hints.wants_pointer, hints.wants_keyboard, hints.cursor_shape);

    // 3. Draw RenderCommands in emission order (`Rect` is `{ x, y, w, h }`; `Rgba` is `{ r, g, b, a }`):
    for cmd in &output.commands {
        match cmd {
            RenderCommand::FillRect { rect, radius, color } => { /* fill rounded rect */ }
            RenderCommand::StrokeRect { rect, radius, width, color } => { /* stroke outline */ }
            RenderCommand::Text { origin, run, color } => match run {
                Run::Glyphs { font, size, glyphs } => { /* draw shaped OpenType glyphs */ }
                Run::Cells { text, style } => {
                    // Terminal mode: `text.as_str()` and `style` (`bold`, `italic`, `underline`).
                    let _ = (text.as_str(), style.bold);
                }
            },
            RenderCommand::Image { rect, uri, alt } => { /* draw cached texture for uri */ }
            RenderCommand::ClipPush { rect, radius } => { /* push scissor/clip region */ }
            RenderCommand::ClipPop => { /* pop scissor/clip region */ }
            RenderCommand::Polyline { points, width, color } => { /* stroke connected line segments */ }
            RenderCommand::Polygon { points, color } => { /* fill closed polygon */ }
            RenderCommand::Embed { rect, slot_kind, slot_id } => { /* draw host viewport/canvas */ }
        }
    }

    // 4. Send outbound CommandInvocations and feed CommandResult replies back into RecordStore:
    for invocation in &output.outbound {
        // After sending `invocation` to your provider and receiving `(result_key, result_bytes)`:
        // store.admit_contract(
        //     Address {
        //         provider: ProviderId::new("game.chars"),
        //         schema: SchemaId::new(CommandResult::SCHEMA_NAME),
        //         key: RecordKey::new(&result_key),
        //     },
        //     result_bytes,
        //     stored_at_rfc3339,
        //     |_| Ok(()),
        // );
        let _ = (invocation, stored_at_rfc3339);
    }

    // 5. Execute HostEffects:
    for effect in &output.effects {
        match effect {
            thing_core::command::HostEffect::OpenSurface { key } => {
                // Surface keys follow `thing:surface:<providerId>.<label>`.
                // Because provider IDs can contain dots while labels never do, split at the last dot:
                if let Some((provider, _label)) = key
                    .strip_prefix("thing:surface:")
                    .and_then(|rest| rest.rsplit_once('.'))
                {
                    core.show(ProviderId::new(provider), RecordKey::new(key));
                }
            }
            thing_core::command::HostEffect::OpenExternal { url, resume } => {
                // Open `url` in browser; save `resume` and call `core.resume(&resume, now, ports)` on return.
                let _ = (url, resume);
            }
        }
    }

    // 6. Sync clipboard, IME (Input Method Editor for CJK/accented text), diagnostics, and timer wakeups:
    if let Some(text) = &output.clipboard { /* write OS clipboard */ }
    if let Some(ime) = &output.ime { /* position OS IME window at `ime.caret` */ }
    for diag in &output.diagnostics { /* inspect diag.code, diag.node, diag.detail */ }
    if let Some(wake_at) = output.next_wake { /* schedule next frame at or after wake_at.0 */ }
}
```

For a complete working Rust host loop, read [`crates/thing-tui/examples/fixture.rs`](../../crates/thing-tui/examples/fixture.rs).

### Drawing text runs in `Metrics::Pixels`

When `RenderCommand::Text` carries `Run::Glyphs { font, size, glyphs }`:
- `origin` `(ox, oy)` is the **top-left corner of the line** in logical pixels.
- Each `Glyph { id, x, y }` holds an OpenType glyph ID (`id`), horizontal offset `x` from `origin.0`, and **baseline-relative Y-down offset `y` from `origin.1`**.
- Draw glyph `id` at logical pixel baseline position `(ox + glyph.x, oy + glyph.y)` (multiplied by `scale` if your GPU canvas renders in device pixels).

## Path B: Native / C / C# host using `thing-ffi`

Build the C ABI library and pair it with [`crates/thing-ffi/include/thing_ffi.h`](../../crates/thing-ffi/include/thing_ffi.h):

```sh
cargo build -p thing-ffi --release --locked
```

This produces `target/release/thing_ffi.dll` (and import `.dll.lib`) on Windows, `target/release/libthing_ffi.so` on Linux, or `target/release/libthing_ffi.dylib` on macOS. Every `ThingHost*` handle isolates its own `Core` (`Metrics::Pixels` + `PixelMeasure`), `RecordStore`, font collection, and output buffers.

### Exact FFI lifecycle

Full C struct definitions (`ThingInput`, `ThingStateMember`, `ThingThemeColor`, `ThingThemeStyle`, `ThingFrameView`) live in [`crates/thing-ffi/include/thing_ffi.h`](../../crates/thing-ffi/include/thing_ffi.h).

1. **Check ABI version:** Verify `thing_ffi_abi_version() == THING_FFI_ABI_VERSION` (`1u`).
2. **Create a host:** `thing_host_create(client_ptr, client_len, timeout_ms, &host)`. Passing `timeout_ms = 0` uses Core's default (`15000` ms).
3. **Check errors:** Every FFI call returns `THING_OK` (`0`) on success or a negative `THING_ERR_*` code. Call `thing_host_last_error(host, &err_ptr, &err_len)` for a UTF-8 diagnostic string.
4. **Register fonts:** Call `thing_host_register_font(host, bytes_ptr, bytes_len, wght, wdth, slnt, &font_id)` for each font face (normal font axes are `400.0f, 100.0f, 0.0f`).
5. **Optional theme:** Call `thing_host_set_theme(host, colors_ptr, colors_len, styles_ptr, styles_len, scrollbar)` with `ThingThemeColor` and `ThingThemeStyle` arrays to customize tokens over `Theme::std()`. Pass a negative `scrollbar` to keep the default (`6.0`).
6. **Register provider schemas:** Call `thing_host_register_schema(host, schema_ptr, schema_len, members_ptr, members_len)` with an array of `ThingStateMember { name_ptr, name_len, slot }` before calling `thing_host_admit_state`.
7. **Admit records:**
   - Contract documents (`SurfaceDocument`, `CompositionDocument`, `CommandResult`, `AssetCatalog`):
     `thing_host_admit_contract(host, provider_ptr, provider_len, schema_ptr, schema_len, key_ptr, key_len, payload_ptr, payload_len, stored_at_ptr, stored_at_len)` (with an RFC 3339 `stored_at` string).
   - Provider state records:
     `thing_host_admit_state(host, provider_ptr, provider_len, schema_ptr, schema_len, key_ptr, key_len, payload_ptr, payload_len)` (with raw MessagePack array bytes).
   - Removals and transport errors: `thing_host_delete_record`, `thing_host_refuse_record`, and `thing_host_purge_records`.
8. **Choose a surface:** Call `thing_host_show_surface(host, provider_ptr, provider_len, key_ptr, key_len)` (passing the full `"thing:surface:..."` key).
9. **Queue input events:** Fill a `ThingInput` struct (defined in [`crates/thing-ffi/include/thing_ffi.h`](../../crates/thing-ffi/include/thing_ffi.h)) and call `thing_host_push_input(host, &input)` for each OS event since the last frame.
   - Typing keys send `THING_INPUT_KEY` first, followed by `THING_INPUT_TEXT` for the produced UTF-8 text. Shortcut chords (`Ctrl+A`, `Ctrl+C`, etc.) send `THING_INPUT_KEY` alone.
   - Mouse coordinates (`x`, `y`) use logical pixels matching `viewport_w` and `viewport_h`.
   - IME preedit uses `THING_INPUT_COMPOSE` with UTF-8 byte offsets in `cursor_start`/`cursor_end`.
10. **Run one frame:** Call `thing_host_frame(host, now_ms, viewport_w, viewport_h, scale, &frame_view)`.
    - **Pointer lifetime rule:** `frame_view` and every pointer inside `ThingFrameView` (`commands_ptr`, `glyphs_ptr`, `points_ptr`, `bytes_ptr`, `outbound_ptr`, `effects_ptr`, `diagnostics_ptr`) remain valid **only until the next mutating call on `host`** (`thing_host_frame`, `thing_host_destroy`, etc.). Copy any `outbound` MessagePack payloads or `resume_bytes` you keep across frames before the next `thing_host_frame`.
11. **Inspect `ThingFrameView`:**
    - Read `commands_ptr[0..commands_len]`: paint each `ThingCmd` in emission order (see the field table below).
    - Read `outbound_ptr[0..outbound_len]`: each `ThingSpan` indexes `bytes_ptr` and contains a MessagePack-encoded `CommandInvocation`.
    - Read `effects_ptr[0..effects_len]`: `THING_EFFECT_OPEN_SURFACE` (`target` is surface key) or `THING_EFFECT_OPEN_EXTERNAL` (`target` is URL, `resume_bytes` is an opaque token to pass back to `thing_host_resume(host, ptr, len, now_ms)`).
    - Check `is_confirming != 0`: call `thing_host_confirming(host, &conf)`, draw your confirmation prompt showing `conf.text_ptr[0..conf.text_len]`, and reply with `thing_host_confirm(host, 1 /* or 0 */, now_ms)`.
    - Read `wants_pointer`, `wants_keyboard`, `cursor_shape`, `ime`, `has_clipboard` / `clipboard`, `has_next_wake` / `next_wake_ms`, and `diagnostics_ptr`.
12. **Clean up:** Call `thing_host_destroy(host)` when shutting down.

#### `ThingCmd` fields by `cmd.kind`

| `cmd.kind` | Fields used on `ThingCmd` |
|---|---|
| `THING_CMD_FILL_RECT` | `(x, y, w, h)`, corner radius `radius_or_size`, `color` |
| `THING_CMD_STROKE_RECT` | `(x, y, w, h)`, corner radius `radius_or_size`, `stroke_width`, `color` |
| `THING_CMD_TEXT` | line top-left `(x, y)`, font size `radius_or_size`, font ID `off2`, glyphs `glyphs_ptr[off1 .. off1 + len1]`, `color` |
| `THING_CMD_IMAGE` | `(x, y, w, h)`, URI `bytes_ptr[off1 .. off1 + len1]`, alt text `bytes_ptr[off2 .. off2 + len2]` |
| `THING_CMD_CLIP_PUSH` | `(x, y, w, h)`, corner radius `radius_or_size` |
| `THING_CMD_CLIP_POP` | pop clip stack |
| `THING_CMD_POLYLINE` | points `points_ptr[off1 .. off1 + len1]`, `stroke_width`, `color` |
| `THING_CMD_POLYGON` | points `points_ptr[off1 .. off1 + len1]`, `color` |
| `THING_CMD_EMBED` | `(x, y, w, h)`, `slot_kind` in `bytes_ptr[off1 .. off1 + len1]`, `slot_id` in `bytes_ptr[off2 .. off2 + len2]` |

### Embedding a game viewport with `Embed`

When a surface includes an `Embed` node (for instance `slot_kind = "world_scene"`, `slot_id = "main_cam"`), Core solves its layout rectangle alongside surrounding panels and emits `RenderCommand::Embed` (`THING_CMD_EMBED`) in exact paint order.

Inside your renderer's command loop:
1. Convert `(cmd.x, cmd.y, cmd.w, cmd.h)` to device pixels by multiplying by `scale` and intersect with your current clip rectangle.
2. Render your engine's 3D scene, minimap, or custom texture into that rectangle (or blit your offscreen render target there).
3. Continue iterating through the remaining `ThingCmd` entries so Thing overlays, dropdowns, and dialogs emitted after the `Embed` draw cleanly on top of your game view.

### Minimal C99 `thing-ffi` skeleton

```c
#include <stdio.h>
#include <string.h>
#include "thing_ffi.h"

static void render_frame(ThingHost* host, int64_t now_ms, float w, float h, float scale) {
    const ThingFrameView* view = NULL;
    if (thing_host_frame(host, now_ms, w, h, scale, &view) != THING_OK) {
        const uint8_t* err = NULL;
        uint32_t err_len = 0;
        thing_host_last_error(host, &err, &err_len);
        fprintf(stderr, "frame error: %.*s\n", (int)err_len, (const char*)err);
        return;
    }

    for (uint32_t i = 0; i < view->commands_len; i++) {
        const ThingCmd* cmd = &view->commands_ptr[i];
        switch (cmd->kind) {
            case THING_CMD_FILL_RECT:
                /* draw_filled_rect(cmd->x, cmd->y, cmd->w, cmd->h, cmd->radius_or_size, cmd->color); */
                break;
            case THING_CMD_TEXT: {
                const ThingGlyph* glyphs = view->glyphs_ptr + cmd->off1;
                uint32_t font_id = cmd->off2;
                float font_size = cmd->radius_or_size;
                for (uint32_t g = 0; g < cmd->len1; g++) {
                    /* draw_glyph(font_id, font_size, glyphs[g].id,
                                  cmd->x + glyphs[g].x, cmd->y + glyphs[g].y, cmd->color); */
                    (void)glyphs; (void)font_id; (void)font_size;
                }
                break;
            }
            case THING_CMD_EMBED: {
                const char* kind = (const char*)(view->bytes_ptr + cmd->off1);
                const char* id = (const char*)(view->bytes_ptr + cmd->off2);
                /* draw_engine_viewport(kind, cmd->len1, id, cmd->len2,
                                        cmd->x, cmd->y, cmd->w, cmd->h); */
                (void)kind; (void)id;
                break;
            }
            default:
                break;
        }
    }

    for (uint32_t i = 0; i < view->outbound_len; i++) {
        ThingSpan span = view->outbound_ptr[i];
        const uint8_t* msgpack_invocation = view->bytes_ptr + span.off;
        /* send_to_provider(msgpack_invocation, span.len); */
        (void)msgpack_invocation;
    }
}
```
