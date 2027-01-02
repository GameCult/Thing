#ifndef THING_FFI_H
#define THING_FFI_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/*
 * thing-ffi C99/C11 ABI v7.
 * Platform ABI: 64-bit LP64 / LLP64 only (ILP32 is unsupported).
 *
 * View Lifetime (single-threaded per ThingHost):
 *   Pointers returned in ThingFrameView, ThingGpuFrameView, ThingAtlasDelta
 *   (chunks_ptr, staging_bytes_ptr), thing_host_last_error, thing_host_confirming,
 *   and thing_host_active_drag borrow per-host internal arenas and remain valid ONLY
 *   until the next thing_host_* call on that same host (or thing_host_destroy).
 *   thing_host_compile_gpu invalidates any previous ThingGpuFrameView on entry,
 *   even if compilation fails.
 *   thing_ffi_shader_source, thing_ffi_ui_shader_source, and thing_ffi_harfbuzz_version
 *   return 'static UTF-8 slices valid for the entire process lifetime
 *   (out_ptr is NULL when out_len == 0).
 *
 * Clipboard Paste:
 *   Clipboard paste uses THING_INPUT_TEXT via thing_host_push_input (there is no
 *   separate paste FFI entry point). Read OS/engine clipboard text and push it as
 *   THING_INPUT_TEXT when handling Ctrl/Cmd+V.
 */

#define THING_FFI_ABI_VERSION 7u

/* Status codes returned by extern "C" entry points. */
#define THING_OK 0
#define THING_ERR_NULL (-1)
#define THING_ERR_INVALID_ARG (-2)
#define THING_ERR_INVALID_UTF8 (-3)
#define THING_ERR_INVALID_FONT (-4)
#define THING_ERR_CODEC (-5)
#define THING_ERR_PANIC (-6)
#define THING_ERR_INTERNAL (-7)
#define THING_ERR_COMPILE (-8)
#define THING_ERR_NO_FRAME (-9)

/* HarfBuzz GPU shader discovery constants (GLSL, HLSL, MSL only). */
#define THING_SHADER_STAGE_VERTEX 0u
#define THING_SHADER_STAGE_FRAGMENT 1u

#define THING_SHADER_KIND_SHARED 0u
#define THING_SHADER_KIND_DRAW 1u
#define THING_SHADER_KIND_PAINT 2u

#define THING_SHADER_LANG_GLSL 0u
#define THING_SHADER_LANG_HLSL 1u
#define THING_SHADER_LANG_MSL 2u
#define THING_SHADER_LANG_WGSL 3u /* UI shader only; rejected by thing_ffi_shader_source */

/* Entry points for thing_ffi_ui_shader_source. */
#define THING_UI_SHADER_ALL 0u
#define THING_UI_SHADER_VS_RECT 1u
#define THING_UI_SHADER_FS_RECT 2u
#define THING_UI_SHADER_VS_HBGPU 3u
#define THING_UI_SHADER_FS_HBGPU_DRAW 4u
#define THING_UI_SHADER_FS_HBGPU_PAINT 5u
#define THING_UI_SHADER_VS_IMAGE 6u
#define THING_UI_SHADER_FS_IMAGE 7u

/* GPU atlas layout & texel format constants.
 *
 * IMPORTANT — composite UI shaders (`thing_ffi_ui_shader_source`):
 *   `thing_ffi_ui_shader_source` REQUIRES `THING_ATLAS_LAYOUT_LINEAR` + `THING_ATLAS_FORMAT_RGBA32I`
 *   (`array<vec4<i32>>`, 16 bytes/texel). `THING_ATLAS_FORMAT_RGBA16I` (8 bytes/texel) and
 *   `THING_ATLAS_LAYOUT_TEX2D` are ONLY for custom shaders written against raw `thing_ffi_shader_source`;
 *   passing `THING_ATLAS_FORMAT_RGBA16I` with `thing_ffi_ui_shader_source` will silently misread
 *   8-byte texels as 16-byte `vec4<i32>` and corrupt output.
 */
#define THING_ATLAS_LAYOUT_LINEAR 0u
#define THING_ATLAS_LAYOUT_TEX2D 1u

#define THING_ATLAS_FORMAT_RGBA16I 0u
#define THING_ATLAS_FORMAT_RGBA32I 1u

/* GpuBatch draw kinds packed into ThingGpuBatch.kind.
 * THING_BATCH_IMAGE and THING_BATCH_BITMAP_GLYPH sample via fs_image (`img_tex`), which expects
 * straight-alpha RGBA8_UNORM textures (fs_image performs in-shader sRGB conversion + premultiplication;
 * do NOT bind RGBA8_UNORM_SRGB or premultiplied textures).
 */
