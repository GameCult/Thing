#ifndef THING_FFI_H
#define THING_FFI_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define THING_FFI_ABI_VERSION 1u

/* Status codes returned by extern "C" entry points. */
#define THING_OK 0
#define THING_ERR_NULL (-1)
#define THING_ERR_INVALID_ARG (-2)
#define THING_ERR_INVALID_UTF8 (-3)
#define THING_ERR_INVALID_FONT (-4)
#define THING_ERR_CODEC (-5)
#define THING_ERR_PANIC (-6)
#define THING_ERR_INTERNAL (-7)

/* RenderCommand kinds packed into ThingCmd.kind. */
#define THING_CMD_FILL_RECT 0u
#define THING_CMD_STROKE_RECT 1u
#define THING_CMD_TEXT 2u
#define THING_CMD_IMAGE 3u
#define THING_CMD_CLIP_PUSH 4u
#define THING_CMD_CLIP_POP 5u
#define THING_CMD_POLYLINE 6u
#define THING_CMD_POLYGON 7u
#define THING_CMD_EMBED 8u

/* HostEffect kinds packed into ThingEffect.kind. */
#define THING_EFFECT_OPEN_SURFACE 0u
#define THING_EFFECT_OPEN_EXTERNAL 1u

/* Host cursor shapes reported in ThingFrameView.cursor_shape. */
#define THING_CURSOR_DEFAULT 0u
#define THING_CURSOR_POINTER 1u
#define THING_CURSOR_TEXT 2u
#define THING_CURSOR_EW_RESIZE 3u
#define THING_CURSOR_NS_RESIZE 4u

/* Diagnostic codes (0..=26) matching thing_core::diagnostic::Code. */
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

/* Bitflags for ThingInput.modifiers. */
#define THING_MOD_SHIFT 1u
#define THING_MOD_CTRL 2u
#define THING_MOD_ALT 4u
#define THING_MOD_META 8u

/* Pointer buttons for ThingInput.button. */
#define THING_BUTTON_PRIMARY 0u
#define THING_BUTTON_SECONDARY 1u
#define THING_BUTTON_MIDDLE 2u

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

typedef struct ThingGlyph {
    uint32_t id;
    float x;
    float y;
} ThingGlyph;

typedef struct ThingPoint {
    float x;
    float y;
} ThingPoint;

typedef struct ThingCmd {
    uint32_t kind;
    ThingRgba color;
    float x;
    float y;
    float w;
    float h;
    float radius_or_size;
    float stroke_width;
    uint32_t off1;
    uint32_t len1;
    uint32_t off2;
    uint32_t len2;
} ThingCmd;

typedef struct ThingIme {
    uint32_t active;
    uint32_t multiline;
    float caret_x;
    float caret_y;
    float caret_w;
    float caret_h;
    ThingSpan node;
    ThingSpan text;
    uint32_t window_start;
    uint32_t selection_start;
    uint32_t selection_end;
    uint32_t has_composition;
    uint32_t composition_start;
    uint32_t composition_end;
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
    const uint8_t* text_ptr;
    uint32_t kind;
    uint32_t text_len;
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
    uint32_t cursor_start;
    uint32_t cursor_end;
} ThingInput;

typedef struct ThingThemeColor {
    const uint8_t* name_ptr;
    uint32_t name_len;
    ThingRgba color;
} ThingThemeColor;

typedef struct ThingThemeStyle {
    const uint8_t* name_ptr;
    uint32_t name_len;
    ThingRgba color;
    uint32_t has_font;
    uint32_t font_id;
    float size;
    uint32_t bold;
    uint32_t italic;
    uint32_t underline;
} ThingThemeStyle;

typedef struct ThingStateMember {
    const uint8_t* name_ptr;
    uint32_t name_len;
    uint32_t slot;
} ThingStateMember;

typedef struct ThingFrameView {
    const ThingCmd* commands_ptr;
    const ThingGlyph* glyphs_ptr;
    const ThingPoint* points_ptr;
    const uint8_t* bytes_ptr;
    const ThingSpan* outbound_ptr;
    const ThingEffect* effects_ptr;
    const ThingDiagnostic* diagnostics_ptr;
    int64_t next_wake_ms;
    uint32_t commands_len;
    uint32_t glyphs_len;
    uint32_t points_len;
    uint32_t bytes_len;
    uint32_t outbound_len;
    uint32_t effects_len;
    uint32_t diagnostics_len;
    uint32_t has_next_wake;
    uint32_t has_clipboard;
    ThingSpan clipboard;
    uint32_t wants_pointer;
    uint32_t wants_keyboard;
    uint32_t cursor_shape;
    uint32_t is_confirming;
    uint32_t _pad;
    ThingIme ime;
} ThingFrameView;

uint32_t thing_ffi_abi_version(void);

int32_t thing_host_create(
    const uint8_t* client_ptr,
    uint32_t client_len,
    uint32_t timeout_ms,
    ThingHost** out_host);

void thing_host_destroy(ThingHost* host);

int32_t thing_host_last_error(
    const ThingHost* host,
    const uint8_t** out_ptr,
    uint32_t* out_len);

int32_t thing_host_register_font(
    ThingHost* host,
    const uint8_t* bytes_ptr,
    uint32_t bytes_len,
    float wght,
    float wdth,
    float slnt,
    uint32_t* out_font_id);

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

int32_t thing_host_clear_surface(ThingHost* host);

int32_t thing_host_push_input(ThingHost* host, const ThingInput* input);

int32_t thing_host_confirm(ThingHost* host, uint32_t accept, int64_t now_ms);

int32_t thing_host_confirming(ThingHost* host, ThingConfirming* out_confirming);

int32_t thing_host_resume(
    ThingHost* host,
    const uint8_t* resume_ptr,
    uint32_t resume_len,
    int64_t now_ms);

int32_t thing_host_frame(
    ThingHost* host,
    int64_t now_ms,
    float viewport_w,
    float viewport_h,
    float scale,
    const ThingFrameView** out_frame);

#ifdef __cplusplus
}
#endif

#endif /* THING_FFI_H */
