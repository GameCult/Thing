# 3. Build a Host

A **Host** embeds Thing's layout, text-shaping, and input engine, feeds WebSocket frames or records into `thing-state`, forwards user input events, sends `outbound` `CommandInvocation`s to providers, and paints the resulting draw operations.

Three integration paths are available depending on your target environment:

- **Path A (`thing-ffi`):** C99/C11 shared library (ABI v7) for C, C++, C#, Zig, or native game engines.
- **Path B (`@gamecult/thing-web` + WASM):** Browser Canvas 2D host (`RENDER_IR_VERSION = 3`) with `passthrough: true` WebGL overlay mode, hidden `<textarea>` IME, and binary WebSockets.
- **Path C (`thing-native` / Rust `thing-core`):** Prebuilt `winit` + `wgpu` desktop/widget host, or a minimal `Core::frame` loop in Rust.

## Path A: Native host via `thing-ffi` (ABI v7)

Building `thing-hbgpu`, `thing-ffi`, or `thing-native` requires `cmake` and a C/C++ compiler on your `PATH`. Build the C shared library and pair it with [`crates/thing-ffi/include/thing_ffi.h`](../../crates/thing-ffi/include/thing_ffi.h):

```sh
cargo build -p thing-ffi --release --locked
```

This produces `target/release/thing_ffi.dll` on Windows, `target/release/libthing_ffi.so` on Linux, or `target/release/libthing_ffi.dylib` on macOS. Every `ThingHost*` instance owns its own `Core`, `RecordStore`, `HbGpuEncoder`, `HbGpuAtlas`, and `GpuFrameCompiler`. `thing-ffi` targets 64-bit platforms only (`LP64` / `LLP64`), and callers must synchronize or confine all calls on a given `ThingHost*` to a single thread.

`thing-ffi` intentionally does not include a WebSocket client or binary WebSocket frame decoder; your host opens WebSocket connections, decodes incoming frames (matching [`crates/thing-contract/src/wire/ws.rs`](../../crates/thing-contract/src/wire/ws.rs)), and feeds payloads into `thing_host_admit_contract` and `thing_host_admit_state`.

### 1. Lifecycle, starter config, and font setup

1. **Verify ABI version:** Check `thing_ffi_abi_version() == THING_FFI_ABI_VERSION` (`7u`).
2. **Create a host:** Fill `ThingHostConfig` (48B: setting `client_ptr`/`client_len`, `timeout_ms` where `0` uses `15000` ms, `ThingAtlasConfig`, `text_change_debounce_ms` where `0` uses `0` ms, and `stream_timeout_ms` where `0` uses `500` ms) and call `thing_host_create(&cfg, &host)`. When finished, free it with `thing_host_destroy(host)`.
3. **Register fonts and variants:** Call `thing_host_register_face(host, bytes_ptr, bytes_len, face_index, &face_id, &font_id)` for each TTF/OTF face, and `thing_host_register_font_variant(host, base_font_id, bold, italic, bytes_ptr, bytes_len, face_index, &out_face_id)` to register static bold/italic faces (invalidates layout automatically; unmapped bold/italic styles fall back to variable axes, then deterministic synthesis with `+0.2125` italic shear and `THING_GPU_INSTANCE_FLAG_FAUX_BOLD` at zero double-alpha). Optionally configure fallback chains with `thing_host_set_font_fallback` (multi-face GPU glyph encoding works end-to-end across both text measurement and GPU atlas compilation) and custom tokens with `thing_host_set_theme`.
4. **Register schemas and admit records:** Call `thing_host_register_schema` (`ThingStateMember[]`, 64B each, preserving `type_name`, `target_schema`, `index_alias`, `is_reference`, `is_many`, `is_name`) before `thing_host_admit_state`. Pass `SurfaceDocument`, `CompositionDocument`, `AssetCatalog`, and `CommandResult` payloads through `thing_host_admit_contract`. Both `thing_host_admit_contract` and `thing_host_admit_state` return explicit error codes (`THING_ERR_CODEC` / `THING_ERR_INVALID_ARG`) on malformed payloads or unregistered schemas while still evicting stale records. Call `thing_host_show_surface(host, provider_ptr, provider_len, surface_key_ptr, surface_key_len)` with the full `"thing:surface:<provider>.<label>"` key.

