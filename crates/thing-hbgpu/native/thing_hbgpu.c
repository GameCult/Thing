#include "thing_hbgpu.h"

#include "hb.h"
#include "hb-gpu.h"
#include "hb-ot.h"

#include <limits.h>
#include <math.h>
#include <stdbool.h>
#include <stdlib.h>
#include <string.h>

#define THING_HB_PI 3.14159265358979323846
#define THING_HB_CUBIC_KAPPA 0.5522847498307936f

struct ThingHbFace {
    hb_face_t* face;
};

struct ThingHbFont {
    hb_face_t*   face;
    hb_font_t*   font;
    hb_buffer_t* buf;
};

struct ThingHbEncoder {
    hb_gpu_draw_t*  draw;
    hb_gpu_paint_t* paint;
};

static void fill_extents(const hb_glyph_extents_t* ext, ThingHbExtents* out_ext) {
    if (!out_ext) return;
    out_ext->min_x = ext->x_bearing;
    out_ext->max_y = ext->y_bearing;
    out_ext->max_x = ext->x_bearing + ext->width;
    out_ext->min_y = ext->y_bearing + ext->height;
}

static int32_t copy_and_recycle_draw_blob(
    hb_gpu_draw_t*  draw,
    hb_blob_t*      blob,
    int16_t*        out_rgba16i,
    uint32_t        cap_texels,
    ThingHbExtents* out_ext)
{
    if (!blob) {
        return -1;
    }

    unsigned int byte_len = 0;
    const char* data = hb_blob_get_data(blob, &byte_len);

    if (byte_len == 0) {
        if (out_ext) memset(out_ext, 0, sizeof(*out_ext));
        hb_gpu_draw_recycle_blob(draw, blob);
        return 0;
    }

    if ((byte_len & 7u) != 0u || !data) {
        hb_gpu_draw_recycle_blob(draw, blob);
        return -1;
    }

    uint32_t texels = byte_len >> 3u;
    if (texels > (uint32_t)INT32_MAX) {
        hb_gpu_draw_recycle_blob(draw, blob);
        return -1;
    }

    if (texels > cap_texels || !out_rgba16i) {
        hb_gpu_draw_recycle_blob(draw, blob);
        return -(int32_t)texels;
    }

    memcpy(out_rgba16i, data, byte_len);
    hb_gpu_draw_recycle_blob(draw, blob);
    return (int32_t)texels;
}

static int32_t finalize_draw_blob(
    hb_gpu_draw_t*  draw,
    int16_t*        out_rgba16i,
    uint32_t        cap_texels,
    ThingHbExtents* out_ext)
{
    hb_glyph_extents_t hb_ext;
    memset(&hb_ext, 0, sizeof(hb_ext));

    hb_blob_t* blob = hb_gpu_draw_encode(draw, &hb_ext);
    fill_extents(&hb_ext, out_ext);
    if (!blob) {
        return -1;
    }

    return copy_and_recycle_draw_blob(draw, blob, out_rgba16i, cap_texels, out_ext);
}

static int32_t finalize_paint_blob(
    hb_gpu_paint_t* paint,
    int16_t*        out_rgba16i,
    uint32_t        cap_texels,
    ThingHbExtents* out_ext)
{
    hb_glyph_extents_t hb_ext;
    memset(&hb_ext, 0, sizeof(hb_ext));

    hb_blob_t* blob = hb_gpu_paint_encode(paint, &hb_ext);
    fill_extents(&hb_ext, out_ext);
    if (!blob) {
        return -1;
    }

    unsigned int byte_len = 0;
    const char* data = hb_blob_get_data(blob, &byte_len);

    if (byte_len == 0) {
        if (out_ext) memset(out_ext, 0, sizeof(*out_ext));
        hb_gpu_paint_recycle_blob(paint, blob);
        return 0;
    }

    if ((byte_len & 7u) != 0u || !data) {
        hb_gpu_paint_recycle_blob(paint, blob);
        return -1;
    }

    uint32_t texels = byte_len >> 3u;
    if (texels > (uint32_t)INT32_MAX) {
        hb_gpu_paint_recycle_blob(paint, blob);
        return -1;
    }

    if (texels > cap_texels || !out_rgba16i) {
        hb_gpu_paint_recycle_blob(paint, blob);
        return -(int32_t)texels;
    }

    memcpy(out_rgba16i, data, byte_len);
    hb_gpu_paint_recycle_blob(paint, blob);
    return (int32_t)texels;
}

