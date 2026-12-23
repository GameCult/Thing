#ifndef THING_HBGPU_H
#define THING_HBGPU_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct ThingHbFace ThingHbFace;
typedef struct ThingHbFont ThingHbFont;
typedef struct ThingHbEncoder ThingHbEncoder;

typedef struct ThingHbAxis {
    uint32_t tag;   /* big-endian OpenType 4-byte tag, e.g. 'wght' */
    float    value; /* finite axis coordinate */
} ThingHbAxis;

typedef struct ThingHbFeature {
    uint32_t tag;
    uint32_t value;
    uint32_t start;
    uint32_t end;   /* UINT32_MAX = HB_FEATURE_GLOBAL_END */
} ThingHbFeature;

typedef struct ThingHbFontMetrics {
    int32_t upem;
    int32_t ascender;    /* OpenType Y-up (> 0) */
    int32_t descender;   /* OpenType Y-up (< 0) */
    int32_t line_gap;    /* >= 0 */
    int32_t cap_height;  /* OS/2 sCapHeight, or fallback from 'H' ink / 0.7 * ascender */
    int32_t x_height;    /* OS/2 sxHeight, or fallback from 'x' ink / 0.5 * ascender */
} ThingHbFontMetrics;

typedef struct ThingHbExtents {
    int32_t min_x;
    int32_t min_y; /* Y-up bottom (y_bearing + height, height <= 0) */
    int32_t max_x; /* x_bearing + width */
    int32_t max_y; /* Y-up top (y_bearing) */
} ThingHbExtents;

typedef struct ThingHbShapedGlyph {
    uint32_t glyph_id;
    uint32_t cluster; /* UTF-8 byte offset */
    int32_t  x_adv;
    int32_t  y_adv;
    int32_t  x_off;
    int32_t  y_off;
} ThingHbShapedGlyph;

enum {
    THING_HB_STAGE_VERTEX   = 0u,
    THING_HB_STAGE_FRAGMENT = 1u
};

enum {
    THING_HB_SHADER_SHARED = 0u,
    THING_HB_SHADER_DRAW   = 1u,
    THING_HB_SHADER_PAINT  = 2u
};

enum {
    THING_HB_LANG_GLSL = 0u,
    THING_HB_LANG_HLSL = 1u,
    THING_HB_LANG_MSL  = 2u
};

enum {
    THING_HB_DIR_LTR = 0u,
    THING_HB_DIR_RTL = 1u
};

enum {
    /* Raw filled outline verbs (caller owns winding/non-overlap; hb-gpu.h:137-143): */
    THING_HB_VERB_MOVE_TO      = 0u, /* args: x, y */
    THING_HB_VERB_LINE_TO      = 1u, /* args: x, y */
    THING_HB_VERB_QUAD_TO      = 2u, /* args: cx, cy, x, y */
    THING_HB_VERB_CUBIC_TO     = 3u, /* args: c1x, c1y, c2x, c2y, x, y */
    THING_HB_VERB_CLOSE        = 4u, /* args: none */
    /* Single tapered segment (hb_draw_line; zero self-overlap): */
    THING_HB_VERB_LINE         = 5u, /* args: x0, y0, w0, x1, y1, w1, square_cap(0/1) */
    /* Analytic opposite-winding non-overlapping contours (Y-up: y = min_y bottom-left;
     * HB_GPU_UNITS_PER_EM = 4 gives vertex coord bound [-8192.0, +8191.75] in 16-bit Q2).
     * stroke_width < 0 or NaN = filled; 0.0 or +/-Inf = error (-1). */
    THING_HB_VERB_RECT         = 6u, /* args: x, y, w, h, stroke_width */
    THING_HB_VERB_CIRCLE       = 7u, /* args: cx, cy, r, stroke_width */
    THING_HB_VERB_ROUNDED_RECT = 8u, /* args: x, y, w, h, r_tl, r_tr, r_br, r_bl, stroke_width */
    THING_HB_VERB_ARC          = 9u  /* args: cx, cy, radius, start_rad, end_rad, stroke_width */
};

typedef struct ThingHbPathCmd {
    uint32_t verb;
    float    args[9]; /* sized for ROUNDED_RECT (9 floats); unused slots zeroed */
} ThingHbPathCmd;

const char* thing_hb_version_string(void);
/* Returns upstream HarfBuzz 15.2.0 shader source verbatim (caller prepends #define HB_GPU_NO_MSAA). */
const char* thing_hb_shader_source(uint32_t stage, uint32_t kind, uint32_t lang);

ThingHbFace* thing_hb_face_create(const uint8_t* data, uint32_t len, uint32_t face_index);
void         thing_hb_face_destroy(ThingHbFace* face);
uint32_t     thing_hb_face_get_upem(const ThingHbFace* face);
uint32_t     thing_hb_face_get_count(const uint8_t* data, uint32_t len);

ThingHbFont* thing_hb_font_create(ThingHbFace* face);
void         thing_hb_font_destroy(ThingHbFont* font);
void         thing_hb_font_set_variations(ThingHbFont* font, const ThingHbAxis* axes, uint32_t count);
void         thing_hb_font_get_metrics(ThingHbFont* font, ThingHbFontMetrics* out_metrics);
uint32_t     thing_hb_font_nominal_glyph(ThingHbFont* font, uint32_t unicode);

uint32_t thing_hb_shape_utf8(
    ThingHbFont*          font,
    const uint8_t*        utf8,
    uint32_t              len,
    uint32_t              direction,
    uint32_t              script_tag,
    const ThingHbFeature* feats,
    uint32_t              n_feats,
    ThingHbShapedGlyph*   out,
    uint32_t              cap);

ThingHbEncoder* thing_hb_encoder_create(void);
void            thing_hb_encoder_destroy(ThingHbEncoder* enc);

/* Returns >= 0 texel count written, or -(needed_texels) if cap_texels too small, or -1 on error.
 * Copies texels out of hb_blob_t into out_rgba16i BEFORE calling hb_gpu_draw_recycle_blob. */
int32_t thing_hb_encode_glyph(
    ThingHbEncoder* enc,
    ThingHbFont*    font,
    uint32_t        glyph_id,
    int16_t*        out_rgba16i,
    uint32_t        cap_texels,
    ThingHbExtents* out_ext);

/* Encodes a glyph via hb_gpu_paint_t (COLRv0/v1 color trees or foreground fallback).
 * Returns >= 0 texel count written, or -(needed_texels) if cap_texels too small, or -1 on error.
 * Copies texels out of hb_blob_t into out_rgba16i BEFORE calling hb_gpu_paint_recycle_blob. */
int32_t thing_hb_encode_paint_glyph(
    ThingHbEncoder* enc,
    ThingHbFont*    font,
    uint32_t        glyph_id,
    uint32_t        palette,
    int16_t*        out_rgba16i,
    uint32_t        cap_texels,
    ThingHbExtents* out_ext);

/* Calls hb_gpu_draw_set_scale(draw, design_upem, design_upem); requires design_upem in 1..=32767.
 * Copies texels out BEFORE calling hb_gpu_draw_recycle_blob. */
int32_t thing_hb_encode_path(
    ThingHbEncoder*       enc,
    uint32_t              design_upem,
    const ThingHbPathCmd* cmds,
    uint32_t              n_cmds,
    int16_t*              out_rgba16i,
    uint32_t              cap_texels,
    ThingHbExtents*       out_ext);

#ifdef __cplusplus
}
#endif

#endif /* THING_HBGPU_H */
