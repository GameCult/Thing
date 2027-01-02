use std::mem::{align_of, offset_of, size_of};
use std::path::PathBuf;
use std::process::Command;
use std::ptr;
use std::slice;

use cultcache_rs::DatabaseEntry;
use thing_contract::{
    AssetCatalog, AssetEntry, Bind, Border, BoxNode, BoxStyle, ColorVal, CommandDecl,
    CommandIdRef, CommandInvocation, CommandRef, CommandResult, ContentAlign, CornerRadii,
    CursorIcon, DropShadow, Effect, EmbedNode, FillPaint, Gradient, GradientKind, GradientStop,
    ImageFit, ImageNode, InputKind, InsetVal, InteractionStyles, ItemAlign, LinearGradient,
    LiteralOptions, Node, OpenExternalEffect, OpenSurfaceEffect, OptionList, Overflow, Paint,
    PathCircle, PathNode, PathOp, PlotMark, PlotNode, Rgba, Role, SelectNode, SelectOption, Seq,
    Size2, StateRef, StateSource, StrokeCap, StrokeJoin, StrokeStyle, SurfaceDocument,
    TextInputNode, TextNode,
};
use thing_ffi::*;
use thing_testkit::build::*;
use thing_testkit::store::{PINNED_CLOCK, payload};

const PROVIDER: &str = "provider.ffi";
const STATE_SCHEMA: &str = "gamecult.thing.test.ffi_state.v1";

fn font_bytes(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../Resources/Fonts").join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn header_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("include/thing_ffi.h")
}

fn default_atlas_cfg() -> ThingAtlasConfig {
    ThingAtlasConfig {
        total_texels: 65536,
        persistent_texels: 49152,
        reset_watermark_texels: 40960,
        layout: THING_ATLAS_LAYOUT_LINEAR,
        tex2d_width: 0,
        texel_format: THING_ATLAS_FORMAT_RGBA32I,
    }
}

fn host_cfg(client: &str, timeout_ms: u32, atlas: ThingAtlasConfig) -> ThingHostConfig {
    ThingHostConfig {
        client_ptr: if client.is_empty() { ptr::null() } else { client.as_ptr() },
        client_len: client.len() as u32,
        timeout_ms,
        atlas,
        text_change_debounce_ms: 0,
        stream_timeout_ms: 0,
    }
}

unsafe fn host_err(host: *const ThingHost) -> String {
    let mut ptr = ptr::null();
    let mut len = 0u32;
    let rc = unsafe { thing_host_last_error(host, &mut ptr, &mut len) };
    assert_eq!(rc, THING_OK);
    if len == 0 {
        assert!(ptr.is_null());
        return String::new();
    }
    let bytes = unsafe { slice::from_raw_parts(ptr, len as usize) };
    std::str::from_utf8(bytes).unwrap().to_string()
}

unsafe fn span_str(view: &ThingFrameView, span: ThingSpan) -> &str {
    if span.len == 0 {
        return "";
    }
    let bytes = unsafe { slice::from_raw_parts(view.bytes_ptr.add(span.off as usize), span.len as usize) };
    std::str::from_utf8(bytes).unwrap()
}

unsafe fn span_bytes(view: &ThingFrameView, span: ThingSpan) -> &[u8] {
    if span.len == 0 {
        return &[];
    }
    unsafe { slice::from_raw_parts(view.bytes_ptr.add(span.off as usize), span.len as usize) }
}

unsafe fn gpu_span_str(view: &ThingGpuFrameView, span: ThingSpan) -> &str {
    if span.len == 0 {
        return "";
    }
    let bytes = unsafe { slice::from_raw_parts(view.strings_ptr.add(span.off as usize), span.len as usize) };
    std::str::from_utf8(bytes).unwrap()
}

fn make_input(kind: u32) -> ThingInput {
    ThingInput { kind, ..ThingInput::default() }
}

fn tag_u32(bytes: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*bytes)
}

fn resolve_on_path_in(name: &str, path_var: &std::ffi::OsStr) -> Option<PathBuf> {
    let sep = if cfg!(windows) { ';' } else { ':' };
    let path_str = path_var.to_string_lossy();
    for raw_dir in path_str.split(sep) {
        let dir_str = raw_dir.trim().trim_matches('"');
        if dir_str.is_empty() {
            continue;
        }
        let cand = std::path::Path::new(dir_str).join(name);
        if cand.is_file() {
            return Some(cand);
        }
        if cfg!(windows) && std::path::Path::new(name).extension().is_none() {
            let with_exe = std::path::Path::new(dir_str).join(format!("{name}.exe"));
            if with_exe.is_file() {
                return Some(with_exe);
            }
        }
    }
    None
}

fn resolve_on_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    resolve_on_path_in(name, &path_var)
}

fn resolve_cc_candidate_in(cc: &str, path_var: Option<&std::ffi::OsStr>) -> PathBuf {
    let trimmed = cc.trim();
    let path = PathBuf::from(trimmed);
    let mut comps = path.components();
    let is_bare_normal = comps
        .next()
        .is_some_and(|c| matches!(c, std::path::Component::Normal(_)))
        && comps.next().is_none();
    if is_bare_normal
        && let Some(pv) = path_var
        && let Some(found) = resolve_on_path_in(trimmed, pv)
    {
        return found;
    }
    path
}