#define THING_BATCH_SOLID_RECT 0u
#define THING_BATCH_GRADIENT_RECT 1u
#define THING_BATCH_HBGPU_DRAW 2u
#define THING_BATCH_HBGPU_PAINT 3u
#define THING_BATCH_IMAGE 4u
#define THING_BATCH_EMBED 5u
#define THING_BATCH_BITMAP_GLYPH 6u

/* Bitflags packed into ThingGpuInstance.flags. */
#define THING_GPU_INSTANCE_FLAG_SHADOW (1u << 0)
#define THING_GPU_INSTANCE_FLAG_RADIAL_GRADIENT (1u << 1)
#define THING_GPU_INSTANCE_FLAG_FAUX_BOLD (1u << 2)

/* Bitflags packed into ThingNodeTransform.flags. */
#define THING_TRANSFORM_HAS_TRANSLATE (1u << 0)
#define THING_TRANSFORM_HAS_Z_ORDER (1u << 1)
#define THING_TRANSFORM_HAS_VISIBLE (1u << 2)
#define THING_TRANSFORM_HAS_ROTATION (1u << 3)
#define THING_TRANSFORM_HAS_SCALE (1u << 4)

/* Compile / atlas error kinds packed into ThingCompileError.kind. */
#define THING_COMPILE_ERR_NONE 0u
#define THING_COMPILE_ERR_INVALID_IR 1u
/* Reserved/unused in ABI v3 (stroked paths now lower via expand_stroke; numbering preserved). */
#define THING_COMPILE_ERR_UNSUPPORTED_STROKED 2u
/* Reserved/unused in ABI v3 (Cells text mode removed; numbering preserved). */
#define THING_COMPILE_ERR_UNSUPPORTED_CELLS 3u
#define THING_COMPILE_ERR_UNKNOWN_FONT 4u
#define THING_COMPILE_ERR_INVALID_GEOMETRY 5u
#define THING_COMPILE_ERR_FONT 6u
#define THING_COMPILE_ERR_ATLAS_CONFIG 7u
#define THING_COMPILE_ERR_FRAME_NOT_STARTED 8u
#define THING_COMPILE_ERR_COMPLETED_AHEAD 9u
#define THING_COMPILE_ERR_NON_MONOTONIC_FRAME 10u
#define THING_COMPILE_ERR_NON_MONOTONIC_DONE 11u
#define THING_COMPILE_ERR_RESET_PENDING 12u
#define THING_COMPILE_ERR_PERSISTENT_FULL 13u
#define THING_COMPILE_ERR_DYNAMIC_RING_FULL 14u
#define THING_COMPILE_ERR_BLOB_TOO_LARGE 15u
#define THING_COMPILE_ERR_OUT_OF_BOUNDS 16u
#define THING_COMPILE_ERR_ENCODE 17u

/* HostEffect kinds packed into ThingEffect.kind. */
#define THING_EFFECT_OPEN_SURFACE 0u
#define THING_EFFECT_OPEN_EXTERNAL 1u

/* Host cursor shapes reported in ThingFrameView.cursor_shape and ThingHostHints.cursor_shape. */
#define THING_CURSOR_DEFAULT 0u
#define THING_CURSOR_POINTER 1u
#define THING_CURSOR_TEXT 2u
#define THING_CURSOR_EW_RESIZE 3u
#define THING_CURSOR_NS_RESIZE 4u
#define THING_CURSOR_GRAB 5u
#define THING_CURSOR_GRABBING 6u
#define THING_CURSOR_MOVE 7u
#define THING_CURSOR_NOT_ALLOWED 8u
#define THING_CURSOR_CROSSHAIR 9u
#define THING_CURSOR_NESW_RESIZE 10u
#define THING_CURSOR_NWSE_RESIZE 11u