### 2. Forwarding input, `ThingHostHints`, `ThingActiveDrag`, and host seams

Full input, button, modifier, key, and cursor enum values (`THING_INPUT_*`, `THING_CURSOR_*` `0..=11`, `THING_BUTTON_MASK_*`) are defined in [`crates/thing-ffi/include/thing_ffi.h`](../../crates/thing-ffi/include/thing_ffi.h). Populate `ThingInput` and call `thing_host_push_input(host, &input)` for each event since the last frame, noting these details:

- **Clipboard paste (`THING_INPUT_TEXT`):** `THING_INPUT_TEXT` is the single clipboard-paste and text-input nerve—read OS/engine clipboard text on Ctrl/Cmd+V and push it as `THING_INPUT_TEXT`.
- **Button mask (`ThingInput.buttons`):** On `THING_INPUT_POINTER_MOVE`, populate `buttons` with `THING_BUTTON_MASK_PRIMARY` (`1`), `THING_BUTTON_MASK_SECONDARY` (`2`), and `THING_BUTTON_MASK_MIDDLE` (`4`) so `:drag_over` (`HitMode::DropTarget`) activates while dragging.
- **Pointer exit (`THING_INPUT_CURSOR_LEFT` = `9`):** Send `THING_INPUT_CURSOR_LEFT` whenever the cursor leaves the host viewport so `:hover`, `:drag_over`, and tooltip timers clear immediately.
- **Cursor, press-gating, and routing probes:** `ThingFrameView.cursor_shape` and `ThingHostHints.cursor_shape` return values in `0..=11` (`THING_CURSOR_DEFAULT` through `THING_CURSOR_NWSE_RESIZE`). Both `ThingFrameView` (176B) and `ThingHostHints` (32B) include `dragging` and `drag_over_surface` alongside `wants_pointer`, `wants_wheel`, `wants_pointer_handler`, `over_surface`, and `wants_keyboard`. Call `thing_host_host_hints_at(host, x, y, &hints)` before routing an OS event, `thing_host_wants_wheel_delta(host, x, y, dx, dy, &out_wants)` to test wheel boundary consumption, and `thing_host_would_start_pointer_press(host, x, y, button, fresh, &out_would)` to check whether a pointer press at `(x, y)` would be claimed by Thing. `wants_keyboard` is `true` only when Thing is actively capturing keyboard input (an open `Select` session, modal overlay, focused `TextInput`, or visible keyboard focus ring — declaring passive shortcuts does not steal game WASD/camera input). Pressing unmodified `Escape` in a focused `TextInput` (when not swallowed by active IME composition or command confirmation, and after active drag/scrollbar cancel, open `Select` chooser, and dismissible modal overlay priority) blurs focus and drops `wants_keyboard` to `false`. `wants_wheel` is `true` when any ancestor at or above `modal_floor` declares an `on_wheel` handler, is a scrollable `Overflow::Scroll` container (`max_scroll > 0`), or when the pointer is over an open `Select` dropdown.
- **Reconnect / store reset (`thing_host_reset_store`):** Call `thing_host_reset_store(host)` on WebSocket reconnect to clear `RecordStore` plus `Core`'s `shown`/`wanted`/drafts/focus/`host_transforms` while preserving registered fonts, font variants, fallback chain, `HbGpuAtlas`, and theme.
- **Active drag inspection (`thing_host_active_drag`):** Call `thing_host_active_drag(host, &active_drag)` to populate a `ThingActiveDrag` (40B: `active`, `over_surface`, `payload_ptr`/`payload_len`, `source_node_ptr`/`source_node_len`, `x`, `y`). When `active != 0` and `over_surface == 0` (with `hide_off_surface` hiding the 2D ghost), a 3D engine host can render a world-space drag preview using `payload_ptr` and `(x, y)`.
- **60–120 FPS node transforms and programmatic scroll:** Call `thing_host_set_node_transforms(host, surface_ptr, surface_len, transforms_ptr, transforms_len)` (and `thing_host_clear_node_transforms` with `ThingStrSlice` 16B) to drive `ThingNodeTransform` (48B: post-Taffy `tx`, `ty`, `rotation_rad`, `scale_x`, `scale_y`, `z_order`, `visible`, gated by `THING_TRANSFORM_HAS_TRANSLATE`, `THING_TRANSFORM_HAS_Z_ORDER`, `THING_TRANSFORM_HAS_VISIBLE`, `THING_TRANSFORM_HAS_ROTATION`, `THING_TRANSFORM_HAS_SCALE`) for world-projected 3D markers at frame rate—zero MessagePack, zero relayout, and hiding (or zero-scaling) a node automatically hides descendants, anchored overlays, and active focus/IME. Use `thing_host_scroll_to(host, surface_ptr, surface_len, node_ptr, node_len, x, y, &out_applied)` for programmatic scrolling.
- **Text shaping & GPU bitmap-emoji caches:** `thing-text` caches shaped runs/measurements in a bounded 2048-entry LRU cache (skipping strings `> 4096` bytes and invalidating on theme/variant/fallback mutations), and `HbGpuAtlas` caches positive bitmap-strike entries (`has_bitmap_strikes` faces only) bounded at `512` glyphs / `32 MiB` (arming `PendingReset` / `full_reset` only when stale unused entries exist past either cap, so outline fonts and live steady-state emojis never thrash).