const char* thing_hb_version_string(void) {
    return hb_version_string();
}

const char* thing_hb_shader_source(uint32_t stage, uint32_t kind, uint32_t lang) {
    hb_gpu_shader_stage_t hb_stage;
    if (stage == THING_HB_STAGE_VERTEX) {
        hb_stage = HB_GPU_SHADER_STAGE_VERTEX;
    } else if (stage == THING_HB_STAGE_FRAGMENT) {
        hb_stage = HB_GPU_SHADER_STAGE_FRAGMENT;
    } else {
        return NULL;
    }

    hb_gpu_shader_lang_t hb_lang;
    if (lang == THING_HB_LANG_GLSL) {
        hb_lang = HB_GPU_SHADER_LANG_GLSL;
    } else if (lang == THING_HB_LANG_HLSL) {
        hb_lang = HB_GPU_SHADER_LANG_HLSL;
    } else if (lang == THING_HB_LANG_MSL) {
        hb_lang = HB_GPU_SHADER_LANG_MSL;
    } else {
        return NULL;
    }

    if (kind == THING_HB_SHADER_SHARED) {
        return hb_gpu_shader_source(hb_stage, hb_lang);
    }
    if (kind == THING_HB_SHADER_DRAW) {
        return hb_gpu_draw_shader_source(hb_stage, hb_lang);
    }
    if (kind == THING_HB_SHADER_PAINT) {
        return hb_gpu_paint_shader_source(hb_stage, hb_lang);
    }
    return NULL;
}

uint32_t thing_hb_face_get_count(const uint8_t* data, uint32_t len) {
    if (!data || len == 0) return 0u;
    hb_blob_t* blob = hb_blob_create((const char*)data, len, HB_MEMORY_MODE_READONLY, NULL, NULL);
    if (!blob) return 0u;
    uint32_t count = hb_face_count(blob);
    hb_blob_destroy(blob);
    return count;
}

ThingHbFace* thing_hb_face_create(const uint8_t* data, uint32_t len, uint32_t face_index) {
    if (!data || len == 0) return NULL;

    hb_blob_t* blob = hb_blob_create((const char*)data, len, HB_MEMORY_MODE_DUPLICATE, NULL, NULL);
    if (!blob || hb_blob_get_length(blob) == 0) {
        if (blob) hb_blob_destroy(blob);
        return NULL;
    }

    uint32_t face_count = hb_face_count(blob);
    if (face_count == 0u || face_index >= face_count) {
        hb_blob_destroy(blob);
        return NULL;
    }

    hb_face_t* face = hb_face_create_or_fail(blob, face_index);
    hb_blob_destroy(blob);
    if (!face) {
        return NULL;
    }

    ThingHbFace* out = (ThingHbFace*)calloc(1, sizeof(ThingHbFace));
    if (!out) {
        hb_face_destroy(face);
        return NULL;
    }
    out->face = face;
    return out;
}

void thing_hb_face_destroy(ThingHbFace* face) {
    if (!face) return;
    if (face->face) hb_face_destroy(face->face);
    free(face);
}

uint32_t thing_hb_face_get_upem(const ThingHbFace* face) {
    if (!face || !face->face) return 0u;
    return hb_face_get_upem(face->face);
}

ThingHbFont* thing_hb_font_create(ThingHbFace* face) {
    if (!face || !face->face) return NULL;

    hb_face_t* hb_face = hb_face_reference(face->face);
    hb_font_t* hb_font = hb_font_create(hb_face);
    hb_buffer_t* buf = hb_buffer_create();
    if (!hb_font || !buf || buf == hb_buffer_get_empty()) {
        if (buf) hb_buffer_destroy(buf);
        if (hb_font) hb_font_destroy(hb_font);
        hb_face_destroy(hb_face);
        return NULL;
    }

    ThingHbFont* out = (ThingHbFont*)calloc(1, sizeof(ThingHbFont));
    if (!out) {
        hb_buffer_destroy(buf);
        hb_font_destroy(hb_font);
        hb_face_destroy(hb_face);
        return NULL;
    }

    out->face = hb_face;
    out->font = hb_font;
    out->buf = buf;
    return out;
}

