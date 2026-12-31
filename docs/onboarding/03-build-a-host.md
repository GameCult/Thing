# 3. Build a Host

A **Host** embeds Thing's layout, text-shaping, and input engine, feeds WebSocket frames or records into `thing-state`, forwards user input events, sends `outbound` `CommandInvocation`s to providers, and paints the resulting draw operations.

Three integration paths are available depending on your target environment:

- **Path A (`thing-ffi`):** C99/C11 shared library (ABI v4) for C, C++, C#, Zig, or native game engines.
- **Path B (`@gamecult/thing-web` + WASM):** Browser Canvas 2D host with hidden `<textarea>` IME and binary WebSockets.
- **Path C (`thing-native` / Rust `thing-core`):** Prebuilt `winit` + `wgpu` desktop/widget host, or direct Rust embedding over `thing-core`, `thing-state`, and `thing-hbgpu`.

## Path A: Native host via `thing-ffi` (ABI v4)

Build the C shared library and pair it with [`crates/thing-ffi/include/thing_ffi.h`](../../crates/thing-ffi/include/thing_ffi.h):

```sh
cargo build -p thing-ffi --release --locked
```

This produces `target/release/thing_ffi.dll` on Windows, `target/release/libthing_ffi.so` on Linux, or `target/release/libthing_ffi.dylib` on macOS. Every `ThingHost*` instance owns its own `Core`, `RecordStore`, `HbGpuEncoder`, `HbGpuAtlas`, and `GpuFrameCompiler`.

### 1. Lifecycle and font setup

1. **Verify ABI version:** Check `thing_ffi_abi_version() == THING_FFI_ABI_VERSION` (`4u`).
2. **Create a host:** Fill `ThingHostConfig` (setting `client_ptr`/`client_len`, `timeout_ms` where `0` uses `15000` ms, and `ThingAtlasConfig` layout/format) and call `thing_host_create(&cfg, &host)`.
3. **Register fonts:** Call `thing_host_register_face(host, bytes_ptr, bytes_len, face_index, &face_id, &font_id)` for each TTF/OTF face. Optionally configure fallback chains with `thing_host_set_font_fallback` and custom tokens with `thing_host_set_theme`.
4. **Register schemas and admit records:** Call `thing_host_register_schema` (`ThingStateMember[]`) before `thing_host_admit_state`. Pass `SurfaceDocument`, `CompositionDocument`, `AssetCatalog`, and `CommandResult` payloads through `thing_host_admit_contract`. Call `thing_host_show_surface(host, provider_ptr, provider_len, surface_key_ptr, surface_key_len)` with the full `"thing:surface:<provider>.<label>"` key.

### 2. Forwarding input and `ThingHostHints`

Populate `ThingInput` and call `thing_host_push_input(host, &input)` for each event since the last frame:

- **Input kinds (`0..=9`):** `THING_INPUT_KEY` (`0`), `THING_INPUT_TEXT` (`1`), `THING_INPUT_COMPOSE` (`2`), `THING_INPUT_POINTER_DOWN` (`3`), `THING_INPUT_POINTER_MOVE` (`4`), `THING_INPUT_POINTER_UP` (`5`), `THING_INPUT_POINTER_CANCEL` (`6`), `THING_INPUT_WHEEL` (`7`), `THING_INPUT_FOCUS` (`8`), and `THING_INPUT_CURSOR_LEFT` (`9`).
- **Button state bitmask (`ThingInput.buttons`):** Set `THING_BUTTON_MASK_PRIMARY` (`1`), `THING_BUTTON_MASK_SECONDARY` (`2`), and `THING_BUTTON_MASK_MIDDLE` (`4`) on `THING_INPUT_POINTER_MOVE` so `:drag_over` (`HitMode::DropTarget`) activates accurately while dragging.
- **Pointer exit:** Send `THING_INPUT_CURSOR_LEFT` when the cursor leaves the host viewport so `:hover`, `:drag_over`, and tooltip timers clear immediately.
- **Cursors (`0..=11`):** `ThingFrameView.cursor_shape` and `ThingHostHints.cursor_shape` report `THING_CURSOR_DEFAULT` (`0`), `THING_CURSOR_POINTER` (`1`), `THING_CURSOR_TEXT` (`2`), `THING_CURSOR_EW_RESIZE` (`3`), `THING_CURSOR_NS_RESIZE` (`4`), `THING_CURSOR_GRAB` (`5`), `THING_CURSOR_GRABBING` (`6`), `THING_CURSOR_MOVE` (`7`), `THING_CURSOR_NOT_ALLOWED` (`8`), `THING_CURSOR_CROSSHAIR` (`9`), `THING_CURSOR_NESW_RESIZE` (`10`), and `THING_CURSOR_NWSE_RESIZE` (`11`).
- **Immediate hit-test probe:** Call `thing_host_host_hints_at(host, x, y, &hints)` before routing an OS event to decide whether the UI wants pointer, wheel, `on_pointer` capture, or keyboard focus at `(x, y)`.