### 3. Stepping frames, `next_wake_ms`, GPU compilation, shaders, and pointer lifetimes

Call `thing_host_step(host, now_ms, viewport_w, viewport_h, scale, &frame_view)` each frame to drain admitted records, run layout, and collect `outbound_ptr[0..outbound_len]` (raw MessagePack `CommandInvocation` buffers matching `wire::decode_invocation` inside `frame_view->bytes_ptr` — unlike `thing-web`, `thing-ffi` does NOT wrap outbound buffers in `0x10` WS frames, so your host prepends the `0x10` header / `provider_id` before sending over WebSocket), `effects_ptr` (`THING_EFFECT_OPEN_SURFACE` / `THING_EFFECT_OPEN_EXTERNAL` with `thing_host_resume`), `is_confirming` (`thing_host_confirming` / `thing_host_confirm`), `dragging`, `drag_over_surface`, `ime`, `clipboard`, and `diagnostics_ptr`.

When `frame_view->has_next_wake != 0`, schedule a timer wakeup at `frame_view->next_wake_ms` (Unix epoch milliseconds). Thing uses `next_wake_ms` to drive 450 ms tooltip reveals and command timeouts when no input events arrive.

After `thing_host_step`, call `thing_host_compile_gpu(host, frame_id, completed_frame_id, &gpu_view, &compile_err)` (`ThingGpuFrameView` 176B, `ThingGpuGlobals` 32B, `ThingGpuClipRect` 64B, `ThingGpuInstance` 128B, `ThingGpuStop` 32B) with strictly monotonic `frame_id >= 1` (`completed_frame_id = 0` before any GPU frame finishes). Upload `gpu_view->atlas_delta` before drawing `gpu_view->batches_ptr[0..batches_len]`: if `atlas_delta.full_reset != 0`, clear or reallocate your GPU atlas first (even if `chunks_len == 0`) AND drop/recreate any cached `bitmap_id` textures (matching `thing-native`'s `uploaded_bitmaps.clear()`), then copy each chunk from `staging_bytes_ptr` at `byte_offset..byte_offset+byte_len` to `dst_texel_offset`. For `CBDT`/`CBLC`/`sbix` straight-RGBA8 bitmap color emoji (`THING_BATCH_BITMAP_GLYPH = 6`), upload `gpu_view->bitmap_uploads_ptr[0..bitmap_uploads_len]` (`ThingBitmapGlyphUpload` 20B) from `gpu_view->bitmap_staging_ptr`; `COLR`/`CPAL` color glyphs lower directly as atlas batches (default palette `0`). Both `THING_BATCH_IMAGE` and `THING_BATCH_BITMAP_GLYPH` draw through `fs_image`, which expects straight-alpha **`RGBA8_UNORM`** textures (in-shader sRGB conversion + premultiplication — do NOT bind `RGBA8_UNORM_SRGB` or premultiplied textures).

To fetch the composite Thing 3 UI shaders transpiled at build time via `naga` (`=30.0.2`) from single-source `crates/thing-hbgpu/shaders/hbgpu.wgsl`, call `thing_ffi_ui_shader_source(entry_point, lang, &src_ptr, &src_len)`:
- `THING_SHADER_LANG_WGSL`, `THING_SHADER_LANG_HLSL`, and `THING_SHADER_LANG_MSL` return unified modules containing all 7 entry points (`THING_UI_SHADER_ALL..=THING_UI_SHADER_FS_IMAGE`). HLSL is drop-in **SM 5.0** (compiles directly in Unity ShaderLab, DX11 FXC `vs_5_0`/`ps_5_0`, and DX12 DXC with zero sampler heap) binding `globals @ b0`, `cbuffer _NagaConstants { NagaConstants _NagaConstants; } @ b1` (`first_instance = batch.start`), `img_tex @ t0`, `img_sampler @ s0`, and `ByteAddressBuffer` storage (Unity `GraphicsBuffer.Target.Raw`, NOT `StructuredBuffer` or `cbuffer`: `clips @ t1`, `instances @ t2`, `stops @ t3`, `hb_gpu_atlas @ t4`). MSL 2.3 requires binding the runtime buffer-sizes array at `buffer(5)` alongside `globals @ buffer(0)`, `clips @ buffer(1)`, `instances @ buffer(2)`, `stops @ buffer(3)`, `hb_gpu_atlas @ buffer(4)`, `img_tex @ texture(0)`, and `img_sampler @ sampler(0)` (see the `ui_shader.msl` header comment).
- `THING_SHADER_LANG_GLSL` (430 core) requires a specific `entry_point` (`THING_UI_SHADER_VS_RECT..THING_UI_SHADER_FS_IMAGE`, `1..=7`), renders right-side-up on standard OpenGL Y-up framebuffers with zero Y-flip (interpolating `logical_pos` from vertex shaders for `eval_clip_alpha`), emits `uniform uint naga_vs_first_instance`, and documents combined `sampler2D` bindings in header comments.
- Calling `thing_host_clear_focus(host)` (or `Core::clear_focus()`) during an active `Press::ItemDrag` or `Press::Pointer` cleanly queues `DragPhase::Cancel` or `PointerPhase::Cancel` for the next `thing_host_step`/`Core::frame` instead of dropping the press silently.
- If you only need the standalone HarfBuzz 15.2.0 GPU glyph shader snippets (`GLSL`, `HLSL`, or `MSL`), call `thing_ffi_shader_source(stage, kind, lang, &src_ptr, &src_len)`, prepend `"#define HB_GPU_NO_MSAA\n"` on `THING_SHADER_STAGE_FRAGMENT` + `THING_SHADER_KIND_SHARED`, and expect empty returns (`out_ptr = NULL`, `out_len = 0`) for `THING_SHADER_STAGE_VERTEX` × `{DRAW, PAINT}`.

#### GPU Pipeline State & Atlas Format Requirements

- **Mandatory atlas layout & format for `thing_ffi_ui_shader_source`:** Always configure `ThingAtlasConfig` with `THING_ATLAS_LAYOUT_LINEAR` + `THING_ATLAS_FORMAT_RGBA32I` (`array<vec4<i32>>`, 16 bytes/texel). `THING_ATLAS_FORMAT_RGBA16I` (8 bytes/texel) and `THING_ATLAS_LAYOUT_TEX2D` are **only** for custom shaders written against raw `thing_ffi_shader_source`; passing `THING_ATLAS_FORMAT_RGBA16I` with `thing_ffi_ui_shader_source` silently misreads 8-byte texels as 16-byte `vec4<i32>` and corrupts output.
- **Primitive topology:** `TriangleStrip`, 4 vertices per instance (`0..4`), zero vertex buffers (`draw(0..4, first_instance..first_instance + instance_count)`).
- **Color/alpha blending:** Premultiplied alpha (`src = One`, `dst = OneMinusSrcAlpha`, `op = Add` for both color and alpha).
- **Depth/stencil:** Disabled (batches render strictly in painter's order).
- **Face culling:** `None` (no backface culling; required so negative-scale `ThingNodeTransform` / `NodeTransformOverride` reflections are not culled).
- **`fs_image` (`img_tex`) texture format:** Straight-alpha `RGBA8_UNORM` for both `THING_BATCH_IMAGE` and `THING_BATCH_BITMAP_GLYPH` (never `RGBA8_UNORM_SRGB` and never premultiplied; `fs_image` performs sRGB-to-linear conversion and premultiplication in-shader).
- **Non-blocking game-engine atlas reset pattern:** Advance `completed_frame_id` from your GPU frame fence/completion callback rather than stalling the render thread. When `thing_host_compile_gpu` returns `THING_COMPILE_ERR_RESET_PENDING` or `THING_COMPILE_ERR_DYNAMIC_RING_FULL`, keep rendering/advancing `completed_frame_id` and retry on the next frame (or grow/recreate the atlas on `THING_COMPILE_ERR_PERSISTENT_FULL` / `THING_COMPILE_ERR_BLOB_TOO_LARGE`).
- **`OP_IMAGE` cross-host URI & raster format contract:** Inline `data:image/(png|jpeg|jpg|webp|gif|bmp);base64,...` URIs work identically across both `@gamecult/thing-web` and `thing-native`/`ansuz`. `thing-native` intentionally decodes only inline `data:image/(png|jpeg|jpg|webp|gif|bmp);base64,...` URIs and local raster files confined under `--asset-dir` — it does **not** perform ambient `http(s)://` fetches (unlike `@gamecult/thing-web`, which delegates allowed URLs to the browser) so desktop hosts never initiate unrequested outbound network traffic. SVG (`data:image/svg+xml`) is rejected on both hosts.

All pointers inside `ThingFrameView`, `ThingGpuFrameView`, `ThingAtlasDelta`, `thing_host_last_error`, `thing_host_confirming`, and `thing_host_active_drag` borrow per-host internal arenas and remain valid **only until the next `thing_host_*` call on that `ThingHost`** (or `thing_host_destroy`). Copy any `outbound`, `resume_bytes`, or drag payload slices you retain across calls.

```c
#include <stdio.h>
#include <string.h>
#include "thing_ffi.h"

static ThingHost* create_starter_host(void) {
    const char* client = "my-native-host";
    /* Starter linear atlas (256 Ki texels); grow or re-create on
       THING_COMPILE_ERR_PERSISTENT_FULL / THING_COMPILE_ERR_DYNAMIC_RING_FULL. */
    ThingHostConfig cfg = {
        .client_ptr = (const uint8_t*)client,
        .client_len = (uint32_t)strlen(client),
        .timeout_ms = 0,
        .atlas = {
            .total_texels = 262144,
            .persistent_texels = 196608,
            .reset_watermark_texels = 163840,
            .layout = THING_ATLAS_LAYOUT_LINEAR,
            .tex2d_width = 0,
            .texel_format = THING_ATLAS_FORMAT_RGBA32I,
        },
        .text_change_debounce_ms = 0,
        .stream_timeout_ms = 0,
    };
    ThingHost* host = NULL;
    if (thing_host_create(&cfg, &host) != THING_OK) {
        return NULL;
    }
    return host;
}

static void step_and_draw(ThingHost* host, int64_t now_ms, uint64_t frame_id,
                          uint64_t completed_frame_id, float w, float h, float scale) {
    const ThingFrameView* view = NULL;
    if (thing_host_step(host, now_ms, w, h, scale, &view) != THING_OK) {
        const uint8_t* err = NULL;
        uint32_t err_len = 0;
        thing_host_last_error(host, &err, &err_len);
        if (err != NULL && err_len > 0) {
            fprintf(stderr, "step failed: %.*s\n", (int)err_len, (const char*)err);
        }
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

First build the `thing-web` WebAssembly package and the TypeScript host wrapper from the repository root:

```sh
wasm-pack build crates/thing-web --target web --out-dir ../../packages/thing-web/pkg
cd packages/thing-web && npm install && npm run build
```

Then import `ThingWeb` from the generated `./pkg/thing_web.js` bundle alongside `mountThingWeb` from `@gamecult/thing-web`:

```ts
import initWasm, { ThingWeb } from "./pkg/thing_web.js";
import { mountThingWeb, setTheme } from "@gamecult/thing-web";

async function start(container: HTMLElement, fontUrl: string, wsUrl: string) {
  await initWasm();

  const host = new ThingWeb("renderer.web", 15_000);
  // Optional live-input timing overrides (persisted across reconnects):
  // host.set_text_change_debounce_ms(120);
  // host.set_stream_timeout_ms(500);
  const fontBytes = new Uint8Array(await (await fetch(fontUrl)).arrayBuffer());
  const baseFontId = host.register_font(fontBytes, 400, 100, 0);
  // Or register by TTC/OTF face_index and attach static bold/italic variants:
  // const baseFontId = host.register_face(fontBytes, 0);
  // host.register_font_variant(baseFontId, true, false, boldBytes, 0);

  // Optional custom colors or text styles over Theme::std():
  setTheme(host, {
    colors: [{ name: "thing.surface", rgba: 0x11131aff }],
  });

  const mounted = mountThingWeb({
    container,
    host,
    wsUrl,
    // Optional WebGL overlay mode: sets canvas pointer-events: none, routes pointer/wheel
    // on eventTarget in capture phase, saves/restores eventTarget.style.cursor, and keeps
    // ImeBridge passthrough free of click/wheel/drag leakage.
    // passthrough: true,
    // eventTarget: webglCanvas,
    // imageCrossOrigin: "anonymous",
    // onImageError: (uri, reason) => console.warn("Image failed:", uri, reason),
    // Optional: pass surfaceKey (e.g. "thing:surface:provider.main") when connecting to a
    // provider that does not auto-mount via 0x05 MountSurface (such as /ws?mode=widgets).
    // surfaceKey,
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
      if (!confirming) return;
      setTimeout(() => {
        mounted.confirm(window.confirm(confirming.text));
      }, 0);
    },
    onDiagnostic: (diag) => console.warn("Thing diagnostic:", diag),
    onConnectionChange: (status) => console.log("WS status:", status),
  });

  return mounted;
}
```

`mountThingWeb` handles:

- Creating and sizing a DPR-scaled `<canvas>` via `ResizeObserver` and `matchMedia` dppx listeners (`RENDER_IR_VERSION = 3` with `text_meta` carrying per-run `palette` and `synth` flags)
- Painting `COLR`/`CPAL` color glyphs (with isolated offscreen layers, Porter-Duff `Clear`/`Dest`, and bounded 2048-entry `colrGlyphCache` LRU offscreen caching), `CBDT`/`CBLC`/`sbix` bitmap emoji, and zero-double-alpha faux-bold + `+0.2125` italic shear in Canvas 2D
- Validating `OP_IMAGE` URIs against the allowlist (`https://`, `http://`, `blob:`, `asset://`, same-origin relative `/` rejecting `//` and `/\`, and raster `data:image/*` blocking `data:image/svg+xml`), caching up to 512 entries (LRU), drawing non-blank loading/error placeholders (`imageLoadingFill` / `imageErrorStroke`), and exposing `clearImageCache(uri?)`
- Translating pointer events (including `ev.buttons` for `:drag_over` and `pointerleave` -> `host.push_cursor_left()`), wheel units/lines, keyboard shortcuts, and IME composition via a hidden `<textarea>` (with synchronous `wantsKeyboard` refresh on `pointerdown`/`Escape` eliminating 1-frame `rAF` key-leakage lag), plus `passthrough: true` WebGL overlay routing on `eventTarget` (setting/restoring `container.style.pointerEvents = "none"` when `container !== passthroughTarget`, i.e. `eventTarget ?? container.parentElement ?? window`; unclaimed clicks blur the Thing canvas/IME and call `host.clear_focus()` immediately; capture-phase `pointerup`/`pointercancel` (plus capture-phase `mouseup`/`click` on `window` so outside-target releases clear compatibility suppression without swallowing sibling UI) stop propagation for UI controls while letting off-surface `ItemDrag` `pointermove`, `pointerup`, `mouseup`, and `click` reach 3D; `host.wants_wheel_delta(x, y, dx, dy)` passes boundary wheel events through to 3D camera zoom)
- Updating `canvas.style.cursor` (or saving/restoring `eventTarget.style.cursor` in `passthrough` mode) from `frame.cursor_shape()` (`cursorCss`)
- Exposing `mounted.scrollTo(surfaceKey, nodeId, x, y)`, `mounted.setNodeTransforms(surfaceKey, updates)` (`NodeTransformUpdate`: `translate?`, `rotationRad?`, `scaleX?`, `scaleY?`, `zOrder?`, `visible?`), `mounted.clearNodeTransforms(surfaceKey?, nodeIds?)`, and `mounted.clearImageCache(uri?)`
- Scheduling `setTimeout` wakeups from `frame.next_wake_ms()` for 450 ms tooltips and command timeouts
- Connecting `ThingWsClient` to `wsUrl`, resetting the store on reconnect (`host.reset_store()`), feeding binary `0x01..0x05` frames to `host.apply_ws_frame(bytes)`, and sending `0x10` outbound frames (note: `thing-web` wraps outbound `CommandInvocation`s in `0x10` WS frames, whereas `thing-ffi` emits raw MessagePack `CommandInvocation` buffers; browser tooling can import `decodeWsFrame` directly from `@gamecult/thing-web`, which enforces the 256-level `SchemaCatalog` MessagePack depth limit in pure browser-safe ESM, while `@gamecult/thing-contract` is the Node/server provider SDK and raw contract/state payloads are decoded via `@gamecult/cultcache-ts` / `decode_payload`)

> **Cross-origin dev servers (CSWSH policy):** Providers reject cross-origin and cross-port loopback browser `Origin` headers with `403 Forbidden` unless explicitly whitelisted. When serving `@gamecult/thing-web` from a separate dev origin (such as Vite on `http://localhost:5173`) against a provider on another port (such as `ws://127.0.0.1:18890/ws`), add `"http://localhost:5173"` to the provider's `allowed_origins` (Rust), `AllowedOrigins` (C#), or `allowedOrigins` (TypeScript).

`new ThingWeb(client, timeout_ms)` configures `invocation_timeout_ms` (`15_000` ms when `0`); `host.set_text_change_debounce_ms(ms)` (`0` ms default) and `host.set_stream_timeout_ms(ms)` (`500` ms default when `0`) override live-input coalescing and persist across `reset_store()` reconnects.

When integrating `ThingWeb` into an interactive web canvas or 3D WebGL/WebGPU scene, use `readHostHintsAt(host, x, y)` from `@gamecult/thing-web` to read `HostHints` (`wantsPointer`, `wantsWheel`, `wantsPointerHandler`, `overSurface`, `wantsKeyboard`, `cursorShape`, `dragging`, `dragOverSurface`), and read `host.active_drag_payload?.()` (or `frame.active_drag_payload?.()`) to forward the active drag payload when `dragging && !dragOverSurface`. As in native hosts, `wantsKeyboard` is `true` only when Thing is actively capturing keyboard input (an open `Select` session, modal overlay, focused `TextInput`, or visible keyboard focus ring — declaring passive `document.shortcuts` does not set `wantsKeyboard`), and `wantsWheel` is `true` when any ancestor at or above `modal_floor` declares an `on_wheel` handler, is a scrollable `Overflow::Scroll` container (`max_scroll > 0`), or when the pointer is over an open `Select` dropdown.

## Path C: `thing-native`, `ansuz`, and minimal `Core::frame` loop in Rust

### Running `thing-native` or `ansuz`

Use `thing-native` directly to host any single-surface or multi-provider WebSocket dashboard on desktop (`winit` + `wgpu`):

```sh
cargo run -p thing-native -- --url ws://127.0.0.1:18890/ws --font "Resources/Fonts/UbuntuSans[wdth,wght].ttf"
```

Common flags on `thing-native` and `ansuz`:

- `--url <ws://|wss://...>`: connect to a single provider (`ws://` for loopback/WireGuard and `wss://` for TLS-terminated reverse proxies like Caddy/nginx)
- `--config <providers.toml>`: connect to multiple providers in `/ws?mode=widgets` bento layout
- `--widget`: undecorated transparent window with 6 px edge resize and drag move
- `--acrylic`: enable Windows 11 Acrylic translucency (falls back cleanly on other platforms)
- `--asset-dir <dir>`: allow local `ImageNode` URIs strictly inside `<dir>`

### Minimal `Core::frame` loop in Rust

The snippet below wires `HbGpuMeasure` (from `thing-hbgpu`), `RecordStore` (from `thing-state`), and `Core` (from `thing-core`) into a minimal frame loop. For full WebSocket frame decoding, `RecordStore` admission, and `wgpu` rendering, read [`crates/thing-native/src/host.rs`](../../crates/thing-native/src/host.rs).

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
    let mut cfg = Config::new("my-rust-host");
    cfg.stream_timeout_ms = 500;       // coalesced PointerMove / Wheel stream timeout
    cfg.text_change_debounce_ms = 0;   // debounce ms for TextInputNode.on_change (0 = coalescing only)
    Ok(Core::new(cfg, Box::new(measure)))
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