/* Diagnostic codes (0..=28) matching thing_core::diagnostic::Code. */
#define THING_DIAG_DECODE_REFUSED 0u
#define THING_DIAG_UNRESOLVED_USE 1u
#define THING_DIAG_COMPOSITION_CYCLE 2u
#define THING_DIAG_COMPOSITION_INVALID 3u
#define THING_DIAG_UNDECLARED_COMMAND 4u
#define THING_DIAG_DUPLICATE_NODE_ID 5u
#define THING_DIAG_UNBOUND_PARAM 6u
#define THING_DIAG_EXPANSION_LIMIT 7u
#define THING_DIAG_TOO_DEEP_TO_RESOLVE 8u
#define THING_DIAG_BIND_SCHEMA_MISMATCH 9u
#define THING_DIAG_ASSET_MISSING 10u
#define THING_DIAG_BIND_MEMBER_MISSING 11u
#define THING_DIAG_BIND_TYPE_MISMATCH 12u
#define THING_DIAG_REPEAT_KEY_DUPLICATE 13u
#define THING_DIAG_STALE_VERSION_IGNORED 14u
#define THING_DIAG_STYLE_VALUE_INVALID 15u
#define THING_DIAG_LAYOUT_OUT_OF_RANGE 16u
#define THING_DIAG_OVERLAY_ANCHOR_MISSING 17u
#define THING_DIAG_THEME_TOKEN_UNKNOWN 18u
#define THING_DIAG_MALFORMED_RESULT 19u
#define THING_DIAG_UNKNOWN_INVOCATION 20u
#define THING_DIAG_RESULT_AFTER_TERMINAL 21u
#define THING_DIAG_INVOCATION_TIMED_OUT 22u
#define THING_DIAG_CAPTURE_UNAVAILABLE 23u
#define THING_DIAG_CAPTURE_UNDECLARED 24u
#define THING_DIAG_ACTIVATION_REFUSED 25u
#define THING_DIAG_ACTIVATION_BLOCKED 26u
#define THING_DIAG_INVALID_INTERACTION 27u
#define THING_DIAG_DUPLICATE_SHORTCUT 28u

/* Input event kinds for ThingInput.kind. */
#define THING_INPUT_KEY 0u
#define THING_INPUT_TEXT 1u
#define THING_INPUT_COMPOSE 2u
#define THING_INPUT_POINTER_DOWN 3u
#define THING_INPUT_POINTER_MOVE 4u
#define THING_INPUT_POINTER_UP 5u
#define THING_INPUT_POINTER_CANCEL 6u
#define THING_INPUT_WHEEL 7u
#define THING_INPUT_FOCUS 8u
#define THING_INPUT_CURSOR_LEFT 9u

/* Bitflags for ThingInput.modifiers. */
#define THING_MOD_SHIFT 1u
#define THING_MOD_CTRL 2u
#define THING_MOD_ALT 4u
#define THING_MOD_META 8u

/* Pointer buttons for ThingInput.button. */
#define THING_BUTTON_PRIMARY 0u
#define THING_BUTTON_SECONDARY 1u
#define THING_BUTTON_MIDDLE 2u

/* Pointer button bitmasks for ThingInput.buttons. */
#define THING_BUTTON_MASK_PRIMARY 1u
#define THING_BUTTON_MASK_SECONDARY 2u
#define THING_BUTTON_MASK_MIDDLE 4u

/* Wheel units for ThingInput.wheel_unit. */
#define THING_WHEEL_UNITS 0u
#define THING_WHEEL_LINES 1u

/* Key kinds for ThingInput.key_kind. */
#define THING_KEY_CHAR 0u
#define THING_KEY_ENTER 1u
#define THING_KEY_TAB 2u
#define THING_KEY_BACKSPACE 3u
#define THING_KEY_DELETE 4u
#define THING_KEY_ESCAPE 5u
#define THING_KEY_LEFT 6u
#define THING_KEY_RIGHT 7u
#define THING_KEY_UP 8u
#define THING_KEY_DOWN 9u
#define THING_KEY_HOME 10u
#define THING_KEY_END 11u
#define THING_KEY_PAGE_UP 12u
#define THING_KEY_PAGE_DOWN 13u
#define THING_KEY_INSERT 14u
#define THING_KEY_F 15u

typedef struct ThingHost ThingHost;

typedef struct ThingRgba {
    uint8_t r;
    uint8_t g;
    uint8_t b;
    uint8_t a;
} ThingRgba;

typedef struct ThingSpan {
    uint32_t off;
    uint32_t len;
} ThingSpan;

typedef struct ThingIme {
    uint32_t active;
    uint32_t multiline;
    float caret_x;
    float caret_y;
    float caret_w;
    float caret_h;
    ThingSpan node;
    ThingSpan text;
    uint32_t window_start;      /* UTF-8 byte offset into full node text where `text` starts */
    uint32_t selection_start;   /* UTF-8 byte offset within `text` */
    uint32_t selection_end;     /* UTF-8 byte offset within `text` */
    uint32_t has_composition;
    uint32_t composition_start; /* UTF-8 byte offset within `text` (when has_composition != 0) */
    uint32_t composition_end;   /* UTF-8 byte offset within `text` (when has_composition != 0) */
} ThingIme;

typedef struct ThingEffect {
    uint32_t kind;
    ThingSpan target;
    ThingSpan resume_bytes;
} ThingEffect;