void thing_hb_font_destroy(ThingHbFont* font) {
    if (!font) return;
    if (font->buf) hb_buffer_destroy(font->buf);
    if (font->font) hb_font_destroy(font->font);
    if (font->face) hb_face_destroy(font->face);
    free(font);
}

void thing_hb_font_set_variations(ThingHbFont* font, const ThingHbAxis* axes, uint32_t count) {
    if (!font || !font->font) return;
    if (count == 0 || !axes) {
        hb_font_set_variations(font->font, NULL, 0);
        return;
    }

    hb_variation_t stack_vars[16];
    hb_variation_t* vars = stack_vars;
    if (count > 16u) {
        vars = (hb_variation_t*)malloc((size_t)count * sizeof(hb_variation_t));
        if (!vars) return;
    }
    for (uint32_t i = 0; i < count; i++) {
        vars[i].tag = (hb_tag_t)axes[i].tag;
        vars[i].value = axes[i].value;
    }
    hb_font_set_variations(font->font, vars, count);
    if (vars != stack_vars) {
        free(vars);
    }
}

void thing_hb_font_get_metrics(ThingHbFont* font, ThingHbFontMetrics* out_metrics) {
    if (!font || !font->font || !font->face || !out_metrics) return;

    memset(out_metrics, 0, sizeof(*out_metrics));

    hb_font_extents_t fe;
    memset(&fe, 0, sizeof(fe));
    hb_font_get_h_extents(font->font, &fe);

    out_metrics->upem = (int32_t)hb_face_get_upem(font->face);
    out_metrics->ascender = fe.ascender;
    out_metrics->descender = fe.descender;
    out_metrics->line_gap = fe.line_gap >= 0 ? fe.line_gap : 0;

    hb_position_t cap_h = 0;
    if (hb_ot_metrics_get_position(font->font, HB_OT_METRICS_TAG_CAP_HEIGHT, &cap_h) && cap_h > 0) {
        out_metrics->cap_height = cap_h;
    } else {
        hb_codepoint_t gid = 0;
        hb_glyph_extents_t ext;
        if (hb_font_get_nominal_glyph(font->font, (hb_codepoint_t)'H', &gid) &&
            hb_font_get_glyph_extents(font->font, gid, &ext) &&
            ext.y_bearing > 0) {
            out_metrics->cap_height = ext.y_bearing;
        } else {
            out_metrics->cap_height = (int32_t)lround(0.7 * (double)fe.ascender);
        }
    }

    hb_position_t x_h = 0;
    if (hb_ot_metrics_get_position(font->font, HB_OT_METRICS_TAG_X_HEIGHT, &x_h) && x_h > 0) {
        out_metrics->x_height = x_h;
    } else {
        hb_codepoint_t gid = 0;
        hb_glyph_extents_t ext;
        if (hb_font_get_nominal_glyph(font->font, (hb_codepoint_t)'x', &gid) &&
            hb_font_get_glyph_extents(font->font, gid, &ext) &&
            ext.y_bearing > 0) {
            out_metrics->x_height = ext.y_bearing;
        } else {
            out_metrics->x_height = (int32_t)lround(0.5 * (double)fe.ascender);
        }
    }
}

uint32_t thing_hb_font_nominal_glyph(ThingHbFont* font, uint32_t unicode) {
    if (!font || !font->font) return 0u;
    hb_codepoint_t gid = 0u;
    if (!hb_font_get_nominal_glyph(font->font, (hb_codepoint_t)unicode, &gid)) {
        return 0u;
    }
    return (uint32_t)gid;
}