### 3. Stepping frames, `next_wake`, and GPU compilation

1. **Step the UI frame:** Call `thing_host_step(host, now_ms, viewport_w, viewport_h, scale, &frame_view)`.
   - Inspect `frame_view->outbound_ptr[0..outbound_len]` (`ThingSpan` slices inside `frame_view->bytes_ptr`) and forward each `CommandInvocation` to its provider.
   - Handle `frame_view->effects_ptr[0..effects_len]` (`THING_EFFECT_OPEN_SURFACE` / `THING_EFFECT_OPEN_EXTERNAL` with `thing_host_resume`), `frame_view->is_confirming` (`thing_host_confirming` / `thing_host_confirm`), `frame_view->ime`, `frame_view->clipboard`, and `frame_view->diagnostics_ptr`.
   - **Timer wakeups (`next_wake_ms`):** When `frame_view->has_next_wake != 0`, schedule a wakeup at `frame_view->next_wake_ms` (Unix epoch milliseconds). This drives 450 ms tooltip reveals and command timeouts when no other input events arrive.
2. **Compile GPU batches and atlas deltas:** Call `thing_host_compile_gpu(host, frame_id, completed_frame_id, &gpu_view, &compile_err)` with strictly monotonic `frame_id >= 1` (`completed_frame_id = 0` before any GPU frame completes).
   - Upload `gpu_view->atlas_delta` chunks (`staging_bytes_ptr` / `chunks_ptr`, resetting the GPU atlas if `full_reset != 0`) to your GPU buffer or 2D texture.
   - Draw `gpu_view->batches_ptr[0..batches_len]` (`THING_BATCH_SOLID_RECT`, `THING_BATCH_GRADIENT_RECT`, `THING_BATCH_HBGPU_DRAW`, `THING_BATCH_HBGPU_PAINT`, `THING_BATCH_IMAGE`, `THING_BATCH_EMBED`) using `gpu_view->instances_ptr`, `clips_ptr`, `stops_ptr`, and the HarfBuzz GPU shaders returned by `thing_ffi_shader_source(stage, kind, lang, &src_ptr, &src_len)` (supporting `THING_SHADER_LANG_GLSL`, `HLSL`, and `MSL`).
3. **Pointer lifetime rule:** All pointers inside `ThingFrameView`, `ThingGpuFrameView`, `ThingAtlasDelta`, `thing_host_last_error`, and `thing_host_confirming` remain valid **only until the next `thing_host_*` call on that `ThingHost`** (or `thing_host_destroy`). Copy any `outbound` or `resume_bytes` slices you keep across calls.

```c
#include <stdio.h>
#include "thing_ffi.h"

static void step_and_draw(ThingHost* host, int64_t now_ms, uint64_t frame_id,
                          uint64_t completed_frame_id, float w, float h, float scale) {
    const ThingFrameView* view = NULL;
    if (thing_host_step(host, now_ms, w, h, scale, &view) != THING_OK) {
        const uint8_t* err = NULL;
        uint32_t err_len = 0;
        thing_host_last_error(host, &err, &err_len);
        fprintf(stderr, "step failed: %.*s\n", (int)err_len, (const char*)err);
        return;
    }

    /* Forward outbound CommandInvocations before the next thing_host_* call. */
    for (uint32_t i = 0; i < view->outbound_len; i++) {
        ThingSpan span = view->outbound_ptr[i];
        const uint8_t* msgpack_invocation = view->bytes_ptr + span.off;
        /* send_command_invocation(msgpack_invocation, span.len); */
        (void)msgpack_invocation;
    }

    /* Schedule timer wakeup for 450 ms tooltips and command timeouts. */
    if (view->has_next_wake) {
        /* schedule_wakeup_at_epoch_ms(view->next_wake_ms); */
    }

    const ThingGpuFrameView* gpu = NULL;
    ThingCompileError cerr = {0};
    if (thing_host_compile_gpu(host, frame_id, completed_frame_id, &gpu, &cerr) == THING_OK) {
        /* 1. Apply gpu->atlas_delta (handle full_reset != 0, then copy chunks). */
        /* 2. Submit gpu->batches_ptr[0..gpu->batches_len] to your GPU command encoder. */
        (void)gpu;
    }
}
```

## Path B: Browser host via `@gamecult/thing-web` and WASM `ThingWeb`