typedef struct ThingDiagnostic {
    uint32_t code;
    uint32_t has_node;
    ThingSpan surface;
    ThingSpan node;
    ThingSpan detail;
} ThingDiagnostic;

typedef struct ThingConfirming {
    const uint8_t* surface_ptr;
    const uint8_t* node_ptr;
    const uint8_t* command_ptr;
    const uint8_t* text_ptr;
    uint32_t active;
    uint32_t surface_len;
    uint32_t node_len;
    uint32_t command_len;
    uint32_t text_len;
    uint32_t _pad;
} ThingConfirming;

typedef struct ThingInput {
    const uint8_t* text_ptr;    /* UTF-8 bytes for THING_INPUT_TEXT / THING_INPUT_COMPOSE */
    uint32_t kind;
    uint32_t text_len;          /* UTF-8 byte length of text_ptr */
    float x;
    float y;
    float dx;
    float dy;
    uint32_t modifiers;
    uint32_t button;
    uint32_t wheel_unit;
    uint32_t key_kind;
    uint32_t key_code;
    uint32_t repeat;
    uint32_t focused;
    uint32_t has_cursor;
    uint32_t cursor_start;      /* UTF-8 byte offset within text_ptr[..text_len] (for THING_INPUT_COMPOSE) */
    uint32_t cursor_end;        /* UTF-8 byte offset within text_ptr[..text_len] (for THING_INPUT_COMPOSE) */
    uint32_t buttons;
    uint32_t _pad;
} ThingInput;

typedef struct ThingThemeColor {
    const uint8_t* name_ptr;
    uint32_t name_len;
    ThingRgba color;
} ThingThemeColor;

typedef struct ThingFontAxis {
    uint32_t tag; /* 4-byte OpenType tag packed big-endian */
    float value;
} ThingFontAxis;

typedef struct ThingFontFeature {
    uint32_t tag;   /* 4-byte OpenType tag packed big-endian */
    uint32_t value;
    uint32_t start; /* UTF-8 byte offset in shaped text (0 = run start) */
    uint32_t end;   /* UTF-8 byte offset in shaped text (UINT32_MAX = run end) */
} ThingFontFeature;

typedef struct ThingFallbackFont {
    const ThingFontAxis* axes_ptr;
    uint32_t face_id;
    uint32_t inherit_axes;
    uint32_t axes_len;
    uint32_t _pad;
} ThingFallbackFont;

typedef struct ThingDropShadow {
    float offset_x;
    float offset_y;
    float blur_px;
    ThingRgba color;
} ThingDropShadow;

typedef struct ThingThemeStyle {
    const uint8_t* name_ptr;
    const ThingFontAxis* axes_ptr;
    const ThingFontFeature* features_ptr;
    uint32_t name_len;
    ThingRgba color;
    uint32_t has_font;
    uint32_t font_id;
    float size;
    uint32_t bold;
    uint32_t italic;
    uint32_t underline;
    uint32_t axes_len;
    uint32_t features_len;
    uint32_t has_palette;
    uint32_t palette;
    uint32_t has_shadow;
    ThingDropShadow shadow;
    uint32_t _pad;
} ThingThemeStyle;

typedef struct ThingStateMember {
    const uint8_t* name_ptr;
    const uint8_t* type_name_ptr;
    const uint8_t* target_schema_ptr;
    const uint8_t* index_alias_ptr;
    uint32_t name_len;
    uint32_t type_name_len;
    uint32_t target_schema_len;
    uint32_t index_alias_len;
    uint32_t slot;
    uint32_t is_reference;
    uint32_t is_many;
    uint32_t is_name;
} ThingStateMember;

typedef struct ThingNodeTransform {
    const uint8_t* node_id_ptr; /* offset 0 */
    uint32_t node_id_len;       /* offset 8 */
    uint32_t flags;             /* offset 12 */
    float tx;                   /* offset 16 */
    float ty;                   /* offset 20 */
    double z_order;             /* offset 24 */
    uint8_t visible;            /* offset 32 */
    uint8_t _pad0[3];           /* offset 33..35 */
    float rotation_rad;         /* offset 36 */
    float scale_x;              /* offset 40 */
    float scale_y;              /* offset 44 */
} ThingNodeTransform;           /* sizeof == 48, align == 8 */

typedef struct ThingStrSlice {
    const uint8_t* ptr;
    uint32_t len;
    uint32_t _pad;
} ThingStrSlice;

typedef struct ThingAtlasConfig {
    uint32_t total_texels;
    uint32_t persistent_texels;
    uint32_t reset_watermark_texels;
    uint32_t layout;
    uint32_t tex2d_width;
    uint32_t texel_format;
} ThingAtlasConfig;