uint32_t thing_hb_shape_utf8(
    ThingHbFont*          font,
    const uint8_t*        utf8,
    uint32_t              len,
    uint32_t              direction,
    uint32_t              script_tag,
    const ThingHbFeature* feats,
    uint32_t              n_feats,
    ThingHbShapedGlyph*   out,
    uint32_t              cap)
{
    if (!font || !font->font || !font->buf) return 0u;
    if (len == 0u || !utf8 || len > (uint32_t)INT_MAX) return 0u;

    hb_buffer_clear_contents(font->buf);
    hb_buffer_add_utf8(font->buf, (const char*)utf8, (int)len, 0, (int)len);

    if (direction == THING_HB_DIR_RTL) {
        hb_buffer_set_direction(font->buf, HB_DIRECTION_RTL);
    } else {
        hb_buffer_set_direction(font->buf, HB_DIRECTION_LTR);
    }

    if (script_tag != 0u) {
        hb_script_t script = hb_script_from_iso15924_tag((hb_tag_t)script_tag);
        if (script != HB_SCRIPT_INVALID) {
            hb_buffer_set_script(font->buf, script);
        }
    }

    hb_buffer_guess_segment_properties(font->buf);

    hb_feature_t stack_feats[32];
    hb_feature_t* hb_feats = NULL;
    if (n_feats > 0u && feats) {
        hb_feats = (n_feats <= 32u)
            ? stack_feats
            : (hb_feature_t*)malloc((size_t)n_feats * sizeof(hb_feature_t));
        if (!hb_feats) return 0u;
        for (uint32_t i = 0; i < n_feats; i++) {
            hb_feats[i].tag   = (hb_tag_t)feats[i].tag;
            hb_feats[i].value = feats[i].value;
            hb_feats[i].start = feats[i].start;
            hb_feats[i].end   = feats[i].end;
        }
    }

    hb_shape(font->font, font->buf, hb_feats, (n_feats > 0u && feats) ? n_feats : 0u);

    if (hb_feats && hb_feats != stack_feats) {
        free(hb_feats);
    }

    unsigned int count = 0;
    const hb_glyph_info_t* infos = hb_buffer_get_glyph_infos(font->buf, &count);
    const hb_glyph_position_t* pos = hb_buffer_get_glyph_positions(font->buf, &count);

    if (out && cap > 0u) {
        uint32_t to_copy = count < cap ? count : cap;
        for (uint32_t i = 0; i < to_copy; i++) {
            out[i].glyph_id = infos[i].codepoint;
            out[i].cluster  = infos[i].cluster;
            out[i].x_adv    = pos[i].x_advance;
            out[i].y_adv    = pos[i].y_advance;
            out[i].x_off    = pos[i].x_offset;
            out[i].y_off    = pos[i].y_offset;
        }
    }

    return count;
}

ThingHbEncoder* thing_hb_encoder_create(void) {
    hb_gpu_draw_t* draw = hb_gpu_draw_create_or_fail();
    hb_gpu_paint_t* paint = hb_gpu_paint_create_or_fail();
    if (!draw || !paint) {
        if (paint) hb_gpu_paint_destroy(paint);
        if (draw) hb_gpu_draw_destroy(draw);
        return NULL;
    }

    ThingHbEncoder* enc = (ThingHbEncoder*)calloc(1, sizeof(ThingHbEncoder));
    if (!enc) {
        hb_gpu_paint_destroy(paint);
        hb_gpu_draw_destroy(draw);
        return NULL;
    }

    enc->draw = draw;
    enc->paint = paint;
    return enc;
}

void thing_hb_encoder_destroy(ThingHbEncoder* enc) {
    if (!enc) return;
    if (enc->paint) hb_gpu_paint_destroy(enc->paint);
    if (enc->draw) hb_gpu_draw_destroy(enc->draw);
    free(enc);
}

int32_t thing_hb_encode_glyph(
    ThingHbEncoder* enc,
    ThingHbFont*    font,
    uint32_t        glyph_id,
    int16_t*        out_rgba16i,
    uint32_t        cap_texels,
    ThingHbExtents* out_ext)
{
    if (!enc || !enc->draw || !font || !font->font) return -1;

    hb_gpu_draw_clear(enc->draw);
    hb_gpu_draw_glyph(enc->draw, font->font, glyph_id);
    return finalize_draw_blob(enc->draw, out_rgba16i, cap_texels, out_ext);
}

int32_t thing_hb_encode_paint_glyph(
    ThingHbEncoder* enc,
    ThingHbFont*    font,
    uint32_t        glyph_id,
    uint32_t        palette,
    int16_t*        out_rgba16i,
    uint32_t        cap_texels,
    ThingHbExtents* out_ext)
{
    if (!enc || !enc->paint || !font || !font->font) return -1;

    hb_gpu_paint_clear(enc->paint);
    hb_gpu_paint_set_palette(enc->paint, palette);
    hb_gpu_paint_glyph(enc->paint, font->font, glyph_id);
    return finalize_paint_blob(enc->paint, out_rgba16i, cap_texels, out_ext);
}