`@gamecult/thing-web` pairs the compiled `thing-web` WebAssembly package (`ThingWeb`) with a Canvas 2D painter, a hidden `<textarea>` IME bridge, DPR-aware resize tracking, and `ThingWsClient`.

```ts
import initWasm, { ThingWeb } from "./pkg/thing_web.js";
import { mountThingWeb, setTheme } from "@gamecult/thing-web";

async function start(container: HTMLElement, fontUrl: string, wsUrl: string) {
  await initWasm();

  const host = new ThingWeb("renderer.web", 15_000);
  const fontBytes = new Uint8Array(await (await fetch(fontUrl)).arrayBuffer());
  host.register_font(fontBytes, 400, 100, 0);

  // Optional custom colors or text styles over Theme::std():
  setTheme(host, {
    colors: [{ name: "thing.surface", rgba: 0x11131aff }],
  });

  const mounted = mountThingWeb({
    container,
    host,
    wsUrl,
    onEffect: (effect) => {
      if (effect.kind === "open_surface") {
        host.show_surface_key(effect.key);
        mounted.markDirty();
      } else if (effect.kind === "open_external") {
        window.open(effect.url, "_blank", "noopener,noreferrer");
        mounted.resume(effect.resumeBytes);
      }
    },
    onConfirmChange: (confirming) => {
      if (confirming && window.confirm(confirming.text)) {
        mounted.confirm(true);
      } else if (confirming) {
        mounted.confirm(false);
      }
    },
    onDiagnostic: (diag) => console.warn("Thing diagnostic:", diag),
    onConnectionChange: (status) => console.log("WS status:", status),
  });

  return mounted;
}
```

`mountThingWeb` handles:

- Creating and sizing a DPR-scaled `<canvas>` via `ResizeObserver` and `matchMedia` dppx listeners
- Translating pointer events (including `ev.buttons` for `:drag_over` and `pointerleave` -> `host.push_cursor_left()`), wheel units/lines, keyboard shortcuts, and IME composition
- Updating `canvas.style.cursor` from `frame.cursor_shape()` (`cursorCss`)
- Scheduling `setTimeout` wakeups from `frame.next_wake_ms()` for 450 ms tooltips and command timeouts
- Connecting `ThingWsClient` to `wsUrl`, resetting the store on reconnect (`host.reset_store()`), feeding binary `0x01..0x05` frames to `host.apply_ws_frame(bytes)`, and sending `0x10` outbound frames

## Path C: `thing-native`, `ansuz`, and direct Rust embedding

### Running `thing-native` or `ansuz`

Use `thing-native` directly to host any single-surface or multi-provider WebSocket dashboard on desktop (`winit` + `wgpu`):

```sh
cargo run -p thing-native -- --url ws://127.0.0.1:18890/ws --font Resources/Fonts/UbuntuSans.ttf
```

Common flags on `thing-native` and `ansuz`:

- `--url <ws://...>`: connect to a single provider
- `--config <providers.toml>`: connect to multiple providers in `/ws?mode=widgets` bento layout
- `--widget`: undecorated transparent window with 6 px edge resize and drag move
- `--acrylic`: Windows 11 Acrylic translucency
- `--asset-dir <dir>`: allow local `ImageNode` URIs strictly inside `<dir>`

### Embedding `thing-core` directly in Rust

When embedding Thing inside a custom Rust application or renderer, wire `HbGpuMeasure` (from `thing-hbgpu`), `RecordStore` (from `thing-state`), and `Core` (from `thing-core`):

```rust
use thing_core::input::InputEvent;
use thing_core::port::IdSource;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_hbgpu::HbGpuMeasure;
use thing_state::RecordStore;

struct SeqIds(u128);
impl IdSource for SeqIds {
    fn fill(&mut self, bytes: &mut [u8; 16]) {
        self.0 = self.0.wrapping_add(1);
        *bytes = self.0.to_be_bytes();
    }
}

pub fn create_core(font_bytes: &[u8]) -> anyhow::Result<Core> {
    let mut measure = HbGpuMeasure::new();
    measure.register_face_font(font_bytes, 0)?;
    Ok(Core::new(Config::new("my-rust-host"), Box::new(measure)))
}

pub fn tick(
    core: &mut Core,
    store: &mut RecordStore,
    ids: &mut SeqIds,
    now_ms: i64,
    viewport: (f32, f32),
    scale: f32,
    events: Vec<InputEvent>,
) {
    let out = core.frame(
        FrameInput { now: Timestamp(now_ms), viewport, scale, events },
        Ports { state: store, ids },
    );
    let hints = core.host_hints(None);
    let _ = (out.ir, out.outbound, out.effects, out.next_wake, hints.cursor_shape);
}
```