typedef struct ThingHostConfig {
    const uint8_t* client_ptr;
    uint32_t client_len;
    uint32_t timeout_ms;
    ThingAtlasConfig atlas;
    uint32_t text_change_debounce_ms;
    uint32_t stream_timeout_ms;
} ThingHostConfig;

typedef struct ThingRect {
    float x;
    float y;
    float w;
    float h;
} ThingRect;

typedef struct ThingRadii {
    float tl;
    float tr;
    float br;
    float bl;
} ThingRadii;

typedef struct ThingAffine2D {
    float a;
    float b;
    float c;
    float d;
    float tx;
    float ty;
} ThingAffine2D;

typedef struct ThingGpuGlobals {
    float logical_viewport[2];
    float phys_viewport[2];
    float dpr;
    uint32_t is_srgb;
    uint32_t _pad0;
    uint32_t _pad1;
} ThingGpuGlobals;

typedef struct ThingGpuStop {
    float color[4];
    float offset;
    uint32_t _pad[3];
} ThingGpuStop;

typedef struct ThingGpuImage {
    ThingSpan uri;
    ThingSpan alt;
} ThingGpuImage;

typedef struct ThingGpuEmbed {
    ThingSpan slot_kind;
    ThingSpan slot_id;
} ThingGpuEmbed;

typedef struct ThingGpuClipRect {
    ThingRect rect;
    ThingRadii radii;
    ThingAffine2D inv_transform;
    int32_t parent;
    uint32_t _pad;
} ThingGpuClipRect;

typedef struct ThingGpuBatch {
    uint64_t atlas_epoch;
    ThingRect scissor;
    uint32_t kind;
    uint32_t start;
    uint32_t count;
    uint32_t has_scissor;
    uint32_t has_clip;
    uint32_t clip_id;
} ThingGpuBatch;

/*
 * 128 bytes, align 4 — byte-identical to GpuInstanceData in hbgpu.wgsl.
 * HLSL (SM 5.0) binds ByteAddressBuffer (Unity GraphicsBuffer.Target.Raw),
 * NOT StructuredBuffer and NOT cbuffer; GLSL/MSL/WGSL bind storage buffer
 * (readonly buffer / device const / var<storage, read>).
 */
typedef struct ThingGpuInstance {
    float bounds[4];
    float radii[4];
    ThingAffine2D transform;
    float opacity;
    float stroke_width;
    float color[4];
    float gradient[4];
    float shadow_blur_px;
    uint32_t atlas_offset;
    uint32_t flags;
    uint32_t data_offset;
    uint32_t data_len;
    int32_t clip_id;
    uint32_t _pad0;
    uint32_t _pad1;
} ThingGpuInstance;

typedef struct ThingAtlasChunk {
    uint32_t dst_texel_offset;
    uint32_t texel_len;
    uint32_t byte_offset;
    uint32_t byte_len;
} ThingAtlasChunk;

/*
 * staging_bytes_ptr is byte-aligned (copy via memcpy / Buffer.MemoryCopy).
 * Initial atlas epoch is 1 (full_reset == 0 on Frame 1).
 * Handle full_reset != 0 even when chunks_len == 0.
 * On full_reset != 0 (or atlas recreation), integrators MUST also drop/recreate
 * cached bitmap_id textures (matching thing-native's uploaded_bitmaps.clear()).
 */
typedef struct ThingAtlasDelta {
    const ThingAtlasChunk* chunks_ptr;
    const uint8_t* staging_bytes_ptr;
    uint64_t epoch;
    uint64_t frame_id;
    uint32_t chunks_len;
    uint32_t staging_bytes_len;
    uint32_t full_reset;
    uint32_t texel_format;
} ThingAtlasDelta;

typedef struct ThingBitmapGlyphUpload {
    uint32_t bitmap_id;
    uint32_t width;
    uint32_t height;
    uint32_t byte_offset;
    uint32_t byte_len;
} ThingBitmapGlyphUpload;

typedef struct ThingGpuFrameView {
    const ThingGpuBatch* batches_ptr;
    const ThingGpuInstance* instances_ptr;
    const ThingGpuClipRect* clips_ptr;
    const ThingGpuStop* stops_ptr;
    const uint8_t* strings_ptr;
    const ThingGpuImage* images_ptr;
    const ThingGpuEmbed* embeds_ptr;
    const ThingBitmapGlyphUpload* bitmap_uploads_ptr;
    const uint8_t* bitmap_staging_ptr;
    uint64_t atlas_epoch;
    uint32_t atlas_layout;
    uint32_t atlas_tex2d_width;
    uint32_t batches_len;
    uint32_t instances_len;
    uint32_t clips_len;
    uint32_t stops_len;
    uint32_t strings_len;
    uint32_t images_len;
    uint32_t embeds_len;
    uint32_t bitmap_uploads_len;
    uint32_t bitmap_staging_len;
    uint32_t _pad;
    ThingAtlasDelta atlas_delta;
} ThingGpuFrameView;