static bool all_finite(const float* vals, uint32_t n) {
    for (uint32_t i = 0; i < n; i++) {
        if (!isfinite(vals[i])) return false;
    }
    return true;
}

/* Validates stroke_width for RECT/CIRCLE/ROUNDED_RECT:
 * - NaN or finite < 0 -> filled (sets *out_filled = true, *out_sw = NAN)
 * - 0.0 or +/-Inf -> returns false (error)
 * - finite > 0 -> stroked (sets *out_filled = false, *out_sw = sw)
 */
static bool normalize_fill_or_stroke(float sw, bool* out_filled, float* out_sw) {
    if (isnan(sw)) {
        *out_filled = true;
        *out_sw = NAN;
        return true;
    }
    if (!isfinite(sw) || sw == 0.0f) {
        return false;
    }
    if (sw < 0.0f) {
        *out_filled = true;
        *out_sw = NAN;
        return true;
    }
    *out_filled = false;
    *out_sw = sw;
    return true;
}

static void clamp_css_radii(float w, float h, float r[4]) {
    /* r = [tl, tr, br, bl] */
    for (int i = 0; i < 4; i++) {
        if (r[i] < 0.0f) r[i] = 0.0f;
    }
    float f = 1.0f;
    float s_top    = r[0] + r[1];
    float s_right  = r[1] + r[2];
    float s_bottom = r[3] + r[2];
    float s_left   = r[0] + r[3];
    if (s_top    > 0.0f) f = fminf(f, w / s_top);
    if (s_right  > 0.0f) f = fminf(f, h / s_right);
    if (s_bottom > 0.0f) f = fminf(f, w / s_bottom);
    if (s_left   > 0.0f) f = fminf(f, h / s_left);
    if (f < 1.0f) {
        for (int i = 0; i < 4; i++) {
            r[i] *= f;
        }
    }
}

static void emit_rounded_rect_contour(
    hb_draw_funcs_t* dfuncs,
    void*            draw_data,
    hb_draw_state_t* st,
    float            x,
    float            y,
    float            w,
    float            h,
    const float      r[4], /* [tl, tr, br, bl] */
    bool             ccw)
{
    const float k = THING_HB_CUBIC_KAPPA;
    float r_tl = r[0], r_tr = r[1], r_br = r[2], r_bl = r[3];

    if (ccw) {
        hb_draw_move_to(dfuncs, draw_data, st, x + r_bl, y);
        hb_draw_line_to(dfuncs, draw_data, st, x + w - r_br, y);
        if (r_br > 0.0f) {
            float ck = r_br * k;
            hb_draw_cubic_to(dfuncs, draw_data, st,
                x + w - r_br + ck, y,
                x + w, y + r_br - ck,
                x + w, y + r_br);
        }
        hb_draw_line_to(dfuncs, draw_data, st, x + w, y + h - r_tr);
        if (r_tr > 0.0f) {
            float ck = r_tr * k;
            hb_draw_cubic_to(dfuncs, draw_data, st,
                x + w, y + h - r_tr + ck,
                x + w - r_tr + ck, y + h,
                x + w - r_tr, y + h);
        }
        hb_draw_line_to(dfuncs, draw_data, st, x + r_tl, y + h);
        if (r_tl > 0.0f) {
            float ck = r_tl * k;
            hb_draw_cubic_to(dfuncs, draw_data, st,
                x + r_tl - ck, y + h,
                x, y + h - r_tl + ck,
                x, y + h - r_tl);
        }
        hb_draw_line_to(dfuncs, draw_data, st, x, y + r_bl);
        if (r_bl > 0.0f) {
            float ck = r_bl * k;
            hb_draw_cubic_to(dfuncs, draw_data, st,
                x, y + r_bl - ck,
                x + r_bl - ck, y,
                x + r_bl, y);
        }
        hb_draw_close_path(dfuncs, draw_data, st);
    } else {
        /* CW hole contour */
        hb_draw_move_to(dfuncs, draw_data, st, x + r_bl, y);
        if (r_bl > 0.0f) {
            float ck = r_bl * k;
            hb_draw_cubic_to(dfuncs, draw_data, st,
                x + r_bl - ck, y,
                x, y + r_bl - ck,
                x, y + r_bl);
        }
        hb_draw_line_to(dfuncs, draw_data, st, x, y + h - r_tl);
        if (r_tl > 0.0f) {
            float ck = r_tl * k;
            hb_draw_cubic_to(dfuncs, draw_data, st,
                x, y + h - r_tl + ck,
                x + r_tl - ck, y + h,
                x + r_tl, y + h);
        }
        hb_draw_line_to(dfuncs, draw_data, st, x + w - r_tr, y + h);
        if (r_tr > 0.0f) {
            float ck = r_tr * k;
            hb_draw_cubic_to(dfuncs, draw_data, st,
                x + w - r_tr + ck, y + h,
                x + w, y + h - r_tr + ck,
                x + w, y + h - r_tr);
        }
        hb_draw_line_to(dfuncs, draw_data, st, x + w, y + r_br);
        if (r_br > 0.0f) {
            float ck = r_br * k;
            hb_draw_cubic_to(dfuncs, draw_data, st,
                x + w, y + r_br - ck,
                x + w - r_br + ck, y,
                x + w - r_br, y);
        }
        hb_draw_line_to(dfuncs, draw_data, st, x + r_bl, y);
        hb_draw_close_path(dfuncs, draw_data, st);
    }
}