#[test]
fn abi_layout_and_c99_header_parity() {
    assert_eq!(thing_ffi_abi_version(), 7);
    assert_eq!(THING_OK, 0);
    assert_eq!(THING_ERR_NULL, -1);
    assert_eq!(THING_ERR_INVALID_ARG, -2);
    assert_eq!(THING_ERR_INVALID_UTF8, -3);
    assert_eq!(THING_ERR_INVALID_FONT, -4);
    assert_eq!(THING_ERR_CODEC, -5);
    assert_eq!(THING_ERR_PANIC, -6);
    assert_eq!(THING_ERR_INTERNAL, -7);
    assert_eq!(THING_ERR_COMPILE, -8);
    assert_eq!(THING_ERR_NO_FRAME, -9);

    assert_eq!(THING_SHADER_STAGE_VERTEX, 0);
    assert_eq!(THING_SHADER_STAGE_FRAGMENT, 1);
    assert_eq!(THING_SHADER_KIND_SHARED, 0);
    assert_eq!(THING_SHADER_KIND_DRAW, 1);
    assert_eq!(THING_SHADER_KIND_PAINT, 2);
    assert_eq!(THING_SHADER_LANG_GLSL, 0);
    assert_eq!(THING_SHADER_LANG_HLSL, 1);
    assert_eq!(THING_SHADER_LANG_MSL, 2);
    assert_eq!(THING_SHADER_LANG_WGSL, 3);

    assert_eq!(THING_UI_SHADER_ALL, 0);
    assert_eq!(THING_UI_SHADER_VS_RECT, 1);
    assert_eq!(THING_UI_SHADER_FS_RECT, 2);
    assert_eq!(THING_UI_SHADER_VS_HBGPU, 3);
    assert_eq!(THING_UI_SHADER_FS_HBGPU_DRAW, 4);
    assert_eq!(THING_UI_SHADER_FS_HBGPU_PAINT, 5);
    assert_eq!(THING_UI_SHADER_VS_IMAGE, 6);
    assert_eq!(THING_UI_SHADER_FS_IMAGE, 7);

    assert_eq!(THING_ATLAS_LAYOUT_LINEAR, 0);
    assert_eq!(THING_ATLAS_LAYOUT_TEX2D, 1);
    assert_eq!(THING_ATLAS_FORMAT_RGBA16I, 0);
    assert_eq!(THING_ATLAS_FORMAT_RGBA32I, 1);

    assert_eq!(THING_BATCH_SOLID_RECT, 0);
    assert_eq!(THING_BATCH_GRADIENT_RECT, 1);
    assert_eq!(THING_BATCH_HBGPU_DRAW, 2);
    assert_eq!(THING_BATCH_HBGPU_PAINT, 3);
    assert_eq!(THING_BATCH_IMAGE, 4);
    assert_eq!(THING_BATCH_EMBED, 5);
    assert_eq!(THING_BATCH_BITMAP_GLYPH, 6);

    assert_eq!(THING_GPU_INSTANCE_FLAG_SHADOW, 1);
    assert_eq!(THING_GPU_INSTANCE_FLAG_RADIAL_GRADIENT, 2);
    assert_eq!(THING_GPU_INSTANCE_FLAG_FAUX_BOLD, 4);

    assert_eq!(THING_TRANSFORM_HAS_TRANSLATE, 1);
    assert_eq!(THING_TRANSFORM_HAS_Z_ORDER, 2);
    assert_eq!(THING_TRANSFORM_HAS_VISIBLE, 4);
    assert_eq!(THING_TRANSFORM_HAS_ROTATION, 8);
    assert_eq!(THING_TRANSFORM_HAS_SCALE, 16);

    assert_eq!(THING_COMPILE_ERR_NONE, 0);
    assert_eq!(THING_COMPILE_ERR_INVALID_IR, 1);
    assert_eq!(THING_COMPILE_ERR_UNSUPPORTED_STROKED, 2);
    assert_eq!(THING_COMPILE_ERR_UNSUPPORTED_CELLS, 3);
    assert_eq!(THING_COMPILE_ERR_UNKNOWN_FONT, 4);
    assert_eq!(THING_COMPILE_ERR_INVALID_GEOMETRY, 5);
    assert_eq!(THING_COMPILE_ERR_FONT, 6);
    assert_eq!(THING_COMPILE_ERR_ATLAS_CONFIG, 7);
    assert_eq!(THING_COMPILE_ERR_FRAME_NOT_STARTED, 8);
    assert_eq!(THING_COMPILE_ERR_COMPLETED_AHEAD, 9);
    assert_eq!(THING_COMPILE_ERR_NON_MONOTONIC_FRAME, 10);
    assert_eq!(THING_COMPILE_ERR_NON_MONOTONIC_DONE, 11);
    assert_eq!(THING_COMPILE_ERR_RESET_PENDING, 12);
    assert_eq!(THING_COMPILE_ERR_PERSISTENT_FULL, 13);
    assert_eq!(THING_COMPILE_ERR_DYNAMIC_RING_FULL, 14);
    assert_eq!(THING_COMPILE_ERR_BLOB_TOO_LARGE, 15);
    assert_eq!(THING_COMPILE_ERR_OUT_OF_BOUNDS, 16);
    assert_eq!(THING_COMPILE_ERR_ENCODE, 17);

    assert_eq!(size_of::<ThingRgba>(), 4);
    assert_eq!(align_of::<ThingRgba>(), 1);

    assert_eq!(size_of::<ThingSpan>(), 8);
    assert_eq!(align_of::<ThingSpan>(), 4);
    assert_eq!(offset_of!(ThingSpan, off), 0);
    assert_eq!(offset_of!(ThingSpan, len), 4);

    assert_eq!(size_of::<ThingIme>(), 64);
    assert_eq!(align_of::<ThingIme>(), 4);
    assert_eq!(offset_of!(ThingIme, active), 0);
    assert_eq!(offset_of!(ThingIme, multiline), 4);
    assert_eq!(offset_of!(ThingIme, caret_x), 8);
    assert_eq!(offset_of!(ThingIme, caret_y), 12);
    assert_eq!(offset_of!(ThingIme, caret_w), 16);
    assert_eq!(offset_of!(ThingIme, caret_h), 20);
    assert_eq!(offset_of!(ThingIme, node), 24);
    assert_eq!(offset_of!(ThingIme, text), 32);
    assert_eq!(offset_of!(ThingIme, window_start), 40);
    assert_eq!(offset_of!(ThingIme, selection_start), 44);
    assert_eq!(offset_of!(ThingIme, selection_end), 48);
    assert_eq!(offset_of!(ThingIme, has_composition), 52);
    assert_eq!(offset_of!(ThingIme, composition_start), 56);
    assert_eq!(offset_of!(ThingIme, composition_end), 60);

    assert_eq!(size_of::<ThingEffect>(), 20);
    assert_eq!(align_of::<ThingEffect>(), 4);
    assert_eq!(offset_of!(ThingEffect, kind), 0);
    assert_eq!(offset_of!(ThingEffect, target), 4);
    assert_eq!(offset_of!(ThingEffect, resume_bytes), 12);

    assert_eq!(size_of::<ThingDiagnostic>(), 32);
    assert_eq!(align_of::<ThingDiagnostic>(), 4);
    assert_eq!(offset_of!(ThingDiagnostic, code), 0);
    assert_eq!(offset_of!(ThingDiagnostic, has_node), 4);
    assert_eq!(offset_of!(ThingDiagnostic, surface), 8);
    assert_eq!(offset_of!(ThingDiagnostic, node), 16);
    assert_eq!(offset_of!(ThingDiagnostic, detail), 24);

    assert_eq!(size_of::<ThingConfirming>(), 56);
    assert_eq!(align_of::<ThingConfirming>(), 8);
    assert_eq!(offset_of!(ThingConfirming, surface_ptr), 0);
    assert_eq!(offset_of!(ThingConfirming, node_ptr), 8);
    assert_eq!(offset_of!(ThingConfirming, command_ptr), 16);
    assert_eq!(offset_of!(ThingConfirming, text_ptr), 24);
    assert_eq!(offset_of!(ThingConfirming, active), 32);
    assert_eq!(offset_of!(ThingConfirming, surface_len), 36);
    assert_eq!(offset_of!(ThingConfirming, node_len), 40);
    assert_eq!(offset_of!(ThingConfirming, command_len), 44);
    assert_eq!(offset_of!(ThingConfirming, text_len), 48);
    assert_eq!(offset_of!(ThingConfirming, _pad), 52);

    assert_eq!(THING_CURSOR_DEFAULT, 0);
    assert_eq!(THING_CURSOR_POINTER, 1);
    assert_eq!(THING_CURSOR_TEXT, 2);
    assert_eq!(THING_CURSOR_EW_RESIZE, 3);
    assert_eq!(THING_CURSOR_NS_RESIZE, 4);
    assert_eq!(THING_CURSOR_GRAB, 5);
    assert_eq!(THING_CURSOR_GRABBING, 6);
    assert_eq!(THING_CURSOR_MOVE, 7);
    assert_eq!(THING_CURSOR_NOT_ALLOWED, 8);
    assert_eq!(THING_CURSOR_CROSSHAIR, 9);
    assert_eq!(THING_CURSOR_NESW_RESIZE, 10);
    assert_eq!(THING_CURSOR_NWSE_RESIZE, 11);

    assert_eq!(THING_INPUT_CURSOR_LEFT, 9);
    assert_eq!(THING_BUTTON_MASK_PRIMARY, 1);
    assert_eq!(THING_BUTTON_MASK_SECONDARY, 2);
    assert_eq!(THING_BUTTON_MASK_MIDDLE, 4);

    assert_eq!(size_of::<ThingInput>(), 80);
    assert_eq!(align_of::<ThingInput>(), 8);
    assert_eq!(offset_of!(ThingInput, text_ptr), 0);
    assert_eq!(offset_of!(ThingInput, kind), 8);
    assert_eq!(offset_of!(ThingInput, text_len), 12);
    assert_eq!(offset_of!(ThingInput, x), 16);
    assert_eq!(offset_of!(ThingInput, modifiers), 32);
    assert_eq!(offset_of!(ThingInput, key_kind), 44);
    assert_eq!(offset_of!(ThingInput, cursor_end), 68);
    assert_eq!(offset_of!(ThingInput, buttons), 72);
    assert_eq!(offset_of!(ThingInput, _pad), 76);

    assert_eq!(size_of::<ThingThemeColor>(), 16);
    assert_eq!(align_of::<ThingThemeColor>(), 8);
    assert_eq!(offset_of!(ThingThemeColor, name_ptr), 0);
    assert_eq!(offset_of!(ThingThemeColor, name_len), 8);
    assert_eq!(offset_of!(ThingThemeColor, color), 12);

    assert_eq!(size_of::<ThingFontAxis>(), 8);
    assert_eq!(align_of::<ThingFontAxis>(), 4);
    assert_eq!(offset_of!(ThingFontAxis, tag), 0);
    assert_eq!(offset_of!(ThingFontAxis, value), 4);

    assert_eq!(size_of::<ThingFontFeature>(), 16);
    assert_eq!(align_of::<ThingFontFeature>(), 4);
    assert_eq!(offset_of!(ThingFontFeature, tag), 0);
    assert_eq!(offset_of!(ThingFontFeature, value), 4);
    assert_eq!(offset_of!(ThingFontFeature, start), 8);
    assert_eq!(offset_of!(ThingFontFeature, end), 12);

    assert_eq!(size_of::<ThingFallbackFont>(), 24);
    assert_eq!(align_of::<ThingFallbackFont>(), 8);
    assert_eq!(offset_of!(ThingFallbackFont, axes_ptr), 0);
    assert_eq!(offset_of!(ThingFallbackFont, face_id), 8);
    assert_eq!(offset_of!(ThingFallbackFont, inherit_axes), 12);
    assert_eq!(offset_of!(ThingFallbackFont, axes_len), 16);
    assert_eq!(offset_of!(ThingFallbackFont, _pad), 20);

    assert_eq!(size_of::<ThingDropShadow>(), 16);
    assert_eq!(align_of::<ThingDropShadow>(), 4);
    assert_eq!(offset_of!(ThingDropShadow, offset_x), 0);
    assert_eq!(offset_of!(ThingDropShadow, offset_y), 4);
    assert_eq!(offset_of!(ThingDropShadow, blur_px), 8);
    assert_eq!(offset_of!(ThingDropShadow, color), 12);

    assert_eq!(size_of::<ThingThemeStyle>(), 96);
    assert_eq!(align_of::<ThingThemeStyle>(), 8);
    assert_eq!(offset_of!(ThingThemeStyle, name_ptr), 0);
    assert_eq!(offset_of!(ThingThemeStyle, axes_ptr), 8);
    assert_eq!(offset_of!(ThingThemeStyle, features_ptr), 16);
    assert_eq!(offset_of!(ThingThemeStyle, name_len), 24);
    assert_eq!(offset_of!(ThingThemeStyle, color), 28);
    assert_eq!(offset_of!(ThingThemeStyle, has_font), 32);
    assert_eq!(offset_of!(ThingThemeStyle, font_id), 36);
    assert_eq!(offset_of!(ThingThemeStyle, size), 40);
    assert_eq!(offset_of!(ThingThemeStyle, bold), 44);
    assert_eq!(offset_of!(ThingThemeStyle, italic), 48);
    assert_eq!(offset_of!(ThingThemeStyle, underline), 52);
    assert_eq!(offset_of!(ThingThemeStyle, axes_len), 56);
    assert_eq!(offset_of!(ThingThemeStyle, features_len), 60);
    assert_eq!(offset_of!(ThingThemeStyle, has_palette), 64);
    assert_eq!(offset_of!(ThingThemeStyle, palette), 68);
    assert_eq!(offset_of!(ThingThemeStyle, has_shadow), 72);
    assert_eq!(offset_of!(ThingThemeStyle, shadow), 76);
    assert_eq!(offset_of!(ThingThemeStyle, _pad), 92);

    assert_eq!(size_of::<ThingStateMember>(), 64);
    assert_eq!(align_of::<ThingStateMember>(), 8);
    assert_eq!(offset_of!(ThingStateMember, name_ptr), 0);
    assert_eq!(offset_of!(ThingStateMember, type_name_ptr), 8);
    assert_eq!(offset_of!(ThingStateMember, target_schema_ptr), 16);
    assert_eq!(offset_of!(ThingStateMember, index_alias_ptr), 24);
    assert_eq!(offset_of!(ThingStateMember, name_len), 32);
    assert_eq!(offset_of!(ThingStateMember, type_name_len), 36);
    assert_eq!(offset_of!(ThingStateMember, target_schema_len), 40);
    assert_eq!(offset_of!(ThingStateMember, index_alias_len), 44);
    assert_eq!(offset_of!(ThingStateMember, slot), 48);
    assert_eq!(offset_of!(ThingStateMember, is_reference), 52);
    assert_eq!(offset_of!(ThingStateMember, is_many), 56);
    assert_eq!(offset_of!(ThingStateMember, is_name), 60);

    assert_eq!(size_of::<ThingNodeTransform>(), 48);
    assert_eq!(align_of::<ThingNodeTransform>(), 8);
    assert_eq!(offset_of!(ThingNodeTransform, node_id_ptr), 0);
    assert_eq!(offset_of!(ThingNodeTransform, node_id_len), 8);
    assert_eq!(offset_of!(ThingNodeTransform, flags), 12);
    assert_eq!(offset_of!(ThingNodeTransform, tx), 16);
    assert_eq!(offset_of!(ThingNodeTransform, ty), 20);
    assert_eq!(offset_of!(ThingNodeTransform, z_order), 24);
    assert_eq!(offset_of!(ThingNodeTransform, visible), 32);
    assert_eq!(offset_of!(ThingNodeTransform, _pad0), 33);
    assert_eq!(offset_of!(ThingNodeTransform, rotation_rad), 36);
    assert_eq!(offset_of!(ThingNodeTransform, scale_x), 40);
    assert_eq!(offset_of!(ThingNodeTransform, scale_y), 44);

    assert_eq!(size_of::<ThingStrSlice>(), 16);
    assert_eq!(align_of::<ThingStrSlice>(), 8);
    assert_eq!(offset_of!(ThingStrSlice, ptr), 0);
    assert_eq!(offset_of!(ThingStrSlice, len), 8);
    assert_eq!(offset_of!(ThingStrSlice, _pad), 12);

    assert_eq!(size_of::<ThingAtlasConfig>(), 24);
    assert_eq!(align_of::<ThingAtlasConfig>(), 4);
    assert_eq!(offset_of!(ThingAtlasConfig, total_texels), 0);
    assert_eq!(offset_of!(ThingAtlasConfig, persistent_texels), 4);
    assert_eq!(offset_of!(ThingAtlasConfig, reset_watermark_texels), 8);
    assert_eq!(offset_of!(ThingAtlasConfig, layout), 12);
    assert_eq!(offset_of!(ThingAtlasConfig, tex2d_width), 16);
    assert_eq!(offset_of!(ThingAtlasConfig, texel_format), 20);

    assert_eq!(size_of::<ThingHostConfig>(), 48);
    assert_eq!(align_of::<ThingHostConfig>(), 8);
    assert_eq!(offset_of!(ThingHostConfig, client_ptr), 0);
    assert_eq!(offset_of!(ThingHostConfig, client_len), 8);
    assert_eq!(offset_of!(ThingHostConfig, timeout_ms), 12);
    assert_eq!(offset_of!(ThingHostConfig, atlas), 16);
    assert_eq!(offset_of!(ThingHostConfig, text_change_debounce_ms), 40);
    assert_eq!(offset_of!(ThingHostConfig, stream_timeout_ms), 44);

    assert_eq!(size_of::<ThingRect>(), 16);
    assert_eq!(align_of::<ThingRect>(), 4);
    assert_eq!(offset_of!(ThingRect, x), 0);
    assert_eq!(offset_of!(ThingRect, y), 4);
    assert_eq!(offset_of!(ThingRect, w), 8);
    assert_eq!(offset_of!(ThingRect, h), 12);

    assert_eq!(size_of::<ThingRadii>(), 16);
    assert_eq!(align_of::<ThingRadii>(), 4);
    assert_eq!(offset_of!(ThingRadii, tl), 0);
    assert_eq!(offset_of!(ThingRadii, tr), 4);
    assert_eq!(offset_of!(ThingRadii, br), 8);
    assert_eq!(offset_of!(ThingRadii, bl), 12);

    assert_eq!(size_of::<ThingAffine2D>(), 24);
    assert_eq!(align_of::<ThingAffine2D>(), 4);
    assert_eq!(offset_of!(ThingAffine2D, a), 0);
    assert_eq!(offset_of!(ThingAffine2D, b), 4);
    assert_eq!(offset_of!(ThingAffine2D, c), 8);
    assert_eq!(offset_of!(ThingAffine2D, d), 12);
    assert_eq!(offset_of!(ThingAffine2D, tx), 16);
    assert_eq!(offset_of!(ThingAffine2D, ty), 20);

    assert_eq!(size_of::<ThingGpuGlobals>(), 32);
    assert_eq!(align_of::<ThingGpuGlobals>(), 4);
    assert_eq!(offset_of!(ThingGpuGlobals, logical_viewport), 0);
    assert_eq!(offset_of!(ThingGpuGlobals, phys_viewport), 8);
    assert_eq!(offset_of!(ThingGpuGlobals, dpr), 16);
    assert_eq!(offset_of!(ThingGpuGlobals, is_srgb), 20);
    assert_eq!(offset_of!(ThingGpuGlobals, _pad0), 24);
    assert_eq!(offset_of!(ThingGpuGlobals, _pad1), 28);

    assert_eq!(size_of::<ThingGpuStop>(), 32);
    assert_eq!(align_of::<ThingGpuStop>(), 4);
    assert_eq!(offset_of!(ThingGpuStop, color), 0);
    assert_eq!(offset_of!(ThingGpuStop, offset), 16);
    assert_eq!(offset_of!(ThingGpuStop, _pad), 20);

    assert_eq!(size_of::<ThingGpuImage>(), 16);
    assert_eq!(align_of::<ThingGpuImage>(), 4);
    assert_eq!(offset_of!(ThingGpuImage, uri), 0);
    assert_eq!(offset_of!(ThingGpuImage, alt), 8);

    assert_eq!(size_of::<ThingGpuEmbed>(), 16);
    assert_eq!(align_of::<ThingGpuEmbed>(), 4);
    assert_eq!(offset_of!(ThingGpuEmbed, slot_kind), 0);
    assert_eq!(offset_of!(ThingGpuEmbed, slot_id), 8);

    assert_eq!(size_of::<ThingGpuClipRect>(), 64);
    assert_eq!(align_of::<ThingGpuClipRect>(), 4);
    assert_eq!(offset_of!(ThingGpuClipRect, rect), 0);
    assert_eq!(offset_of!(ThingGpuClipRect, radii), 16);
    assert_eq!(offset_of!(ThingGpuClipRect, inv_transform), 32);
    assert_eq!(offset_of!(ThingGpuClipRect, parent), 56);
    assert_eq!(offset_of!(ThingGpuClipRect, _pad), 60);

    assert_eq!(size_of::<ThingGpuBatch>(), 48);
    assert_eq!(align_of::<ThingGpuBatch>(), 8);
    assert_eq!(offset_of!(ThingGpuBatch, atlas_epoch), 0);
    assert_eq!(offset_of!(ThingGpuBatch, scissor), 8);
    assert_eq!(offset_of!(ThingGpuBatch, kind), 24);
    assert_eq!(offset_of!(ThingGpuBatch, start), 28);
    assert_eq!(offset_of!(ThingGpuBatch, count), 32);
    assert_eq!(offset_of!(ThingGpuBatch, has_scissor), 36);
    assert_eq!(offset_of!(ThingGpuBatch, has_clip), 40);
    assert_eq!(offset_of!(ThingGpuBatch, clip_id), 44);

    assert_eq!(size_of::<ThingGpuInstance>(), 128);
    assert_eq!(align_of::<ThingGpuInstance>(), 4);
    assert_eq!(offset_of!(ThingGpuInstance, bounds), 0);
    assert_eq!(offset_of!(ThingGpuInstance, radii), 16);
    assert_eq!(offset_of!(ThingGpuInstance, transform), 32);
    assert_eq!(offset_of!(ThingGpuInstance, opacity), 56);
    assert_eq!(offset_of!(ThingGpuInstance, stroke_width), 60);
    assert_eq!(offset_of!(ThingGpuInstance, color), 64);
    assert_eq!(offset_of!(ThingGpuInstance, gradient), 80);
    assert_eq!(offset_of!(ThingGpuInstance, shadow_blur_px), 96);
    assert_eq!(offset_of!(ThingGpuInstance, atlas_offset), 100);
    assert_eq!(offset_of!(ThingGpuInstance, flags), 104);
    assert_eq!(offset_of!(ThingGpuInstance, data_offset), 108);
    assert_eq!(offset_of!(ThingGpuInstance, data_len), 112);
    assert_eq!(offset_of!(ThingGpuInstance, clip_id), 116);
    assert_eq!(offset_of!(ThingGpuInstance, _pad0), 120);
    assert_eq!(offset_of!(ThingGpuInstance, _pad1), 124);

    assert_eq!(size_of::<ThingAtlasChunk>(), 16);
    assert_eq!(align_of::<ThingAtlasChunk>(), 4);
    assert_eq!(offset_of!(ThingAtlasChunk, dst_texel_offset), 0);
    assert_eq!(offset_of!(ThingAtlasChunk, texel_len), 4);
    assert_eq!(offset_of!(ThingAtlasChunk, byte_offset), 8);
    assert_eq!(offset_of!(ThingAtlasChunk, byte_len), 12);

    assert_eq!(size_of::<ThingAtlasDelta>(), 48);
    assert_eq!(align_of::<ThingAtlasDelta>(), 8);
    assert_eq!(offset_of!(ThingAtlasDelta, chunks_ptr), 0);
    assert_eq!(offset_of!(ThingAtlasDelta, staging_bytes_ptr), 8);
    assert_eq!(offset_of!(ThingAtlasDelta, epoch), 16);
    assert_eq!(offset_of!(ThingAtlasDelta, frame_id), 24);
    assert_eq!(offset_of!(ThingAtlasDelta, chunks_len), 32);
    assert_eq!(offset_of!(ThingAtlasDelta, staging_bytes_len), 36);
    assert_eq!(offset_of!(ThingAtlasDelta, full_reset), 40);
    assert_eq!(offset_of!(ThingAtlasDelta, texel_format), 44);

    assert_eq!(size_of::<ThingBitmapGlyphUpload>(), 20);
    assert_eq!(align_of::<ThingBitmapGlyphUpload>(), 4);
    assert_eq!(offset_of!(ThingBitmapGlyphUpload, bitmap_id), 0);
    assert_eq!(offset_of!(ThingBitmapGlyphUpload, width), 4);
    assert_eq!(offset_of!(ThingBitmapGlyphUpload, height), 8);
    assert_eq!(offset_of!(ThingBitmapGlyphUpload, byte_offset), 12);
    assert_eq!(offset_of!(ThingBitmapGlyphUpload, byte_len), 16);

    assert_eq!(size_of::<ThingGpuFrameView>(), 176);
    assert_eq!(align_of::<ThingGpuFrameView>(), 8);
    assert_eq!(offset_of!(ThingGpuFrameView, batches_ptr), 0);
    assert_eq!(offset_of!(ThingGpuFrameView, instances_ptr), 8);
    assert_eq!(offset_of!(ThingGpuFrameView, clips_ptr), 16);
    assert_eq!(offset_of!(ThingGpuFrameView, stops_ptr), 24);
    assert_eq!(offset_of!(ThingGpuFrameView, strings_ptr), 32);
    assert_eq!(offset_of!(ThingGpuFrameView, images_ptr), 40);
    assert_eq!(offset_of!(ThingGpuFrameView, embeds_ptr), 48);
    assert_eq!(offset_of!(ThingGpuFrameView, bitmap_uploads_ptr), 56);
    assert_eq!(offset_of!(ThingGpuFrameView, bitmap_staging_ptr), 64);
    assert_eq!(offset_of!(ThingGpuFrameView, atlas_epoch), 72);
    assert_eq!(offset_of!(ThingGpuFrameView, atlas_layout), 80);
    assert_eq!(offset_of!(ThingGpuFrameView, atlas_tex2d_width), 84);
    assert_eq!(offset_of!(ThingGpuFrameView, batches_len), 88);
    assert_eq!(offset_of!(ThingGpuFrameView, instances_len), 92);
    assert_eq!(offset_of!(ThingGpuFrameView, clips_len), 96);
    assert_eq!(offset_of!(ThingGpuFrameView, stops_len), 100);
    assert_eq!(offset_of!(ThingGpuFrameView, strings_len), 104);
    assert_eq!(offset_of!(ThingGpuFrameView, images_len), 108);
    assert_eq!(offset_of!(ThingGpuFrameView, embeds_len), 112);
    assert_eq!(offset_of!(ThingGpuFrameView, bitmap_uploads_len), 116);
    assert_eq!(offset_of!(ThingGpuFrameView, bitmap_staging_len), 120);
    assert_eq!(offset_of!(ThingGpuFrameView, _pad), 124);
    assert_eq!(offset_of!(ThingGpuFrameView, atlas_delta), 128);

    assert_eq!(size_of::<ThingHostHints>(), 32);
    assert_eq!(align_of::<ThingHostHints>(), 4);
    assert_eq!(offset_of!(ThingHostHints, wants_pointer), 0);
    assert_eq!(offset_of!(ThingHostHints, wants_wheel), 4);
    assert_eq!(offset_of!(ThingHostHints, wants_pointer_handler), 8);
    assert_eq!(offset_of!(ThingHostHints, over_surface), 12);
    assert_eq!(offset_of!(ThingHostHints, wants_keyboard), 16);
    assert_eq!(offset_of!(ThingHostHints, cursor_shape), 20);
    assert_eq!(offset_of!(ThingHostHints, dragging), 24);
    assert_eq!(offset_of!(ThingHostHints, drag_over_surface), 28);

    assert_eq!(size_of::<ThingActiveDrag>(), 40);
    assert_eq!(align_of::<ThingActiveDrag>(), 8);
    assert_eq!(offset_of!(ThingActiveDrag, payload_ptr), 0);
    assert_eq!(offset_of!(ThingActiveDrag, source_node_ptr), 8);
    assert_eq!(offset_of!(ThingActiveDrag, active), 16);
    assert_eq!(offset_of!(ThingActiveDrag, over_surface), 20);
    assert_eq!(offset_of!(ThingActiveDrag, payload_len), 24);
    assert_eq!(offset_of!(ThingActiveDrag, source_node_len), 28);
    assert_eq!(offset_of!(ThingActiveDrag, x), 32);
    assert_eq!(offset_of!(ThingActiveDrag, y), 36);

    assert_eq!(size_of::<ThingFrameView>(), 176);
    assert_eq!(align_of::<ThingFrameView>(), 8);
    assert_eq!(offset_of!(ThingFrameView, bytes_ptr), 0);
    assert_eq!(offset_of!(ThingFrameView, outbound_ptr), 8);
    assert_eq!(offset_of!(ThingFrameView, effects_ptr), 16);
    assert_eq!(offset_of!(ThingFrameView, diagnostics_ptr), 24);
    assert_eq!(offset_of!(ThingFrameView, next_wake_ms), 32);
    assert_eq!(offset_of!(ThingFrameView, bytes_len), 40);
    assert_eq!(offset_of!(ThingFrameView, outbound_len), 44);
    assert_eq!(offset_of!(ThingFrameView, effects_len), 48);
    assert_eq!(offset_of!(ThingFrameView, diagnostics_len), 52);
    assert_eq!(offset_of!(ThingFrameView, has_next_wake), 56);
    assert_eq!(offset_of!(ThingFrameView, has_clipboard), 60);
    assert_eq!(offset_of!(ThingFrameView, clipboard), 64);
    assert_eq!(offset_of!(ThingFrameView, wants_pointer), 72);
    assert_eq!(offset_of!(ThingFrameView, wants_wheel), 76);
    assert_eq!(offset_of!(ThingFrameView, wants_pointer_handler), 80);
    assert_eq!(offset_of!(ThingFrameView, over_surface), 84);
    assert_eq!(offset_of!(ThingFrameView, dragging), 88);
    assert_eq!(offset_of!(ThingFrameView, drag_over_surface), 92);
    assert_eq!(offset_of!(ThingFrameView, wants_keyboard), 96);
    assert_eq!(offset_of!(ThingFrameView, cursor_shape), 100);
    assert_eq!(offset_of!(ThingFrameView, is_confirming), 104);
    assert_eq!(offset_of!(ThingFrameView, ime), 108);
    assert_eq!(offset_of!(ThingFrameView, _pad), 172);

    assert_eq!(size_of::<ThingCompileError>(), 80);
    assert_eq!(align_of::<ThingCompileError>(), 8);
    assert_eq!(offset_of!(ThingCompileError, retiring_epoch), 0);
    assert_eq!(offset_of!(ThingCompileError, wait_for_frame_id), 8);
    assert_eq!(offset_of!(ThingCompileError, frame_id), 16);
    assert_eq!(offset_of!(ThingCompileError, completed_frame_id), 24);
    assert_eq!(offset_of!(ThingCompileError, prev_id), 32);
    assert_eq!(offset_of!(ThingCompileError, got_id), 40);
    assert_eq!(offset_of!(ThingCompileError, kind), 48);
    assert_eq!(offset_of!(ThingCompileError, font_id), 52);
    assert_eq!(offset_of!(ThingCompileError, needed), 56);
    assert_eq!(offset_of!(ThingCompileError, free_texels), 60);
    assert_eq!(offset_of!(ThingCompileError, texels), 64);
    assert_eq!(offset_of!(ThingCompileError, cap), 68);
    assert_eq!(offset_of!(ThingCompileError, offset), 72);
    assert_eq!(offset_of!(ThingCompileError, total_texels), 76);

    // Live C99/C11 header compilation and sizeof/offsetof parity check.
    let stamp = format!("thing_ffi_c99_{}", std::process::id());
    let dir = std::env::temp_dir().join(stamp);
    std::fs::create_dir_all(&dir).unwrap();
    let c_src = dir.join("check_abi.c");
    let exe = dir.join(if cfg!(windows) { "check_abi.exe" } else { "check_abi" });
    let obj = dir.join("check_abi.obj");
    let hdr = header_path();
    let c_code = format!(
        r#"#include <stddef.h>
#include "{hdr}"

#if defined(__STDC_VERSION__) && __STDC_VERSION__ >= 201112L
#define CHECK_ABI(id, cond) _Static_assert((cond), #cond)
#else
#define CHECK_ABI(id, cond) typedef char abi_check_##id[(cond) ? 1 : -1]
#endif

CHECK_ABI(abi_version, THING_FFI_ABI_VERSION == 7u);
CHECK_ABI(ui_shader_consts, THING_SHADER_LANG_WGSL == 3u && THING_UI_SHADER_ALL == 0u && THING_UI_SHADER_FS_IMAGE == 7u);
CHECK_ABI(batch_consts, THING_BATCH_SOLID_RECT == 0u && THING_BATCH_GRADIENT_RECT == 1u && THING_BATCH_HBGPU_DRAW == 2u &&
      THING_BATCH_HBGPU_PAINT == 3u && THING_BATCH_IMAGE == 4u && THING_BATCH_EMBED == 5u && THING_BATCH_BITMAP_GLYPH == 6u);
CHECK_ABI(flags_consts, THING_GPU_INSTANCE_FLAG_FAUX_BOLD == 4u && THING_TRANSFORM_HAS_TRANSLATE == 1u &&
      THING_TRANSFORM_HAS_Z_ORDER == 2u && THING_TRANSFORM_HAS_VISIBLE == 4u &&
      THING_TRANSFORM_HAS_ROTATION == 8u && THING_TRANSFORM_HAS_SCALE == 16u);
CHECK_ABI(cursor_consts, THING_CURSOR_DEFAULT == 0u && THING_CURSOR_POINTER == 1u && THING_CURSOR_TEXT == 2u &&
      THING_CURSOR_EW_RESIZE == 3u && THING_CURSOR_NS_RESIZE == 4u && THING_CURSOR_GRAB == 5u &&
      THING_CURSOR_GRABBING == 6u && THING_CURSOR_MOVE == 7u && THING_CURSOR_NOT_ALLOWED == 8u &&
      THING_CURSOR_CROSSHAIR == 9u && THING_CURSOR_NESW_RESIZE == 10u && THING_CURSOR_NWSE_RESIZE == 11u);
CHECK_ABI(input_consts, THING_INPUT_CURSOR_LEFT == 9u && THING_BUTTON_MASK_PRIMARY == 1u &&
      THING_BUTTON_MASK_SECONDARY == 2u && THING_BUTTON_MASK_MIDDLE == 4u);
CHECK_ABI(err_codes, THING_ERR_COMPILE == -8 && THING_ERR_NO_FRAME == -9);
CHECK_ABI(compile_err_consts, THING_COMPILE_ERR_NONE == 0u && THING_COMPILE_ERR_ENCODE == 17u);
CHECK_ABI(diag_consts, THING_DIAG_INVALID_INTERACTION == 27u && THING_DIAG_DUPLICATE_SHORTCUT == 28u);

CHECK_ABI(rgba, sizeof(ThingRgba) == 4);
CHECK_ABI(span, sizeof(ThingSpan) == 8 && offsetof(ThingSpan, off) == 0 && offsetof(ThingSpan, len) == 4);
CHECK_ABI(ime, sizeof(ThingIme) == 64 && offsetof(ThingIme, active) == 0 && offsetof(ThingIme, multiline) == 4 &&
      offsetof(ThingIme, caret_x) == 8 && offsetof(ThingIme, node) == 24 && offsetof(ThingIme, text) == 32 &&
      offsetof(ThingIme, window_start) == 40 && offsetof(ThingIme, has_composition) == 52 && offsetof(ThingIme, composition_end) == 60);
CHECK_ABI(effect, sizeof(ThingEffect) == 20 && offsetof(ThingEffect, kind) == 0 && offsetof(ThingEffect, target) == 4 && offsetof(ThingEffect, resume_bytes) == 12);
CHECK_ABI(diagnostic, sizeof(ThingDiagnostic) == 32 && offsetof(ThingDiagnostic, code) == 0 && offsetof(ThingDiagnostic, has_node) == 4 &&
      offsetof(ThingDiagnostic, surface) == 8 && offsetof(ThingDiagnostic, node) == 16 && offsetof(ThingDiagnostic, detail) == 24);
CHECK_ABI(confirming, sizeof(ThingConfirming) == 56 && offsetof(ThingConfirming, surface_ptr) == 0 && offsetof(ThingConfirming, node_ptr) == 8 &&
      offsetof(ThingConfirming, command_ptr) == 16 && offsetof(ThingConfirming, text_ptr) == 24 && offsetof(ThingConfirming, active) == 32 &&
      offsetof(ThingConfirming, surface_len) == 36 && offsetof(ThingConfirming, node_len) == 40 && offsetof(ThingConfirming, command_len) == 44 &&
      offsetof(ThingConfirming, text_len) == 48 && offsetof(ThingConfirming, _pad) == 52);
CHECK_ABI(input, sizeof(ThingInput) == 80 && offsetof(ThingInput, text_ptr) == 0 && offsetof(ThingInput, kind) == 8 &&
      offsetof(ThingInput, text_len) == 12 && offsetof(ThingInput, x) == 16 && offsetof(ThingInput, modifiers) == 32 &&
      offsetof(ThingInput, key_kind) == 44 && offsetof(ThingInput, cursor_end) == 68 &&
      offsetof(ThingInput, buttons) == 72 && offsetof(ThingInput, _pad) == 76);
CHECK_ABI(theme_color, sizeof(ThingThemeColor) == 16 && offsetof(ThingThemeColor, name_ptr) == 0 && offsetof(ThingThemeColor, name_len) == 8 && offsetof(ThingThemeColor, color) == 12);
CHECK_ABI(font_axis, sizeof(ThingFontAxis) == 8 && offsetof(ThingFontAxis, tag) == 0 && offsetof(ThingFontAxis, value) == 4);
CHECK_ABI(font_feature, sizeof(ThingFontFeature) == 16 && offsetof(ThingFontFeature, tag) == 0 && offsetof(ThingFontFeature, value) == 4 &&
      offsetof(ThingFontFeature, start) == 8 && offsetof(ThingFontFeature, end) == 12);
CHECK_ABI(fallback_font, sizeof(ThingFallbackFont) == 24 && offsetof(ThingFallbackFont, axes_ptr) == 0 && offsetof(ThingFallbackFont, face_id) == 8 &&
      offsetof(ThingFallbackFont, inherit_axes) == 12 && offsetof(ThingFallbackFont, axes_len) == 16 && offsetof(ThingFallbackFont, _pad) == 20);
CHECK_ABI(drop_shadow, sizeof(ThingDropShadow) == 16 && offsetof(ThingDropShadow, offset_x) == 0 && offsetof(ThingDropShadow, offset_y) == 4 &&
      offsetof(ThingDropShadow, blur_px) == 8 && offsetof(ThingDropShadow, color) == 12);
CHECK_ABI(theme_style, sizeof(ThingThemeStyle) == 96 && offsetof(ThingThemeStyle, name_ptr) == 0 && offsetof(ThingThemeStyle, axes_ptr) == 8 &&
      offsetof(ThingThemeStyle, features_ptr) == 16 && offsetof(ThingThemeStyle, name_len) == 24 && offsetof(ThingThemeStyle, color) == 28 &&
      offsetof(ThingThemeStyle, has_font) == 32 && offsetof(ThingThemeStyle, font_id) == 36 && offsetof(ThingThemeStyle, size) == 40 &&
      offsetof(ThingThemeStyle, bold) == 44 && offsetof(ThingThemeStyle, italic) == 48 && offsetof(ThingThemeStyle, underline) == 52 &&
      offsetof(ThingThemeStyle, axes_len) == 56 && offsetof(ThingThemeStyle, features_len) == 60 && offsetof(ThingThemeStyle, has_palette) == 64 &&
      offsetof(ThingThemeStyle, palette) == 68 && offsetof(ThingThemeStyle, has_shadow) == 72 && offsetof(ThingThemeStyle, shadow) == 76 &&
      offsetof(ThingThemeStyle, _pad) == 92);
CHECK_ABI(state_member, sizeof(ThingStateMember) == 64 && offsetof(ThingStateMember, name_ptr) == 0 &&
      offsetof(ThingStateMember, type_name_ptr) == 8 && offsetof(ThingStateMember, target_schema_ptr) == 16 &&
      offsetof(ThingStateMember, index_alias_ptr) == 24 && offsetof(ThingStateMember, name_len) == 32 &&
      offsetof(ThingStateMember, type_name_len) == 36 && offsetof(ThingStateMember, target_schema_len) == 40 &&
      offsetof(ThingStateMember, index_alias_len) == 44 && offsetof(ThingStateMember, slot) == 48 &&
      offsetof(ThingStateMember, is_reference) == 52 && offsetof(ThingStateMember, is_many) == 56 &&
      offsetof(ThingStateMember, is_name) == 60);
#if defined(__STDC_VERSION__) && __STDC_VERSION__ >= 201112L
CHECK_ABI(node_transform_align, _Alignof(ThingNodeTransform) == 8);
#endif
CHECK_ABI(node_transform, sizeof(ThingNodeTransform) == 48 &&
      offsetof(ThingNodeTransform, node_id_ptr) == 0 && offsetof(ThingNodeTransform, node_id_len) == 8 &&
      offsetof(ThingNodeTransform, flags) == 12 && offsetof(ThingNodeTransform, tx) == 16 &&
      offsetof(ThingNodeTransform, ty) == 20 && offsetof(ThingNodeTransform, z_order) == 24 &&
      offsetof(ThingNodeTransform, visible) == 32 && offsetof(ThingNodeTransform, _pad0) == 33 &&
      offsetof(ThingNodeTransform, rotation_rad) == 36 && offsetof(ThingNodeTransform, scale_x) == 40 &&
      offsetof(ThingNodeTransform, scale_y) == 44);
CHECK_ABI(str_slice, sizeof(ThingStrSlice) == 16 && offsetof(ThingStrSlice, ptr) == 0 &&
      offsetof(ThingStrSlice, len) == 8 && offsetof(ThingStrSlice, _pad) == 12);
CHECK_ABI(atlas_cfg, sizeof(ThingAtlasConfig) == 24 && offsetof(ThingAtlasConfig, total_texels) == 0 && offsetof(ThingAtlasConfig, persistent_texels) == 4 &&
      offsetof(ThingAtlasConfig, reset_watermark_texels) == 8 && offsetof(ThingAtlasConfig, layout) == 12 && offsetof(ThingAtlasConfig, tex2d_width) == 16 &&
      offsetof(ThingAtlasConfig, texel_format) == 20);
CHECK_ABI(host_cfg, sizeof(ThingHostConfig) == 48 && offsetof(ThingHostConfig, client_ptr) == 0 && offsetof(ThingHostConfig, client_len) == 8 &&
      offsetof(ThingHostConfig, timeout_ms) == 12 && offsetof(ThingHostConfig, atlas) == 16 &&
      offsetof(ThingHostConfig, text_change_debounce_ms) == 40 && offsetof(ThingHostConfig, stream_timeout_ms) == 44);
CHECK_ABI(rect, sizeof(ThingRect) == 16 && offsetof(ThingRect, x) == 0 && offsetof(ThingRect, y) == 4 && offsetof(ThingRect, w) == 8 && offsetof(ThingRect, h) == 12);
CHECK_ABI(radii, sizeof(ThingRadii) == 16 && offsetof(ThingRadii, tl) == 0 && offsetof(ThingRadii, tr) == 4 && offsetof(ThingRadii, br) == 8 && offsetof(ThingRadii, bl) == 12);
CHECK_ABI(affine2d, sizeof(ThingAffine2D) == 24 && offsetof(ThingAffine2D, a) == 0 && offsetof(ThingAffine2D, b) == 4 && offsetof(ThingAffine2D, c) == 8 &&
      offsetof(ThingAffine2D, d) == 12 && offsetof(ThingAffine2D, tx) == 16 && offsetof(ThingAffine2D, ty) == 20);
CHECK_ABI(gpu_globals, sizeof(ThingGpuGlobals) == 32 && offsetof(ThingGpuGlobals, logical_viewport) == 0 &&
      offsetof(ThingGpuGlobals, phys_viewport) == 8 && offsetof(ThingGpuGlobals, dpr) == 16 &&
      offsetof(ThingGpuGlobals, is_srgb) == 20 && offsetof(ThingGpuGlobals, _pad0) == 24 &&
      offsetof(ThingGpuGlobals, _pad1) == 28);
CHECK_ABI(gpu_stop, sizeof(ThingGpuStop) == 32 && offsetof(ThingGpuStop, color) == 0 &&
      offsetof(ThingGpuStop, offset) == 16 && offsetof(ThingGpuStop, _pad) == 20);
CHECK_ABI(gpu_image, sizeof(ThingGpuImage) == 16 && offsetof(ThingGpuImage, uri) == 0 && offsetof(ThingGpuImage, alt) == 8);
CHECK_ABI(gpu_embed, sizeof(ThingGpuEmbed) == 16 && offsetof(ThingGpuEmbed, slot_kind) == 0 && offsetof(ThingGpuEmbed, slot_id) == 8);
CHECK_ABI(gpu_clip, sizeof(ThingGpuClipRect) == 64 && offsetof(ThingGpuClipRect, rect) == 0 && offsetof(ThingGpuClipRect, radii) == 16 &&
      offsetof(ThingGpuClipRect, inv_transform) == 32 && offsetof(ThingGpuClipRect, parent) == 56 && offsetof(ThingGpuClipRect, _pad) == 60);
CHECK_ABI(gpu_batch, sizeof(ThingGpuBatch) == 48 && offsetof(ThingGpuBatch, atlas_epoch) == 0 && offsetof(ThingGpuBatch, scissor) == 8 &&
      offsetof(ThingGpuBatch, kind) == 24 && offsetof(ThingGpuBatch, start) == 28 && offsetof(ThingGpuBatch, count) == 32 &&
      offsetof(ThingGpuBatch, has_scissor) == 36 && offsetof(ThingGpuBatch, has_clip) == 40 && offsetof(ThingGpuBatch, clip_id) == 44);
CHECK_ABI(gpu_inst, sizeof(ThingGpuInstance) == 128 && offsetof(ThingGpuInstance, bounds) == 0 && offsetof(ThingGpuInstance, radii) == 16 &&
      offsetof(ThingGpuInstance, transform) == 32 && offsetof(ThingGpuInstance, opacity) == 56 && offsetof(ThingGpuInstance, stroke_width) == 60 &&
      offsetof(ThingGpuInstance, color) == 64 && offsetof(ThingGpuInstance, gradient) == 80 && offsetof(ThingGpuInstance, shadow_blur_px) == 96 &&
      offsetof(ThingGpuInstance, atlas_offset) == 100 && offsetof(ThingGpuInstance, flags) == 104 && offsetof(ThingGpuInstance, data_offset) == 108 &&
      offsetof(ThingGpuInstance, data_len) == 112 && offsetof(ThingGpuInstance, clip_id) == 116 &&
      offsetof(ThingGpuInstance, _pad0) == 120 && offsetof(ThingGpuInstance, _pad1) == 124);
CHECK_ABI(atlas_chunk, sizeof(ThingAtlasChunk) == 16 && offsetof(ThingAtlasChunk, dst_texel_offset) == 0 && offsetof(ThingAtlasChunk, texel_len) == 4 &&
      offsetof(ThingAtlasChunk, byte_offset) == 8 && offsetof(ThingAtlasChunk, byte_len) == 12);
CHECK_ABI(atlas_delta, sizeof(ThingAtlasDelta) == 48 && offsetof(ThingAtlasDelta, chunks_ptr) == 0 && offsetof(ThingAtlasDelta, staging_bytes_ptr) == 8 &&
      offsetof(ThingAtlasDelta, epoch) == 16 && offsetof(ThingAtlasDelta, frame_id) == 24 && offsetof(ThingAtlasDelta, chunks_len) == 32 &&
      offsetof(ThingAtlasDelta, staging_bytes_len) == 36 && offsetof(ThingAtlasDelta, full_reset) == 40 && offsetof(ThingAtlasDelta, texel_format) == 44);
CHECK_ABI(bitmap_upload, sizeof(ThingBitmapGlyphUpload) == 20 && offsetof(ThingBitmapGlyphUpload, bitmap_id) == 0 &&
      offsetof(ThingBitmapGlyphUpload, width) == 4 && offsetof(ThingBitmapGlyphUpload, height) == 8 &&
      offsetof(ThingBitmapGlyphUpload, byte_offset) == 12 && offsetof(ThingBitmapGlyphUpload, byte_len) == 16);
CHECK_ABI(gpu_frame_view, sizeof(ThingGpuFrameView) == 176 && offsetof(ThingGpuFrameView, batches_ptr) == 0 && offsetof(ThingGpuFrameView, instances_ptr) == 8 &&
      offsetof(ThingGpuFrameView, clips_ptr) == 16 && offsetof(ThingGpuFrameView, stops_ptr) == 24 && offsetof(ThingGpuFrameView, strings_ptr) == 32 &&
      offsetof(ThingGpuFrameView, images_ptr) == 40 && offsetof(ThingGpuFrameView, embeds_ptr) == 48 &&
      offsetof(ThingGpuFrameView, bitmap_uploads_ptr) == 56 && offsetof(ThingGpuFrameView, bitmap_staging_ptr) == 64 &&
      offsetof(ThingGpuFrameView, atlas_epoch) == 72 &&
      offsetof(ThingGpuFrameView, atlas_layout) == 80 && offsetof(ThingGpuFrameView, atlas_tex2d_width) == 84 && offsetof(ThingGpuFrameView, batches_len) == 88 &&
      offsetof(ThingGpuFrameView, instances_len) == 92 && offsetof(ThingGpuFrameView, clips_len) == 96 && offsetof(ThingGpuFrameView, stops_len) == 100 &&
      offsetof(ThingGpuFrameView, strings_len) == 104 && offsetof(ThingGpuFrameView, images_len) == 108 && offsetof(ThingGpuFrameView, embeds_len) == 112 &&
      offsetof(ThingGpuFrameView, bitmap_uploads_len) == 116 && offsetof(ThingGpuFrameView, bitmap_staging_len) == 120 &&
      offsetof(ThingGpuFrameView, _pad) == 124 && offsetof(ThingGpuFrameView, atlas_delta) == 128);
CHECK_ABI(host_hints, sizeof(ThingHostHints) == 32 && offsetof(ThingHostHints, wants_pointer) == 0 &&
      offsetof(ThingHostHints, wants_wheel) == 4 && offsetof(ThingHostHints, wants_pointer_handler) == 8 &&
      offsetof(ThingHostHints, over_surface) == 12 && offsetof(ThingHostHints, wants_keyboard) == 16 &&
      offsetof(ThingHostHints, cursor_shape) == 20 && offsetof(ThingHostHints, dragging) == 24 &&
      offsetof(ThingHostHints, drag_over_surface) == 28);
CHECK_ABI(active_drag, sizeof(ThingActiveDrag) == 40 && offsetof(ThingActiveDrag, payload_ptr) == 0 &&
      offsetof(ThingActiveDrag, source_node_ptr) == 8 && offsetof(ThingActiveDrag, active) == 16 &&
      offsetof(ThingActiveDrag, over_surface) == 20 && offsetof(ThingActiveDrag, payload_len) == 24 &&
      offsetof(ThingActiveDrag, source_node_len) == 28 && offsetof(ThingActiveDrag, x) == 32 &&
      offsetof(ThingActiveDrag, y) == 36);
CHECK_ABI(frame_view, sizeof(ThingFrameView) == 176 && offsetof(ThingFrameView, bytes_ptr) == 0 && offsetof(ThingFrameView, outbound_ptr) == 8 &&
      offsetof(ThingFrameView, effects_ptr) == 16 && offsetof(ThingFrameView, diagnostics_ptr) == 24 && offsetof(ThingFrameView, next_wake_ms) == 32 &&
      offsetof(ThingFrameView, bytes_len) == 40 && offsetof(ThingFrameView, outbound_len) == 44 && offsetof(ThingFrameView, effects_len) == 48 &&
      offsetof(ThingFrameView, diagnostics_len) == 52 && offsetof(ThingFrameView, has_next_wake) == 56 && offsetof(ThingFrameView, has_clipboard) == 60 &&
      offsetof(ThingFrameView, clipboard) == 64 && offsetof(ThingFrameView, wants_pointer) == 72 && offsetof(ThingFrameView, wants_wheel) == 76 &&
      offsetof(ThingFrameView, wants_pointer_handler) == 80 && offsetof(ThingFrameView, over_surface) == 84 &&
      offsetof(ThingFrameView, dragging) == 88 && offsetof(ThingFrameView, drag_over_surface) == 92 &&
      offsetof(ThingFrameView, wants_keyboard) == 96 && offsetof(ThingFrameView, cursor_shape) == 100 &&
      offsetof(ThingFrameView, is_confirming) == 104 && offsetof(ThingFrameView, ime) == 108 &&
      offsetof(ThingFrameView, _pad) == 172);
CHECK_ABI(compile_err, sizeof(ThingCompileError) == 80 && offsetof(ThingCompileError, retiring_epoch) == 0 &&
      offsetof(ThingCompileError, wait_for_frame_id) == 8 && offsetof(ThingCompileError, frame_id) == 16 &&
      offsetof(ThingCompileError, completed_frame_id) == 24 && offsetof(ThingCompileError, prev_id) == 32 &&
      offsetof(ThingCompileError, got_id) == 40 && offsetof(ThingCompileError, kind) == 48 &&
      offsetof(ThingCompileError, font_id) == 52 && offsetof(ThingCompileError, needed) == 56 &&
      offsetof(ThingCompileError, free_texels) == 60 && offsetof(ThingCompileError, texels) == 64 &&
      offsetof(ThingCompileError, cap) == 68 && offsetof(ThingCompileError, offset) == 72 &&
      offsetof(ThingCompileError, total_texels) == 76);

int main(void) {{
    (void)sizeof(thing_host_wants_wheel_delta((const ThingHost*)0, 0.0f, 0.0f, 0.0f, 0.0f, (uint8_t*)0));
    (void)sizeof(thing_host_reset_store((ThingHost*)0));
    return 0;
}}
"#,
        hdr = hdr.to_string_lossy().replace('\\', "/")
    );
    std::fs::write(&c_src, c_code).unwrap();
    let cc_env = std::env::var("CC").ok().filter(|s| !s.trim().is_empty());
    let path_env = std::env::var_os("PATH");
    let candidates: Vec<PathBuf> = match cc_env {
        Some(cc) => vec![resolve_cc_candidate_in(&cc, path_env.as_deref())],
        None if cfg!(windows) => ["cl.exe", "gcc", "clang", "cc"]
            .into_iter()
            .filter_map(|name| resolve_on_path(name).or_else(|| Some(PathBuf::from(name))))
            .collect(),
        None => ["cc", "gcc", "clang"]
            .into_iter()
            .map(PathBuf::from)
            .collect(),
    };
    let mut compile = None;
    let mut used_compiler = std::path::PathBuf::new();
    for compiler in &candidates {
        let is_cl = compiler
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|stem| stem.eq_ignore_ascii_case("cl"));
        let mut cmd = Command::new(compiler);
        if is_cl {
            cmd.args(["/nologo", "/std:c11", "/W4", "/WX"])
                .arg(format!("/Fe:{}", exe.display()))
                .arg(format!("/Fo:{}", obj.display()))
                .arg(&c_src);
        } else {
            cmd.args(["-std=c99", "-Wall", "-Wextra", "-Werror"])
                .arg(&c_src)
                .arg("-o")
                .arg(&exe);
        }
        match cmd.output() {
            Ok(out) => {
                used_compiler = compiler.clone();
                compile = Some(out);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => panic!("failed to invoke C compiler '{}': {e}", compiler.display()),
        }
    }
    let compile = compile.unwrap_or_else(|| {
        panic!("no C compiler found among {candidates:?} to verify C header parity")
    });
    assert!(
        compile.status.success(),
        "C ABI compile failed with {}:\nstdout: {}\nstderr: {}",
        used_compiler.display(),
        String::from_utf8_lossy(&compile.stdout),
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(&exe).output().expect("run check_abi");
    assert!(
        run.status.success(),
        "C99 ABI check failed:\nstderr: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn thing_ffi_shader_source_all_langs_no_wgsl() {
    unsafe {
        let mut ptr = ptr::null();
        let mut len = 0u32;
        assert_eq!(thing_ffi_harfbuzz_version(&mut ptr, &mut len), THING_OK);
        let ver = std::str::from_utf8(slice::from_raw_parts(ptr, len as usize)).unwrap();
        assert!(ver.starts_with("15.2."), "expected 15.2.x, got {ver:?}");

        let sentinel = b"x".as_ptr();
        ptr = sentinel;
        assert_eq!(thing_ffi_harfbuzz_version(&mut ptr, ptr::null_mut()), THING_ERR_NULL);
        assert!(ptr.is_null(), "non-null out_ptr must be cleared on error");
        ptr = sentinel;
        len = 99;
        assert_eq!(thing_ffi_harfbuzz_version(ptr::null_mut(), &mut len), THING_ERR_NULL);
        assert_eq!(len, 0, "non-null out_len must be cleared on error");

        let langs = [THING_SHADER_LANG_GLSL, THING_SHADER_LANG_HLSL, THING_SHADER_LANG_MSL];
        let mut non_empty = 0usize;
        let mut empty = 0usize;

        for lang in langs {
            // Vertex x Shared (non-empty)
            assert_eq!(
                thing_ffi_shader_source(THING_SHADER_STAGE_VERTEX, THING_SHADER_KIND_SHARED, lang, &mut ptr, &mut len),
                THING_OK
            );
            assert!(len > 0 && !ptr.is_null());
            let vs = std::str::from_utf8(slice::from_raw_parts(ptr, len as usize)).unwrap();
            assert!(vs.contains("hb_gpu_dilate"));
            non_empty += 1;

            // Vertex x {Draw, Paint} (empty "")
            for kind in [THING_SHADER_KIND_DRAW, THING_SHADER_KIND_PAINT] {
                ptr = sentinel;
                len = 77;
                assert_eq!(
                    thing_ffi_shader_source(THING_SHADER_STAGE_VERTEX, kind, lang, &mut ptr, &mut len),
                    THING_OK
                );
                assert_eq!(len, 0);
                assert!(ptr.is_null());
                empty += 1;
            }

            // Fragment x Shared (non-empty, verbatim with #ifndef HB_GPU_NO_MSAA)
            assert_eq!(
                thing_ffi_shader_source(THING_SHADER_STAGE_FRAGMENT, THING_SHADER_KIND_SHARED, lang, &mut ptr, &mut len),
                THING_OK
            );
            assert!(len > 0 && !ptr.is_null());
            let fs = std::str::from_utf8(slice::from_raw_parts(ptr, len as usize)).unwrap();
            assert!(fs.contains("#ifndef HB_GPU_NO_MSAA"));
            assert!(!fs.starts_with("#define HB_GPU_NO_MSAA"));
            non_empty += 1;

            // Fragment x Draw (non-empty)
            assert_eq!(
                thing_ffi_shader_source(THING_SHADER_STAGE_FRAGMENT, THING_SHADER_KIND_DRAW, lang, &mut ptr, &mut len),
                THING_OK
            );
            assert!(len > 0 && !ptr.is_null());
            let fd = std::str::from_utf8(slice::from_raw_parts(ptr, len as usize)).unwrap();
            assert!(fd.contains("hb_gpu_draw"));
            non_empty += 1;

            // Fragment x Paint (non-empty)
            assert_eq!(
                thing_ffi_shader_source(THING_SHADER_STAGE_FRAGMENT, THING_SHADER_KIND_PAINT, lang, &mut ptr, &mut len),
                THING_OK
            );
            assert!(len > 0 && !ptr.is_null());
            let fp = std::str::from_utf8(slice::from_raw_parts(ptr, len as usize)).unwrap();
            assert!(fp.contains("hb_gpu_paint") || fp.contains("_hb_gpu_stop_color"));
            non_empty += 1;
        }

        assert_eq!(non_empty, 12);
        assert_eq!(empty, 6);

        // WGSL (lang=3) and invalid args return THING_ERR_INVALID_ARG and zero out_*
        for (st, kd, lg) in [(0, 0, 3), (1, 0, 3), (1, 1, 99), (2, 0, 0), (0, 3, 0)] {
            ptr = sentinel;
            len = 55;
            assert_eq!(thing_ffi_shader_source(st, kd, lg, &mut ptr, &mut len), THING_ERR_INVALID_ARG);
            assert!(ptr.is_null());
            assert_eq!(len, 0);
        }
        ptr = sentinel;
        assert_eq!(thing_ffi_shader_source(0, 0, 0, &mut ptr, ptr::null_mut()), THING_ERR_NULL);
        assert!(ptr.is_null());
        len = 55;
        assert_eq!(thing_ffi_shader_source(0, 0, 0, ptr::null_mut(), &mut len), THING_ERR_NULL);
        assert_eq!(len, 0);
    }
}

#[test]
fn null_and_error_boundary_safety() {
    unsafe {
        thing_host_destroy(ptr::null_mut());
        let valid_atlas = default_atlas_cfg();
        let cfg = host_cfg("c", 0, valid_atlas);
        assert_eq!(thing_host_create(&cfg, ptr::null_mut()), THING_ERR_NULL);

        let mut host = b"dummy".as_ptr() as *mut ThingHost;
        assert_eq!(thing_host_create(ptr::null(), &mut host), THING_ERR_NULL);
        assert!(host.is_null(), "out_host must be cleared to NULL on error");

        let mut bad_cfg = host_cfg("", 0, valid_atlas);
        bad_cfg.client_ptr = ptr::null();
        bad_cfg.client_len = 3;
        assert_eq!(thing_host_create(&bad_cfg, &mut host), THING_ERR_NULL);
        assert!(host.is_null());

        let bad_utf8 = [0xFFu8, 0xFE];
        let bad_utf8_cfg = ThingHostConfig {
            client_ptr: bad_utf8.as_ptr(),
            client_len: 2,
            timeout_ms: 0,
            atlas: valid_atlas,
            text_change_debounce_ms: 0,
            stream_timeout_ms: 0,
        };
        assert_eq!(thing_host_create(&bad_utf8_cfg, &mut host), THING_ERR_INVALID_UTF8);
        assert!(host.is_null());

        // Invalid ThingAtlasConfig variants.
        for bad_atlas in [
            ThingAtlasConfig { layout: 2, ..valid_atlas },
            ThingAtlasConfig { texel_format: 2, ..valid_atlas },
            ThingAtlasConfig { layout: THING_ATLAS_LAYOUT_LINEAR, tex2d_width: 64, ..valid_atlas },
            ThingAtlasConfig { total_texels: 0, persistent_texels: 0, reset_watermark_texels: 0, ..valid_atlas },
            ThingAtlasConfig { persistent_texels: valid_atlas.total_texels + 1, ..valid_atlas },
            ThingAtlasConfig { reset_watermark_texels: valid_atlas.persistent_texels + 1, ..valid_atlas },
            ThingAtlasConfig { layout: THING_ATLAS_LAYOUT_TEX2D, tex2d_width: 0, ..valid_atlas },
            ThingAtlasConfig { layout: THING_ATLAS_LAYOUT_TEX2D, tex2d_width: 12, ..valid_atlas },
        ] {
            let c = host_cfg("test", 0, bad_atlas);
            assert_eq!(thing_host_create(&c, &mut host), THING_ERR_INVALID_ARG);
            assert!(host.is_null());
        }

        assert_eq!(thing_host_create(&host_cfg("test", 0, valid_atlas), &mut host), THING_OK);
        assert!(!host.is_null());
        assert_eq!(host_err(host), "");

        // NULL host on every entry point; out_* cleared on entry.
        let mut face_id = 77u32;
        let mut font_id = 88u32;
        let mut conf = ThingConfirming { active: 1, surface_len: 5, ..ThingConfirming::default() };
        let mut fv: *const ThingFrameView = ptr::dangling();
        let mut gpu: *const ThingGpuFrameView = ptr::dangling();
        let mut cerr = ThingCompileError { kind: 9, prev_id: 1, got_id: 2, ..ThingCompileError::default() };
        let mut ep = b"x".as_ptr();
        let mut el = 99u32;

        assert_eq!(thing_host_last_error(ptr::null(), &mut ep, &mut el), THING_ERR_NULL);
        assert!(ep.is_null());
        assert_eq!(el, 0);
        ep = b"x".as_ptr();
        assert_eq!(thing_host_last_error(host, &mut ep, ptr::null_mut()), THING_ERR_NULL);
        assert!(ep.is_null());
        el = 99;
        assert_eq!(thing_host_last_error(host, ptr::null_mut(), &mut el), THING_ERR_NULL);
        assert_eq!(el, 0);

        assert_eq!(
            thing_host_register_face(ptr::null_mut(), ptr::null(), 0, 0, &mut face_id, &mut font_id),
            THING_ERR_NULL
        );
        assert_eq!((face_id, font_id), (0, 0));
        assert_eq!(thing_host_set_font_fallback(ptr::null_mut(), ptr::null(), 0), THING_ERR_NULL);
        assert_eq!(thing_host_set_theme(ptr::null_mut(), ptr::null(), 0, ptr::null(), 0, -1.0), THING_ERR_NULL);
        assert_eq!(thing_host_register_schema(ptr::null_mut(), b"s".as_ptr(), 1, ptr::null(), 0), THING_ERR_NULL);
        assert_eq!(
            thing_host_admit_contract(ptr::null_mut(), b"p".as_ptr(), 1, b"s".as_ptr(), 1, b"k".as_ptr(), 1, ptr::null(), 0, b"t".as_ptr(), 1),
            THING_ERR_NULL
        );
        assert_eq!(
            thing_host_admit_state(ptr::null_mut(), b"p".as_ptr(), 1, b"s".as_ptr(), 1, b"k".as_ptr(), 1, ptr::null(), 0),
            THING_ERR_NULL
        );
        assert_eq!(thing_host_delete_record(ptr::null_mut(), b"p".as_ptr(), 1, b"s".as_ptr(), 1, b"k".as_ptr(), 1), THING_ERR_NULL);
        assert_eq!(
            thing_host_refuse_record(ptr::null_mut(), b"p".as_ptr(), 1, b"s".as_ptr(), 1, b"k".as_ptr(), 1, b"d".as_ptr(), 1),
            THING_ERR_NULL
        );
        assert_eq!(thing_host_purge_records(ptr::null_mut(), b"p".as_ptr(), 1, b"s".as_ptr(), 1), THING_ERR_NULL);
        assert_eq!(thing_host_show_surface(ptr::null_mut(), b"p".as_ptr(), 1, b"k".as_ptr(), 1), THING_ERR_NULL);
        assert_eq!(thing_host_clear_surface(ptr::null_mut(), 1), THING_ERR_NULL);
        assert_eq!(thing_host_clear_focus(ptr::null_mut()), THING_ERR_NULL);
        assert_eq!(thing_host_reset_drafts(ptr::null_mut(), ptr::null(), 0, 1), THING_ERR_NULL);
        assert_eq!(thing_host_push_input(ptr::null_mut(), &make_input(THING_INPUT_POINTER_CANCEL)), THING_ERR_NULL);
        assert_eq!(thing_host_confirm(ptr::null_mut(), 1, 0), THING_ERR_NULL);
        assert_eq!(thing_host_confirming(ptr::null_mut(), &mut conf), THING_ERR_NULL);
        assert_eq!(conf, ThingConfirming::default());
        assert_eq!(thing_host_resume(ptr::null_mut(), b"x".as_ptr(), 1, 0), THING_ERR_NULL);
        assert_eq!(thing_host_step(ptr::null_mut(), 0, 100.0, 100.0, 1.0, &mut fv), THING_ERR_NULL);
        assert!(fv.is_null());
        assert_eq!(thing_host_compile_gpu(ptr::null_mut(), 1, 0, &mut gpu, &mut cerr), THING_ERR_NULL);
        assert!(gpu.is_null());
        assert_eq!(cerr, ThingCompileError::default());

        // register_face boundaries: NULL outs, (NULL, 0) -> INVALID_FONT + zeroed outs, (NULL, 3) -> NULL, bad font -> INVALID_FONT.
        face_id = 55;
        font_id = 66;
        assert_eq!(thing_host_register_face(host, b"abc".as_ptr(), 3, 0, &mut face_id, ptr::null_mut()), THING_ERR_NULL);
        assert_eq!(face_id, 0);
        assert!(host_err(host).contains("out_font_id"));
        assert_eq!(thing_host_register_face(host, b"abc".as_ptr(), 3, 0, ptr::null_mut(), &mut font_id), THING_ERR_NULL);
        assert_eq!(font_id, 0);
        assert!(host_err(host).contains("out_face_id"));

        face_id = 55;
        font_id = 66;
        assert_eq!(thing_host_register_face(host, ptr::null(), 0, 0, &mut face_id, &mut font_id), THING_ERR_INVALID_FONT);
        assert_eq!((face_id, font_id), (0, 0));
        assert!(!host_err(host).is_empty());

        face_id = 55;
        font_id = 66;
        assert_eq!(thing_host_register_face(host, ptr::null(), 3, 0, &mut face_id, &mut font_id), THING_ERR_NULL);
        assert_eq!((face_id, font_id), (0, 0));

        assert_eq!(thing_host_register_face(host, b"not a font".as_ptr(), 10, 0, &mut face_id, &mut font_id), THING_ERR_INVALID_FONT);
        assert!(!host_err(host).is_empty());

        let mono = font_bytes("UbuntuSansMono.ttf");
        assert_eq!(thing_host_register_face(host, mono.as_ptr(), mono.len() as u32, 99, &mut face_id, &mut font_id), THING_ERR_INVALID_FONT);
        assert_eq!(thing_host_register_face(host, mono.as_ptr(), mono.len() as u32, 0, &mut face_id, &mut font_id), THING_OK);
        assert_eq!((face_id, font_id), (0, 0));

        // compile_gpu before step -> THING_ERR_NO_FRAME (with out_err != NULL and out_err == NULL).
        gpu = ptr::dangling();
        cerr = ThingCompileError { kind: 7, ..ThingCompileError::default() };
        assert_eq!(thing_host_compile_gpu(host, 1, 0, &mut gpu, &mut cerr), THING_ERR_NO_FRAME);
        assert!(gpu.is_null());
        assert_eq!(cerr, ThingCompileError::default());
        assert_eq!(thing_host_compile_gpu(host, 1, 0, &mut gpu, ptr::null_mut()), THING_ERR_NO_FRAME);
        assert!(gpu.is_null());

        // frame_id == 0 rejected with THING_ERR_INVALID_ARG.
        assert_eq!(thing_host_compile_gpu(host, 0, 0, &mut gpu, &mut cerr), THING_ERR_INVALID_ARG);
        assert!(gpu.is_null());

        // fallback validation: inherit_axes!=0 && axes_len!=0, unknown face_id, bad axis, clear with len=0.
        let axis = ThingFontAxis { tag: tag_u32(b"wght"), value: 600.0 };
        let bad_fb_both = ThingFallbackFont { axes_ptr: &axis, face_id: 0, inherit_axes: 1, axes_len: 1, _pad: 0 };
        assert_eq!(thing_host_set_font_fallback(host, &bad_fb_both, 1), THING_ERR_INVALID_ARG);
        let bad_fb_face = ThingFallbackFont { axes_ptr: ptr::null(), face_id: 999, inherit_axes: 1, axes_len: 0, _pad: 0 };
        assert_eq!(thing_host_set_font_fallback(host, &bad_fb_face, 1), THING_ERR_INVALID_ARG);
        let bad_axis = ThingFontAxis { tag: tag_u32(b"wght"), value: f32::NAN };
        let bad_fb_axis = ThingFallbackFont { axes_ptr: &bad_axis, face_id: 0, inherit_axes: 0, axes_len: 1, _pad: 0 };
        assert_eq!(thing_host_set_font_fallback(host, &bad_fb_axis, 1), THING_ERR_INVALID_ARG);
        assert_eq!(thing_host_set_font_fallback(host, ptr::null(), 0), THING_OK);

        // Theme atomicity & validation: establish a valid theme, then attempt invalid updates (unknown font_id, bad axis, bad feature, bad shadow).
        let base_color = ThingThemeColor {
            name_ptr: b"thing.surface".as_ptr(),
            name_len: 13,
            color: ThingRgba { r: 11, g: 22, b: 33, a: 255 },
        };
        let base_style = ThingThemeStyle {
            name_ptr: b"thing.text".as_ptr(),
            name_len: 10,
            color: ThingRgba { r: 200, g: 210, b: 220, a: 255 },
            has_font: 1,
            font_id: 0,
            size: 16.0,
            ..ThingThemeStyle::default()
        };
        assert_eq!(thing_host_set_theme(host, &base_color, 1, &base_style, 1, 6.0), THING_OK);

        assert_eq!(thing_host_set_theme(host, ptr::null(), 0, ptr::null(), 0, f32::NAN), THING_ERR_INVALID_ARG);
        let bad_size = ThingThemeStyle { size: 0.0, ..base_style };
        assert_eq!(thing_host_set_theme(host, ptr::null(), 0, &bad_size, 1, -1.0), THING_ERR_INVALID_ARG);
        let bad_font = ThingThemeStyle { font_id: 99, ..base_style };
        assert_eq!(thing_host_set_theme(host, ptr::null(), 0, &bad_font, 1, -1.0), THING_ERR_INVALID_ARG);
        let bad_axis_st = ThingThemeStyle { axes_ptr: &bad_axis, axes_len: 1, ..base_style };
        assert_eq!(thing_host_set_theme(host, ptr::null(), 0, &bad_axis_st, 1, -1.0), THING_ERR_INVALID_ARG);
        let bad_feat = ThingFontFeature { tag: tag_u32(b"liga"), value: 1, start: 5, end: 2 };
        let bad_feat_st = ThingThemeStyle { features_ptr: &bad_feat, features_len: 1, ..base_style };
        assert_eq!(thing_host_set_theme(host, ptr::null(), 0, &bad_feat_st, 1, -1.0), THING_ERR_INVALID_ARG);
        let bad_shadow_st = ThingThemeStyle {
            has_shadow: 1,
            shadow: ThingDropShadow { offset_x: 0.0, offset_y: 1.0, blur_px: -1.0, color: ThingRgba::default() },
            ..base_style
        };
        assert_eq!(thing_host_set_theme(host, ptr::null(), 0, &bad_shadow_st, 1, -1.0), THING_ERR_INVALID_ARG);

        // reset_drafts contradictory & empty arguments.
        assert_eq!(thing_host_reset_drafts(host, b"surf".as_ptr(), 4, 1), THING_ERR_INVALID_ARG);
        assert_eq!(thing_host_reset_drafts(host, ptr::null(), 0, 0), THING_ERR_INVALID_ARG);
        assert_eq!(thing_host_reset_drafts(host, ptr::null(), 0, 1), THING_OK);

        // Invalid input enums / resume / step non-finite viewport.
        assert_eq!(thing_host_push_input(host, ptr::null()), THING_ERR_NULL);
        assert_eq!(thing_host_push_input(host, &make_input(99)), THING_ERR_INVALID_ARG);
        let mut bad_txt = make_input(THING_INPUT_TEXT);
        bad_txt.text_ptr = bad_utf8.as_ptr();
        bad_txt.text_len = 2;
        assert_eq!(thing_host_push_input(host, &bad_txt), THING_ERR_INVALID_UTF8);
        assert_eq!(thing_host_resume(host, ptr::null(), 0, 0), THING_ERR_CODEC);

        fv = ptr::dangling();
        assert_eq!(thing_host_step(host, 0, f32::NAN, 100.0, 1.0, &mut fv), THING_ERR_INVALID_ARG);
        assert!(fv.is_null());

        // Step once, compile_gpu succeeds, then a failed compile_gpu (frame_id=0 or out_gpu=NULL) clears prior out_gpu.
        assert_eq!(thing_host_step(host, 0, 100.0, 100.0, 1.0, &mut fv), THING_OK);
        assert!(!fv.is_null());
        assert_eq!(thing_host_compile_gpu(host, 1, 0, &mut gpu, ptr::null_mut()), THING_OK);
        assert!(!gpu.is_null());
        assert_eq!(thing_host_compile_gpu(host, 0, 0, &mut gpu, &mut cerr), THING_ERR_INVALID_ARG);
        assert!(gpu.is_null());

        thing_host_destroy(host);
    }
}

#[test]
fn multi_instance_send_isolation() {
    struct SendHost(*mut ThingHost);
    // SAFETY: ThingHost is Send and each thread owns its distinct instance exclusively.
    unsafe impl Send for SendHost {}

    fn assert_send<T: Send>() {}
    assert_send::<ThingHost>();

    let mono = font_bytes("UbuntuSansMono.ttf");
    let var = font_bytes("UbuntuSans[wdth,wght].ttf");

    let run_host = |label: &'static str, first_font: Vec<u8>, second_font: Vec<u8>| -> (u32, u32, String) {
        let mut host = ptr::null_mut();
        let cfg = host_cfg(label, 0, default_atlas_cfg());
        assert_eq!(unsafe { thing_host_create(&cfg, &mut host) }, THING_OK);
        let wrapped = SendHost(host);
        std::thread::spawn(move || {
            let wrapped = wrapped;
            let host = wrapped.0;
            let mut face0 = 99u32;
            let mut font0 = 99u32;
            let mut face1 = 99u32;
            let mut font1 = 99u32;
            assert_eq!(
                unsafe { thing_host_register_face(host, first_font.as_ptr(), first_font.len() as u32, 0, &mut face0, &mut font0) },
                THING_OK
            );
            assert_eq!(
                unsafe { thing_host_register_face(host, second_font.as_ptr(), second_font.len() as u32, 0, &mut face1, &mut font1) },
                THING_OK
            );

            let doc = SurfaceDocument {
                provider_id: String::from(PROVIDER),
                label: seg(label),
                version: ver(1),
                title: label.into(),
                root: boxed("root", vec![text("t", label)]),
                commands: vec![],
                shortcuts: vec![],
                styles: None,
            };
            let bytes = payload(&doc);
            let key = doc.record_key();
            unsafe {
                assert_eq!(
                    thing_host_admit_contract(
                        host,
                        PROVIDER.as_ptr(),
                        PROVIDER.len() as u32,
                        SurfaceDocument::SCHEMA_NAME.as_ptr(),
                        SurfaceDocument::SCHEMA_NAME.len() as u32,
                        key.as_ptr(),
                        key.len() as u32,
                        bytes.as_ptr(),
                        bytes.len() as u32,
                        PINNED_CLOCK.as_ptr(),
                        PINNED_CLOCK.len() as u32,
                    ),
                    THING_OK
                );
                assert_eq!(
                    thing_host_show_surface(host, PROVIDER.as_ptr(), PROVIDER.len() as u32, key.as_ptr(), key.len() as u32),
                    THING_OK
                );
                let mut fv: *const ThingFrameView = ptr::null();
                assert_eq!(thing_host_step(host, 10, 320.0, 200.0, 1.0, &mut fv), THING_OK);
                let mut gpu: *const ThingGpuFrameView = ptr::null();
                assert_eq!(thing_host_compile_gpu(host, 1, 0, &mut gpu, ptr::null_mut()), THING_OK);
                let gpu_view = &*gpu;
                assert_eq!(gpu_view.atlas_epoch, 1);
                assert_eq!(gpu_view.atlas_delta.epoch, 1);
                assert_eq!(gpu_view.atlas_delta.full_reset, 0);
                let batches = slice::from_raw_parts(gpu_view.batches_ptr, gpu_view.batches_len as usize);
                assert!(batches.iter().any(|b| b.kind == THING_BATCH_HBGPU_DRAW && b.count > 0));
                thing_host_destroy(host);
            }
            (font0, font1, label.to_string())
        })
        .join()
        .unwrap()
    };

    let (a0, a1, la) = run_host("alpha", mono.clone(), var.clone());
    let (b0, b1, lb) = run_host("beta", var, mono);
    assert_eq!((a0, a1, la.as_str()), (0, 1, "alpha"));
    assert_eq!((b0, b1, lb.as_str()), (0, 1, "beta"));
}

#[test]
fn end_to_end_ffi_flow_with_real_font_and_msgpack() {
    let mono = font_bytes("UbuntuSansMono.ttf");
    let var = font_bytes("UbuntuSans[wdth,wght].ttf");
    unsafe {
        // Part A: Rgba16I + Tex2D row-split chunking & byte-copy check.
        let tex2d_atlas = ThingAtlasConfig {
            total_texels: 16384,
            persistent_texels: 12288,
            reset_watermark_texels: 10240,
            layout: THING_ATLAS_LAYOUT_TEX2D,
            tex2d_width: 16, // Small power-of-2 width forces row-split chunks.
            texel_format: THING_ATLAS_FORMAT_RGBA16I,
        };
        let mut tex2d_host = ptr::null_mut();
        assert_eq!(thing_host_create(&host_cfg("renderer.tex2d", 5000, tex2d_atlas), &mut tex2d_host), THING_OK);
        let (mut f0, mut k0) = (0u32, 0u32);
        assert_eq!(thing_host_register_face(tex2d_host, mono.as_ptr(), mono.len() as u32, 0, &mut f0, &mut k0), THING_OK);
        let tex2d_doc = SurfaceDocument {
            provider_id: String::from(PROVIDER),
            label: seg("tex2d"),
            version: ver(1),
            title: "tex2d".into(),
            root: boxed("root", vec![text("t", "RowSplitTex2D")]),
            commands: vec![],
            shortcuts: vec![],
            styles: None,
        };
        let td_bytes = payload(&tex2d_doc);
        let td_key = tex2d_doc.record_key();
        assert_eq!(
            thing_host_admit_contract(
                tex2d_host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                SurfaceDocument::SCHEMA_NAME.as_ptr(),
                SurfaceDocument::SCHEMA_NAME.len() as u32,
                td_key.as_ptr(),
                td_key.len() as u32,
                td_bytes.as_ptr(),
                td_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_OK
        );
        assert_eq!(thing_host_show_surface(tex2d_host, PROVIDER.as_ptr(), PROVIDER.len() as u32, td_key.as_ptr(), td_key.len() as u32), THING_OK);
        let mut td_fv: *const ThingFrameView = ptr::null();
        assert_eq!(thing_host_step(tex2d_host, 100, 320.0, 200.0, 1.0, &mut td_fv), THING_OK);
        let mut td_gpu: *const ThingGpuFrameView = ptr::null();
        assert_eq!(thing_host_compile_gpu(tex2d_host, 1, 0, &mut td_gpu, ptr::null_mut()), THING_OK);
        let td_view = &*td_gpu;
        assert_eq!(td_view.atlas_layout, THING_ATLAS_LAYOUT_TEX2D);
        assert_eq!(td_view.atlas_tex2d_width, 16);
        assert_eq!(td_view.atlas_epoch, 1);
        assert_eq!(td_view.atlas_delta.full_reset, 0);
        assert_eq!(td_view.atlas_delta.texel_format, THING_ATLAS_FORMAT_RGBA16I);
        let td_chunks = slice::from_raw_parts(td_view.atlas_delta.chunks_ptr, td_view.atlas_delta.chunks_len as usize);
        assert!(!td_chunks.is_empty());
        assert!(td_chunks.iter().any(|c| (c.dst_texel_offset & 15) + c.texel_len <= 16));
        assert!(td_chunks.iter().all(|c| c.byte_len == c.texel_len * 8));
        thing_host_destroy(tex2d_host);

        // Part B: Full E2E with Rgba32I + Linear, fallback storage/layout, live theme axes/features/palette/shadow,
        // v2 PathNode/gradient/radii/shadow, input/IME/confirm/resume, clear_focus/reset_drafts/clear_surface(1),
        // PersistentAtlasFull -> abort_frame -> ResetPending -> NonMonotonic* -> retry epoch=2, and stroked PathNode.
        let mut host = ptr::null_mut();
        assert_eq!(thing_host_create(&host_cfg("renderer.ffi", 5000, default_atlas_cfg()), &mut host), THING_OK);

        let mut face0 = 99u32;
        let mut font0 = 99u32;
        assert_eq!(thing_host_register_face(host, mono.as_ptr(), mono.len() as u32, 0, &mut face0, &mut font0), THING_OK);
        assert_eq!((face0, font0), (0, 0));
        // Re-registering same face deduplicates cleanly.
        let (mut face0_dup, mut font0_dup) = (99u32, 99u32);
        assert_eq!(thing_host_register_face(host, mono.as_ptr(), mono.len() as u32, 0, &mut face0_dup, &mut font0_dup), THING_OK);
        assert_eq!((face0_dup, font0_dup), (0, 0));

        let mut face1 = 99u32;
        let mut font1 = 99u32;
        assert_eq!(thing_host_register_face(host, var.as_ptr(), var.len() as u32, 0, &mut face1, &mut font1), THING_OK);
        assert_eq!((face1, font1), (1, 1));

        // Configure fallback chain for layout, measurement, and GPU glyph encoding.
        let fb_entries = [ThingFallbackFont {
            axes_ptr: ptr::null(),
            face_id: face0,
            inherit_axes: 1,
            axes_len: 0,
            _pad: 0,
        }];
        assert_eq!(thing_host_set_font_fallback(host, fb_entries.as_ptr(), fb_entries.len() as u32), THING_OK);

        let color_name = b"thing.surface";
        let color = ThingThemeColor {
            name_ptr: color_name.as_ptr(),
            name_len: color_name.len() as u32,
            color: ThingRgba { r: 16, g: 18, b: 24, a: 255 },
        };
        let style_name = b"thing.text";
        let axes = [ThingFontAxis { tag: tag_u32(b"wght"), value: 700.0 }];
        let feats = [ThingFontFeature { tag: tag_u32(b"calt"), value: 1, start: 0, end: u32::MAX }];
        let style_entry = ThingThemeStyle {
            name_ptr: style_name.as_ptr(),
            axes_ptr: axes.as_ptr(),
            features_ptr: feats.as_ptr(),
            name_len: style_name.len() as u32,
            color: ThingRgba { r: 240, g: 242, b: 250, a: 255 },
            has_font: 1,
            font_id: font1,
            size: 20.0,
            bold: 0,
            italic: 0,
            underline: 0,
            axes_len: axes.len() as u32,
            features_len: feats.len() as u32,
            has_palette: 1,
            palette: 0,
            has_shadow: 1,
            shadow: ThingDropShadow {
                offset_x: 1.0,
                offset_y: 2.0,
                blur_px: 3.0,
                color: ThingRgba { r: 0, g: 0, b: 0, a: 160 },
            },
            _pad: 0,
        };
        assert_eq!(thing_host_set_theme(host, &color, 1, &style_entry, 1, 8.0), THING_OK);

        // Register schema and admit state.
        let members = [
            ThingStateMember { name_ptr: b"Title".as_ptr(), name_len: 5, slot: 0, ..ThingStateMember::default() },
            ThingStateMember { name_ptr: b"Count".as_ptr(), name_len: 5, slot: 1, ..ThingStateMember::default() },
            ThingStateMember { name_ptr: b"Choice".as_ptr(), name_len: 6, slot: 2, ..ThingStateMember::default() },
            ThingStateMember { name_ptr: b"Series".as_ptr(), name_len: 6, slot: 3, ..ThingStateMember::default() },
        ];
        assert_eq!(
            thing_host_register_schema(host, STATE_SCHEMA.as_ptr(), STATE_SCHEMA.len() as u32, members.as_ptr(), members.len() as u32),
            THING_OK
        );
        let state_bytes = rmp_serde::to_vec(&("Hello FFI", 7i64, "a", vec![1.0f64, 3.0, 2.0])).unwrap();
        assert_eq!(
            thing_host_admit_state(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                STATE_SCHEMA.as_ptr(),
                STATE_SCHEMA.len() as u32,
                b"state-1".as_ptr(),
                7,
                state_bytes.as_ptr(),
                state_bytes.len() as u32,
            ),
            THING_OK
        );

        let catalog = AssetCatalog {
            provider_id: String::from(PROVIDER),
            catalog_id: seg("icons"),
            version: ver(1),
            assets: vec![AssetEntry {
                id: "logo".into(),
                media_type: "image/png".into(),
                uri: "asset://icon.png".into(),
                width: count(32),
                height: count(24),
            }],
        };
        let cat_bytes = payload(&catalog);
        let cat_key = catalog.record_key();
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                AssetCatalog::SCHEMA_NAME.as_ptr(),
                AssetCatalog::SCHEMA_NAME.len() as u32,
                cat_key.as_ptr(),
                cat_key.len() as u32,
                cat_bytes.as_ptr(),
                cat_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_OK
        );

        let bound_title = thing_contract::ValString::Bind(Bind {
            source: StateSource::Record(StateRef {
                provider: Some(String::from(PROVIDER)),
                schema: String::from(STATE_SCHEMA),
                key: String::from("state-1"),
            }),
            member: path(&["Title"]),
            format: None,
            transform: None,
        });
        let series_bind = Bind {
            source: StateSource::Record(StateRef {
                provider: Some(String::from(PROVIDER)),
                schema: String::from(STATE_SCHEMA),
                key: String::from("state-1"),
            }),
            member: path(&["Series"]),
            format: None,
            transform: None,
        };
        let mut panel_style = style();
        panel_style.size = Size2 { width: px(200.0), height: px(36.0) };
        panel_style.margin = edges(px(0.0));
        panel_style.padding = edges(px(4.0));
        panel_style.gap = size2(px(0.0), px(0.0));
        panel_style.grow = non_neg(0.0);
        panel_style.overflow = Overflow::Clip;
        let panel_box = Node::Box(BoxNode {
            common: common("panel"),
            style: panel_style,
            paint: Paint {
                background: Some(FillPaint::Gradient(Gradient {
                    gradient_kind: GradientKind::Linear(LinearGradient {
                        start_x: fin(0.0),
                        start_y: fin(0.0),
                        end_x: fin(1.0),
                        end_y: fin(0.0),
                        units: None,
                    }),
                    stops: vec![
                        GradientStop { offset: fin(0.0), color: ColorVal::Rgba(rgba_u8(30, 40, 50, 255)) },
                        GradientStop { offset: fin(1.0), color: ColorVal::Rgba(rgba_u8(60, 80, 100, 255)) },
                    ],
                })),
                border: Some(Border {
                    fill: solid(ColorVal::Rgba(rgba_u8(200, 100, 50, 255))),
                    width: val_f64(2.0),
                }),
                radii: CornerRadii { tl: val_f64(6.0), tr: val_f64(10.0), br: val_f64(6.0), bl: val_f64(2.0) },
                shadow: Some(DropShadow {
                    offset_x: val_f64(2.0),
                    offset_y: val_f64(3.0),
                    blur_px: val_f64(4.0),
                    color: ColorVal::Rgba(rgba_u8(0, 0, 0, 120)),
                }),
            },
            role: Role::Group,
            children: vec![Node::Text(TextNode {
                common: common("panel-txt"),
                content: lit_text("Clipped"),
                style_token: "thing.text".into(),
                wrap: false,
                max_lines: None,
                selectable: false,
                axes: vec![],
                features: vec![],
                palette: None,
                ellipsis: None,
                spans: None,
            })],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let filled_path = Node::Path(PathNode {
            common: common("badge-path"),
            width: non_neg(24.0),
            height: non_neg(24.0),
            ops: vec![PathOp::Circle(PathCircle { cx: fin(12.0), cy: fin(12.0), r: non_neg(10.0), stroke_width: None })],
            cache_key: Some(777),
            fill: Some(solid(ColorVal::Rgba(rgba_u8(90, 180, 250, 255)))),
            stroke: None,
            stroke_paint: None,
            shadow: None,
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let mut root_style = style();
        root_style.size = Size2 { width: px(480.0), height: px(500.0) };
        root_style.padding = edges(px(8.0));
        root_style.margin = edges(px(0.0));
        root_style.gap = size2(px(4.0), px(4.0));
        root_style.align_items = ItemAlign::Start;
        root_style.justify_content = ContentAlign::Start;
        let doc = SurfaceDocument {
            provider_id: String::from(PROVIDER),
            label: seg("main"),
            version: ver(1),
            title: "main".into(),
            root: Node::Box(BoxNode {
                common: common("root"),
                style: root_style,
                paint: plain_paint(),
                role: Role::Group,
                children: vec![
                    panel_box,
                    filled_path,
                    Node::Text(TextNode {
                        common: common("title-txt"),
                        content: bound_title,
                        style_token: "unknown.style".into(),
                        wrap: false,
                        max_lines: None,
                        selectable: false,
                        axes: vec![],
                        features: vec![],
                        palette: None,
                        ellipsis: None,
                        spans: None,
                    }),
                    Node::TextInput(TextInputNode {
                        common: common("ti"),
                        input_kind: InputKind::Text,
                        placeholder: lit_text(""),
                        initial: lit_text("hello"),
                        multiline: false,
                        submit: command("submit_text"),
                        on_change: None,
                        enabled: None,
                        read_only: None,
                        max_length: None,
                    }),
                    Node::Select(SelectNode {
                        common: common("sel"),
                        options: OptionList::Literal(LiteralOptions {
                            options: vec![
                                SelectOption { value: "a".into(), label: "Alpha".into() },
                                SelectOption { value: "b".into(), label: "Beta".into() },
                            ],
                        }),
                        value: Bind {
                            source: StateSource::Record(StateRef {
                                provider: Some(String::from(PROVIDER)),
                                schema: String::from(STATE_SCHEMA),
                                key: String::from("state-1"),
                            }),
                            member: path(&["Choice"]),
                            format: None,
                            transform: None,
                        },
                        on_change: command("pick_opt"),
                        enabled: None,
                    }),
                    Node::Button(thing_contract::ButtonNode {
                        common: common("btn"),
                        content: vec![text("btn-txt", "Send")],
                        on_activate: command("do_action"),
                        enabled: lit_bool(true),
                        active: None,
                        tooltip_node: None,
                        arg: None,
                    }),
                    Node::Button(thing_contract::ButtonNode {
                        common: common("btn-ext"),
                        content: vec![text("btn-ext-txt", "Ext")],
                        on_activate: command("open_ext"),
                        enabled: lit_bool(true),
                        active: None,
                        tooltip_node: None,
                        arg: None,
                    }),
                    Node::Embed(EmbedNode {
                        common: common("emb"),
                        slot_kind: "canvas".into(),
                        slot_id: "c1".into(),
                        width: non_neg(40.0),
                        height: non_neg(20.0),
                    }),
                    Node::Image(ImageNode {
                        common: common("img"),
                        catalog: "icons".into(),
                        asset: "logo".into(),
                        fit: ImageFit::Unscaled,
                        alt: lit_text("Icon"),
                        tooltip_node: None,
                    }),
                    Node::Plot(PlotNode {
                        common: common("plot-area"),
                        series: series_bind.clone(),
                        mark: PlotMark::Area,
                        x_min: None,
                        x_max: None,
                        y_min: None,
                        y_max: None,
                        width: None,
                        height: None,
                        on_pointer: None,
                        on_wheel: None,
                        stroke_paint: None,
                        fill_paint: None,
                        stroke_width: None,
                        glow: None,
                        guide_color: None,
                        peak_marker: None,
                        extra_series: None,
                    }),
                    Node::Plot(PlotNode {
                        common: common("plot-line"),
                        series: series_bind,
                        mark: PlotMark::Line,
                        x_min: None,
                        x_max: None,
                        y_min: None,
                        y_max: None,
                        width: None,
                        height: None,
                        on_pointer: None,
                        on_wheel: None,
                        stroke_paint: None,
                        fill_paint: None,
                        stroke_width: None,
                        glow: None,
                        guide_color: None,
                        peak_marker: None,
                        extra_series: None,
                    }),
                    Node::Box(BoxNode {
                        common: common("scroll-box"),
                        style: BoxStyle {
                            size: Size2 { width: px(100.0), height: px(20.0) },
                            margin: edges(px(0.0)),
                            padding: edges(px(0.0)),
                            gap: size2(px(0.0), px(0.0)),
                            shrink: non_neg(0.0),
                            overflow: Overflow::Scroll,
                            ..style()
                        },
                        paint: plain_paint(),
                        role: Role::Group,
                        children: vec![Node::Box(BoxNode {
                            common: common("scroll-inner"),
                            style: BoxStyle {
                                size: Size2 { width: px(100.0), height: px(60.0) },
                                margin: edges(px(0.0)),
                                padding: edges(px(0.0)),
                                gap: size2(px(0.0), px(0.0)),
                                shrink: non_neg(0.0),
                                ..style()
                            },
                            paint: Paint {
                                background: Some(solid(ColorVal::Rgba(rgba_u8(12, 34, 56, 255)))),
                                border: None,
                                radii: radii(0.0),
                                shadow: None,
                            },
                            role: Role::Group,
                            children: vec![],
                            on_pointer: None,
                            on_wheel: None,
                            tooltip_node: None,
                        })],
                        on_pointer: None,
                        on_wheel: None,
                        tooltip_node: None,
                    }),
                ],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            commands: vec![
                CommandDecl {
                    id: String::from("submit_text"),
                    payload_schema: String::from("gamecult.thing.test.submit.v1"),
                    captures: vec![nid("ti")],
                    confirm: None,
                },
                CommandDecl {
                    id: String::from("pick_opt"),
                    payload_schema: String::from("gamecult.thing.test.pick.v1"),
                    captures: vec![],
                    confirm: None,
                },
                CommandDecl {
                    id: String::from("do_action"),
                    payload_schema: String::from("gamecult.thing.test.action.v1"),
                    captures: vec![nid("ti")],
                    confirm: Some("Proceed?".into()),
                },
                CommandDecl {
                    id: String::from("open_ext"),
                    payload_schema: String::from("gamecult.thing.test.ext.v1"),
                    captures: vec![],
                    confirm: None,
                },
            ],
            shortcuts: vec![],
            styles: None,
        };
        let doc_bytes = payload(&doc);
        let doc_key = doc.record_key();
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                SurfaceDocument::SCHEMA_NAME.as_ptr(),
                SurfaceDocument::SCHEMA_NAME.len() as u32,
                doc_key.as_ptr(),
                doc_key.len() as u32,
                doc_bytes.as_ptr(),
                doc_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_OK
        );
        assert_eq!(
            thing_host_show_surface(host, PROVIDER.as_ptr(), PROVIDER.len() as u32, doc_key.as_ptr(), doc_key.len() as u32),
            THING_OK
        );

        let mut frame_id = 1u64;
        let mut completed_id = 0u64;
        let mut fv: *const ThingFrameView = ptr::null();
        let mut gpu: *const ThingGpuFrameView = ptr::null();

        assert_eq!(thing_host_step(host, 1000, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        let v1 = &*fv;
        assert!(v1.diagnostics_len >= 1);
        let v1_diags = slice::from_raw_parts(v1.diagnostics_ptr, v1.diagnostics_len as usize);
        let tok_diag = v1_diags.iter().find(|d| d.code == 18).expect("ThemeTokenUnknown");
        assert_eq!(span_str(v1, tok_diag.node), "title-txt");

        assert_eq!(thing_host_compile_gpu(host, frame_id, completed_id, &mut gpu, ptr::null_mut()), THING_OK);
        completed_id = frame_id;
        frame_id += 1;

        let g1 = &*gpu;
        assert_eq!(g1.atlas_epoch, 1);
        assert_eq!(g1.atlas_layout, THING_ATLAS_LAYOUT_LINEAR);
        assert_eq!(g1.atlas_tex2d_width, 0);
        assert_eq!(g1.atlas_delta.epoch, 1);
        assert_eq!(g1.atlas_delta.frame_id, 1);
        assert_eq!(g1.atlas_delta.full_reset, 0);
        assert_eq!(g1.atlas_delta.texel_format, THING_ATLAS_FORMAT_RGBA32I);

        let chunks1 = slice::from_raw_parts(g1.atlas_delta.chunks_ptr, g1.atlas_delta.chunks_len as usize);
        assert!(!chunks1.is_empty());
        assert!(chunks1.iter().all(|c| c.byte_len == c.texel_len * 16));
        let staging1 = slice::from_raw_parts(g1.atlas_delta.staging_bytes_ptr, g1.atlas_delta.staging_bytes_len as usize);
        // Verify Rgba32I sign extension: at least one 32-bit lane is negative (0xFFFFxxxx).
        let lanes: Vec<i32> = staging1
            .chunks_exact(4)
            .map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        assert!(lanes.iter().any(|&v| v < 0), "expected negative Rgba32I lanes from sign extension");
        assert!(lanes.iter().all(|&v| (i16::MIN as i32..=i16::MAX as i32).contains(&v)));

        let batches1 = slice::from_raw_parts(g1.batches_ptr, g1.batches_len as usize);
        let insts1 = slice::from_raw_parts(g1.instances_ptr, g1.instances_len as usize);
        let clips1 = slice::from_raw_parts(g1.clips_ptr, g1.clips_len as usize);
        let stops1 = slice::from_raw_parts(g1.stops_ptr, g1.stops_len as usize);
        let images1 = slice::from_raw_parts(g1.images_ptr, g1.images_len as usize);
        let embeds1 = slice::from_raw_parts(g1.embeds_ptr, g1.embeds_len as usize);

        assert!(batches1.iter().any(|b| b.kind == THING_BATCH_GRADIENT_RECT));
        assert!(batches1.iter().any(|b| b.kind == THING_BATCH_SOLID_RECT));
        assert!(batches1.iter().any(|b| b.kind == THING_BATCH_HBGPU_DRAW));
        assert!(batches1.iter().any(|b| b.kind == THING_BATCH_IMAGE));
        assert!(batches1.iter().any(|b| b.kind == THING_BATCH_EMBED));
        assert!(!clips1.is_empty());
        assert!(clips1.iter().any(|c| c.radii.tr > c.radii.tl));
        assert!(stops1.len() >= 2);
        assert!(insts1.iter().any(|i| (i.flags & THING_GPU_INSTANCE_FLAG_SHADOW) != 0));
        assert_eq!(images1.len(), 1);
        assert_eq!(gpu_span_str(g1, images1[0].uri), "asset://icon.png");
        assert_eq!(gpu_span_str(g1, images1[0].alt), "Icon");
        assert_eq!(embeds1.len(), 1);
        assert_eq!(gpu_span_str(g1, embeds1[0].slot_kind), "canvas");
        assert_eq!(gpu_span_str(g1, embeds1[0].slot_id), "c1");

        // Locate control bounding boxes from SolidRect stroke instances (panel border, TextInput, Select, btn, btn-ext).
        let border_insts: Vec<&ThingGpuInstance> = insts1
            .iter()
            .filter(|i| i.stroke_width > 0.0 && (i.flags & THING_GPU_INSTANCE_FLAG_SHADOW) == 0)
            .collect();
        assert!(border_insts.len() >= 5);
        let ti_b = border_insts[1].bounds;
        let sel_b = border_insts[2].bounds;
        let btn_b = border_insts[3].bounds;
        let ext_b = border_insts[4].bounds;

        // Click TextInput, type "!", verify IME, test clear_focus & reset_drafts!
        let mut down = make_input(THING_INPUT_POINTER_DOWN);
        down.x = ti_b[0] + 8.0;
        down.y = ti_b[1] + 8.0;
        down.button = THING_BUTTON_PRIMARY;
        let mut up = make_input(THING_INPUT_POINTER_UP);
        up.x = down.x;
        up.y = down.y;
        up.button = THING_BUTTON_PRIMARY;
        let mut end_key = make_input(THING_INPUT_KEY);
        end_key.key_kind = THING_KEY_END;
        let mut txt = make_input(THING_INPUT_TEXT);
        txt.text_ptr = b"!".as_ptr();
        txt.text_len = 1;
        for ev in [down, up, end_key, txt] {
            assert_eq!(thing_host_push_input(host, &ev), THING_OK);
        }
        assert_eq!(thing_host_step(host, 1002, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).ime.active, 1);
        assert_eq!(span_str(&*fv, (*fv).ime.text), "hello!");

        // clear_focus blurs IME without clearing drafts.
        assert_eq!(thing_host_clear_focus(host), THING_OK);
        assert_eq!(thing_host_step(host, 1003, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).ime.active, 0);

        // Re-focus TextInput, then reset_drafts resets "hello!" back to "hello" while keeping focus.
        assert_eq!(thing_host_push_input(host, &down), THING_OK);
        assert_eq!(thing_host_push_input(host, &up), THING_OK);
        assert_eq!(thing_host_step(host, 1004, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).ime.active, 1);
        assert_eq!(thing_host_reset_drafts(host, doc_key.as_ptr(), doc_key.len() as u32, 0), THING_OK);
        assert_eq!(thing_host_step(host, 1005, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).ime.active, 1);
        assert_eq!(span_str(&*fv, (*fv).ime.text), "hello");

        // Re-append "!" for confirming button capture check.
        assert_eq!(thing_host_push_input(host, &end_key), THING_OK);
        assert_eq!(thing_host_push_input(host, &txt), THING_OK);
        assert_eq!(thing_host_step(host, 1006, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        assert_eq!(span_str(&*fv, (*fv).ime.text), "hello!");

        // Select option "Beta" -> outbound CommandInvocation.
        let mut s_down = make_input(THING_INPUT_POINTER_DOWN);
        s_down.x = sel_b[0] + 8.0;
        s_down.y = sel_b[1] + 8.0;
        let mut s_up = make_input(THING_INPUT_POINTER_UP);
        s_up.x = s_down.x;
        s_up.y = s_down.y;
        assert_eq!(thing_host_push_input(host, &s_down), THING_OK);
        assert_eq!(thing_host_push_input(host, &s_up), THING_OK);
        assert_eq!(thing_host_step(host, 1007, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        assert_eq!(thing_host_compile_gpu(host, frame_id, completed_id, &mut gpu, ptr::null_mut()), THING_OK);
        completed_id = frame_id;
        frame_id += 1;

        let g_sel = &*gpu;
        let sel_insts = slice::from_raw_parts(g_sel.instances_ptr, g_sel.instances_len as usize);
        let row0 = sel_insts
            .iter()
            .rev()
            .find(|i| i.stroke_width == 0.0 && i.atlas_offset == 0 && (i.flags & THING_GPU_INSTANCE_FLAG_SHADOW) == 0)
            .unwrap();
        let mut r1_down = make_input(THING_INPUT_POINTER_DOWN);
        r1_down.x = row0.bounds[0] + 8.0;
        r1_down.y = row0.bounds[3] + 4.0;
        let mut r1_up = make_input(THING_INPUT_POINTER_UP);
        r1_up.x = r1_down.x;
        r1_up.y = r1_down.y;
        assert_eq!(thing_host_push_input(host, &r1_down), THING_OK);
        assert_eq!(thing_host_push_input(host, &r1_up), THING_OK);
        assert_eq!(thing_host_step(host, 1008, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).outbound_len, 1);
        let out_spans = slice::from_raw_parts((*fv).outbound_ptr, 1);
        let inv_pick: CommandInvocation = rmp_serde::from_slice(span_bytes(&*fv, out_spans[0])).unwrap();
        assert_eq!(inv_pick.command, String::from("pick_opt"));

        // Confirming button + OpenExternal + Resume roundtrip.
        let mut b_down = make_input(THING_INPUT_POINTER_DOWN);
        b_down.x = btn_b[0] + 8.0;
        b_down.y = btn_b[1] + 8.0;
        let mut b_up = make_input(THING_INPUT_POINTER_UP);
        b_up.x = b_down.x;
        b_up.y = b_down.y;
        assert_eq!(thing_host_push_input(host, &b_down), THING_OK);
        assert_eq!(thing_host_push_input(host, &b_up), THING_OK);
        assert_eq!(thing_host_step(host, 1009, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).is_confirming, 1);
        let mut conf = ThingConfirming::default();
        assert_eq!(thing_host_confirming(host, &mut conf), THING_OK);
        assert_eq!(conf.active, 1);
        assert_eq!(thing_host_confirm(host, 1, 1010), THING_OK);
        assert_eq!(thing_host_step(host, 1011, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).outbound_len, 1);

        let mut e_down = make_input(THING_INPUT_POINTER_DOWN);
        e_down.x = ext_b[0] + 8.0;
        e_down.y = ext_b[1] + 8.0;
        let mut e_up = make_input(THING_INPUT_POINTER_UP);
        e_up.x = e_down.x;
        e_up.y = e_down.y;
        assert_eq!(thing_host_push_input(host, &e_down), THING_OK);
        assert_eq!(thing_host_push_input(host, &e_up), THING_OK);
        assert_eq!(thing_host_step(host, 1012, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        let inv_ext: CommandInvocation = rmp_serde::from_slice(span_bytes(&*fv, *(*fv).outbound_ptr)).unwrap();
        let res_ext = CommandResult::completed(
            &inv_ext,
            Seq::first(),
            None,
            false,
            Some(Effect::OpenExternal(OpenExternalEffect {
                url: "https://example.invalid/auth".into(),
                resume: CommandRef::Id(CommandIdRef { id: String::from("pick_opt") }),
            })),
        );
        let res_ext_bytes = payload(&res_ext);
        let res_ext_key = res_ext.record_key();
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                CommandResult::SCHEMA_NAME.as_ptr(),
                CommandResult::SCHEMA_NAME.len() as u32,
                res_ext_key.as_ptr(),
                res_ext_key.len() as u32,
                res_ext_bytes.as_ptr(),
                res_ext_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_OK
        );
        assert_eq!(thing_host_step(host, 1013, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        let eff_ext = *(*fv).effects_ptr;
        assert_eq!(eff_ext.kind, THING_EFFECT_OPEN_EXTERNAL);
        let resume_tok = span_bytes(&*fv, eff_ext.resume_bytes).to_vec();
        assert_eq!(thing_host_resume(host, resume_tok.as_ptr(), resume_tok.len() as u32, 1014), THING_OK);
        assert_eq!(thing_host_step(host, 1015, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).outbound_len, 1);

        // OpenSurface effect check + clear_surface(purge_drafts=1).
        let res_surf = CommandResult::completed(
            &inv_ext,
            Seq::try_new(2).unwrap(),
            None,
            false,
            Some(Effect::OpenSurface(OpenSurfaceEffect { key: "thing:surface:provider.ffi.other".into() })),
        );
        let rs_bytes = payload(&res_surf);
        let rs_key = res_surf.record_key();
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                CommandResult::SCHEMA_NAME.as_ptr(),
                CommandResult::SCHEMA_NAME.len() as u32,
                rs_key.as_ptr(),
                rs_key.len() as u32,
                rs_bytes.as_ptr(),
                rs_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_OK
        );
        assert_eq!(thing_host_clear_surface(host, 1), THING_OK);
        assert_eq!(thing_host_step(host, 1016, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        assert_eq!(thing_host_compile_gpu(host, frame_id, completed_id, &mut gpu, ptr::null_mut()), THING_OK);
        assert_eq!((*gpu).batches_len, 0);
        assert_eq!((*fv).wants_pointer, 0);
        assert_eq!((*fv).wants_keyboard, 0);
        thing_host_destroy(host);

        // Part C: PersistentAtlasFull -> abort_frame rollback -> ResetPending -> NonMonotonic* -> retry epoch=2 with outbound preserved,
        // plus stroked Circle PathNode lowering.
        let tight_atlas = ThingAtlasConfig {
            total_texels: 2048,
            persistent_texels: 1024,
            reset_watermark_texels: 900,
            layout: THING_ATLAS_LAYOUT_LINEAR,
            tex2d_width: 0,
            texel_format: THING_ATLAS_FORMAT_RGBA32I,
        };
        let mut tight_host = ptr::null_mut();
        assert_eq!(thing_host_create(&host_cfg("renderer.tight", 5000, tight_atlas), &mut tight_host), THING_OK);
        let (mut tf, mut tk) = (0u32, 0u32);
        assert_eq!(thing_host_register_face(tight_host, mono.as_ptr(), mono.len() as u32, 0, &mut tf, &mut tk), THING_OK);

        let small_doc = SurfaceDocument {
            provider_id: String::from(PROVIDER),
            label: seg("small"),
            version: ver(1),
            title: "small".into(),
            root: boxed("root", vec![text("t", "Hi")]),
            commands: vec![],
            shortcuts: vec![],
            styles: None,
        };
        let sd_bytes = payload(&small_doc);
        let sd_key = small_doc.record_key();
        assert_eq!(
            thing_host_admit_contract(
                tight_host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                SurfaceDocument::SCHEMA_NAME.as_ptr(),
                SurfaceDocument::SCHEMA_NAME.len() as u32,
                sd_key.as_ptr(),
                sd_key.len() as u32,
                sd_bytes.as_ptr(),
                sd_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_OK
        );
        assert_eq!(thing_host_show_surface(tight_host, PROVIDER.as_ptr(), PROVIDER.len() as u32, sd_key.as_ptr(), sd_key.len() as u32), THING_OK);
        assert_eq!(thing_host_step(tight_host, 10, 320.0, 200.0, 1.0, &mut fv), THING_OK);
        assert_eq!(thing_host_compile_gpu(tight_host, 1, 0, &mut gpu, ptr::null_mut()), THING_OK);
        assert_eq!((*gpu).atlas_epoch, 1);

        // Next surface has many distinct glyphs + a button that produces outbound when clicked.
        let big_doc = SurfaceDocument {
            provider_id: String::from(PROVIDER),
            label: seg("big"),
            version: ver(1),
            title: "big".into(),
            root: boxed(
                "root",
                vec![
                    text("t", "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789abcdefghijklmnopqrstuvwxyz"),
                    Node::Button(thing_contract::ButtonNode {
                        common: common("go-btn"),
                        content: vec![text("go-txt", "Go")],
                        on_activate: command("go"),
                        enabled: lit_bool(true),
                        active: None,
                        tooltip_node: None,
                        arg: None,
                    }),
                ],
            ),
            commands: vec![CommandDecl {
                id: String::from("go"),
                payload_schema: String::from("gamecult.thing.test.go.v1"),
                captures: vec![],
                confirm: None,
            }],
            shortcuts: vec![],
            styles: None,
        };
        let bd_bytes = payload(&big_doc);
        let bd_key = big_doc.record_key();
        assert_eq!(
            thing_host_admit_contract(
                tight_host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                SurfaceDocument::SCHEMA_NAME.as_ptr(),
                SurfaceDocument::SCHEMA_NAME.len() as u32,
                bd_key.as_ptr(),
                bd_key.len() as u32,
                bd_bytes.as_ptr(),
                bd_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_OK
        );
        assert_eq!(thing_host_show_surface(tight_host, PROVIDER.as_ptr(), PROVIDER.len() as u32, bd_key.as_ptr(), bd_key.len() as u32), THING_OK);

        // Step produces FrameView (with outbound intact), compile_gpu overflows PersistentAtlasFull and rolls back!
        assert_eq!(thing_host_step(tight_host, 20, 320.0, 200.0, 1.0, &mut fv), THING_OK);
        let mut cerr = ThingCompileError::default();
        assert_eq!(thing_host_compile_gpu(tight_host, 2, 0, &mut gpu, &mut cerr), THING_ERR_COMPILE);
        assert!(gpu.is_null());
        assert_eq!(cerr.kind, THING_COMPILE_ERR_PERSISTENT_FULL);
        assert_eq!(cerr.retiring_epoch, 1);
        assert_eq!(cerr.wait_for_frame_id, 1);
        assert!(cerr.needed > cerr.free_texels);

        // Retry with frame_id=3 while completed_frame_id=0 -> ResetPending (wait_for_frame_id=1).
        assert_eq!(thing_host_compile_gpu(tight_host, 3, 0, &mut gpu, &mut cerr), THING_ERR_COMPILE);
        assert_eq!(cerr.kind, THING_COMPILE_ERR_RESET_PENDING);
        assert_eq!(cerr.retiring_epoch, 1);
        assert_eq!(cerr.wait_for_frame_id, 1);
        assert_eq!(cerr.completed_frame_id, 0);

        // Reusing frame_id=3 triggers NonMonotonicFrameId (prev_id=3, got_id=3).
        assert_eq!(thing_host_compile_gpu(tight_host, 3, 1, &mut gpu, &mut cerr), THING_ERR_COMPILE);
        assert_eq!(cerr.kind, THING_COMPILE_ERR_NON_MONOTONIC_FRAME);
        assert_eq!((cerr.prev_id, cerr.got_id), (3, 3));

        // Regression of completed_frame_id after completed=0 -> still need to test NonMonotonicCompletedFrameId:
        // First advance completed_frame_id via a ResetPending or valid frame, or test after frame 4 completes.
        // Now switch back to small_doc (fits in new epoch=2!) and click or check outbound preservation:
        // Switch back to small_doc? Actually test outbound preservation: step small_doc with a button!
        let small_btn_doc = SurfaceDocument {
            provider_id: String::from(PROVIDER),
            label: seg("small_btn"),
            version: ver(1),
            title: "small_btn".into(),
            root: boxed(
                "root",
                vec![Node::Button(thing_contract::ButtonNode {
                    common: common("sb"),
                    content: vec![text("sbt", "Ok")],
                    on_activate: command("go"),
                    enabled: lit_bool(true),
                    active: None,
                    tooltip_node: None,
                    arg: None,
                })],
            ),
            commands: big_doc.commands.clone(),
            shortcuts: vec![],
            styles: None,
        };
        let sbd_bytes = payload(&small_btn_doc);
        let sbd_key = small_btn_doc.record_key();
        assert_eq!(
            thing_host_admit_contract(
                tight_host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                SurfaceDocument::SCHEMA_NAME.as_ptr(),
                SurfaceDocument::SCHEMA_NAME.len() as u32,
                sbd_key.as_ptr(),
                sbd_key.len() as u32,
                sbd_bytes.as_ptr(),
                sbd_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_OK
        );
        assert_eq!(thing_host_show_surface(tight_host, PROVIDER.as_ptr(), PROVIDER.len() as u32, sbd_key.as_ptr(), sbd_key.len() as u32), THING_OK);
        assert_eq!(thing_host_step(tight_host, 21, 320.0, 200.0, 1.0, &mut fv), THING_OK);

        // Once fence completes (completed_frame_id=1) and frame_id increments to 4, epoch resets to 2 with full_reset=1!
        assert_eq!(thing_host_compile_gpu(tight_host, 4, 1, &mut gpu, &mut cerr), THING_OK);
        assert_eq!((*gpu).atlas_epoch, 2);
        assert_eq!((*gpu).atlas_delta.epoch, 2);
        assert_eq!((*gpu).atlas_delta.full_reset, 1);

        let btn_inst = slice::from_raw_parts((*gpu).instances_ptr, (*gpu).instances_len as usize)
            .iter()
            .find(|i| i.stroke_width > 0.0)
            .unwrap()
            .bounds;

        // Verify NonMonotonicCompletedFrameId (prev_id=1, got_id=0) on frame_id=5.
        assert_eq!(thing_host_compile_gpu(tight_host, 5, 0, &mut gpu, &mut cerr), THING_ERR_COMPILE);
        assert!(gpu.is_null());
        assert_eq!(cerr.kind, THING_COMPILE_ERR_NON_MONOTONIC_DONE);
        assert_eq!((cerr.prev_id, cerr.got_id), (1, 0));

        // Verify Core::frame outbound stays independent of GPU compile error:
        let mut sb_down = make_input(THING_INPUT_POINTER_DOWN);
        sb_down.x = btn_inst[0] + 4.0;
        sb_down.y = btn_inst[1] + 4.0;
        let mut sb_up = make_input(THING_INPUT_POINTER_UP);
        sb_up.x = sb_down.x;
        sb_up.y = sb_down.y;
        assert_eq!(thing_host_push_input(tight_host, &sb_down), THING_OK);
        assert_eq!(thing_host_push_input(tight_host, &sb_up), THING_OK);
        assert_eq!(thing_host_step(tight_host, 22, 320.0, 200.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).outbound_len, 1);
        // Even if compile_gpu fails with CompletedAheadOfFrame, Core::frame's outbound was already delivered by step!
        assert_eq!(thing_host_compile_gpu(tight_host, 6, 99, &mut gpu, &mut cerr), THING_ERR_COMPILE);
        assert_eq!(cerr.kind, THING_COMPILE_ERR_COMPLETED_AHEAD);
        assert_eq!((cerr.frame_id, cerr.completed_frame_id), (6, 99));

        // Stroked Circle { stroke_width: None } + stroke: Some(2.0) + stroke_paint compiles Ok via expand_stroke.
        let stroked_doc = SurfaceDocument {
            provider_id: String::from(PROVIDER),
            label: seg("stroked"),
            version: ver(1),
            title: "stroked".into(),
            root: boxed(
                "root",
                vec![Node::Path(PathNode {
                    common: common("stroked-path"),
                    width: non_neg(24.0),
                    height: non_neg(24.0),
                    ops: vec![PathOp::Circle(PathCircle { cx: fin(12.0), cy: fin(12.0), r: non_neg(8.0), stroke_width: None })],
                    cache_key: None,
                    fill: None,
                    stroke: Some(StrokeStyle {
                        width: non_neg(2.0),
                        cap: StrokeCap::Round,
                        join: StrokeJoin::Round,
                        miter_limit: fin(4.0),
                    }),
                    stroke_paint: Some(solid(ColorVal::Rgba(rgba_u8(255, 255, 255, 255)))),
                    shadow: None,
                    on_pointer: None,
                    on_wheel: None,
                    tooltip_node: None,
                })],
            ),
            commands: vec![],
            shortcuts: vec![],
            styles: None,
        };
        let st_bytes = payload(&stroked_doc);
        let st_key = stroked_doc.record_key();
        assert_eq!(
            thing_host_admit_contract(
                tight_host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                SurfaceDocument::SCHEMA_NAME.as_ptr(),
                SurfaceDocument::SCHEMA_NAME.len() as u32,
                st_key.as_ptr(),
                st_key.len() as u32,
                st_bytes.as_ptr(),
                st_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_OK
        );
        assert_eq!(thing_host_show_surface(tight_host, PROVIDER.as_ptr(), PROVIDER.len() as u32, st_key.as_ptr(), st_key.len() as u32), THING_OK);
        assert_eq!(thing_host_step(tight_host, 23, 320.0, 200.0, 1.0, &mut fv), THING_OK);
        assert_eq!(thing_host_compile_gpu(tight_host, 7, 4, &mut gpu, &mut cerr), THING_OK);
        let batches = slice::from_raw_parts((*gpu).batches_ptr, (*gpu).batches_len as usize);
        let draw_batch = batches
            .iter()
            .find(|b| b.kind == THING_BATCH_HBGPU_DRAW)
            .expect("stroked path must emit THING_BATCH_HBGPU_DRAW");
        assert!(draw_batch.count >= 1);
        assert!((*gpu).atlas_delta.chunks_len >= 1);
        assert!((*gpu).atlas_delta.staging_bytes_len >= 1);

        thing_host_destroy(tight_host);
    }
}

#[test]
fn resolve_on_path_in_handles_stray_quotes_and_trimmed_bare_cc() {
    let dir = std::env::temp_dir().join(format!("thing_ffi_path_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let bin_name = if cfg!(windows) { "fake-cc.exe" } else { "fake-cc" };
    let expected = dir.join(bin_name);
    std::fs::write(&expected, b"").unwrap();

    let sep = if cfg!(windows) { ';' } else { ':' };
    let path_str = format!(
        "\"\"{sep} \"  \" {sep} \"nonexistent_stray_quote_dir{sep}\"{}\"",
        dir.display()
    );
    let path_os = std::ffi::OsString::from(path_str);

    assert_eq!(resolve_on_path_in("fake-cc", &path_os).as_deref(), Some(expected.as_path()));
    assert_eq!(resolve_cc_candidate_in("  fake-cc  ", Some(&path_os)), expected);
    // Non-bare relative or absolute paths must NOT be rewritten via PATH lookup.
    let rel = format!(".{}fake-cc", std::path::MAIN_SEPARATOR);
    assert_eq!(resolve_cc_candidate_in(&rel, Some(&path_os)), PathBuf::from(&rel));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn host_hints_at_and_frame_view_hints_cover_dnd_wheel_pointer_and_errors() {
    use thing_contract::{
        HitMode, NodeCommon, PointerEventPayload, Position, WheelEventPayload,
    };

    let sentinel = ThingHostHints {
        wants_pointer: 9,
        wants_wheel: 9,
        wants_pointer_handler: 9,
        over_surface: 9,
        wants_keyboard: 9,
        cursor_shape: 9,
        dragging: 9,
        drag_over_surface: 9,
    };

    unsafe {
        // Null host with non-null out_hints zeroes out_hints and returns THING_ERR_NULL.
        let mut hints = sentinel;
        assert_eq!(thing_host_host_hints_at(ptr::null_mut(), 10.0, 10.0, &mut hints), THING_ERR_NULL);
        assert_eq!(hints, ThingHostHints::default());
        assert_eq!(thing_host_host_hints_at(ptr::null_mut(), 10.0, 10.0, ptr::null_mut()), THING_ERR_NULL);

        let mut host = ptr::null_mut();
        assert_eq!(
            thing_host_create(&host_cfg("renderer.hints", 5000, default_atlas_cfg()), &mut host),
            THING_OK
        );

        // Null out_hints on live host populates last_error and returns THING_ERR_NULL.
        assert_eq!(thing_host_host_hints_at(host, 10.0, 10.0, ptr::null_mut()), THING_ERR_NULL);
        assert!(host_err(host).contains("out_hints"), "expected last_error for null out_hints");

        // Non-finite coordinates (NaN, +Inf, -Inf) populate last_error, return THING_ERR_INVALID_ARG, and zero out_hints.
        for (x, y) in [
            (f32::NAN, 10.0),
            (10.0, f32::NAN),
            (f32::INFINITY, 10.0),
            (10.0, f32::INFINITY),
            (f32::NEG_INFINITY, 10.0),
            (10.0, f32::NEG_INFINITY),
        ] {
            hints = sentinel;
            assert_eq!(thing_host_host_hints_at(host, x, y, &mut hints), THING_ERR_INVALID_ARG);
            assert_eq!(hints, ThingHostHints::default(), "out_hints must be zeroed on ({x}, {y})");
            assert!(
                host_err(host).contains("finite"),
                "expected finite error for ({x}, {y}), got {:?}",
                host_err(host)
            );
        }

        let abs_box = |id: &str,
                       x: f64,
                       y: f64,
                       w: f64,
                       h: f64,
                       bg: Option<Rgba>,
                       hit_mode: HitMode,
                       on_pointer: Option<&str>,
                       on_wheel: Option<&str>| {
            Node::Box(BoxNode {
                common: NodeCommon {
                    hit_mode,
                    ..common(id)
                },
                style: BoxStyle {
                    position: Position::Absolute,
                    inset: InsetVal {
                        top: Some(px(y)),
                        right: None,
                        bottom: None,
                        left: Some(px(x)),
                    },
                    size: Size2 { width: px(w), height: px(h) },
                    ..style()
                },
                paint: Paint {
                    background: bg.map(|c| solid(ColorVal::Rgba(c))),
                    ..plain_paint()
                },
                role: Role::Region,
                children: vec![],
                on_pointer: on_pointer.map(command),
                on_wheel: on_wheel.map(command),
                tooltip_node: None,
            })
        };

        let solid_bg = Some(rgba_u8(64, 96, 140, 255));
        let ghost_bg = Some(rgba_u8(200, 120, 40, 220));
        let doc = SurfaceDocument {
            provider_id: String::from(PROVIDER),
            label: seg("dnd_hints"),
            version: ver(1),
            title: "dnd hints".into(),
            root: Node::Box(BoxNode {
                common: common("root"),
                style: BoxStyle {
                    size: Size2 { width: px(400.0), height: px(240.0) },
                    ..style()
                },
                paint: plain_paint(),
                role: Role::Region,
                children: vec![
                    // Drag source with on_pointer at (0..80, 0..80).
                    abs_box("drag-src", 0.0, 0.0, 80.0, 80.0, solid_bg, HitMode::Auto, Some("drag"), None),
                    // Passive DropTarget at (100..200, 0..80).
                    abs_box("drop-zone", 100.0, 0.0, 100.0, 80.0, None, HitMode::DropTarget, None, None),
                    // Wheel-only node at (0..80, 100..180).
                    abs_box("wheel-zone", 0.0, 100.0, 80.0, 80.0, None, HitMode::Auto, None, Some("zoom")),
                    // Opaque DragGhost (HitMode::Ignore) covering BOTH drop-zone (100..200) and empty 3D scene (200..320).
                    abs_box("drag-ghost", 100.0, 0.0, 220.0, 80.0, ghost_bg, HitMode::Ignore, None, None),
                ],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            commands: vec![
                CommandDecl {
                    id: String::from("drag"),
                    payload_schema: String::from(PointerEventPayload::SCHEMA_NAME),
                    captures: vec![],
                    confirm: None,
                },
                CommandDecl {
                    id: String::from("zoom"),
                    payload_schema: String::from(WheelEventPayload::SCHEMA_NAME),
                    captures: vec![],
                    confirm: None,
                },
            ],
            shortcuts: vec![],
            styles: None,
        };

        let doc_bytes = payload(&doc);
        let doc_key = doc.record_key();
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                SurfaceDocument::SCHEMA_NAME.as_ptr(),
                SurfaceDocument::SCHEMA_NAME.len() as u32,
                doc_key.as_ptr(),
                doc_key.len() as u32,
                doc_bytes.as_ptr(),
                doc_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_OK
        );
        assert_eq!(
            thing_host_show_surface(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                doc_key.as_ptr(),
                doc_key.len() as u32,
            ),
            THING_OK
        );

        let mut fv = ptr::null();
        assert_eq!(thing_host_step(host, 1000, 400.0, 240.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).diagnostics_len, 0);
        assert_eq!((*fv)._pad, 0);

        // 1a. Idle: over HitMode::Ignore DragGhost covering DropTarget -> over_surface == 1, wants_pointer == 1.
        hints = sentinel;
        assert_eq!(thing_host_host_hints_at(host, 140.0, 40.0, &mut hints), THING_OK);
        assert_eq!(hints.over_surface, 1);
        assert_eq!(hints.wants_pointer, 1);
        assert_eq!(hints.wants_pointer_handler, 0);
        assert_eq!(hints.wants_wheel, 0);
        assert_eq!(hints.wants_keyboard, 0);
        assert_eq!(hints.cursor_shape, THING_CURSOR_DEFAULT);

        // 1b. Idle: over HitMode::Ignore DragGhost covering empty 3D scene -> over_surface == 0, wants_pointer == 0.
        hints = sentinel;
        assert_eq!(thing_host_host_hints_at(host, 260.0, 40.0, &mut hints), THING_OK);
        assert_eq!(hints.over_surface, 0);
        assert_eq!(hints.wants_pointer, 0);
        assert_eq!(hints.wants_pointer_handler, 0);
        assert_eq!(hints.wants_wheel, 0);

        // 3a. Over on_wheel node -> wants_wheel == 1, over_surface == 1, wants_pointer == 1.
        hints = sentinel;
        assert_eq!(thing_host_host_hints_at(host, 40.0, 140.0, &mut hints), THING_OK);
        assert_eq!(hints.wants_wheel, 1);
        assert_eq!(hints.wants_pointer, 1);
        assert_eq!(hints.wants_pointer_handler, 0);
        assert_eq!(hints.over_surface, 1);

        // 3b. Over on_pointer node -> wants_pointer_handler == 1, over_surface == 1, wants_pointer == 1.
        hints = sentinel;
        assert_eq!(thing_host_host_hints_at(host, 40.0, 40.0, &mut hints), THING_OK);
        assert_eq!(hints.wants_pointer_handler, 1);
        assert_eq!(hints.wants_pointer, 1);
        assert_eq!(hints.wants_wheel, 0);
        assert_eq!(hints.over_surface, 1);
        assert_eq!(hints.cursor_shape, THING_CURSOR_POINTER);

        // FrameView mirrors wants_wheel when pointer is over on_wheel node.
        let mut mv_wheel = make_input(THING_INPUT_POINTER_MOVE);
        mv_wheel.x = 40.0;
        mv_wheel.y = 140.0;
        assert_eq!(thing_host_push_input(host, &mv_wheel), THING_OK);
        assert_eq!(thing_host_step(host, 1005, 400.0, 240.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).wants_pointer, 1);
        assert_eq!((*fv).wants_wheel, 1);
        assert_eq!((*fv).wants_pointer_handler, 0);
        assert_eq!((*fv).over_surface, 1);

        // 2. Start active Press::Pointer drag on drag-src (40, 40).
        let mut down = make_input(THING_INPUT_POINTER_DOWN);
        down.x = 40.0;
        down.y = 40.0;
        down.button = THING_BUTTON_PRIMARY;
        assert_eq!(thing_host_push_input(host, &down), THING_OK);
        assert_eq!(thing_host_step(host, 1010, 400.0, 240.0, 1.0, &mut fv), THING_OK);

        // Active drag over empty 3D scene (uncovered and under HitMode::Ignore DragGhost):
        // wants_pointer == 1 AND wants_pointer_handler == 1 (blocks 3D camera orbit) while over_surface == 0!
        for (px, py) in [(360.0, 200.0), (260.0, 40.0)] {
            hints = sentinel;
            assert_eq!(thing_host_host_hints_at(host, px, py, &mut hints), THING_OK);
            assert_eq!(hints.wants_pointer, 1, "active drag at ({px}, {py}) keeps wants_pointer=1");
            assert_eq!(hints.wants_pointer_handler, 1, "active drag at ({px}, {py}) keeps wants_pointer_handler=1");
            assert_eq!(hints.over_surface, 0, "empty 3D scene at ({px}, {py}) must have over_surface=0");
        }

        // Active drag over HitMode::Ignore DragGhost covering DropTarget -> over_surface == 1.
        hints = sentinel;
        assert_eq!(thing_host_host_hints_at(host, 140.0, 40.0, &mut hints), THING_OK);
        assert_eq!(hints.wants_pointer, 1);
        assert_eq!(hints.wants_pointer_handler, 1);
        assert_eq!(hints.over_surface, 1);

        // Move pointer over empty 3D scene during active drag and verify ThingFrameView fields match.
        let mut mv_empty = make_input(THING_INPUT_POINTER_MOVE);
        mv_empty.x = 360.0;
        mv_empty.y = 200.0;
        assert_eq!(thing_host_push_input(host, &mv_empty), THING_OK);
        assert_eq!(thing_host_step(host, 1020, 400.0, 240.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).wants_pointer, 1);
        assert_eq!((*fv).wants_pointer_handler, 1);
        assert_eq!((*fv).wants_wheel, 0);
        assert_eq!((*fv).over_surface, 0);
        assert_eq!((*fv)._pad, 0);

        // Move pointer over DragGhost covering DropTarget during active drag and verify ThingFrameView.over_surface == 1.
        let mut mv_drop = make_input(THING_INPUT_POINTER_MOVE);
        mv_drop.x = 140.0;
        mv_drop.y = 40.0;
        assert_eq!(thing_host_push_input(host, &mv_drop), THING_OK);
        assert_eq!(thing_host_step(host, 1030, 400.0, 240.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).wants_pointer, 1);
        assert_eq!((*fv).wants_pointer_handler, 1);
        assert_eq!((*fv).over_surface, 1);

        thing_host_destroy(host);
    }
}

#[test]
fn abi_v4_cursor_left_buttons_all_12_cursors_and_simultaneous_path_fill_stroke() {
    use thing_contract::{
        ColorRef, HitMode, PathLineTo, PathMoveTo, Position, StaticSolidFill, StaticFillPaint,
        StyleOverride,
    };

    unsafe {
        let mut host = ptr::null_mut();
        assert_eq!(
            thing_host_create(&host_cfg("renderer.abiv4", 5000, default_atlas_cfg()), &mut host),
            THING_OK
        );

        let all_cursors = [
            (CursorIcon::Default, THING_CURSOR_DEFAULT),
            (CursorIcon::Pointer, THING_CURSOR_POINTER),
            (CursorIcon::Text, THING_CURSOR_TEXT),
            (CursorIcon::EwResize, THING_CURSOR_EW_RESIZE),
            (CursorIcon::NsResize, THING_CURSOR_NS_RESIZE),
            (CursorIcon::Grab, THING_CURSOR_GRAB),
            (CursorIcon::Grabbing, THING_CURSOR_GRABBING),
            (CursorIcon::Move, THING_CURSOR_MOVE),
            (CursorIcon::NotAllowed, THING_CURSOR_NOT_ALLOWED),
            (CursorIcon::Crosshair, THING_CURSOR_CROSSHAIR),
            (CursorIcon::NeswResize, THING_CURSOR_NESW_RESIZE),
            (CursorIcon::NwseResize, THING_CURSOR_NWSE_RESIZE),
        ];

        let gray = rgba_u8(40, 40, 50, 255);
        let mut children = Vec::new();
        for (idx, (icon, _)) in all_cursors.iter().enumerate() {
            let x = (idx as f64) * 20.0;
            children.push(Node::Box(BoxNode {
                common: thing_contract::NodeCommon {
                    cursor: *icon,
                    ..common(&format!("cur-{idx}"))
                },
                style: BoxStyle {
                    position: Position::Absolute,
                    margin: edges(px(0.0)),
                    inset: InsetVal {
                        top: Some(px(0.0)),
                        right: None,
                        bottom: None,
                        left: Some(px(x)),
                    },
                    size: Size2 { width: px(20.0), height: px(20.0) },
                    ..style()
                },
                paint: Paint {
                    background: Some(solid(ColorVal::Rgba(gray))),
                    ..plain_paint()
                },
                role: Role::Region,
                children: vec![],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }));
        }

        let blue = rgba_u8(10, 40, 230, 255);
        let green = rgba_u8(10, 220, 40, 255);
        let red = rgba_u8(230, 20, 20, 255);
        let drop_zone = Node::Box(BoxNode {
            common: thing_contract::NodeCommon {
                hit_mode: HitMode::DropTarget,
                states: Some(InteractionStyles {
                    hover: Some(StyleOverride {
                        background: Some(StaticFillPaint::Solid(StaticSolidFill {
                            color: ColorRef::Rgba(green),
                        })),
                        border: None,
                        radii: None,
                        shadow: None,
                        opacity: None,
                        text_color: None,
                        path_fill: None,
                        path_stroke_paint: None,
                        cursor: None,
                    }),
                    drag_over: Some(StyleOverride {
                        background: Some(StaticFillPaint::Solid(StaticSolidFill {
                            color: ColorRef::Rgba(red),
                        })),
                        border: None,
                        radii: None,
                        shadow: None,
                        opacity: None,
                        text_color: None,
                        path_fill: None,
                        path_stroke_paint: None,
                        cursor: None,
                    }),
                    active: None,
                    focus: None,
                    disabled: None,
                    dragging: None,
                    selected: None,
                }),
                ..common("drop-zone")
            },
            style: BoxStyle {
                position: Position::Absolute,
                margin: edges(px(0.0)),
                inset: InsetVal {
                    top: Some(px(30.0)),
                    right: None,
                    bottom: None,
                    left: Some(px(0.0)),
                },
                size: Size2 { width: px(80.0), height: px(40.0) },
                ..style()
            },
            paint: Paint {
                background: Some(solid(ColorVal::Rgba(blue))),
                ..plain_paint()
            },
            role: Role::Region,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        children.push(drop_zone);

        let dual_path = Node::Path(PathNode {
            common: common("dual-path"),
            width: non_neg(40.0),
            height: non_neg(40.0),
            ops: vec![
                PathOp::MoveTo(PathMoveTo { x: fin(4.0), y: fin(4.0) }),
                PathOp::LineTo(PathLineTo { x: fin(36.0), y: fin(4.0) }),
                PathOp::LineTo(PathLineTo { x: fin(36.0), y: fin(36.0) }),
                PathOp::Close,
            ],
            cache_key: Some(0x55AA),
            fill: Some(solid(ColorVal::Rgba(blue))),
            stroke: Some(StrokeStyle {
                width: non_neg(3.0),
                cap: StrokeCap::Round,
                join: StrokeJoin::Round,
                miter_limit: fin(4.0),
            }),
            stroke_paint: Some(solid(ColorVal::Rgba(red))),
            shadow: None,
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let dual_path_box = Node::Box(BoxNode {
            common: common("dual-path-wrap"),
            style: BoxStyle {
                position: Position::Absolute,
                margin: edges(px(0.0)),
                padding: edges(px(0.0)),
                inset: InsetVal {
                    top: Some(px(80.0)),
                    right: None,
                    bottom: None,
                    left: Some(px(0.0)),
                },
                size: Size2 { width: px(40.0), height: px(40.0) },
                ..style()
            },
            paint: plain_paint(),
            role: Role::Region,
            children: vec![dual_path],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        children.push(dual_path_box);

        let doc = SurfaceDocument {
            provider_id: String::from(PROVIDER),
            label: seg("abiv4"),
            version: ver(1),
            title: "abiv4".into(),
            root: Node::Box(BoxNode {
                common: common("root"),
                style: BoxStyle {
                    size: Size2 { width: px(320.0), height: px(160.0) },
                    padding: edges(px(0.0)),
                    ..style()
                },
                paint: plain_paint(),
                role: Role::Region,
                children,
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            commands: vec![],
            shortcuts: vec![],
            styles: None,
        };
        let doc_bytes = payload(&doc);
        let doc_key = doc.record_key();
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                SurfaceDocument::SCHEMA_NAME.as_ptr(),
                SurfaceDocument::SCHEMA_NAME.len() as u32,
                doc_key.as_ptr(),
                doc_key.len() as u32,
                doc_bytes.as_ptr(),
                doc_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_OK
        );
        assert_eq!(
            thing_host_show_surface(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                doc_key.as_ptr(),
                doc_key.len() as u32,
            ),
            THING_OK
        );

        let mut fv = ptr::null();
        let mut gpu = ptr::null();
        let mut cerr = ThingCompileError::default();
        assert_eq!(thing_host_step(host, 1000, 320.0, 160.0, 1.0, &mut fv), THING_OK);
        assert_eq!(thing_host_compile_gpu(host, 1, 0, &mut gpu, &mut cerr), THING_OK);

        // Verify simultaneous PathNode fill+stroke emits 2 HbGpuDraw instances with distinct atlas offsets & blue/red colors.
        let batches = slice::from_raw_parts((*gpu).batches_ptr, (*gpu).batches_len as usize);
        let insts = slice::from_raw_parts((*gpu).instances_ptr, (*gpu).instances_len as usize);
        let path_insts: Vec<_> = batches
            .iter()
            .filter(|b| b.kind == THING_BATCH_HBGPU_DRAW)
            .flat_map(|b| &insts[b.start as usize..(b.start + b.count) as usize])
            .collect();
        assert_eq!(path_insts.len(), 2, "expected 2 HbGpuDraw instances for dual fill+stroke PathNode");
        assert_ne!(path_insts[0].atlas_offset, path_insts[1].atlas_offset);
        assert!(path_insts[0].color[2] > 0.8 && path_insts[0].color[0] < 0.2, "fill must be blue");
        assert!(path_insts[1].color[0] > 0.8 && path_insts[1].color[2] < 0.2, "stroke must be red");

        // Verify all 12 cursor shapes map 0..=11 via host_hints_at AND FrameView.cursor_shape.
        let mut hints = ThingHostHints::default();
        for (idx, (_, expected_cursor)) in all_cursors.iter().enumerate() {
            let x = (idx as f32) * 20.0 + 10.0;
            assert_eq!(thing_host_host_hints_at(host, x, 10.0, &mut hints), THING_OK);
            assert_eq!(hints.cursor_shape, *expected_cursor, "cursor index {idx}");
            let mut mv = make_input(THING_INPUT_POINTER_MOVE);
            mv.x = x;
            mv.y = 10.0;
            assert_eq!(thing_host_push_input(host, &mv), THING_OK);
            assert_eq!(thing_host_step(host, 1001 + idx as i64, 320.0, 160.0, 1.0, &mut fv), THING_OK);
            assert_eq!((*fv).cursor_shape, *expected_cursor, "FrameView cursor index {idx}");
        }

        let solid_insts = |gpu_ptr: *const ThingGpuFrameView| -> Vec<ThingGpuInstance> {
            let g = &*gpu_ptr;
            let b = slice::from_raw_parts(g.batches_ptr, g.batches_len as usize);
            let i = slice::from_raw_parts(g.instances_ptr, g.instances_len as usize);
            b.iter()
                .filter(|batch| batch.kind == THING_BATCH_SOLID_RECT)
                .flat_map(|batch| &i[batch.start as usize..(batch.start + batch.count) as usize])
                .copied()
                .collect()
        };

        // Hover over drop-zone (buttons = 0) -> green (:hover).
        let mut mv_hover = make_input(THING_INPUT_POINTER_MOVE);
        mv_hover.x = 40.0;
        mv_hover.y = 50.0;
        mv_hover.buttons = 0;
        assert_eq!(thing_host_push_input(host, &mv_hover), THING_OK);
        assert_eq!(thing_host_step(host, 1020, 320.0, 160.0, 1.0, &mut fv), THING_OK);
        assert_eq!(thing_host_compile_gpu(host, 2, 1, &mut gpu, &mut cerr), THING_OK);
        let insts_hover = solid_insts(gpu);
        assert!(insts_hover.iter().any(|i| i.color[1] > 0.8 && i.color[0] < 0.2), "expected green :hover");

        // Move with THING_BUTTON_MASK_PRIMARY over drop-zone -> red (:drag_over).
        let mut mv_drag = make_input(THING_INPUT_POINTER_MOVE);
        mv_drag.x = 40.0;
        mv_drag.y = 50.0;
        mv_drag.buttons = THING_BUTTON_MASK_PRIMARY;
        assert_eq!(thing_host_push_input(host, &mv_drag), THING_OK);
        assert_eq!(thing_host_step(host, 1021, 320.0, 160.0, 1.0, &mut fv), THING_OK);
        assert_eq!(thing_host_compile_gpu(host, 3, 2, &mut gpu, &mut cerr), THING_OK);
        let insts_drag = solid_insts(gpu);
        assert!(
            insts_drag.iter().any(|i| i.color[0] > 0.8 && i.color[2] < 0.2),
            "expected red :drag_over rect"
        );

        // THING_INPUT_CURSOR_LEFT clears :drag_over and :hover back to base blue!
        let left = make_input(THING_INPUT_CURSOR_LEFT);
        assert_eq!(thing_host_push_input(host, &left), THING_OK);
        assert_eq!(thing_host_step(host, 1022, 320.0, 160.0, 1.0, &mut fv), THING_OK);
        assert_eq!(thing_host_compile_gpu(host, 4, 3, &mut gpu, &mut cerr), THING_OK);
        let insts_left = solid_insts(gpu);
        assert!(
            insts_left.iter().any(|i| i.color[2] > 0.8 && i.color[0] < 0.2),
            "expected base blue rect after CursorLeft"
        );
        assert!(
            !insts_left.iter().any(|i| i.color[0] > 0.8 || i.color[1] > 0.8),
            "neither :hover nor :drag_over may remain active after CursorLeft"
        );

        thing_host_destroy(host);
    }
}

fn build_minimal_ttf(
    ascender: i16,
    descender: i16,
    line_gap: i16,
    box_w: i16,
    box_h: i16,
    codepoint_advances: &[(u32, u16)],
) -> Vec<u8> {
    let mut cps: Vec<(u32, u16)> = codepoint_advances.to_vec();
    cps.sort_by_key(|&(cp, _)| cp);
    let num_glyphs = (cps.len() + 1) as u16;

    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x00010000u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    head[50..52].copy_from_slice(&0i16.to_be_bytes());

    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x00010000u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&ascender.to_be_bytes());
    hhea[6..8].copy_from_slice(&descender.to_be_bytes());
    hhea[8..10].copy_from_slice(&line_gap.to_be_bytes());
    hhea[34..36].copy_from_slice(&num_glyphs.to_be_bytes());

    let mut maxp = vec![0u8; 6];
    maxp[0..4].copy_from_slice(&0x00005000u32.to_be_bytes());
    maxp[4..6].copy_from_slice(&num_glyphs.to_be_bytes());

    let mut hmtx = Vec::with_capacity(num_glyphs as usize * 4);
    hmtx.extend_from_slice(&500u16.to_be_bytes());
    hmtx.extend_from_slice(&0i16.to_be_bytes());
    for &(_, adv) in &cps {
        hmtx.extend_from_slice(&adv.to_be_bytes());
        hmtx.extend_from_slice(&0i16.to_be_bytes());
    }

    let n_groups = cps.len() as u32;
    let fmt12_len = 16u32 + n_groups * 12;
    let mut cmap = Vec::with_capacity(4 + 8 + fmt12_len as usize);
    cmap.extend_from_slice(&0u16.to_be_bytes());
    cmap.extend_from_slice(&1u16.to_be_bytes());
    cmap.extend_from_slice(&3u16.to_be_bytes());
    cmap.extend_from_slice(&10u16.to_be_bytes());
    cmap.extend_from_slice(&12u32.to_be_bytes());
    cmap.extend_from_slice(&12u16.to_be_bytes());
    cmap.extend_from_slice(&0u16.to_be_bytes());
    cmap.extend_from_slice(&fmt12_len.to_be_bytes());
    cmap.extend_from_slice(&0u32.to_be_bytes());
    cmap.extend_from_slice(&n_groups.to_be_bytes());
    for (idx, &(cp, _)) in cps.iter().enumerate() {
        cmap.extend_from_slice(&cp.to_be_bytes());
        cmap.extend_from_slice(&cp.to_be_bytes());
        cmap.extend_from_slice(&((idx + 1) as u32).to_be_bytes());
    }

    let mut glyf = Vec::new();
    let mut loca = Vec::with_capacity((num_glyphs as usize + 1) * 2);
    let mut box_glyph = Vec::with_capacity(36);
    box_glyph.extend_from_slice(&1i16.to_be_bytes());
    box_glyph.extend_from_slice(&100i16.to_be_bytes());
    box_glyph.extend_from_slice(&100i16.to_be_bytes());
    box_glyph.extend_from_slice(&(100 + box_w).to_be_bytes());
    box_glyph.extend_from_slice(&(100 + box_h).to_be_bytes());
    box_glyph.extend_from_slice(&3u16.to_be_bytes());
    box_glyph.extend_from_slice(&0u16.to_be_bytes());
    box_glyph.extend_from_slice(&[0x01, 0x01, 0x01, 0x01]);
    for dx in [100i16, box_w, 0, -box_w] {
        box_glyph.extend_from_slice(&dx.to_be_bytes());
    }
    for dy in [100i16, 0, box_h, 0] {
        box_glyph.extend_from_slice(&dy.to_be_bytes());
    }
    box_glyph.extend_from_slice(&[0u8; 2]);

    loca.extend_from_slice(&0u16.to_be_bytes());
    for &(cp, _) in &cps {
        loca.extend_from_slice(&((glyf.len() / 2) as u16).to_be_bytes());
        if cp != ' ' as u32 {
            glyf.extend_from_slice(&box_glyph);
        }
    }
    loca.extend_from_slice(&((glyf.len() / 2) as u16).to_be_bytes());
    if glyf.is_empty() {
        glyf.resize(4, 0);
    }

    let mut tables: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"cmap", cmap),
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", hmtx),
        (b"loca", loca),
        (b"maxp", maxp),
    ];
    tables.sort_by_key(|&(tag, _)| *tag);

    let num_tables = tables.len() as u16;
    let header_len = 12 + num_tables as usize * 16;
    let mut out = vec![0u8; header_len];
    out[0..4].copy_from_slice(&0x00010000u32.to_be_bytes());
    out[4..6].copy_from_slice(&num_tables.to_be_bytes());

    for (i, (tag, data)) in tables.into_iter().enumerate() {
        let offset = out.len() as u32;
        let length = data.len() as u32;
        out.extend_from_slice(&data);
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
        let rec = 12 + i * 16;
        out[rec..rec + 4].copy_from_slice(tag);
        out[rec + 8..rec + 12].copy_from_slice(&offset.to_be_bytes());
        out[rec + 12..rec + 16].copy_from_slice(&length.to_be_bytes());
    }
    out
}

#[test]
fn seq_ids_do_not_collide_across_host_recreations() {
    let mono = font_bytes("UbuntuSansMono.ttf");
    let btn = thing_contract::authoring::button("go", thing_contract::authoring::text("Go").id("btn-lbl"))
        .id("btn")
        .build();
    let root = thing_contract::authoring::col()
        .id("root")
        .size(thing_contract::authoring::px(200.0), thing_contract::authoring::px(100.0))
        .child(btn)
        .build();
    let doc = SurfaceDocument {
        provider_id: String::from(PROVIDER),
        label: seg("seq-ids"),
        version: ver(1),
        title: "seq-ids".into(),
        root,
        commands: vec![CommandDecl {
            id: "go".into(),
            payload_schema: thing_contract::EMPTY_PAYLOAD_SCHEMA.into(),
            captures: vec![],
            confirm: None,
        }],
        shortcuts: vec![],
        styles: None,
    };
    let doc_bytes = payload(&doc);
    let skey = doc.record_key();

    let click_once = |host: *mut ThingHost, ts: i64, btn_b: [f32; 4]| -> String {
        unsafe {
            let mut down = make_input(THING_INPUT_POINTER_DOWN);
            down.x = btn_b[0] + 4.0;
            down.y = btn_b[1] + 4.0;
            down.button = THING_BUTTON_PRIMARY;
            assert_eq!(thing_host_push_input(host, &down), THING_OK);
            let mut up = make_input(THING_INPUT_POINTER_UP);
            up.x = down.x;
            up.y = down.y;
            up.button = THING_BUTTON_PRIMARY;
            assert_eq!(thing_host_push_input(host, &up), THING_OK);

            let mut fv = ptr::null();
            assert_eq!(thing_host_step(host, ts, 300.0, 200.0, 1.0, &mut fv), THING_OK);
            assert_eq!((*fv).outbound_len, 1);
            let span = *(*fv).outbound_ptr;
            let inv: CommandInvocation = cultcache_rs::decode_payload(span_bytes(&*fv, span)).unwrap();
            inv.invocation_id
        }
    };

    let setup_host = || -> (*mut ThingHost, [f32; 4]) {
        unsafe {
            let mut host = ptr::null_mut();
            assert_eq!(thing_host_create(&host_cfg("renderer.seq", 5000, default_atlas_cfg()), &mut host), THING_OK);
            let (mut face, mut font) = (0u32, 0u32);
            assert_eq!(thing_host_register_face(host, mono.as_ptr(), mono.len() as u32, 0, &mut face, &mut font), THING_OK);
            assert_eq!(
                thing_host_admit_contract(
                    host,
                    PROVIDER.as_ptr(),
                    PROVIDER.len() as u32,
                    SurfaceDocument::SCHEMA_NAME.as_ptr(),
                    SurfaceDocument::SCHEMA_NAME.len() as u32,
                    skey.as_ptr(),
                    skey.len() as u32,
                    doc_bytes.as_ptr(),
                    doc_bytes.len() as u32,
                    PINNED_CLOCK.as_ptr(),
                    PINNED_CLOCK.len() as u32,
                ),
                THING_OK
            );
            assert_eq!(
                thing_host_show_surface(
                    host,
                    PROVIDER.as_ptr(),
                    PROVIDER.len() as u32,
                    skey.as_ptr(),
                    skey.len() as u32,
                ),
                THING_OK
            );
            let mut fv = ptr::null();
            assert_eq!(thing_host_step(host, 100, 300.0, 200.0, 1.0, &mut fv), THING_OK);
            let diags = if (*fv).diagnostics_len == 0 {
                &[][..]
            } else {
                slice::from_raw_parts((*fv).diagnostics_ptr, (*fv).diagnostics_len as usize)
            };
            let diag_msgs: Vec<String> = diags.iter().map(|d| format!("code={} {}", d.code, span_str(&*fv, d.detail))).collect();
            assert!(diags.is_empty(), "unexpected diagnostics: {diag_msgs:?}");
            let mut gpu = ptr::null();
            let mut cerr = ThingCompileError::default();
            assert_eq!(thing_host_compile_gpu(host, 1, 0, &mut gpu, &mut cerr), THING_OK);
            let insts = if (*gpu).instances_len == 0 {
                &[][..]
            } else {
                slice::from_raw_parts((*gpu).instances_ptr, (*gpu).instances_len as usize)
            };
            let btn_b = insts
                .iter()
                .find(|i| i.stroke_width > 0.0)
                .map(|i| i.bounds)
                .expect("button stroke instance");
            (host, btn_b)
        }
    };

    let (host_a, btn_a) = setup_host();
    let inv_a = click_once(host_a, 110, btn_a);
    unsafe { thing_host_destroy(host_a); }

    let (host_b, btn_b) = setup_host();
    let inv_b1 = click_once(host_b, 110, btn_b);
    assert_ne!(inv_a, inv_b1, "recreated ThingHost must never collide with previous host invocation_id");

    // Complete inv_b1 so the button leaves busy state, then click again and verify monotonicity.
    let inv_obj_b1 = CommandInvocation {
        invocation_id: inv_b1.clone(),
        surface_key: skey.clone(),
        surface_version: ver(1),
        command: "go".into(),
        payload: thing_contract::RecordPayload {
            schema: thing_contract::EMPTY_PAYLOAD_SCHEMA.into(),
            bytes: vec![0x90],
        },
        captured: vec![],
        client: "renderer.seq".into(),
        issued_at: PINNED_CLOCK.into(),
        delegation: None,
        source: "btn".into(),
        items: vec![],
        arg: None,
    };
    let res = CommandResult::completed(&inv_obj_b1, Seq::first(), None, false, None);
    let res_bytes = payload(&res);
    let res_key = res.record_key();
    unsafe {
        assert_eq!(
            thing_host_admit_contract(
                host_b,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                CommandResult::SCHEMA_NAME.as_ptr(),
                CommandResult::SCHEMA_NAME.len() as u32,
                res_key.as_ptr(),
                res_key.len() as u32,
                res_bytes.as_ptr(),
                res_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_OK
        );
        let mut fv = ptr::null();
        assert_eq!(thing_host_step(host_b, 115, 300.0, 200.0, 1.0, &mut fv), THING_OK);
    }
    let inv_b2 = click_once(host_b, 120, btn_b);
    assert_ne!(inv_b1, inv_b2);
    assert!(inv_b2 > inv_b1, "within-host SeqIds must remain strictly monotonic: {inv_b1} vs {inv_b2}");
    unsafe { thing_host_destroy(host_b); }
}

#[test]
fn font_fallback_encodes_fallback_glyphs_into_gpu_atlas() {
    // Primary face only has 'a' and ' ' (300x500 box, adv 500); fallback face has 'b' with
    // distinct outline geometry and advance (520x720 box, adv 750) so misrouting 'b' to primary
    // cannot satisfy distinct atlas offsets, quad bounds, and atlas chunks.
    let primary_ttf = build_minimal_ttf(800, -200, 0, 300, 500, &[('a' as u32, 500), (' ' as u32, 300)]);
    let fallback_ttf = build_minimal_ttf(900, -250, 50, 520, 720, &[('b' as u32, 750)]);

    unsafe {
        let mut host = ptr::null_mut();
        assert_eq!(thing_host_create(&host_cfg("renderer.fb", 5000, default_atlas_cfg()), &mut host), THING_OK);

        let (mut primary_face, mut primary_font) = (0u32, 0u32);
        assert_eq!(
            thing_host_register_face(
                host,
                primary_ttf.as_ptr(),
                primary_ttf.len() as u32,
                0,
                &mut primary_face,
                &mut primary_font,
            ),
            THING_OK
        );
        let (mut fallback_face, mut fallback_font) = (0u32, 0u32);
        assert_eq!(
            thing_host_register_face(
                host,
                fallback_ttf.as_ptr(),
                fallback_ttf.len() as u32,
                0,
                &mut fallback_face,
                &mut fallback_font,
            ),
            THING_OK
        );
        assert_ne!(primary_face, fallback_face);
        assert_ne!(primary_font, fallback_font);

        let fb_entry = ThingFallbackFont {
            axes_ptr: ptr::null(),
            face_id: fallback_face,
            inherit_axes: 1,
            axes_len: 0,
            _pad: 0,
        };
        assert_eq!(thing_host_set_font_fallback(host, &fb_entry, 1), THING_OK);

        let style_name = b"body";
        let style = ThingThemeStyle {
            name_ptr: style_name.as_ptr(),
            axes_ptr: ptr::null(),
            features_ptr: ptr::null(),
            name_len: style_name.len() as u32,
            color: ThingRgba { r: 255, g: 255, b: 255, a: 255 },
            has_font: 1,
            font_id: primary_font,
            size: 20.0,
            bold: 0,
            italic: 0,
            underline: 0,
            axes_len: 0,
            features_len: 0,
            has_palette: 0,
            palette: 0,
            has_shadow: 0,
            shadow: ThingDropShadow::default(),
            _pad: 0,
        };
        assert_eq!(thing_host_set_theme(host, ptr::null(), 0, &style, 1, 8.0), THING_OK);

        let doc = SurfaceDocument {
            provider_id: String::from(PROVIDER),
            label: seg("fb"),
            version: ver(1),
            title: "fb".into(),
            root: boxed("root", vec![text("txt", "a b")]),
            commands: vec![],
            shortcuts: vec![],
            styles: None,
        };
        let doc_bytes = payload(&doc);
        let skey = doc.record_key();
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                SurfaceDocument::SCHEMA_NAME.as_ptr(),
                SurfaceDocument::SCHEMA_NAME.len() as u32,
                skey.as_ptr(),
                skey.len() as u32,
                doc_bytes.as_ptr(),
                doc_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_OK
        );
        assert_eq!(
            thing_host_show_surface(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                skey.as_ptr(),
                skey.len() as u32,
            ),
            THING_OK
        );

        let mut fv = ptr::null();
        assert_eq!(thing_host_step(host, 100, 300.0, 120.0, 1.0, &mut fv), THING_OK);
        let mut gpu = ptr::null();
        let mut cerr = ThingCompileError::default();
        assert_eq!(thing_host_compile_gpu(host, 1, 0, &mut gpu, &mut cerr), THING_OK);
        let g = &*gpu;
        let batches = slice::from_raw_parts(g.batches_ptr, g.batches_len as usize);
        let draw_glyph_count: u32 = batches
            .iter()
            .filter(|b| b.kind == THING_BATCH_HBGPU_DRAW)
            .map(|b| b.count)
            .sum();
        assert_eq!(draw_glyph_count, 2, "both primary 'a' and fallback 'b' glyphs must emit GPU instances");
        let insts = slice::from_raw_parts(g.instances_ptr, g.instances_len as usize);
        assert_eq!(insts.len(), 2, "expected exact two glyph instances for 'a' and 'b'");
        assert_ne!(
            insts[0].atlas_offset, insts[1].atlas_offset,
            "primary 'a' and fallback 'b' must occupy distinct atlas offsets"
        );
        assert_ne!(
            insts[0].bounds[2], insts[1].bounds[2],
            "fallback 'b' must reflect its distinct glyph outline width vs primary 'a'"
        );
        assert!(g.atlas_delta.chunks_len >= 2, "atlas_delta must include distinct chunks for primary + fallback glyphs");
        assert!(g.atlas_delta.staging_bytes_len > 0);

        thing_host_destroy(host);
    }
}

#[test]
fn abi_v5_live_drag_active_drag_and_hints() {
    use thing_contract::{
        DragConfig, DragPhase, NonNegF64, Opacity, Position, StyleOverride, ValString,
        ValStringConst, wire,
    };

    unsafe {
        let mut drag_probe = ThingActiveDrag {
            payload_ptr: 1usize as *const u8,
            source_node_ptr: 1usize as *const u8,
            active: 9,
            over_surface: 9,
            payload_len: 9,
            source_node_len: 9,
            x: 9.0,
            y: 9.0,
        };
        assert_eq!(thing_host_active_drag(ptr::null(), &mut drag_probe), THING_ERR_NULL);
        assert_eq!(drag_probe, ThingActiveDrag::default());
        assert_eq!(thing_host_active_drag(ptr::null(), ptr::null_mut()), THING_ERR_NULL);

        let mut host = ptr::null_mut();
        assert_eq!(
            thing_host_create(&host_cfg("renderer.drag", 5000, default_atlas_cfg()), &mut host),
            THING_OK
        );
        assert_eq!(thing_host_active_drag(host, ptr::null_mut()), THING_ERR_NULL);

        let mut tile_common = common("tile");
        tile_common.states = Some(InteractionStyles {
            hover: None,
            active: Some(StyleOverride {
                background: None,
                border: None,
                radii: None,
                shadow: None,
                opacity: Some(Opacity::try_new(0.8).unwrap()),
                text_color: None,
                path_fill: None,
                path_stroke_paint: None,
                cursor: None,
            }),
            focus: None,
            disabled: None,
            drag_over: None,
            dragging: Some(StyleOverride {
                background: None,
                border: None,
                radii: None,
                shadow: None,
                opacity: Some(Opacity::try_new(0.4).unwrap()),
                text_color: None,
                path_fill: None,
                path_stroke_paint: None,
                cursor: Some(CursorIcon::Grabbing),
            }),
            selected: None,
        });
        tile_common.drag = Some(DragConfig {
            payload: ValString::Const(ValStringConst { value: "gem_ruby".into() }),
            hide_off_surface: true,
            threshold_px: NonNegF64::try_new(4.0).unwrap(),
            on_drop: command("inv.drop"),
            ghost_opacity: Some(Opacity::try_new(0.7).unwrap()),
            on_drag_start: Some(command("inv.start")),
            on_cancel: Some(command("inv.cancel")),
        });
        let mut tile_style = style();
        tile_style.margin = edges(px(0.0));
        tile_style.padding = edges(px(0.0));
        tile_style.position = Position::Absolute;
        tile_style.inset = InsetVal { top: Some(px(10.0)), right: None, bottom: None, left: Some(px(10.0)) };
        tile_style.size = Size2 { width: px(40.0), height: px(40.0) };
        let tile = Node::Box(BoxNode {
            common: tile_common,
            style: tile_style,
            paint: Paint {
                background: Some(solid(ColorVal::Rgba(rgba_u8(100, 120, 200, 255)))),
                ..plain_paint()
            },
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });

        let mut drop_common = common("drop_zone");
        drop_common.hit_mode = thing_contract::HitMode::DropTarget;
        let mut drop_style = style();
        drop_style.margin = edges(px(0.0));
        drop_style.padding = edges(px(0.0));
        drop_style.position = Position::Absolute;
        drop_style.inset = InsetVal { top: Some(px(10.0)), right: None, bottom: None, left: Some(px(60.0)) };
        drop_style.size = Size2 { width: px(50.0), height: px(50.0) };
        let drop_zone = Node::Box(BoxNode {
            common: drop_common,
            style: drop_style,
            paint: Paint {
                background: Some(solid(ColorVal::Rgba(rgba_u8(40, 80, 40, 255)))),
                ..plain_paint()
            },
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });

        let mut root_style = style();
        root_style.margin = edges(px(0.0));
        root_style.padding = edges(px(0.0));
        root_style.size = Size2 { width: px(120.0), height: px(120.0) };
        let root = Node::Box(BoxNode {
            common: common("root"),
            style: root_style,
            paint: plain_paint(),
            role: Role::Group,
            children: vec![tile, drop_zone],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });

        let drag_decl = |id: &str| CommandDecl {
            id: id.into(),
            payload_schema: thing_contract::DRAG_EVENT_SCHEMA.into(),
            captures: vec![],
            confirm: None,
        };
        let doc = SurfaceDocument {
            provider_id: String::from(PROVIDER),
            label: seg("drag_v5"),
            version: ver(1),
            title: "drag_v5".into(),
            root,
            commands: vec![drag_decl("inv.start"), drag_decl("inv.drop"), drag_decl("inv.cancel")],
            shortcuts: vec![],
            styles: None,
        };
        let doc_bytes = payload(&doc);
        let skey = doc.record_key();
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                SurfaceDocument::SCHEMA_NAME.as_ptr(),
                SurfaceDocument::SCHEMA_NAME.len() as u32,
                skey.as_ptr(),
                skey.len() as u32,
                doc_bytes.as_ptr(),
                doc_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_OK
        );
        assert_eq!(
            thing_host_show_surface(host, PROVIDER.as_ptr(), PROVIDER.len() as u32, skey.as_ptr(), skey.len() as u32),
            THING_OK
        );

        let mut fv = ptr::null();
        assert_eq!(thing_host_step(host, 10, 300.0, 200.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).dragging, 0);
        assert_eq!((*fv).drag_over_surface, 0);
        assert_eq!(thing_host_active_drag(host, &mut drag_probe), THING_OK);
        assert_eq!(drag_probe.active, 0);

        let ptr_ev = |kind: u32, x: f32, y: f32, button: u32, buttons: u32| ThingInput {
            kind,
            x,
            y,
            button,
            buttons,
            ..ThingInput::default()
        };

        // Press + 2px move (< 4px): stays PendingDrag (dragging == 0).
        assert_eq!(thing_host_push_input(host, &ptr_ev(THING_INPUT_POINTER_DOWN, 20.0, 20.0, THING_BUTTON_PRIMARY, 1)), THING_OK);
        assert_eq!(thing_host_push_input(host, &ptr_ev(THING_INPUT_POINTER_MOVE, 22.0, 20.0, 0, 1)), THING_OK);
        assert_eq!(thing_host_step(host, 11, 300.0, 200.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).dragging, 0);
        assert_eq!((*fv).drag_over_surface, 0);
        let mut hints = ThingHostHints::default();
        assert_eq!(thing_host_host_hints_at(host, 22.0, 20.0, &mut hints), THING_OK);
        assert_eq!(hints.dragging, 0);
        assert_eq!(thing_host_active_drag(host, &mut drag_probe), THING_OK);
        assert_eq!(drag_probe.active, 0);

        // Move 15px (>= 4px): enters ItemDrag -> inv.start + active_drag populated!
        assert_eq!(thing_host_push_input(host, &ptr_ev(THING_INPUT_POINTER_MOVE, 35.0, 20.0, 0, 1)), THING_OK);
        assert_eq!(thing_host_step(host, 12, 300.0, 200.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).dragging, 1);
        assert_eq!((*fv).drag_over_surface, 1);
        assert_eq!((*fv).outbound_len, 1);

        assert_eq!(thing_host_active_drag(host, &mut drag_probe), THING_OK);
        assert_eq!(drag_probe.active, 1);
        assert_eq!(drag_probe.over_surface, 1);
        assert_eq!(drag_probe.x, 35.0);
        assert_eq!(drag_probe.y, 20.0);
        let payload_str = std::str::from_utf8(slice::from_raw_parts(drag_probe.payload_ptr, drag_probe.payload_len as usize)).unwrap();
        let src_str = std::str::from_utf8(slice::from_raw_parts(drag_probe.source_node_ptr, drag_probe.source_node_len as usize)).unwrap();
        assert_eq!(payload_str, "gem_ruby");
        assert_eq!(src_str, "tile");

        // Synchronous off-surface probe reports dragging == 1, drag_over_surface == 0, wants_pointer == 1.
        assert_eq!(thing_host_host_hints_at(host, 250.0, 150.0, &mut hints), THING_OK);
        assert_eq!(hints.wants_pointer, 1);
        assert_eq!(hints.dragging, 1);
        assert_eq!(hints.drag_over_surface, 0);
        assert_eq!(hints.over_surface, 0);

        // Move off-surface onto 3D scene -> step updates active_drag.over_surface == 0 & coordinates.
        assert_eq!(thing_host_push_input(host, &ptr_ev(THING_INPUT_POINTER_MOVE, 250.0, 150.0, 0, 1)), THING_OK);
        assert_eq!(thing_host_step(host, 13, 300.0, 200.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).dragging, 1);
        assert_eq!((*fv).drag_over_surface, 0);
        assert_eq!(thing_host_active_drag(host, &mut drag_probe), THING_OK);
        assert_eq!(drag_probe.active, 1);
        assert_eq!(drag_probe.over_surface, 0);
        assert_eq!(drag_probe.x, 250.0);
        assert_eq!(drag_probe.y, 150.0);

        // Re-enter over drop_zone and drop -> inv.drop with target == drop_zone, active_drag cleared!
        assert_eq!(thing_host_push_input(host, &ptr_ev(THING_INPUT_POINTER_MOVE, 80.0, 30.0, 0, 1)), THING_OK);
        assert_eq!(thing_host_push_input(host, &ptr_ev(THING_INPUT_POINTER_UP, 80.0, 30.0, THING_BUTTON_PRIMARY, 0)), THING_OK);
        assert_eq!(thing_host_step(host, 14, 300.0, 200.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).dragging, 0);
        assert_eq!((*fv).drag_over_surface, 0);
        assert_eq!((*fv).outbound_len, 1);
        let bytes = slice::from_raw_parts((*fv).bytes_ptr, (*fv).bytes_len as usize);
        let spans = slice::from_raw_parts((*fv).outbound_ptr, (*fv).outbound_len as usize);
        let inv_bytes = &bytes[spans[0].off as usize..(spans[0].off + spans[0].len) as usize];
        let inv = wire::decode_invocation(inv_bytes).unwrap();
        assert_eq!(inv.command, "inv.drop");
        let drop_ev = wire::decode_drag_event(&inv.payload).unwrap();
        assert_eq!(drop_ev.phase, DragPhase::Drop);
        assert_eq!(drop_ev.payload, "gem_ruby");
        assert!(drop_ev.over_surface);
        assert_eq!(drop_ev.target.unwrap().node, "drop_zone");

        assert_eq!(thing_host_active_drag(host, &mut drag_probe), THING_OK);
        assert_eq!(drag_probe.active, 0);

        thing_host_destroy(host);
    }
}

#[test]
fn host_config_debounce_stream_timeout_and_theme_bold_italic_underline() {
    use thing_contract::PointerEventPayload;

    unsafe {
        let mut cfg = host_cfg("renderer.ffi.h5a", 15_000, default_atlas_cfg());
        cfg.text_change_debounce_ms = 120;
        cfg.stream_timeout_ms = 200;

        let mut host = ptr::null_mut();
        assert_eq!(thing_host_create(&cfg, &mut host), THING_OK);
        assert!(!host.is_null());

        let font = font_bytes("UbuntuSans[wdth,wght].ttf");
        let mut face_id = 0u32;
        let mut font_id = 0u32;
        assert_eq!(
            thing_host_register_face(host, font.as_ptr(), font.len() as u32, 0, &mut face_id, &mut font_id),
            THING_OK
        );

        let underline_color = ThingRgba { r: 250, g: 180, b: 60, a: 255 };
        let style_name = b"fancy";
        let theme_style = ThingThemeStyle {
            name_ptr: style_name.as_ptr(),
            name_len: style_name.len() as u32,
            color: underline_color,
            has_font: 1,
            font_id,
            size: 18.0,
            bold: 1,
            italic: 1,
            underline: 1,
            ..ThingThemeStyle::default()
        };
        assert_eq!(thing_host_set_theme(host, ptr::null(), 0, &theme_style, 1, 6.0), THING_OK);

        let ti_node = Node::TextInput(TextInputNode {
            common: common("ti"),
            input_kind: InputKind::Text,
            placeholder: lit_text(""),
            initial: lit_text("hi"),
            multiline: false,
            submit: command("submit"),
            on_change: Some(command("changed")),
            enabled: None,
            read_only: None,
            max_length: None,
        });
        let mut pad_style = style();
        pad_style.size = Size2 { width: px(200.0), height: px(60.0) };
        let ptr_box = Node::Box(BoxNode {
            common: common("pad"),
            style: pad_style,
            paint: Paint {
                background: Some(solid(ColorVal::Rgba(rgba_u8(30, 30, 40, 255)))),
                border: None,
                radii: CornerRadii { tl: val_f64(0.0), tr: val_f64(0.0), br: val_f64(0.0), bl: val_f64(0.0) },
                shadow: None,
            },
            role: Role::Region,
            children: vec![Node::Text(TextNode {
                common: common("lbl"),
                content: lit_text("Underlined Bold Italic"),
                style_token: "fancy".into(),
                wrap: false,
                max_lines: None,
                selectable: false,
                axes: vec![],
                features: vec![],
                palette: None,
                ellipsis: None,
                spans: None,
            })],
            on_pointer: Some(command("ptr")),
            on_wheel: None,
            tooltip_node: None,
        });
        let mut root_style = style();
        root_style.direction = thing_contract::Direction::Column;
        root_style.size = Size2 { width: px(400.0), height: px(300.0) };
        root_style.gap = size2(px(0.0), px(0.0));
        let doc = SurfaceDocument {
            provider_id: PROVIDER.into(),
            label: seg("h5a_ffi"),
            version: ver(1),
            title: "H5a FFI".into(),
            root: Node::Box(BoxNode {
                common: common("root"),
                style: root_style,
                paint: plain_paint(),
                role: Role::Region,
                children: vec![ti_node, ptr_box],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            commands: vec![
                CommandDecl { id: "submit".into(), payload_schema: "gamecult.thing3.test.submit.v1".into(), captures: vec![nid("ti")], confirm: None },
                CommandDecl { id: "changed".into(), payload_schema: "gamecult.thing3.test.changed.v1".into(), captures: vec![nid("ti")], confirm: None },
                CommandDecl { id: "ptr".into(), payload_schema: PointerEventPayload::SCHEMA_NAME.into(), captures: vec![], confirm: None },
            ],
            shortcuts: vec![],
            styles: None,
        };
        let doc_key = doc.record_key();
        let doc_bytes = payload(&doc);
        let stored_at = PINNED_CLOCK.as_bytes();
        let schema = SurfaceDocument::SCHEMA_NAME.as_bytes();
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                schema.as_ptr(),
                schema.len() as u32,
                doc_key.as_ptr(),
                doc_key.len() as u32,
                doc_bytes.as_ptr(),
                doc_bytes.len() as u32,
                stored_at.as_ptr(),
                stored_at.len() as u32,
            ),
            THING_OK
        );
        assert_eq!(
            thing_host_show_surface(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                doc_key.as_ptr(),
                doc_key.len() as u32
            ),
            THING_OK
        );

        let mut fv = ptr::null();
        assert_eq!(thing_host_step(host, 1000, 400.0, 300.0, 1.0, &mut fv), THING_OK);

        // Compile GPU frame and verify the font-scaled underline SolidRect with `underline_color` was emitted!
        let mut gpu = ptr::null();
        assert_eq!(thing_host_compile_gpu(host, 1, 0, &mut gpu, ptr::null_mut()), THING_OK);
        assert!((*gpu).instances_len > 0, "expected compiled GPU instances");
        let insts = slice::from_raw_parts((*gpu).instances_ptr, (*gpu).instances_len as usize);
        let exp_r = f32::from(underline_color.r) / 255.0;
        let exp_g = f32::from(underline_color.g) / 255.0;
        let exp_b = f32::from(underline_color.b) / 255.0;
        let exp_h = (18.0_f32 / 16.0).clamp(1.0, 3.0);
        assert!(
            insts.iter().any(|inst| {
                let h = inst.bounds[3] - inst.bounds[1];
                let w = inst.bounds[2] - inst.bounds[0];
                (h - exp_h).abs() < 1e-3
                    && w > 10.0
                    && (inst.color[0] - exp_r).abs() < 1e-2
                    && (inst.color[1] - exp_g).abs() < 1e-2
                    && (inst.color[2] - exp_b).abs() < 1e-2
            }),
            "bold+italic+underline theme style must emit a font-scaled ({exp_h}px) underline SolidRect"
        );

        let pad_bounds = insts
            .iter()
            .find(|inst| {
                (inst.color[0] - 30.0 / 255.0).abs() < 1e-2
                    && (inst.color[1] - 30.0 / 255.0).abs() < 1e-2
                    && (inst.color[2] - 40.0 / 255.0).abs() < 1e-2
            })
            .expect("expected pad SolidRect")
            .bounds;

        // Live test 1: text_change_debounce_ms = 120 holds `changed` until t=1120!
        let mut down = make_input(THING_INPUT_POINTER_DOWN);
        down.x = 10.0;
        down.y = 10.0;
        down.button = THING_BUTTON_PRIMARY;
        let mut up = make_input(THING_INPUT_POINTER_UP);
        up.x = 10.0;
        up.y = 10.0;
        up.button = THING_BUTTON_PRIMARY;
        let mut txt = make_input(THING_INPUT_TEXT);
        txt.text_ptr = b"!".as_ptr();
        txt.text_len = 1;
        for ev in [down, up, txt] {
            assert_eq!(thing_host_push_input(host, &ev), THING_OK);
        }
        assert_eq!(thing_host_step(host, 1000, 400.0, 300.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).outbound_len, 0, "text_change_debounce_ms=120 must debounce at t=1000");
        assert_eq!((*fv).has_next_wake, 1);
        assert_eq!((*fv).next_wake_ms, 1120);

        assert_eq!(thing_host_step(host, 1120, 400.0, 300.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).outbound_len, 1, "debounced changed callback must fire at t=1120");

        // Live test 2: stream_timeout_ms = 200 unblocks pending PointerMove after 200ms!
        let mut pdown = make_input(THING_INPUT_POINTER_DOWN);
        pdown.x = pad_bounds[0] + 10.0;
        pdown.y = pad_bounds[1] + 10.0;
        pdown.button = THING_BUTTON_PRIMARY;
        let mut pmove1 = make_input(THING_INPUT_POINTER_MOVE);
        pmove1.x = pad_bounds[0] + 20.0;
        pmove1.y = pad_bounds[1] + 10.0;
        pmove1.buttons = THING_BUTTON_MASK_PRIMARY;
        let mut pmove2 = make_input(THING_INPUT_POINTER_MOVE);
        pmove2.x = pad_bounds[0] + 30.0;
        pmove2.y = pad_bounds[1] + 10.0;
        pmove2.buttons = THING_BUTTON_MASK_PRIMARY;
        assert_eq!(thing_host_push_input(host, &pdown), THING_OK);
        assert_eq!(thing_host_push_input(host, &pmove1), THING_OK);
        assert_eq!(thing_host_step(host, 2000, 400.0, 300.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).outbound_len, 2, "Down + first Move should mint");
        // Queue a second move while first Move is still in-flight (no result returned).
        assert_eq!(thing_host_push_input(host, &pmove2), THING_OK);
        assert_eq!(thing_host_step(host, 2100, 400.0, 300.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).outbound_len, 0, "second Move coalesces while stream_timeout_ms=200 has not elapsed");
        assert_eq!(thing_host_step(host, 2200, 400.0, 300.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).outbound_len, 1, "pending Move must flush once stream_timeout_ms=200 expires");

        thing_host_destroy(host);
    }
}

#[test]
fn ui_shader_source_exports_wgsl_hlsl_msl_and_all_7_glsl_entrypoints() {
    unsafe {
        let mut ptr = ptr::null();
        let mut len = 0u32;
        let sentinel = b"s".as_ptr();

        // WGSL
        assert_eq!(thing_ffi_ui_shader_source(THING_UI_SHADER_ALL, THING_SHADER_LANG_WGSL, &mut ptr, &mut len), THING_OK);
        let wgsl = std::str::from_utf8(slice::from_raw_parts(ptr, len as usize)).unwrap();
        assert!(wgsl.contains("GPU_INSTANCE_FLAG_FAUX_BOLD"));
        assert!(wgsl.contains("if (do_faux_bold)"));
        assert!(wgsl.contains("vs_rect") && wgsl.contains("fs_image"));

        // HLSL SM 5.0 (drop-in Unity / FXC vs_5_0/ps_5_0 / DXC, zero sampler heap)
        assert_eq!(thing_ffi_ui_shader_source(THING_UI_SHADER_ALL, THING_SHADER_LANG_HLSL, &mut ptr, &mut len), THING_OK);
        let hlsl = std::str::from_utf8(slice::from_raw_parts(ptr, len as usize)).unwrap();
        assert!(hlsl.contains("ByteAddressBuffer"), "HLSL must use ByteAddressBuffer");
        assert!(hlsl.contains("Texture2D<float4> img_tex : register(t0);"), "HLSL must bind img_tex @ t0");
        assert!(hlsl.contains("SamplerState img_sampler : register(s0);"), "HLSL must bind img_sampler @ s0");
        assert!(hlsl.contains("cbuffer globals : register(b0)"), "HLSL must bind globals @ b0");
        assert!(hlsl.contains("cbuffer _NagaConstants : register(b1)"), "HLSL must bind _NagaConstants @ b1");
        assert!(!hlsl.contains("nagaSamplerHeap"), "HLSL SM 5.0 must not emit nagaSamplerHeap");
        assert!(!hlsl.contains("nagaComparisonSamplerHeap"), "HLSL SM 5.0 must not emit nagaComparisonSamplerHeap");
        assert!(!hlsl.contains("nagaGroup1SamplerIndexArray"), "HLSL SM 5.0 must not emit nagaGroup1SamplerIndexArray");
        assert!(!hlsl.contains("space0"), "HLSL SM 5.0 must not emit space0");
        assert!(!hlsl.contains("space1"), "HLSL SM 5.0 must not emit space1");
        assert!(!hlsl.contains("ConstantBuffer<"), "HLSL SM 5.0 must not emit ConstantBuffer<");
        assert!(hlsl.contains("vs_rect") && hlsl.contains("fs_image"));

        // MSL 2.3
        assert_eq!(thing_ffi_ui_shader_source(THING_UI_SHADER_ALL, THING_SHADER_LANG_MSL, &mut ptr, &mut len), THING_OK);
        let msl = std::str::from_utf8(slice::from_raw_parts(ptr, len as usize)).unwrap();
        assert!(msl.contains("vs_rect") && msl.contains("fs_image"));

        // GLSL 430: ALL is invalid, 1..=7 return valid right-side-up entry-point shaders
        ptr = sentinel;
        len = 55;
        assert_eq!(thing_ffi_ui_shader_source(THING_UI_SHADER_ALL, THING_SHADER_LANG_GLSL, &mut ptr, &mut len), THING_ERR_INVALID_ARG);
        assert!(ptr.is_null() && len == 0);

        for ep in THING_UI_SHADER_VS_RECT..=THING_UI_SHADER_FS_IMAGE {
            assert_eq!(thing_ffi_ui_shader_source(ep, THING_SHADER_LANG_GLSL, &mut ptr, &mut len), THING_OK);
            let glsl = std::str::from_utf8(slice::from_raw_parts(ptr, len as usize)).unwrap();
            assert!(glsl.starts_with("#version 430 core"), "GLSL ep {ep} must start with #version 430 core");
            if matches!(ep, THING_UI_SHADER_VS_RECT | THING_UI_SHADER_VS_HBGPU | THING_UI_SHADER_VS_IMAGE) {
                assert!(glsl.contains("naga_vs_first_instance"), "GLSL vertex ep {ep} must expose naga_vs_first_instance");
                assert!(!glsl.contains("-gl_Position.y"), "GLSL vertex ep {ep} must render right-side-up without -gl_Position.y");
            } else {
                assert!(glsl.contains(".logical_pos, inst_1.clip_id)"), "GLSL fragment ep {ep} must clip via logical_pos");
                assert!(!glsl.contains(".frag_pos"), "GLSL fragment ep {ep} must not read frag_pos for clipping");
            }
            if ep == THING_UI_SHADER_FS_IMAGE {
                assert!(glsl.contains("sampler2D") && glsl.contains("Combined sampler2D"), "GLSL fs_image must document combined sampler2D");
            }
        }

        // Null / invalid args
        ptr = sentinel;
        assert_eq!(thing_ffi_ui_shader_source(0, 0, &mut ptr, ptr::null_mut()), THING_ERR_NULL);
        assert!(ptr.is_null());
        len = 77;
        assert_eq!(thing_ffi_ui_shader_source(99, THING_SHADER_LANG_WGSL, &mut ptr, &mut len), THING_ERR_INVALID_ARG);
        assert!(ptr.is_null() && len == 0);
        assert_eq!(thing_ffi_ui_shader_source(0, 99, &mut ptr, &mut len), THING_ERR_INVALID_ARG);
    }
}

#[test]
fn checked_admit_and_schema_validation_falsification() {
    unsafe {
        let cfg = host_cfg("checked-admit", 0, default_atlas_cfg());
        let mut host = ptr::null_mut();
        assert_eq!(thing_host_create(&cfg, &mut host), THING_OK);

        // Register schema on contract kind -> THING_ERR_INVALID_ARG
        let m0 = [ThingStateMember { name_ptr: b"x".as_ptr(), name_len: 1, slot: 0, ..ThingStateMember::default() }];
        assert_eq!(
            thing_host_register_schema(
                host,
                SurfaceDocument::SCHEMA_NAME.as_ptr(),
                SurfaceDocument::SCHEMA_NAME.len() as u32,
                m0.as_ptr(),
                1,
            ),
            THING_ERR_INVALID_ARG
        );
        assert!(!host_err(host).is_empty());

        // Duplicate slot -> THING_ERR_INVALID_ARG
        let dup_slots = [
            ThingStateMember { name_ptr: b"a".as_ptr(), name_len: 1, slot: 0, ..ThingStateMember::default() },
            ThingStateMember { name_ptr: b"b".as_ptr(), name_len: 1, slot: 0, ..ThingStateMember::default() },
        ];
        assert_eq!(
            thing_host_register_schema(host, STATE_SCHEMA.as_ptr(), STATE_SCHEMA.len() as u32, dup_slots.as_ptr(), 2),
            THING_ERR_INVALID_ARG
        );
        assert!(!host_err(host).is_empty());

        // admit_state on unregistered schema -> THING_ERR_INVALID_ARG
        let valid_state = rmp_serde::to_vec(&("sword", "item.v1")).unwrap();
        assert_eq!(
            thing_host_admit_state(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                STATE_SCHEMA.as_ptr(),
                STATE_SCHEMA.len() as u32,
                b"item-1".as_ptr(),
                6,
                valid_state.as_ptr(),
                valid_state.len() as u32,
            ),
            THING_ERR_INVALID_ARG
        );
        assert!(!host_err(host).is_empty());

        // Full metadata ThingStateMember registration
        let full_members = [
            ThingStateMember {
                name_ptr: b"Name".as_ptr(),
                type_name_ptr: b"System.String".as_ptr(),
                target_schema_ptr: ptr::null(),
                index_alias_ptr: b"by_name".as_ptr(),
                name_len: 4,
                type_name_len: 13,
                target_schema_len: 0,
                index_alias_len: 7,
                slot: 0,
                is_reference: 0,
                is_many: 0,
                is_name: 1,
            },
            ThingStateMember {
                name_ptr: b"Owner".as_ptr(),
                type_name_ptr: b"game.player.v1".as_ptr(),
                target_schema_ptr: b"game.player.v1".as_ptr(),
                index_alias_ptr: ptr::null(),
                name_len: 5,
                type_name_len: 14,
                target_schema_len: 14,
                index_alias_len: 0,
                slot: 1,
                is_reference: 1,
                is_many: 0,
                is_name: 0,
            },
        ];
        assert_eq!(
            thing_host_register_schema(host, STATE_SCHEMA.as_ptr(), STATE_SCHEMA.len() as u32, full_members.as_ptr(), 2),
            THING_OK
        );

        // Admit valid state & valid contract surface
        assert_eq!(
            thing_host_admit_state(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                STATE_SCHEMA.as_ptr(),
                STATE_SCHEMA.len() as u32,
                b"item-1".as_ptr(),
                6,
                valid_state.as_ptr(),
                valid_state.len() as u32,
            ),
            THING_OK
        );

        let doc = SurfaceDocument {
            provider_id: String::from(PROVIDER),
            label: seg("hud"),
            version: ver(1),
            title: "HUD".into(),
            root: Node::Text(TextNode {
                common: common("title"),
                content: thing_contract::ValString::Bind(Bind {
                    source: StateSource::Record(StateRef {
                        provider: Some(String::from(PROVIDER)),
                        schema: String::from(STATE_SCHEMA),
                        key: "item-1".into(),
                    }),
                    member: path(&["Name"]),
                    format: None,
                    transform: None,
                }),
                style_token: "body".into(),
                wrap: false,
                max_lines: None,
                selectable: false,
                axes: vec![],
                features: vec![],
                palette: None,
                ellipsis: None,
                spans: None,
            }),
            commands: vec![],
            shortcuts: vec![],
            styles: None,
        };
        let doc_key = doc.record_key();
        let doc_bytes = payload(&doc);
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                SurfaceDocument::SCHEMA_NAME.as_ptr(),
                SurfaceDocument::SCHEMA_NAME.len() as u32,
                doc_key.as_ptr(),
                doc_key.len() as u32,
                doc_bytes.as_ptr(),
                doc_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_OK
        );
        assert_eq!(
            thing_host_show_surface(host, PROVIDER.as_ptr(), PROVIDER.len() as u32, doc_key.as_ptr(), doc_key.len() as u32),
            THING_OK
        );
        let mut fv = ptr::null();
        assert_eq!(thing_host_step(host, 100, 300.0, 200.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).diagnostics_len, 0);

        // Overwrite valid state with malformed MessagePack -> THING_ERR_CODEC + evicts stale record!
        let bad_msgpack = [0xC1u8, 0xFF, 0xFF];
        assert_eq!(
            thing_host_admit_state(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                STATE_SCHEMA.as_ptr(),
                STATE_SCHEMA.len() as u32,
                b"item-1".as_ptr(),
                6,
                bad_msgpack.as_ptr(),
                bad_msgpack.len() as u32,
            ),
            THING_ERR_CODEC
        );
        assert!(!host_err(host).is_empty());

        // Overwrite valid contract with malformed MessagePack -> THING_ERR_CODEC + queues DecodeRefused!
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                SurfaceDocument::SCHEMA_NAME.as_ptr(),
                SurfaceDocument::SCHEMA_NAME.len() as u32,
                doc_key.as_ptr(),
                doc_key.len() as u32,
                bad_msgpack.as_ptr(),
                bad_msgpack.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_ERR_CODEC
        );
        assert!(!host_err(host).is_empty());

        // Next step surfaces DecodeRefused diagnostics (stale records were evicted!).
        assert_eq!(thing_host_step(host, 200, 300.0, 200.0, 1.0, &mut fv), THING_OK);
        let diags = slice::from_raw_parts((*fv).diagnostics_ptr, (*fv).diagnostics_len as usize);
        assert!(
            diags.iter().any(|d| d.code == 0 /* THING_DIAG_DECODE_REFUSED */),
            "expected DecodeRefused after malformed admit over valid records"
        );

        thing_host_destroy(host);
    }
}

#[test]
fn host_transforms_scroll_to_would_start_press_and_paste_falsification() {
    use thing_contract::{Anchor, AnchorNode, ButtonNode, Direction, OverlayNode, PointerEventPayload};

    unsafe {
        let cfg = host_cfg("host-transforms", 0, default_atlas_cfg());
        let mut host = ptr::null_mut();
        assert_eq!(thing_host_create(&cfg, &mut host), THING_OK);

        let roboto = font_bytes("UbuntuSans[wdth,wght].ttf");
        let mut face_id = 0u32;
        let mut font_id = 0u32;
        assert_eq!(
            thing_host_register_face(host, roboto.as_ptr(), roboto.len() as u32, 0, &mut face_id, &mut font_id),
            THING_OK
        );
        let style_entry = ThingThemeStyle {
            name_ptr: b"body".as_ptr(),
            name_len: 4,
            color: ThingRgba { r: 240, g: 240, b: 240, a: 255 },
            has_font: 1,
            font_id,
            size: 14.0,
            ..ThingThemeStyle::default()
        };
        assert_eq!(thing_host_set_theme(host, ptr::null(), 0, &style_entry, 1, 8.0), THING_OK);

        let zero_box_style = || {
            let mut s = style();
            s.padding = edges(px(0.0));
            s.margin = edges(px(0.0));
            s.gap = size2(px(0.0), px(0.0));
            s.justify_content = ContentAlign::Start;
            s.grow = non_neg(0.0);
            s.shrink = non_neg(0.0);
            s
        };

        let mut item_s = zero_box_style();
        item_s.size = size2(px(100.0), px(100.0));
        let item_a = Node::Box(BoxNode {
            common: common("item-a"),
            style: item_s.clone(),
            paint: plain_paint(),
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let item_b = Node::Box(BoxNode {
            common: common("item-b"),
            style: item_s,
            paint: plain_paint(),
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let mut scroll_s = zero_box_style();
        scroll_s.size = size2(px(100.0), px(60.0));
        scroll_s.overflow = Overflow::Scroll;
        let scroll_box = Node::Box(BoxNode {
            common: common("scroll-box"),
            style: scroll_s,
            paint: plain_paint(),
            role: Role::Region,
            children: vec![item_a, item_b],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });

        let mut btn_s = zero_box_style();
        btn_s.size = size2(px(80.0), px(30.0));
        let btn = Node::Box(BoxNode {
            common: common("btn-wrap"),
            style: btn_s,
            paint: plain_paint(),
            role: Role::Group,
            children: vec![Node::Button(ButtonNode {
                common: common("btn"),
                content: vec![text("btn-lbl", "Go")],
                on_activate: command("act"),
                enabled: lit_bool(true),
                active: None,
                tooltip_node: None,
                arg: None,
            })],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });

        let mut pad_s = zero_box_style();
        pad_s.size = size2(px(80.0), px(30.0));
        let pad_paint = Paint {
            background: Some(solid(ColorVal::Rgba(rgba_u8(40, 40, 50, 255)))),
            ..plain_paint()
        };
        let pad = Node::Box(BoxNode {
            common: common("pad"),
            style: pad_s,
            paint: pad_paint.clone(),
            role: Role::Region,
            children: vec![],
            on_pointer: Some(command("ptr")),
            on_wheel: None,
            tooltip_node: None,
        });

        let ti = Node::TextInput(TextInputNode {
            common: common("marker-input"),
            input_kind: InputKind::Text,
            placeholder: lit_text(""),
            initial: lit_text("init"),
            multiline: true,
            submit: command("submit"),
            on_change: None,
            enabled: None,
            read_only: None,
            max_length: None,
        });
        let mut marker_s = zero_box_style();
        marker_s.size = size2(px(100.0), px(40.0));
        let marker = Node::Box(BoxNode {
            common: common("marker"),
            style: marker_s,
            paint: pad_paint.clone(),
            role: Role::Region,
            children: vec![ti],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });

        let mut ov_s = zero_box_style();
        ov_s.size = size2(px(30.0), px(25.0));
        let overlay_box = Node::Box(BoxNode {
            common: common("overlay-box"),
            style: ov_s,
            paint: pad_paint,
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let overlay = Node::Overlay(OverlayNode {
            common: common("marker-tip"),
            anchor: Anchor::Node(AnchorNode { node: "marker".into() }),
            modal: false,
            dismiss: command("act"),
            children: vec![overlay_box],
        });

        let mut root_s = zero_box_style();
        root_s.direction = Direction::Column;
        root_s.size = size2(px(400.0), px(300.0));
        let root = Node::Box(BoxNode {
            common: common("root"),
            style: root_s,
            paint: plain_paint(),
            role: Role::Group,
            children: vec![scroll_box, btn, pad, marker, overlay],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });

        let doc = SurfaceDocument {
            provider_id: String::from(PROVIDER),
            label: seg("hud"),
            version: ver(1),
            title: "HUD".into(),
            root,
            commands: vec![
                CommandDecl { id: "act".into(), payload_schema: "gamecult.thing3.test.act.v1".into(), captures: vec![], confirm: None },
                CommandDecl { id: "ptr".into(), payload_schema: PointerEventPayload::SCHEMA_NAME.into(), captures: vec![], confirm: None },
                CommandDecl { id: "submit".into(), payload_schema: "gamecult.thing3.test.submit.v1".into(), captures: vec![nid("marker-input")], confirm: None },
            ],
            shortcuts: vec![],
            styles: None,
        };
        let doc_key = doc.record_key();
        let doc_bytes = payload(&doc);
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                SurfaceDocument::SCHEMA_NAME.as_ptr(),
                SurfaceDocument::SCHEMA_NAME.len() as u32,
                doc_key.as_ptr(),
                doc_key.len() as u32,
                doc_bytes.as_ptr(),
                doc_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_OK
        );
        assert_eq!(
            thing_host_show_surface(host, PROVIDER.as_ptr(), PROVIDER.len() as u32, doc_key.as_ptr(), doc_key.len() as u32),
            THING_OK
        );

        let mut fv = ptr::null();
        assert_eq!(thing_host_step(host, 1000, 400.0, 300.0, 1.0, &mut fv), THING_OK);

        // 1. would_start_pointer_press: pad (y=90..120) -> 1, btn (y=60..90) -> 0, empty (y=280) -> 0
        let mut would = 99u32;
        assert_eq!(thing_host_would_start_pointer_press(host, 10.0, 100.0, THING_BUTTON_PRIMARY, 0, &mut would), THING_OK);
        assert_eq!(would, 1);
        assert_eq!(thing_host_would_start_pointer_press(host, 10.0, 75.0, THING_BUTTON_PRIMARY, 0, &mut would), THING_OK);
        assert_eq!(would, 0);
        assert_eq!(thing_host_would_start_pointer_press(host, 350.0, 280.0, THING_BUTTON_PRIMARY, 0, &mut would), THING_OK);
        assert_eq!(would, 0);
        assert_eq!(thing_host_would_start_pointer_press(host, f32::NAN, 0.0, THING_BUTTON_PRIMARY, 0, &mut would), THING_ERR_INVALID_ARG);

        // 2. scroll_to: rejects wrong surface & non-finite, applies to scroll-box, returns 0 on btn
        let mut applied = 99u32;
        assert_eq!(
            thing_host_scroll_to(host, b"wrong/surf".as_ptr(), 10, b"scroll-box".as_ptr(), 10, 0.0, 50.0, &mut applied),
            THING_ERR_INVALID_ARG
        );
        assert_eq!(
            thing_host_scroll_to(host, doc_key.as_ptr(), doc_key.len() as u32, b"scroll-box".as_ptr(), 10, 0.0, f32::INFINITY, &mut applied),
            THING_ERR_INVALID_ARG
        );
        assert_eq!(
            thing_host_scroll_to(host, doc_key.as_ptr(), doc_key.len() as u32, b"scroll-box".as_ptr(), 10, 0.0, 50.0, &mut applied),
            THING_OK
        );
        assert_eq!(applied, 1);
        assert_eq!(
            thing_host_scroll_to(host, doc_key.as_ptr(), doc_key.len() as u32, b"btn".as_ptr(), 3, 0.0, 10.0, &mut applied),
            THING_OK
        );
        assert_eq!(applied, 0);

        // 3. set_node_transforms: non-finite rejected, translate moves hit rect (marker at y=120..160 -> shifted by (+150, +100) => x=150..250, y=220..260)
        let bad_tx = [ThingNodeTransform {
            node_id_ptr: b"marker".as_ptr(),
            node_id_len: 6,
            flags: THING_TRANSFORM_HAS_TRANSLATE,
            tx: f32::NAN,
            ty: 0.0,
            z_order: 0.0,
            visible: 1,
            ..Default::default()
        }];
        assert_eq!(
            thing_host_set_node_transforms(host, doc_key.as_ptr(), doc_key.len() as u32, bad_tx.as_ptr(), 1),
            THING_ERR_INVALID_ARG
        );

        let move_marker = [ThingNodeTransform {
            node_id_ptr: b"marker".as_ptr(),
            node_id_len: 6,
            flags: THING_TRANSFORM_HAS_TRANSLATE,
            tx: 150.0,
            ty: 100.0,
            z_order: 0.0,
            visible: 1,
            ..Default::default()
        }];
        assert_eq!(
            thing_host_set_node_transforms(host, doc_key.as_ptr(), doc_key.len() as u32, move_marker.as_ptr(), 1),
            THING_OK
        );
        assert_eq!(thing_host_step(host, 1016, 400.0, 300.0, 1.0, &mut fv), THING_OK);

        let mut hints = ThingHostHints::default();
        assert_eq!(thing_host_host_hints_at(host, 70.0, 135.0, &mut hints), THING_OK);
        assert_eq!(hints.over_surface, 0, "old marker position must no longer hit");
        assert_eq!(thing_host_host_hints_at(host, 220.0, 235.0, &mut hints), THING_OK);
        assert_eq!(hints.over_surface, 1, "translated marker must hit at new coordinates");
        // Anchored overlay box (30x25 at marker's top-left -> x=150..180, y=220..245 after shift)
        assert_eq!(thing_host_host_hints_at(host, 165.0, 230.0, &mut hints), THING_OK);
        assert_eq!(hints.over_surface, 1, "anchored overlay must move with host-transformed anchor");

        // 4. Focus marker-input at (220, 235) (outside 30px overlay-box) and paste multiline UTF-8 via THING_INPUT_TEXT
        let mut down = make_input(THING_INPUT_POINTER_DOWN);
        down.x = 220.0;
        down.y = 235.0;
        down.button = THING_BUTTON_PRIMARY;
        let mut up = make_input(THING_INPUT_POINTER_UP);
        up.x = 220.0;
        up.y = 235.0;
        up.button = THING_BUTTON_PRIMARY;
        let paste = "line1\nline2\u{00e9}";
        let mut txt = make_input(THING_INPUT_TEXT);
        txt.text_ptr = paste.as_ptr();
        txt.text_len = paste.len() as u32;
        for ev in [down, up, txt] {
            assert_eq!(thing_host_push_input(host, &ev), THING_OK);
        }
        assert_eq!(thing_host_step(host, 1032, 400.0, 300.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).wants_keyboard, 1);
        assert_eq!((*fv).ime.active, 1);
        let before_hide_text = span_str(&*fv, (*fv).ime.text).to_string();
        assert!(before_hide_text.contains("line1\nline2\u{00e9}"), "multiline UTF-8 paste failed: {before_hide_text:?}");

        // 5. Hide marker via host_transforms -> suppresses wants_keyboard, ImeRequest, anchored overlay, and key/text/compose!
        let hide_marker = [ThingNodeTransform {
            node_id_ptr: b"marker".as_ptr(),
            node_id_len: 6,
            flags: THING_TRANSFORM_HAS_TRANSLATE | THING_TRANSFORM_HAS_VISIBLE,
            tx: 150.0,
            ty: 100.0,
            z_order: 0.0,
            visible: 0,
            ..Default::default()
        }];
        assert_eq!(
            thing_host_set_node_transforms(host, doc_key.as_ptr(), doc_key.len() as u32, hide_marker.as_ptr(), 1),
            THING_OK
        );
        assert_eq!(thing_host_step(host, 1048, 400.0, 300.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).wants_keyboard, 0, "hidden focused input must suppress wants_keyboard");
        assert_eq!((*fv).ime.active, 0, "hidden focused input must suppress ImeRequest");
        assert_eq!(thing_host_host_hints_at(host, 220.0, 235.0, &mut hints), THING_OK);
        assert_eq!(hints.over_surface, 0);
        assert_eq!(hints.wants_keyboard, 0);
        assert_eq!(thing_host_host_hints_at(host, 165.0, 230.0, &mut hints), THING_OK);
        assert_eq!(hints.over_surface, 0, "anchored overlay must be hidden when anchor is hidden by host");

        // Push Key + Text + Compose while hidden -> must NOT mutate hidden input!
        let mut k = make_input(THING_INPUT_KEY);
        k.key_kind = THING_KEY_BACKSPACE;
        let mut t_hidden = make_input(THING_INPUT_TEXT);
        t_hidden.text_ptr = b"HIDDEN".as_ptr();
        t_hidden.text_len = 6;
        let mut comp = make_input(THING_INPUT_COMPOSE);
        comp.text_ptr = b"COMP".as_ptr();
        comp.text_len = 4;
        for ev in [k, t_hidden, comp] {
            assert_eq!(thing_host_push_input(host, &ev), THING_OK);
        }
        assert_eq!(thing_host_step(host, 1064, 400.0, 300.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).ime.active, 0);

        // 6. Unhide marker -> focus resumes cleanly with text intact!
        assert_eq!(
            thing_host_set_node_transforms(host, doc_key.as_ptr(), doc_key.len() as u32, move_marker.as_ptr(), 1),
            THING_OK
        );
        assert_eq!(thing_host_step(host, 1080, 400.0, 300.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).wants_keyboard, 1);
        assert_eq!((*fv).ime.active, 1);
        let after_unhide_text = span_str(&*fv, (*fv).ime.text).to_string();
        assert_eq!(after_unhide_text, before_hide_text, "hidden input must not have been mutated");

        // reset_drafts & show_surface(same) preserve host_transforms; clear_node_transforms clears them
        assert_eq!(thing_host_reset_drafts(host, doc_key.as_ptr(), doc_key.len() as u32, 0), THING_OK);
        assert_eq!(thing_host_show_surface(host, PROVIDER.as_ptr(), PROVIDER.len() as u32, doc_key.as_ptr(), doc_key.len() as u32), THING_OK);
        assert_eq!(thing_host_step(host, 1096, 400.0, 300.0, 1.0, &mut fv), THING_OK);
        assert_eq!(thing_host_host_hints_at(host, 220.0, 235.0, &mut hints), THING_OK);
        assert_eq!(hints.over_surface, 1, "reset_drafts and show_surface(same) must preserve host_transforms");

        assert_eq!(thing_host_clear_node_transforms(host, doc_key.as_ptr(), doc_key.len() as u32, 0, ptr::null(), 0), THING_OK);
        assert_eq!(thing_host_step(host, 1112, 400.0, 300.0, 1.0, &mut fv), THING_OK);
        assert_eq!(thing_host_host_hints_at(host, 220.0, 235.0, &mut hints), THING_OK);
        assert_eq!(hints.over_surface, 0);
        assert_eq!(thing_host_host_hints_at(host, 70.0, 135.0, &mut hints), THING_OK);
        assert_eq!(hints.over_surface, 1);

        // 7. ABI v7 rotation + scale validation, rotated hit-testing, overlay parity, and compile_gpu!
        let bad_flag = [ThingNodeTransform {
            node_id_ptr: b"marker".as_ptr(),
            node_id_len: 6,
            flags: 1u32 << 5,
            ..Default::default()
        }];
        assert_eq!(
            thing_host_set_node_transforms(host, doc_key.as_ptr(), doc_key.len() as u32, bad_flag.as_ptr(), 1),
            THING_ERR_INVALID_ARG
        );
        let bad_rot = [ThingNodeTransform {
            node_id_ptr: b"marker".as_ptr(),
            node_id_len: 6,
            flags: THING_TRANSFORM_HAS_ROTATION,
            rotation_rad: f32::NAN,
            ..Default::default()
        }];
        assert_eq!(
            thing_host_set_node_transforms(host, doc_key.as_ptr(), doc_key.len() as u32, bad_rot.as_ptr(), 1),
            THING_ERR_INVALID_ARG
        );
        let bad_scale = [ThingNodeTransform {
            node_id_ptr: b"marker".as_ptr(),
            node_id_len: 6,
            flags: THING_TRANSFORM_HAS_SCALE,
            scale_x: f32::INFINITY,
            scale_y: 1.0,
            ..Default::default()
        }];
        assert_eq!(
            thing_host_set_node_transforms(host, doc_key.as_ptr(), doc_key.len() as u32, bad_scale.as_ptr(), 1),
            THING_ERR_INVALID_ARG
        );

        // Rotate marker (0..100, 120..160, center=(50, 140)) by 90 deg and scale (2.0, 2.0):
        // Local (90, 140) -> dx=+40, dy=0 -> scaled (80, 0) -> rotated 90 deg (0, 80) -> screen (50, 220)!
        // Old unrotated far-left (10, 140) is inside scaled width? Wait: scaled height=80 (x in [10..90]), width=200 (y in [40..240]).
        // Check (5, 140) misses (x < 10) while (50, 220) hits!
        let rot_scale_marker = [ThingNodeTransform {
            node_id_ptr: b"marker".as_ptr(),
            node_id_len: 6,
            flags: THING_TRANSFORM_HAS_ROTATION | THING_TRANSFORM_HAS_SCALE,
            rotation_rad: std::f32::consts::FRAC_PI_2,
            scale_x: 2.0,
            scale_y: 2.0,
            ..Default::default()
        }];
        assert_eq!(
            thing_host_set_node_transforms(host, doc_key.as_ptr(), doc_key.len() as u32, rot_scale_marker.as_ptr(), 1),
            THING_OK
        );
        assert_eq!(thing_host_step(host, 1128, 400.0, 300.0, 1.0, &mut fv), THING_OK);
        assert_eq!(thing_host_host_hints_at(host, 150.0, 140.0, &mut hints), THING_OK);
        assert_eq!(hints.over_surface, 0, "point outside rotated+scaled marker must miss");
        assert_eq!(thing_host_host_hints_at(host, 50.0, 220.0, &mut hints), THING_OK);
        assert_eq!(hints.over_surface, 1, "rotated+scaled marker tip at y=220 (beyond unrotated y=160) must hit");

        let mut gpu_view = ptr::null();
        let mut cerr = ThingCompileError::default();
        assert_eq!(thing_host_compile_gpu(host, 1, 0, &mut gpu_view, &mut cerr), THING_OK);
        assert!((*gpu_view).instances_len > 0);
        let instances = std::slice::from_raw_parts((*gpu_view).instances_ptr, (*gpu_view).instances_len as usize);
        assert!(
            instances.iter().any(|inst| inst.transform.a.abs() < 1e-4 && (inst.transform.b.abs() - 2.0).abs() < 1e-4),
            "compiled GPU instances must include 90-deg rotated 2x-scaled affine matrix"
        );

        // Zero scale produces valid frame & compile_gpu without panicking or trapping UI.
        let zero_scale_marker = [ThingNodeTransform {
            node_id_ptr: b"marker".as_ptr(),
            node_id_len: 6,
            flags: THING_TRANSFORM_HAS_SCALE,
            scale_x: 0.0,
            scale_y: 0.0,
            ..Default::default()
        }];
        assert_eq!(
            thing_host_set_node_transforms(host, doc_key.as_ptr(), doc_key.len() as u32, zero_scale_marker.as_ptr(), 1),
            THING_OK
        );
        assert_eq!(thing_host_step(host, 1144, 400.0, 300.0, 1.0, &mut fv), THING_OK);
        assert_eq!(thing_host_host_hints_at(host, 50.0, 140.0, &mut hints), THING_OK);
        assert_eq!(hints.over_surface, 0, "zero-scaled marker must be un-hittable");
        assert_eq!(thing_host_compile_gpu(host, 2, 1, &mut gpu_view, &mut cerr), THING_OK);

        // Non-finite garbage in rotation_rad/scale_x/scale_y MUST be ignored when HAS_ROTATION / HAS_SCALE flag bits are 0.
        let unflagged_garbage = [ThingNodeTransform {
            node_id_ptr: b"marker".as_ptr(),
            node_id_len: 6,
            flags: THING_TRANSFORM_HAS_TRANSLATE,
            tx: 0.0,
            ty: 0.0,
            rotation_rad: f32::NAN,
            scale_x: f32::INFINITY,
            scale_y: f32::NEG_INFINITY,
            ..Default::default()
        }];
        assert_eq!(
            thing_host_set_node_transforms(host, doc_key.as_ptr(), doc_key.len() as u32, unflagged_garbage.as_ptr(), 1),
            THING_OK
        );
        assert_eq!(thing_host_step(host, 1145, 400.0, 300.0, 1.0, &mut fv), THING_OK);
        assert_eq!(thing_host_host_hints_at(host, 50.0, 140.0, &mut hints), THING_OK);
        assert_eq!(hints.over_surface, 1, "unflagged NaN/Inf rotation/scale garbage must be ignored and marker restored");

        thing_host_destroy(host);
    }
}

#[test]
fn ffi_register_font_variant_and_static_synthesis_parity() {
    unsafe {
        let cfg = host_cfg("h8e-variant", 0, default_atlas_cfg());
        let mut host = ptr::null_mut();
        assert_eq!(thing_host_create(&cfg, &mut host), THING_OK);

        // Build minimal static font (no wght/ital/slnt axes) with glyph 'A' so we test static fallback synthesis AND variant override
        let base_font = font_bytes("UbuntuSansMono.ttf");
        let bold_font = font_bytes("Montserrat[wght].ttf");
        let mut base_face = 0u32;
        let mut base_fid = 0u32;
        assert_eq!(
            thing_host_register_face(host, base_font.as_ptr(), base_font.len() as u32, 0, &mut base_face, &mut base_fid),
            THING_OK
        );

        // Bad base_font_id -> THING_ERR_INVALID_ARG; bad bytes -> THING_ERR_INVALID_FONT; nullable out_face_id works!
        assert_eq!(
            thing_host_register_font_variant(host, 999, 1, 0, bold_font.as_ptr(), bold_font.len() as u32, 0, ptr::null_mut()),
            THING_ERR_INVALID_ARG
        );
        assert_eq!(
            thing_host_register_font_variant(host, base_fid, 1, 0, b"bad".as_ptr(), 3, 0, ptr::null_mut()),
            THING_ERR_INVALID_FONT
        );

        // Theme with bold + italic on UbuntuSansMono (has wght axis, lacks ital/slnt -> resolves wght=700 + SYNTH_ITALIC)
        let style_name = b"bi";
        let theme_style = ThingThemeStyle {
            name_ptr: style_name.as_ptr(),
            name_len: style_name.len() as u32,
            color: ThingRgba { r: 240, g: 240, b: 240, a: 255 },
            has_font: 1,
            font_id: base_fid,
            size: 20.0,
            bold: 1,
            italic: 1,
            ..ThingThemeStyle::default()
        };
        assert_eq!(thing_host_set_theme(host, ptr::null(), 0, &theme_style, 1, 6.0), THING_OK);

        let mut root_style = style();
        root_style.size = Size2 { width: px(300.0), height: px(120.0) };
        let doc = SurfaceDocument {
            provider_id: PROVIDER.into(),
            label: seg("h8e_variant"),
            version: ver(1),
            title: "H8e Variant".into(),
            root: Node::Box(BoxNode {
                common: common("root"),
                style: root_style,
                paint: plain_paint(),
                role: Role::Region,
                children: vec![Node::Text(TextNode {
                    common: common("lbl"),
                    content: lit_text("Hi"),
                    style_token: "bi".into(),
                    wrap: false,
                    max_lines: None,
                    selectable: false,
                    axes: vec![],
                    features: vec![],
                    palette: None,
                    ellipsis: None,
                    spans: None,
                })],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            commands: vec![],
            shortcuts: vec![],
            styles: None,
        };
        let doc_key = doc.record_key();
        let doc_bytes = payload(&doc);
        let schema = SurfaceDocument::SCHEMA_NAME.as_bytes();
        let stored_at = PINNED_CLOCK.as_bytes();
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                schema.as_ptr(),
                schema.len() as u32,
                doc_key.as_ptr(),
                doc_key.len() as u32,
                doc_bytes.as_ptr(),
                doc_bytes.len() as u32,
                stored_at.as_ptr(),
                stored_at.len() as u32,
            ),
            THING_OK
        );
        assert_eq!(
            thing_host_show_surface(host, PROVIDER.as_ptr(), PROVIDER.len() as u32, doc_key.as_ptr(), doc_key.len() as u32),
            THING_OK
        );

        let mut fv = ptr::null();
        assert_eq!(thing_host_step(host, 100, 300.0, 120.0, 1.0, &mut fv), THING_OK);
        let mut gpu = ptr::null();
        assert_eq!(thing_host_compile_gpu(host, 1, 0, &mut gpu, ptr::null_mut()), THING_OK);
        let insts = slice::from_raw_parts((*gpu).instances_ptr, (*gpu).instances_len as usize);
        let glyph_inst = insts
            .iter()
            .find(|i| i.atlas_offset != 0 || i.transform.d < 0.0)
            .expect("expected glyph instance");
        assert!(glyph_inst.transform.c > 0.0, "missing italic axis must emit positive +0.2125*s shear");
        assert_eq!(glyph_inst.flags & THING_GPU_INSTANCE_FLAG_FAUX_BOLD, 0, "variable wght font must not set FAUX_BOLD");

        // Now register explicit (bold=true, italic=true) variant face -> must clear italic shear too!
        let mut var_face = 0u32;
        assert_eq!(
            thing_host_register_font_variant(host, base_fid, 1, 1, bold_font.as_ptr(), bold_font.len() as u32, 0, &mut var_face),
            THING_OK
        );
        assert_ne!(var_face, base_face);
        // Nullable out_face_id call also succeeds
        assert_eq!(
            thing_host_register_font_variant(host, base_fid, 1, 0, bold_font.as_ptr(), bold_font.len() as u32, 0, ptr::null_mut()),
            THING_OK
        );
        // register_font_variant must invalidate layout automatically without re-calling set_theme!
        assert_eq!(thing_host_step(host, 116, 300.0, 120.0, 1.0, &mut fv), THING_OK);
        assert_eq!(thing_host_compile_gpu(host, 2, 1, &mut gpu, ptr::null_mut()), THING_OK);
        let insts2 = slice::from_raw_parts((*gpu).instances_ptr, (*gpu).instances_len as usize);
        let glyph_inst2 = insts2
            .iter()
            .find(|i| i.transform.d < 0.0)
            .expect("expected glyph instance after variant registration");
        assert_eq!(glyph_inst2.transform.c, 0.0, "registered (bold, italic) variant must clear synthetic italic shear");

        thing_host_destroy(host);
    }
}

#[test]
fn ffi_clear_focus_cancels_active_item_drag() {
    use thing_contract::{DragConfig, DragEventPayload, DragPhase, Position};

    unsafe {
        let cfg = host_cfg("h9b-clear-focus-drag", 0, default_atlas_cfg());
        let mut host = ptr::null_mut();
        assert_eq!(thing_host_create(&cfg, &mut host), THING_OK);

        let mut card_s = style();
        card_s.margin = edges(px(0.0));
        card_s.padding = edges(px(0.0));
        card_s.position = Position::Absolute;
        card_s.inset = InsetVal { top: Some(px(0.0)), right: None, bottom: None, left: Some(px(0.0)) };
        card_s.size = size2(px(80.0), px(40.0));
        let mut card_common = common("card");
        card_common.drag = Some(DragConfig {
            payload: lit_text("item-1"),
            hide_off_surface: true,
            threshold_px: non_neg(4.0),
            on_drop: command("drag_drop"),
            ghost_opacity: None,
            on_drag_start: Some(command("drag_start")),
            on_cancel: Some(command("drag_cancel")),
        });
        let card = Node::Box(BoxNode {
            common: card_common,
            style: card_s,
            paint: Paint {
                background: Some(solid(ColorVal::Rgba(rgba_u8(50, 90, 140, 255)))),
                ..plain_paint()
            },
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let drag_decl = |id: &str| CommandDecl {
            id: id.into(),
            payload_schema: DragEventPayload::SCHEMA_NAME.into(),
            captures: vec![],
            confirm: None,
        };
        let mut root_s = style();
        root_s.size = size2(px(300.0), px(200.0));
        root_s.padding = edges(px(0.0));
        root_s.margin = edges(px(0.0));
        root_s.justify_content = ContentAlign::Start;
        let root = Node::Box(BoxNode {
            common: common("root"),
            style: root_s,
            paint: plain_paint(),
            role: Role::Group,
            children: vec![card],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let doc = SurfaceDocument {
            provider_id: PROVIDER.into(),
            label: seg("h9b_drag_cancel"),
            version: ver(1),
            title: "Drag Cancel".into(),
            root,
            commands: vec![drag_decl("drag_start"), drag_decl("drag_drop"), drag_decl("drag_cancel")],
            shortcuts: vec![],
            styles: None,
        };
        let doc_key = doc.record_key();
        let doc_bytes = payload(&doc);
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                SurfaceDocument::SCHEMA_NAME.as_ptr(),
                SurfaceDocument::SCHEMA_NAME.len() as u32,
                doc_key.as_ptr(),
                doc_key.len() as u32,
                doc_bytes.as_ptr(),
                doc_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_OK
        );
        assert_eq!(
            thing_host_show_surface(host, PROVIDER.as_ptr(), PROVIDER.len() as u32, doc_key.as_ptr(), doc_key.len() as u32),
            THING_OK
        );

        let mut fv = ptr::null();
        assert_eq!(thing_host_step(host, 100, 300.0, 200.0, 1.0, &mut fv), THING_OK);

        let mut down = make_input(THING_INPUT_POINTER_DOWN);
        down.x = 12.0;
        down.y = 12.0;
        down.button = THING_BUTTON_PRIMARY;
        let mut mv = make_input(THING_INPUT_POINTER_MOVE);
        mv.x = 30.0;
        mv.y = 12.0;
        mv.buttons = THING_BUTTON_MASK_PRIMARY;
        assert_eq!(thing_host_push_input(host, &down), THING_OK);
        assert_eq!(thing_host_push_input(host, &mv), THING_OK);
        assert_eq!(thing_host_step(host, 116, 300.0, 200.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).dragging, 1);
        assert_eq!((*fv).outbound_len, 1);

        // Calling thing_host_clear_focus() twice during active ItemDrag emits exactly 1 DragPhase::Cancel on the next step!
        assert_eq!(thing_host_clear_focus(host), THING_OK);
        let mut active = ThingActiveDrag::default();
        assert_eq!(thing_host_active_drag(host, &mut active), THING_OK);
        assert_eq!(active.active, 0);
        assert_eq!(thing_host_clear_focus(host), THING_OK);

        assert_eq!(thing_host_step(host, 132, 300.0, 200.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).outbound_len, 1, "double clear_focus during ItemDrag must emit exactly 1 DragPhase::Cancel on next step");
        let inv: CommandInvocation = rmp_serde::from_slice(span_bytes(&*fv, *(*fv).outbound_ptr)).unwrap();
        assert_eq!(inv.command.as_str(), "drag_cancel");
        let ev: DragEventPayload = thing_contract::wire::decode_drag_event(&inv.payload).unwrap();
        assert_eq!(ev.phase, DragPhase::Cancel);

        thing_host_destroy(host);
    }
}

#[test]
fn ffi_wants_wheel_delta_boundary_and_null_checks() {
    use thing_contract::WheelEventPayload;

    unsafe {
        let mut wants: u8 = 99;
        assert_eq!(thing_host_wants_wheel_delta(ptr::null(), 0.0, 0.0, 0.0, 10.0, &mut wants), THING_ERR_NULL);
        assert_eq!(wants, 0);

        let cfg = host_cfg("h10b-wheel-delta", 0, default_atlas_cfg());
        let mut host = ptr::null_mut();
        assert_eq!(thing_host_create(&cfg, &mut host), THING_OK);
        assert_eq!(thing_host_wants_wheel_delta(host, 0.0, 0.0, 0.0, 10.0, ptr::null_mut()), THING_ERR_NULL);
        assert_eq!(thing_host_wants_wheel_delta(host, f32::NAN, 0.0, 0.0, 10.0, &mut wants), THING_ERR_INVALID_ARG);
        assert_eq!(thing_host_wants_wheel_delta(host, 0.0, 0.0, f32::INFINITY, 0.0, &mut wants), THING_ERR_INVALID_ARG);

        // Scrollable container (100x100 viewport, 300px tall child) + sibling on_wheel box.
        let zero_style = || BoxStyle {
            margin: edges(px(0.0)),
            padding: edges(px(0.0)),
            gap: size2(px(0.0), px(0.0)),
            shrink: non_neg(0.0),
            justify_content: ContentAlign::Start,
            ..style()
        };
        let mut scroller_s = zero_style();
        scroller_s.size = size2(px(120.0), px(100.0));
        scroller_s.overflow = Overflow::Scroll;
        let mut tall_s = zero_style();
        tall_s.size = size2(px(100.0), px(300.0));
        let scroller = Node::Box(BoxNode {
            common: common("scroller"),
            style: scroller_s,
            paint: plain_paint(),
            role: Role::Group,
            children: vec![Node::Box(BoxNode {
                common: common("tall"),
                style: tall_s,
                paint: plain_paint(),
                role: Role::Group,
                children: vec![],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            })],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let mut whl_s = zero_style();
        whl_s.size = size2(px(120.0), px(60.0));
        let whl_box = Node::Box(BoxNode {
            common: common("whl"),
            style: whl_s,
            paint: plain_paint(),
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: Some(command("on_whl")),
            tooltip_node: None,
        });
        let mut root_s = zero_style();
        root_s.size = size2(px(300.0), px(200.0));
        let root = Node::Box(BoxNode {
            common: common("root"),
            style: root_s,
            paint: plain_paint(),
            role: Role::Group,
            children: vec![scroller, whl_box],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let doc = SurfaceDocument {
            provider_id: PROVIDER.into(),
            label: seg("h10b_wheel"),
            version: ver(1),
            title: "Wheel Delta".into(),
            root,
            commands: vec![CommandDecl {
                id: "on_whl".into(),
                payload_schema: WheelEventPayload::SCHEMA_NAME.into(),
                captures: vec![],
                confirm: None,
            }],
            shortcuts: vec![],
            styles: None,
        };
        let doc_key = doc.record_key();
        let doc_bytes = payload(&doc);
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                SurfaceDocument::SCHEMA_NAME.as_ptr(),
                SurfaceDocument::SCHEMA_NAME.len() as u32,
                doc_key.as_ptr(),
                doc_key.len() as u32,
                doc_bytes.as_ptr(),
                doc_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_OK
        );
        assert_eq!(
            thing_host_show_surface(host, PROVIDER.as_ptr(), PROVIDER.len() as u32, doc_key.as_ptr(), doc_key.len() as u32),
            THING_OK
        );
        let mut fv = ptr::null();
        assert_eq!(thing_host_step(host, 100, 300.0, 200.0, 1.0, &mut fv), THING_OK);

        // Top of scroller: dy < 0 (up) -> 0, dy > 0 (down) -> 1.
        assert_eq!(thing_host_wants_wheel_delta(host, 20.0, 20.0, 0.0, -10.0, &mut wants), THING_OK);
        assert_eq!(wants, 0);
        assert_eq!(thing_host_wants_wheel_delta(host, 20.0, 20.0, 0.0, 10.0, &mut wants), THING_OK);
        assert_eq!(wants, 1);

        // Mid-scroll: both directions -> 1.
        let mut applied = 0u32;
        let scroller_id = "scroller";
        assert_eq!(
            thing_host_scroll_to(
                host,
                doc_key.as_ptr(),
                doc_key.len() as u32,
                scroller_id.as_ptr(),
                scroller_id.len() as u32,
                0.0,
                50.0,
                &mut applied,
            ),
            THING_OK
        );
        assert_eq!(applied, 1);
        assert_eq!(thing_host_wants_wheel_delta(host, 20.0, 20.0, 0.0, -10.0, &mut wants), THING_OK);
        assert_eq!(wants, 1);
        assert_eq!(thing_host_wants_wheel_delta(host, 20.0, 20.0, 0.0, 10.0, &mut wants), THING_OK);
        assert_eq!(wants, 1);

        // Bottom of scroller: dy > 0 -> 0, dy < 0 -> 1.
        assert_eq!(
            thing_host_scroll_to(
                host,
                doc_key.as_ptr(),
                doc_key.len() as u32,
                scroller_id.as_ptr(),
                scroller_id.len() as u32,
                0.0,
                200.0,
                &mut applied,
            ),
            THING_OK
        );
        assert_eq!(thing_host_wants_wheel_delta(host, 20.0, 20.0, 0.0, 10.0, &mut wants), THING_OK);
        assert_eq!(wants, 0);
        assert_eq!(thing_host_wants_wheel_delta(host, 20.0, 20.0, 0.0, -10.0, &mut wants), THING_OK);
        assert_eq!(wants, 1);

        // on_wheel handler consumes both directions.
        assert_eq!(thing_host_wants_wheel_delta(host, 20.0, 120.0, 0.0, -10.0, &mut wants), THING_OK);
        assert_eq!(wants, 1);
        assert_eq!(thing_host_wants_wheel_delta(host, 20.0, 120.0, 0.0, 10.0, &mut wants), THING_OK);
        assert_eq!(wants, 1);

        thing_host_destroy(host);
    }
}

#[test]
fn ffi_reset_store_clears_records_and_drafts_preserving_fonts_variants_and_theme() {
    unsafe {
        assert_eq!(thing_host_reset_store(ptr::null_mut()), THING_ERR_NULL);

        let cfg = host_cfg("h10b-reset-store", 0, default_atlas_cfg());
        let mut host = ptr::null_mut();
        assert_eq!(thing_host_create(&cfg, &mut host), THING_OK);

        let base_font = font_bytes("UbuntuSansMono.ttf");
        let bold_font = font_bytes("Montserrat[wght].ttf");
        let mut base_face = 0u32;
        let mut base_fid = 0u32;
        assert_eq!(
            thing_host_register_face(
                host,
                base_font.as_ptr(),
                base_font.len() as u32,
                0,
                &mut base_face,
                &mut base_fid,
            ),
            THING_OK
        );
        let mut var_face = 0u32;
        assert_eq!(
            thing_host_register_font_variant(
                host,
                base_fid,
                1,
                1,
                bold_font.as_ptr(),
                bold_font.len() as u32,
                0,
                &mut var_face,
            ),
            THING_OK
        );

        let style_name = "body";
        let theme_style = ThingThemeStyle {
            name_ptr: style_name.as_ptr(),
            name_len: style_name.len() as u32,
            color: ThingRgba { r: 240, g: 240, b: 240, a: 255 },
            has_font: 1,
            font_id: base_fid,
            size: 18.0,
            bold: 1,
            italic: 1,
            ..ThingThemeStyle::default()
        };
        assert_eq!(thing_host_set_theme(host, ptr::null(), 0, &theme_style, 1, 14.0), THING_OK);

        let doc = SurfaceDocument {
            provider_id: PROVIDER.into(),
            label: seg("h10b_reset"),
            version: ver(1),
            title: "Reset Store".into(),
            root: boxed(
                "root",
                vec![Node::TextInput(TextInputNode {
                    common: common("ti"),
                    input_kind: InputKind::Text,
                    placeholder: lit_text("type"),
                    initial: lit_text("hello"),
                    multiline: false,
                    submit: command("submit"),
                    on_change: None,
                    enabled: None,
                    read_only: None,
                    max_length: None,
                })],
            ),
            commands: vec![CommandDecl {
                id: "submit".into(),
                payload_schema: "".into(),
                captures: vec![],
                confirm: None,
            }],
            shortcuts: vec![],
            styles: None,
        };
        let doc_key = doc.record_key();
        let doc_bytes = payload(&doc);
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                SurfaceDocument::SCHEMA_NAME.as_ptr(),
                SurfaceDocument::SCHEMA_NAME.len() as u32,
                doc_key.as_ptr(),
                doc_key.len() as u32,
                doc_bytes.as_ptr(),
                doc_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_OK
        );
        assert_eq!(
            thing_host_show_surface(host, PROVIDER.as_ptr(), PROVIDER.len() as u32, doc_key.as_ptr(), doc_key.len() as u32),
            THING_OK
        );

        let mut fv = ptr::null();
        assert_eq!(thing_host_step(host, 100, 320.0, 200.0, 1.0, &mut fv), THING_OK);

        // Focus TextInput at end and type a draft.
        let mut down = make_input(THING_INPUT_POINTER_DOWN);
        down.x = 200.0;
        down.y = 12.0;
        down.button = THING_BUTTON_PRIMARY;
        let mut up = make_input(THING_INPUT_POINTER_UP);
        up.x = 200.0;
        up.y = 12.0;
        up.button = THING_BUTTON_PRIMARY;
        let draft_text = "abc";
        let mut txt = make_input(THING_INPUT_TEXT);
        txt.text_ptr = draft_text.as_ptr();
        txt.text_len = draft_text.len() as u32;
        assert_eq!(thing_host_push_input(host, &down), THING_OK);
        assert_eq!(thing_host_push_input(host, &up), THING_OK);
        assert_eq!(thing_host_push_input(host, &txt), THING_OK);
        assert_eq!(thing_host_step(host, 116, 320.0, 200.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).wants_keyboard, 1);
        assert_eq!(span_str(&*fv, (*fv).ime.text), "helloabc");

        // Compile frame 1 into GPU atlas to verify GPU atlas continues cleanly across reset_store.
        let mut gpu = ptr::null();
        assert_eq!(thing_host_compile_gpu(host, 1, 0, &mut gpu, ptr::null_mut()), THING_OK);
        assert_eq!((*gpu).atlas_epoch, 1);

        // Reset store: clears records/shown/wanted/drafts/focus while preserving fonts, variants, theme, atlas!
        assert_eq!(thing_host_reset_store(host), THING_OK);
        assert_eq!(thing_host_step(host, 132, 320.0, 200.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).wants_keyboard, 0);
        assert_eq!((*fv).ime.active, 0);

        // Re-admit a bold+italic Text document using the surviving `base_fid` & `var_face` + surviving theme!
        let doc2 = SurfaceDocument {
            provider_id: PROVIDER.into(),
            label: seg("h10b_reset_after"),
            version: ver(1),
            title: "After Reset".into(),
            root: boxed(
                "root",
                vec![Node::Text(TextNode {
                    common: common("t"),
                    content: lit_text("Survives"),
                    style_token: style_name.into(),
                    wrap: false,
                    max_lines: None,
                    selectable: false,
                    axes: vec![],
                    features: vec![],
                    palette: None,
                    ellipsis: None,
                    spans: None,
                })],
            ),
            commands: vec![],
            shortcuts: vec![],
            styles: None,
        };
        let doc2_key = doc2.record_key();
        let doc2_bytes = payload(&doc2);
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                SurfaceDocument::SCHEMA_NAME.as_ptr(),
                SurfaceDocument::SCHEMA_NAME.len() as u32,
                doc2_key.as_ptr(),
                doc2_key.len() as u32,
                doc2_bytes.as_ptr(),
                doc2_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_OK
        );
        assert_eq!(
            thing_host_show_surface(host, PROVIDER.as_ptr(), PROVIDER.len() as u32, doc2_key.as_ptr(), doc2_key.len() as u32),
            THING_OK
        );
        assert_eq!(thing_host_step(host, 148, 320.0, 200.0, 1.0, &mut fv), THING_OK);
        assert_eq!(thing_host_compile_gpu(host, 2, 1, &mut gpu, ptr::null_mut()), THING_OK);
        assert_eq!((*gpu).atlas_epoch, 1, "HbGpuAtlas must survive thing_host_reset_store");
        let insts = slice::from_raw_parts((*gpu).instances_ptr, (*gpu).instances_len as usize);
        let glyph_inst = insts.iter().find(|i| i.transform.d < 0.0).expect("surviving font + variant must render glyphs");
        assert_eq!(glyph_inst.transform.c, 0.0, "registered (bold, italic) variant must survive thing_host_reset_store");

        thing_host_destroy(host);
    }
}

#[test]
fn admit_contract_rejects_envelope_mismatch_and_evicts_stale_record() {
    unsafe {
        let cfg = host_cfg("renderer.ffi", 15_000, default_atlas_cfg());
        let mut host = ptr::null_mut();
        assert_eq!(thing_host_create(&cfg, &mut host), THING_OK);
        let font = font_bytes("UbuntuSans[wdth,wght].ttf");
        let mut face_id = 0u32;
        let mut font_id = 0u32;
        assert_eq!(
            thing_host_register_face(
                host,
                font.as_ptr(),
                font.len() as u32,
                0,
                &mut face_id,
                &mut font_id,
            ),
            THING_OK
        );

        let valid_doc = SurfaceDocument {
            provider_id: PROVIDER.into(),
            label: seg("h14_env_check"),
            version: ver(1),
            title: "Envelope Check".into(),
            root: boxed("root", vec![]),
            commands: vec![],
            shortcuts: vec![],
            styles: None,
        };
        let key = valid_doc.record_key();
        let valid_bytes = payload(&valid_doc);
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                SurfaceDocument::SCHEMA_NAME.as_ptr(),
                SurfaceDocument::SCHEMA_NAME.len() as u32,
                key.as_ptr(),
                key.len() as u32,
                valid_bytes.as_ptr(),
                valid_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_OK
        );
        assert_eq!(
            thing_host_show_surface(host, PROVIDER.as_ptr(), PROVIDER.len() as u32, key.as_ptr(), key.len() as u32),
            THING_OK
        );
        let mut fv = ptr::null();
        assert_eq!(thing_host_step(host, 0, 320.0, 200.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).diagnostics_len, 0);

        // 1. Mismatched provider_id at the same envelope address must return THING_ERR_CODEC
        //    AND evict the stale valid surface record.
        let spoof_provider_doc = SurfaceDocument {
            provider_id: "spoof.provider".into(),
            label: seg("h14_env_check"),
            version: ver(1),
            title: "Spoof".into(),
            root: boxed("root", vec![]),
            commands: vec![],
            shortcuts: vec![],
            styles: None,
        };
        let spoof_bytes = payload(&spoof_provider_doc);
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                SurfaceDocument::SCHEMA_NAME.as_ptr(),
                SurfaceDocument::SCHEMA_NAME.len() as u32,
                key.as_ptr(),
                key.len() as u32,
                spoof_bytes.as_ptr(),
                spoof_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_ERR_CODEC
        );
        assert!(host_err(host).contains("provider_id"));

        // Stale record must be evicted (refused) on the next step.
        assert_eq!(thing_host_step(host, 16, 320.0, 200.0, 1.0, &mut fv), THING_OK);
        assert!((*fv).diagnostics_len > 0, "evicted surface must produce a diagnostic");

        // 2. Mismatched record_key must also return THING_ERR_CODEC.
        let wrong_key = "thing:surface:provider.ffi.different";
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                SurfaceDocument::SCHEMA_NAME.as_ptr(),
                SurfaceDocument::SCHEMA_NAME.len() as u32,
                wrong_key.as_ptr(),
                wrong_key.len() as u32,
                valid_bytes.as_ptr(),
                valid_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_ERR_CODEC
        );
        assert!(host_err(host).contains("record_key"));

        // 3. CompositionDocument publisher + record_key mismatches.
        let comp_doc = thing_contract::CompositionDocument {
            publisher: PROVIDER.into(),
            name: seg("comp_check"),
            version: ver(1),
            params: vec![],
            body: boxed("comp-root", vec![]),
        };
        let comp_key = comp_doc.record_key();
        let comp_bytes = payload(&comp_doc);
        assert_eq!(
            thing_host_admit_contract(
                host,
                "other.pub".as_ptr(),
                "other.pub".len() as u32,
                thing_contract::CompositionDocument::SCHEMA_NAME.as_ptr(),
                thing_contract::CompositionDocument::SCHEMA_NAME.len() as u32,
                comp_key.as_ptr(),
                comp_key.len() as u32,
                comp_bytes.as_ptr(),
                comp_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_ERR_CODEC
        );
        assert!(host_err(host).contains("publisher"));
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                thing_contract::CompositionDocument::SCHEMA_NAME.as_ptr(),
                thing_contract::CompositionDocument::SCHEMA_NAME.len() as u32,
                "thing:composition:provider.ffi.other".as_ptr(),
                "thing:composition:provider.ffi.other".len() as u32,
                comp_bytes.as_ptr(),
                comp_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_ERR_CODEC
        );
        assert!(host_err(host).contains("record_key"));

        // 4. AssetCatalog provider_id + record_key mismatches.
        let cat_doc = AssetCatalog {
            provider_id: PROVIDER.into(),
            catalog_id: seg("env_check"),
            version: ver(1),
            assets: vec![],
        };
        let cat_key = cat_doc.record_key();
        let cat_bytes = payload(&cat_doc);
        assert_eq!(
            thing_host_admit_contract(
                host,
                "other.cat".as_ptr(),
                "other.cat".len() as u32,
                AssetCatalog::SCHEMA_NAME.as_ptr(),
                AssetCatalog::SCHEMA_NAME.len() as u32,
                cat_key.as_ptr(),
                cat_key.len() as u32,
                cat_bytes.as_ptr(),
                cat_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_ERR_CODEC
        );
        assert!(host_err(host).contains("provider_id"));
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                AssetCatalog::SCHEMA_NAME.as_ptr(),
                AssetCatalog::SCHEMA_NAME.len() as u32,
                "thing:assets:other".as_ptr(),
                "thing:assets:other".len() as u32,
                cat_bytes.as_ptr(),
                cat_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_ERR_CODEC
        );
        assert!(host_err(host).contains("record_key"));

        // 5. CommandResult empty provider + record_key mismatch.
        let inv = CommandInvocation {
            invocation_id: "inv-env-1".into(),
            surface_key: key.clone(),
            surface_version: ver(1),
            command: "run".into(),
            payload: thing_contract::RecordPayload {
                schema: thing_contract::EMPTY_PAYLOAD_SCHEMA.into(),
                bytes: vec![0x90],
            },
            captured: vec![],
            client: "renderer.ffi".into(),
            issued_at: PINNED_CLOCK.into(),
            delegation: None,
            source: "btn".into(),
            items: vec![],
            arg: None,
        };
        let res_doc = CommandResult::failed(&inv, Seq::first(), "err");
        let res_key = res_doc.record_key();
        let res_bytes = payload(&res_doc);
        let empty_prov = "";
        assert_eq!(
            thing_host_admit_contract(
                host,
                empty_prov.as_ptr(),
                0,
                CommandResult::SCHEMA_NAME.as_ptr(),
                CommandResult::SCHEMA_NAME.len() as u32,
                res_key.as_ptr(),
                res_key.len() as u32,
                res_bytes.as_ptr(),
                res_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_ERR_CODEC
        );
        assert!(host_err(host).contains("provider_id"));
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                CommandResult::SCHEMA_NAME.as_ptr(),
                CommandResult::SCHEMA_NAME.len() as u32,
                "thing:result:other.1".as_ptr(),
                "thing:result:other.1".len() as u32,
                res_bytes.as_ptr(),
                res_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_ERR_CODEC
        );
        assert!(host_err(host).contains("record_key"));

        thing_host_destroy(host);
    }
}

#[test]
fn reset_atlas_preserves_state_and_forces_fresh_upload_and_step_rejects_nonpositive_viewport_or_scale() {
    unsafe {
        assert_eq!(thing_host_reset_atlas(ptr::null_mut()), THING_ERR_NULL);

        let cfg = ThingHostConfig {
            client_ptr: "renderer.ffi".as_ptr(),
            client_len: "renderer.ffi".len() as u32,
            timeout_ms: 15_000,
            atlas: ThingAtlasConfig {
                total_texels: 64 * 1024,
                persistent_texels: 48 * 1024,
                reset_watermark_texels: 36 * 1024,
                layout: THING_ATLAS_LAYOUT_LINEAR,
                tex2d_width: 0,
                texel_format: THING_ATLAS_FORMAT_RGBA32I,
            },
            text_change_debounce_ms: 0,
            stream_timeout_ms: 0,
        };
        let mut host = ptr::null_mut();
        assert_eq!(thing_host_create(&cfg, &mut host), THING_OK);

        let mut fv = ptr::null();
        assert_eq!(thing_host_step(host, 0, 0.0, 200.0, 1.0, &mut fv), THING_ERR_INVALID_ARG);
        assert_eq!(thing_host_step(host, 0, 320.0, 0.0, 1.0, &mut fv), THING_ERR_INVALID_ARG);
        assert_eq!(thing_host_step(host, 0, -10.0, 200.0, 1.0, &mut fv), THING_ERR_INVALID_ARG);
        assert_eq!(thing_host_step(host, 0, 320.0, 200.0, 0.0, &mut fv), THING_ERR_INVALID_ARG);
        assert_eq!(thing_host_step(host, 0, 320.0, 200.0, -1.0, &mut fv), THING_ERR_INVALID_ARG);

        let base_bytes = font_bytes("UbuntuSansMono.ttf");
        let mut base_face = 0u32;
        let mut base_fid = 0u32;
        assert_eq!(
            thing_host_register_face(
                host,
                base_bytes.as_ptr(),
                base_bytes.len() as u32,
                0,
                &mut base_face,
                &mut base_fid,
            ),
            THING_OK
        );

        let doc = SurfaceDocument {
            provider_id: PROVIDER.into(),
            label: seg("atlas_reset"),
            version: ver(1),
            title: "Atlas Reset".into(),
            root: boxed(
                "root",
                vec![Node::TextInput(TextInputNode {
                    common: common("ti"),
                    input_kind: InputKind::Text,
                    placeholder: lit_text("type"),
                    initial: lit_text("hello"),
                    multiline: false,
                    submit: command("submit"),
                    on_change: None,
                    enabled: None,
                    read_only: None,
                    max_length: None,
                })],
            ),
            commands: vec![CommandDecl {
                id: "submit".into(),
                payload_schema: "".into(),
                captures: vec![],
                confirm: None,
            }],
            shortcuts: vec![],
            styles: None,
        };
        let doc_key = doc.record_key();
        let doc_bytes = payload(&doc);
        assert_eq!(
            thing_host_admit_contract(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                SurfaceDocument::SCHEMA_NAME.as_ptr(),
                SurfaceDocument::SCHEMA_NAME.len() as u32,
                doc_key.as_ptr(),
                doc_key.len() as u32,
                doc_bytes.as_ptr(),
                doc_bytes.len() as u32,
                PINNED_CLOCK.as_ptr(),
                PINNED_CLOCK.len() as u32,
            ),
            THING_OK
        );
        assert_eq!(
            thing_host_show_surface(host, PROVIDER.as_ptr(), PROVIDER.len() as u32, doc_key.as_ptr(), doc_key.len() as u32),
            THING_OK
        );

        assert_eq!(thing_host_step(host, 100, 320.0, 200.0, 1.0, &mut fv), THING_OK);
        let mut down = make_input(THING_INPUT_POINTER_DOWN);
        down.x = 200.0;
        down.y = 12.0;
        down.button = THING_BUTTON_PRIMARY;
        let mut up = make_input(THING_INPUT_POINTER_UP);
        up.x = 200.0;
        up.y = 12.0;
        up.button = THING_BUTTON_PRIMARY;
        let draft_text = "xyz";
        let mut txt = make_input(THING_INPUT_TEXT);
        txt.text_ptr = draft_text.as_ptr();
        txt.text_len = draft_text.len() as u32;
        assert_eq!(thing_host_push_input(host, &down), THING_OK);
        assert_eq!(thing_host_push_input(host, &up), THING_OK);
        assert_eq!(thing_host_push_input(host, &txt), THING_OK);
        assert_eq!(thing_host_step(host, 116, 320.0, 200.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).wants_keyboard, 1);
        assert_eq!(span_str(&*fv, (*fv).ime.text), "helloxyz");

        // Compile frame 1 (populates atlas), then frame 2 (atlas steady-state: 0 new chunks).
        let mut gpu = ptr::null();
        assert_eq!(thing_host_compile_gpu(host, 1, 0, &mut gpu, ptr::null_mut()), THING_OK);
        assert_eq!((*gpu).atlas_epoch, 1);
        assert!((*gpu).atlas_delta.chunks_len > 0);
        assert!((*gpu).atlas_delta.staging_bytes_len > 0);
        assert_eq!((*gpu).atlas_delta.full_reset, 0);

        assert_eq!(thing_host_step(host, 132, 320.0, 200.0, 1.0, &mut fv), THING_OK);
        assert_eq!(thing_host_compile_gpu(host, 2, 1, &mut gpu, ptr::null_mut()), THING_OK);
        assert_eq!((*gpu).atlas_delta.chunks_len, 0);
        assert_eq!((*gpu).atlas_delta.staging_bytes_len, 0);

        // Simulate GPU device loss -> reset atlas only.
        assert_eq!(thing_host_reset_atlas(host), THING_OK);

        // Next step + compile_gpu preserves focus/draft/store/fonts AND forces full glyph re-upload.
        assert_eq!(thing_host_step(host, 148, 320.0, 200.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).wants_keyboard, 1);
        assert_eq!((*fv).ime.active, 1);
        assert_eq!(span_str(&*fv, (*fv).ime.text), "helloxyz");

        assert_eq!(thing_host_compile_gpu(host, 1, 0, &mut gpu, ptr::null_mut()), THING_OK);
        assert_eq!((*gpu).atlas_epoch, 2);
        assert_eq!((*gpu).atlas_delta.epoch, 2);
        assert_eq!((*gpu).atlas_delta.full_reset, 1);
        assert!((*gpu).atlas_delta.chunks_len > 0, "reset_atlas must re-upload all glyphs");
        assert!((*gpu).atlas_delta.staging_bytes_len > 0);

        thing_host_destroy(host);
    }
}