typedef struct ThingCompileError {
    uint64_t retiring_epoch;
    uint64_t wait_for_frame_id;
    uint64_t frame_id;
    uint64_t completed_frame_id;
    uint64_t prev_id;
    uint64_t got_id;
    uint32_t kind;
    uint32_t font_id;
    uint32_t needed;
    uint32_t free_texels;
    uint32_t texels;
    uint32_t cap;
    uint32_t offset;
    uint32_t total_texels;
} ThingCompileError;

typedef struct ThingHostHints {
    uint32_t wants_pointer;
    uint32_t wants_wheel;
    uint32_t wants_pointer_handler;
    uint32_t over_surface;
    uint32_t wants_keyboard;
    uint32_t cursor_shape;
    uint32_t dragging;
    uint32_t drag_over_surface;
} ThingHostHints;

typedef struct ThingActiveDrag {
    const uint8_t* payload_ptr;
    const uint8_t* source_node_ptr;
    uint32_t active;
    uint32_t over_surface;
    uint32_t payload_len;
    uint32_t source_node_len;
    float x;
    float y;
} ThingActiveDrag;

typedef struct ThingFrameView {
    const uint8_t* bytes_ptr;
    const ThingSpan* outbound_ptr;
    const ThingEffect* effects_ptr;
    const ThingDiagnostic* diagnostics_ptr;
    int64_t next_wake_ms;
    uint32_t bytes_len;
    uint32_t outbound_len;
    uint32_t effects_len;
    uint32_t diagnostics_len;
    uint32_t has_next_wake;
    uint32_t has_clipboard;
    ThingSpan clipboard;
    uint32_t wants_pointer;
    uint32_t wants_wheel;
    uint32_t wants_pointer_handler;
    uint32_t over_surface;
    uint32_t dragging;
    uint32_t drag_over_surface;
    uint32_t wants_keyboard;
    uint32_t cursor_shape;
    uint32_t is_confirming;
    ThingIme ime;
    uint32_t _pad;
} ThingFrameView;

uint32_t thing_ffi_abi_version(void);

int32_t thing_ffi_harfbuzz_version(
    const uint8_t** out_ptr,
    uint32_t* out_len);

/*
 * Returns verbatim HarfBuzz 15.2.0 shader source for GLSL/HLSL/MSL (12 non-empty:
 * Vertex x Shared, Fragment x {Shared, Draw, Paint} x 3 langs; plus 6 empty
 * strings with out_ptr=NULL, out_len=0 for Vertex x {Draw, Paint} x 3 langs).
 * Caller prepends "#define HB_GPU_NO_MSAA\n" on fragment shared.
 * Any lang >= 3 is unsupported and returns THING_ERR_INVALID_ARG.
 */
int32_t thing_ffi_shader_source(
    uint32_t stage,
    uint32_t kind,
    uint32_t lang,
    const uint8_t** out_ptr,
    uint32_t* out_len);