static void emit_arc_segments(
    hb_draw_funcs_t* dfuncs,
    void*            draw_data,
    hb_draw_state_t* st,
    double           cx,
    double           cy,
    double           radius,
    double           a0,
    double           a1,
    bool             ccw)
{
    double sweep = a1 - a0;
    int n_segs = (int)ceil(sweep / (THING_HB_PI * 0.5));
    if (n_segs < 1) n_segs = 1;
    if (n_segs > 4) n_segs = 4;

    double step = (ccw ? sweep : -sweep) / (double)n_segs;
    double half_abs = fabs(step) * 0.25;
    double alpha = (4.0 / 3.0) * tan(half_abs);
    double dir_sign = ccw ? 1.0 : -1.0;

    for (int i = 0; i < n_segs; i++) {
        double t0 = (ccw ? a0 : a1) + (double)i * step;
        double t1 = t0 + step;

        double cos0 = cos(t0), sin0 = sin(t0);
        double cos1 = cos(t1), sin1 = sin(t1);

        double p0x = cx + radius * cos0;
        double p0y = cy + radius * sin0;
        double p3x = cx + radius * cos1;
        double p3y = cy + radius * sin1;

        double p1x = p0x - dir_sign * alpha * radius * sin0;
        double p1y = p0y + dir_sign * alpha * radius * cos0;
        double p2x = p3x + dir_sign * alpha * radius * sin1;
        double p2y = p3y - dir_sign * alpha * radius * cos1;

        hb_draw_cubic_to(dfuncs, draw_data, st,
            (float)p1x, (float)p1y,
            (float)p2x, (float)p2y,
            (float)p3x, (float)p3y);
    }
}