/*
 * Returns the composite Thing 3 UI shader (hbgpu.wgsl or naga 30.0.2 HLSL/MSL/GLSL).
 *
 * Mandatory atlas configuration for `thing_ffi_ui_shader_source`:
 *   REQUIRES `THING_ATLAS_LAYOUT_LINEAR` + `THING_ATLAS_FORMAT_RGBA32I` (`array<vec4<i32>>`,
 *   16 bytes/texel). `THING_ATLAS_FORMAT_RGBA16I` (8 bytes/texel) and `THING_ATLAS_LAYOUT_TEX2D`
 *   are ONLY for custom shaders written against raw `thing_ffi_shader_source`; passing `RGBA16I`
 *   with `thing_ffi_ui_shader_source` will silently misread 8-byte texels as 16-byte `vec4<i32>`
 *   and corrupt output.
 *
 * Mandatory GPU pipeline state for `thing_ffi_ui_shader_source`:
 *   - Primitive topology: TriangleStrip, 4 vertices per instance (`0..4`), zero vertex buffers
 *     (`draw(0..4, first_instance..first_instance + instance_count)`).
 *   - Color/alpha blending: premultiplied alpha (`src = One`, `dst = OneMinusSrcAlpha`, `op = Add`
 *     for both color and alpha).
 *   - Depth/stencil: disabled (painter's order).
 *   - Face culling: None (no backface culling).
 *   - `fs_image` (`img_tex`, used by `THING_BATCH_IMAGE` and `THING_BATCH_BITMAP_GLYPH`):
 *     straight-alpha `RGBA8_UNORM` textures (in-shader sRGB conversion + premultiplication — do NOT
 *     bind `RGBA8_UNORM_SRGB` or premultiplied textures).
 *
 * Backend bindings:
 * - WGSL/HLSL/MSL: unified module containing all 7 entry points (entry_point 0..=7).
 *   HLSL is drop-in SM 5.0 (compiles directly in Unity ShaderLab, DX11 FXC vs_5_0/ps_5_0, and DX12 DXC)
 *   with globals @ b0, cbuffer _NagaConstants { first_vertex, first_instance } @ b1 (set first_instance = batch.start),
 *   img_tex @ t0, img_sampler @ s0, and ByteAddressBuffer storage (clips @ t1, instances @ t2, stops @ t3, hb_gpu_atlas @ t4).
 *   MSL 2.3 binds globals @ buffer(0), clips @ buffer(1), instances @ buffer(2), stops @ buffer(3),
 *   hb_gpu_atlas @ buffer(4), runtime array buffer-sizes @ buffer(5), img_tex @ texture(0), img_sampler @ sampler(0).
 * - GLSL 430: entry_point MUST be THING_UI_SHADER_VS_RECT..THING_UI_SHADER_FS_IMAGE (1..=7; ALL returns
 *   THING_ERR_INVALID_ARG). Renders right-side-up on standard OpenGL Y-up framebuffers (no Y-flip, clipping
 *   interpolated via vertex logical_pos), exposes uniform uint naga_vs_first_instance, and documents
 *   combined sampler2D bindings in header comments.
 */
int32_t thing_ffi_ui_shader_source(
    uint32_t entry_point,
    uint32_t lang,
    const uint8_t** out_ptr,
    uint32_t* out_len);

int32_t thing_host_create(
    const ThingHostConfig* config,
    ThingHost** out_host);

void thing_host_destroy(ThingHost* host);

int32_t thing_host_last_error(
    const ThingHost* host,
    const uint8_t** out_ptr,
    uint32_t* out_len);

int32_t thing_host_register_face(
    ThingHost* host,
    const uint8_t* bytes_ptr,
    uint32_t bytes_len,
    uint32_t face_index,
    uint32_t* out_face_id,
    uint32_t* out_font_id);

/*
 * Registers a bold/italic static font face variant for an existing base_font_id.
 * out_face_id may be NULL if the caller only needs style-resolution registration.
 */
int32_t thing_host_register_font_variant(
    ThingHost* host,
    uint32_t base_font_id,
    uint32_t bold,
    uint32_t italic,
    const uint8_t* bytes_ptr,
    uint32_t bytes_len,
    uint32_t face_index,
    uint32_t* out_face_id);

/*
 * Configures fallback font faces for layout/measurement and multi-face GPU glyph
 * encoding (entries_len == 0 clears the chain).
 * Entries with inherit_axes != 0 MUST set axes_len == 0.
 */
int32_t thing_host_set_font_fallback(
    ThingHost* host,
    const ThingFallbackFont* entries_ptr,
    uint32_t entries_len);

int32_t thing_host_set_theme(
    ThingHost* host,
    const ThingThemeColor* colors_ptr,
    uint32_t colors_len,
    const ThingThemeStyle* styles_ptr,
    uint32_t styles_len,
    float scrollbar);

int32_t thing_host_register_schema(
    ThingHost* host,
    const uint8_t* schema_ptr,
    uint32_t schema_len,
    const ThingStateMember* members_ptr,
    uint32_t members_len);

int32_t thing_host_admit_contract(
    ThingHost* host,
    const uint8_t* provider_ptr,
    uint32_t provider_len,
    const uint8_t* schema_ptr,
    uint32_t schema_len,
    const uint8_t* key_ptr,
    uint32_t key_len,
    const uint8_t* payload_ptr,
    uint32_t payload_len,
    const uint8_t* stored_at_ptr,
    uint32_t stored_at_len);

int32_t thing_host_admit_state(
    ThingHost* host,
    const uint8_t* provider_ptr,
    uint32_t provider_len,
    const uint8_t* schema_ptr,
    uint32_t schema_len,
    const uint8_t* key_ptr,
    uint32_t key_len,
    const uint8_t* payload_ptr,
    uint32_t payload_len);