int32_t thing_hb_encode_path(
    ThingHbEncoder*       enc,
    uint32_t              design_upem,
    const ThingHbPathCmd* cmds,
    uint32_t              n_cmds,
    int16_t*              out_rgba16i,
    uint32_t              cap_texels,
    ThingHbExtents*       out_ext)
{
    if (!enc || !enc->draw) return -1;
    if (design_upem == 0u || design_upem > 32767u) return -1;
    if (!cmds || n_cmds == 0u) return -1;

    hb_gpu_draw_clear(enc->draw);
    hb_gpu_draw_set_scale(enc->draw, (int)design_upem, (int)design_upem);

    hb_draw_funcs_t* dfuncs = hb_gpu_draw_get_funcs(enc->draw);
    hb_draw_state_t st = HB_DRAW_STATE_DEFAULT;

    for (uint32_t i = 0; i < n_cmds; i++) {
        const ThingHbPathCmd* c = &cmds[i];
        switch (c->verb) {
            case THING_HB_VERB_MOVE_TO:
                if (!all_finite(c->args, 2)) { hb_gpu_draw_clear(enc->draw); return -1; }
                hb_draw_move_to(dfuncs, enc->draw, &st, c->args[0], c->args[1]);
                break;

            case THING_HB_VERB_LINE_TO:
                if (!all_finite(c->args, 2)) { hb_gpu_draw_clear(enc->draw); return -1; }
                hb_draw_line_to(dfuncs, enc->draw, &st, c->args[0], c->args[1]);
                break;

            case THING_HB_VERB_QUAD_TO:
                if (!all_finite(c->args, 4)) { hb_gpu_draw_clear(enc->draw); return -1; }
                hb_draw_quadratic_to(dfuncs, enc->draw, &st,
                    c->args[0], c->args[1], c->args[2], c->args[3]);
                break;

            case THING_HB_VERB_CUBIC_TO:
                if (!all_finite(c->args, 6)) { hb_gpu_draw_clear(enc->draw); return -1; }
                hb_draw_cubic_to(dfuncs, enc->draw, &st,
                    c->args[0], c->args[1], c->args[2], c->args[3], c->args[4], c->args[5]);
                break;

            case THING_HB_VERB_CLOSE:
                hb_draw_close_path(dfuncs, enc->draw, &st);
                break;

            case THING_HB_VERB_LINE: {
                float w0 = c->args[2];
                float w1 = c->args[5];
                if (!isfinite(c->args[0]) || !isfinite(c->args[1]) ||
                    !isfinite(c->args[3]) || !isfinite(c->args[4]) ||
                    !isfinite(w0) || w0 < 0.0f ||
                    (!isnan(w1) && (!isfinite(w1) || w1 < 0.0f)) ||
                    !isfinite(c->args[6])) {
                    hb_gpu_draw_clear(enc->draw);
                    return -1;
                }
                hb_draw_line(dfuncs, enc->draw, &st,
                    c->args[0], c->args[1], w0,
                    c->args[3], c->args[4], w1,
                    c->args[6] >= 0.5f ? HB_DRAW_LINE_CAP_SQUARE : HB_DRAW_LINE_CAP_BUTT);
                break;
            }

            case THING_HB_VERB_RECT: {
                if (!all_finite(c->args, 4)) { hb_gpu_draw_clear(enc->draw); return -1; }
                bool filled = false;
                float sw = 0.0f;
                if (!normalize_fill_or_stroke(c->args[4], &filled, &sw)) {
                    hb_gpu_draw_clear(enc->draw);
                    return -1;
                }
                float x = c->args[0];
                float y = c->args[1];
                float w = c->args[2];
                float h = c->args[3];
                if (w < 0.0f) { x += w; w = -w; }
                if (h < 0.0f) { y += h; h = -h; }
                hb_draw_rectangle(dfuncs, enc->draw, &st,
                    x, y, w, h,
                    filled ? NAN : sw);
                break;
            }

            case THING_HB_VERB_CIRCLE: {
                if (!all_finite(c->args, 3) || c->args[2] <= 0.0f) {
                    hb_gpu_draw_clear(enc->draw);
                    return -1;
                }
                bool filled = false;
                float sw = 0.0f;
                if (!normalize_fill_or_stroke(c->args[3], &filled, &sw)) {
                    hb_gpu_draw_clear(enc->draw);
                    return -1;
                }
                hb_draw_circle(dfuncs, enc->draw, &st,
                    c->args[0], c->args[1], c->args[2],
                    filled ? NAN : sw);
                break;
            }

            case THING_HB_VERB_ROUNDED_RECT: {
                if (!all_finite(c->args, 8)) { hb_gpu_draw_clear(enc->draw); return -1; }
                bool filled = false;
                float sw = 0.0f;
                if (!normalize_fill_or_stroke(c->args[8], &filled, &sw)) {
                    hb_gpu_draw_clear(enc->draw);
                    return -1;
                }
                float x = c->args[0];
                float y = c->args[1];
                float w = c->args[2];
                float h = c->args[3];
                if (w < 0.0f) { x += w; w = -w; }
                if (h < 0.0f) { y += h; h = -h; }

                float r[4] = { c->args[4], c->args[5], c->args[6], c->args[7] };
                clamp_css_radii(w, h, r);

                if (filled) {
                    if (w == 0.0f || h == 0.0f) break;
                    emit_rounded_rect_contour(dfuncs, enc->draw, &st, x, y, w, h, r, true);
                } else {
                    float s = 0.5f * sw;
                    float ow = w + sw;
                    float oh = h + sw;
                    float r_out[4] = {
                        r[0] > 0.0f ? r[0] + s : 0.0f,
                        r[1] > 0.0f ? r[1] + s : 0.0f,
                        r[2] > 0.0f ? r[2] + s : 0.0f,
                        r[3] > 0.0f ? r[3] + s : 0.0f
                    };
                    clamp_css_radii(ow, oh, r_out);
                    emit_rounded_rect_contour(dfuncs, enc->draw, &st, x - s, y - s, ow, oh, r_out, true);

                    float iw = w - sw;
                    float ih = h - sw;
                    if (iw > 0.0f && ih > 0.0f) {
                        float r_in[4] = {
                            fmaxf(0.0f, r[0] - s),
                            fmaxf(0.0f, r[1] - s),
                            fmaxf(0.0f, r[2] - s),
                            fmaxf(0.0f, r[3] - s)
                        };
                        clamp_css_radii(iw, ih, r_in);
                        emit_rounded_rect_contour(dfuncs, enc->draw, &st, x + s, y + s, iw, ih, r_in, false);
                    }
                }
                break;
            }

            case THING_HB_VERB_ARC: {
                if (!all_finite(c->args, 6)) { hb_gpu_draw_clear(enc->draw); return -1; }
                float cx = c->args[0];
                float cy = c->args[1];
                float radius = c->args[2];
                float start_rad = c->args[3];
                float end_rad = c->args[4];
                float sw = c->args[5];
                if (radius <= 0.0f || sw <= 0.0f) {
                    hb_gpu_draw_clear(enc->draw);
                    return -1;
                }

                double sweep = (double)end_rad - (double)start_rad;
                double abs_sweep = fabs(sweep);
                if (abs_sweep == 0.0) {
                    break;
                }

                float s = 0.5f * sw;
                float r_out = radius + s;
                float r_in = radius - s;

                if (abs_sweep >= 2.0 * THING_HB_PI) {
                    if (r_in <= 0.0f) {
                        hb_draw_circle(dfuncs, enc->draw, &st, cx, cy, r_out, NAN);
                    } else {
                        /* Full ring: outer CCW circle + inner CW circle */
                        hb_draw_move_to(dfuncs, enc->draw, &st, cx + r_out, cy);
                        emit_arc_segments(dfuncs, enc->draw, &st, cx, cy, r_out, 0.0, 2.0 * THING_HB_PI, true);
                        hb_draw_close_path(dfuncs, enc->draw, &st);

                        hb_draw_move_to(dfuncs, enc->draw, &st, cx + r_in, cy);
                        emit_arc_segments(dfuncs, enc->draw, &st, cx, cy, r_in, 0.0, 2.0 * THING_HB_PI, false);
                        hb_draw_close_path(dfuncs, enc->draw, &st);
                    }
                    break;
                }

                double a0 = (double)start_rad;
                double a1 = (double)end_rad;
                if (sweep < 0.0) {
                    double tmp = a0;
                    a0 = a1;
                    a1 = tmp;
                }

                if (r_in <= 0.0f) {
                    /* Filled sector */
                    double sx = (double)cx + (double)r_out * cos(a0);
                    double sy = (double)cy + (double)r_out * sin(a0);
                    hb_draw_move_to(dfuncs, enc->draw, &st, cx, cy);
                    hb_draw_line_to(dfuncs, enc->draw, &st, (float)sx, (float)sy);
                    emit_arc_segments(dfuncs, enc->draw, &st, cx, cy, r_out, a0, a1, true);
                    hb_draw_close_path(dfuncs, enc->draw, &st);
                } else {
                    /* Single simple CCW annular arc */
                    double ox0 = (double)cx + (double)r_out * cos(a0);
                    double oy0 = (double)cy + (double)r_out * sin(a0);
                    double ix1 = (double)cx + (double)r_in * cos(a1);
                    double iy1 = (double)cy + (double)r_in * sin(a1);
                    hb_draw_move_to(dfuncs, enc->draw, &st, (float)ox0, (float)oy0);
                    emit_arc_segments(dfuncs, enc->draw, &st, cx, cy, r_out, a0, a1, true);
                    hb_draw_line_to(dfuncs, enc->draw, &st, (float)ix1, (float)iy1);
                    emit_arc_segments(dfuncs, enc->draw, &st, cx, cy, r_in, a0, a1, false);
                    hb_draw_close_path(dfuncs, enc->draw, &st);
                }
                break;
            }

            default:
                hb_gpu_draw_clear(enc->draw);
                return -1;
        }
    }

    return finalize_draw_blob(enc->draw, out_rgba16i, cap_texels, out_ext);
}