int32_t thing_host_delete_record(
    ThingHost* host,
    const uint8_t* provider_ptr,
    uint32_t provider_len,
    const uint8_t* schema_ptr,
    uint32_t schema_len,
    const uint8_t* key_ptr,
    uint32_t key_len);

int32_t thing_host_refuse_record(
    ThingHost* host,
    const uint8_t* provider_ptr,
    uint32_t provider_len,
    const uint8_t* schema_ptr,
    uint32_t schema_len,
    const uint8_t* key_ptr,
    uint32_t key_len,
    const uint8_t* detail_ptr,
    uint32_t detail_len);

int32_t thing_host_purge_records(
    ThingHost* host,
    const uint8_t* provider_ptr,
    uint32_t provider_len,
    const uint8_t* schema_ptr,
    uint32_t schema_len);

int32_t thing_host_show_surface(
    ThingHost* host,
    const uint8_t* provider_ptr,
    uint32_t provider_len,
    const uint8_t* key_ptr,
    uint32_t key_len);

int32_t thing_host_clear_surface(ThingHost* host, uint32_t purge_drafts);

int32_t thing_host_clear_focus(ThingHost* host);

int32_t thing_host_reset_store(ThingHost* host);

/*
 * Invalidates/resets the GPU glyph & bitmap atlas after GPU device loss, forcing a full
 * re-upload (`atlas_delta.full_reset != 0`) on the next compiled frame while preserving
 * RecordStore, Core state (drafts, focus, open surfaces, scroll, pending commands),
 * registered fonts, fallback chain, and theme.
 */
int32_t thing_host_reset_atlas(ThingHost* host);

int32_t thing_host_reset_drafts(
    ThingHost* host,
    const uint8_t* surface_ptr,
    uint32_t surface_len,
    uint32_t all_surfaces);

int32_t thing_host_push_input(ThingHost* host, const ThingInput* input);

int32_t thing_host_confirm(ThingHost* host, uint32_t accept, int64_t now_ms);

int32_t thing_host_host_hints_at(
    ThingHost* host,
    float x,
    float y,
    ThingHostHints* out_hints);

int32_t thing_host_wants_wheel_delta(
    const ThingHost* host,
    float x,
    float y,
    float dx,
    float dy,
    uint8_t* out_wants);

int32_t thing_host_would_start_pointer_press(
    const ThingHost* host,
    float x,
    float y,
    uint32_t button,
    uint32_t fresh,
    uint32_t* out_would);

int32_t thing_host_scroll_to(
    ThingHost* host,
    const uint8_t* surface_ptr,
    uint32_t surface_len,
    const uint8_t* node_ptr,
    uint32_t node_len,
    float x,
    float y,
    uint32_t* out_applied);

int32_t thing_host_set_node_transforms(
    ThingHost* host,
    const uint8_t* surface_ptr,
    uint32_t surface_len,
    const ThingNodeTransform* transforms_ptr,
    uint32_t transforms_len);

int32_t thing_host_clear_node_transforms(
    ThingHost* host,
    const uint8_t* surface_ptr,
    uint32_t surface_len,
    uint32_t all_surfaces,
    const ThingStrSlice* node_ids_ptr,
    uint32_t node_ids_len);

int32_t thing_host_confirming(ThingHost* host, ThingConfirming* out_confirming);

int32_t thing_host_active_drag(const ThingHost* host, ThingActiveDrag* out_drag);

int32_t thing_host_resume(
    ThingHost* host,
    const uint8_t* resume_ptr,
    uint32_t resume_len,
    int64_t now_ms);

/*
 * Steps Core::frame (decoupled from GPU atlas backpressure) and returns
 * ThingFrameView valid until the next thing_host_* call on host.
 */
int32_t thing_host_step(
    ThingHost* host,
    int64_t now_ms,
    float viewport_w,
    float viewport_h,
    float scale,
    const ThingFrameView** out_frame);

/*
 * Compiles the last stepped frame's RenderIr via GpuFrameCompiler.
 * frame_id MUST be >= 1 (0 is reserved as the none-completed sentinel);
 * completed_frame_id == 0 means no GPU frame has completed yet.
 * Initial atlas epoch is 1.
 * Even after THING_ERR_COMPILE (e.g. ResetPending / PersistentAtlasFull), callers
 * must advance frame_id on subsequent attempts.
 * out_err may be NULL; prior gpu_frame_view pointers are invalidated on entry.
 */
int32_t thing_host_compile_gpu(
    ThingHost* host,
    uint64_t frame_id,
    uint64_t completed_frame_id,
    const ThingGpuFrameView** out_gpu,
    ThingCompileError* out_err);

#ifdef __cplusplus
}
#endif

#endif /* THING_FFI_H */
