use std::mem::{align_of, offset_of, size_of};
use std::path::PathBuf;
use std::process::Command;
use std::ptr;
use std::slice;

use cultcache_rs::DatabaseEntry;
use thing_contract::*;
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

fn make_input(kind: u32) -> ThingInput {
    ThingInput { kind, ..ThingInput::default() }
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
    assert_eq!(thing_ffi_abi_version(), 1);
    assert_eq!(THING_OK, 0);
    assert_eq!(THING_ERR_NULL, -1);
    assert_eq!(THING_ERR_INVALID_ARG, -2);
    assert_eq!(THING_ERR_INVALID_UTF8, -3);
    assert_eq!(THING_ERR_INVALID_FONT, -4);
    assert_eq!(THING_ERR_CODEC, -5);
    assert_eq!(THING_ERR_PANIC, -6);
    assert_eq!(THING_ERR_INTERNAL, -7);

    assert_eq!(size_of::<ThingRgba>(), 4);
    assert_eq!(align_of::<ThingRgba>(), 1);

    assert_eq!(size_of::<ThingSpan>(), 8);
    assert_eq!(align_of::<ThingSpan>(), 4);
    assert_eq!(offset_of!(ThingSpan, off), 0);
    assert_eq!(offset_of!(ThingSpan, len), 4);

    assert_eq!(size_of::<ThingGlyph>(), 12);
    assert_eq!(align_of::<ThingGlyph>(), 4);
    assert_eq!(offset_of!(ThingGlyph, id), 0);
    assert_eq!(offset_of!(ThingGlyph, x), 4);
    assert_eq!(offset_of!(ThingGlyph, y), 8);

    assert_eq!(size_of::<ThingPoint>(), 8);
    assert_eq!(align_of::<ThingPoint>(), 4);
    assert_eq!(offset_of!(ThingPoint, x), 0);
    assert_eq!(offset_of!(ThingPoint, y), 4);

    assert_eq!(size_of::<ThingCmd>(), 48);
    assert_eq!(align_of::<ThingCmd>(), 4);
    assert_eq!(offset_of!(ThingCmd, kind), 0);
    assert_eq!(offset_of!(ThingCmd, color), 4);
    assert_eq!(offset_of!(ThingCmd, x), 8);
    assert_eq!(offset_of!(ThingCmd, y), 12);
    assert_eq!(offset_of!(ThingCmd, w), 16);
    assert_eq!(offset_of!(ThingCmd, h), 20);
    assert_eq!(offset_of!(ThingCmd, radius_or_size), 24);
    assert_eq!(offset_of!(ThingCmd, stroke_width), 28);
    assert_eq!(offset_of!(ThingCmd, off1), 32);
    assert_eq!(offset_of!(ThingCmd, len1), 36);
    assert_eq!(offset_of!(ThingCmd, off2), 40);
    assert_eq!(offset_of!(ThingCmd, len2), 44);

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

    assert_eq!(size_of::<ThingInput>(), 72);
    assert_eq!(align_of::<ThingInput>(), 8);
    assert_eq!(offset_of!(ThingInput, text_ptr), 0);
    assert_eq!(offset_of!(ThingInput, kind), 8);
    assert_eq!(offset_of!(ThingInput, text_len), 12);
    assert_eq!(offset_of!(ThingInput, x), 16);
    assert_eq!(offset_of!(ThingInput, y), 20);
    assert_eq!(offset_of!(ThingInput, dx), 24);
    assert_eq!(offset_of!(ThingInput, dy), 28);
    assert_eq!(offset_of!(ThingInput, modifiers), 32);
    assert_eq!(offset_of!(ThingInput, button), 36);
    assert_eq!(offset_of!(ThingInput, wheel_unit), 40);
    assert_eq!(offset_of!(ThingInput, key_kind), 44);
    assert_eq!(offset_of!(ThingInput, key_code), 48);
    assert_eq!(offset_of!(ThingInput, repeat), 52);
    assert_eq!(offset_of!(ThingInput, focused), 56);
    assert_eq!(offset_of!(ThingInput, has_cursor), 60);
    assert_eq!(offset_of!(ThingInput, cursor_start), 64);
    assert_eq!(offset_of!(ThingInput, cursor_end), 68);

    assert_eq!(size_of::<ThingThemeColor>(), 16);
    assert_eq!(align_of::<ThingThemeColor>(), 8);
    assert_eq!(offset_of!(ThingThemeColor, name_ptr), 0);
    assert_eq!(offset_of!(ThingThemeColor, name_len), 8);
    assert_eq!(offset_of!(ThingThemeColor, color), 12);

    assert_eq!(size_of::<ThingThemeStyle>(), 40);
    assert_eq!(align_of::<ThingThemeStyle>(), 8);
    assert_eq!(offset_of!(ThingThemeStyle, name_ptr), 0);
    assert_eq!(offset_of!(ThingThemeStyle, name_len), 8);
    assert_eq!(offset_of!(ThingThemeStyle, color), 12);
    assert_eq!(offset_of!(ThingThemeStyle, has_font), 16);
    assert_eq!(offset_of!(ThingThemeStyle, font_id), 20);
    assert_eq!(offset_of!(ThingThemeStyle, size), 24);
    assert_eq!(offset_of!(ThingThemeStyle, bold), 28);
    assert_eq!(offset_of!(ThingThemeStyle, italic), 32);
    assert_eq!(offset_of!(ThingThemeStyle, underline), 36);

    assert_eq!(size_of::<ThingStateMember>(), 16);
    assert_eq!(align_of::<ThingStateMember>(), 8);
    assert_eq!(offset_of!(ThingStateMember, name_ptr), 0);
    assert_eq!(offset_of!(ThingStateMember, name_len), 8);
    assert_eq!(offset_of!(ThingStateMember, slot), 12);

    assert_eq!(size_of::<ThingFrameView>(), 192);
    assert_eq!(align_of::<ThingFrameView>(), 8);
    assert_eq!(offset_of!(ThingFrameView, commands_ptr), 0);
    assert_eq!(offset_of!(ThingFrameView, glyphs_ptr), 8);
    assert_eq!(offset_of!(ThingFrameView, points_ptr), 16);
    assert_eq!(offset_of!(ThingFrameView, bytes_ptr), 24);
    assert_eq!(offset_of!(ThingFrameView, outbound_ptr), 32);
    assert_eq!(offset_of!(ThingFrameView, effects_ptr), 40);
    assert_eq!(offset_of!(ThingFrameView, diagnostics_ptr), 48);
    assert_eq!(offset_of!(ThingFrameView, next_wake_ms), 56);
    assert_eq!(offset_of!(ThingFrameView, commands_len), 64);
    assert_eq!(offset_of!(ThingFrameView, glyphs_len), 68);
    assert_eq!(offset_of!(ThingFrameView, points_len), 72);
    assert_eq!(offset_of!(ThingFrameView, bytes_len), 76);
    assert_eq!(offset_of!(ThingFrameView, outbound_len), 80);
    assert_eq!(offset_of!(ThingFrameView, effects_len), 84);
    assert_eq!(offset_of!(ThingFrameView, diagnostics_len), 88);
    assert_eq!(offset_of!(ThingFrameView, has_next_wake), 92);
    assert_eq!(offset_of!(ThingFrameView, has_clipboard), 96);
    assert_eq!(offset_of!(ThingFrameView, clipboard), 100);
    assert_eq!(offset_of!(ThingFrameView, wants_pointer), 108);
    assert_eq!(offset_of!(ThingFrameView, wants_keyboard), 112);
    assert_eq!(offset_of!(ThingFrameView, cursor_shape), 116);
    assert_eq!(offset_of!(ThingFrameView, is_confirming), 120);
    assert_eq!(offset_of!(ThingFrameView, _pad), 124);
    assert_eq!(offset_of!(ThingFrameView, ime), 128);

    // Live C99 header compilation and sizeof/offsetof parity check.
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

CHECK_ABI(abi_version, THING_FFI_ABI_VERSION == 1u);
CHECK_ABI(rgba, sizeof(ThingRgba) == 4);
CHECK_ABI(span, sizeof(ThingSpan) == 8 && offsetof(ThingSpan, off) == 0 && offsetof(ThingSpan, len) == 4);
CHECK_ABI(glyph, sizeof(ThingGlyph) == 12 && offsetof(ThingGlyph, id) == 0 && offsetof(ThingGlyph, x) == 4 && offsetof(ThingGlyph, y) == 8);
CHECK_ABI(point, sizeof(ThingPoint) == 8 && offsetof(ThingPoint, x) == 0 && offsetof(ThingPoint, y) == 4);
CHECK_ABI(cmd, sizeof(ThingCmd) == 48 && offsetof(ThingCmd, kind) == 0 && offsetof(ThingCmd, color) == 4 &&
      offsetof(ThingCmd, x) == 8 && offsetof(ThingCmd, y) == 12 && offsetof(ThingCmd, w) == 16 &&
      offsetof(ThingCmd, h) == 20 && offsetof(ThingCmd, radius_or_size) == 24 && offsetof(ThingCmd, stroke_width) == 28 &&
      offsetof(ThingCmd, off1) == 32 && offsetof(ThingCmd, len1) == 36 && offsetof(ThingCmd, off2) == 40 && offsetof(ThingCmd, len2) == 44);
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
CHECK_ABI(input, sizeof(ThingInput) == 72 && offsetof(ThingInput, text_ptr) == 0 && offsetof(ThingInput, kind) == 8 &&
      offsetof(ThingInput, text_len) == 12 && offsetof(ThingInput, x) == 16 && offsetof(ThingInput, modifiers) == 32 &&
      offsetof(ThingInput, key_kind) == 44 && offsetof(ThingInput, cursor_end) == 68);
CHECK_ABI(theme_color, sizeof(ThingThemeColor) == 16 && offsetof(ThingThemeColor, name_ptr) == 0 && offsetof(ThingThemeColor, name_len) == 8 && offsetof(ThingThemeColor, color) == 12);
CHECK_ABI(theme_style, sizeof(ThingThemeStyle) == 40 && offsetof(ThingThemeStyle, name_ptr) == 0 && offsetof(ThingThemeStyle, name_len) == 8 &&
      offsetof(ThingThemeStyle, color) == 12 && offsetof(ThingThemeStyle, has_font) == 16 && offsetof(ThingThemeStyle, font_id) == 20 &&
      offsetof(ThingThemeStyle, size) == 24 && offsetof(ThingThemeStyle, bold) == 28 && offsetof(ThingThemeStyle, underline) == 36);
CHECK_ABI(state_member, sizeof(ThingStateMember) == 16 && offsetof(ThingStateMember, name_ptr) == 0 && offsetof(ThingStateMember, name_len) == 8 && offsetof(ThingStateMember, slot) == 12);
CHECK_ABI(frame_view, sizeof(ThingFrameView) == 192 && offsetof(ThingFrameView, commands_ptr) == 0 && offsetof(ThingFrameView, diagnostics_ptr) == 48 &&
      offsetof(ThingFrameView, next_wake_ms) == 56 && offsetof(ThingFrameView, commands_len) == 64 && offsetof(ThingFrameView, diagnostics_len) == 88 &&
      offsetof(ThingFrameView, has_next_wake) == 92 && offsetof(ThingFrameView, has_clipboard) == 96 && offsetof(ThingFrameView, clipboard) == 100 &&
      offsetof(ThingFrameView, wants_pointer) == 108 && offsetof(ThingFrameView, wants_keyboard) == 112 && offsetof(ThingFrameView, cursor_shape) == 116 &&
      offsetof(ThingFrameView, is_confirming) == 120 && offsetof(ThingFrameView, _pad) == 124 && offsetof(ThingFrameView, ime) == 128);

int main(void) {{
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
fn null_and_error_boundary_safety() {
    unsafe {
        thing_host_destroy(ptr::null_mut());
        assert_eq!(thing_host_create(b"c".as_ptr(), 1, 0, ptr::null_mut()), THING_ERR_NULL);

        let mut host = ptr::null_mut();
        assert_eq!(thing_host_create(ptr::null(), 3, 0, &mut host), THING_ERR_NULL);
        assert!(host.is_null());
        assert_eq!(thing_host_create([0xFFu8].as_ptr(), 1, 0, &mut host), THING_ERR_INVALID_UTF8);
        assert!(host.is_null());

        assert_eq!(thing_host_create(b"test".as_ptr(), 4, 0, &mut host), THING_OK);
        assert!(!host.is_null());
        assert_eq!(host_err(host), "");

        // NULL host on every entry point.
        let mut fid = 0u32;
        let mut conf = ThingConfirming::default();
        let mut fv: *const ThingFrameView = ptr::null();
        let mut ep = ptr::null();
        let mut el = 0u32;
        assert_eq!(thing_host_last_error(ptr::null(), &mut ep, &mut el), THING_ERR_NULL);
        assert_eq!(thing_host_last_error(host, ptr::null_mut(), &mut el), THING_ERR_NULL);
        assert_eq!(thing_host_last_error(host, &mut ep, ptr::null_mut()), THING_ERR_NULL);
        assert_eq!(thing_host_register_font(ptr::null_mut(), ptr::null(), 0, 400.0, 100.0, 0.0, &mut fid), THING_ERR_NULL);
        assert_eq!(thing_host_set_theme(ptr::null_mut(), ptr::null(), 0, ptr::null(), 0, -1.0), THING_ERR_NULL);
        assert_eq!(thing_host_register_schema(ptr::null_mut(), b"s".as_ptr(), 1, ptr::null(), 0), THING_ERR_NULL);
        assert_eq!(thing_host_admit_contract(ptr::null_mut(), b"p".as_ptr(), 1, b"s".as_ptr(), 1, b"k".as_ptr(), 1, ptr::null(), 0, b"t".as_ptr(), 1), THING_ERR_NULL);
        assert_eq!(thing_host_admit_state(ptr::null_mut(), b"p".as_ptr(), 1, b"s".as_ptr(), 1, b"k".as_ptr(), 1, ptr::null(), 0), THING_ERR_NULL);
        assert_eq!(thing_host_delete_record(ptr::null_mut(), b"p".as_ptr(), 1, b"s".as_ptr(), 1, b"k".as_ptr(), 1), THING_ERR_NULL);
        assert_eq!(thing_host_refuse_record(ptr::null_mut(), b"p".as_ptr(), 1, b"s".as_ptr(), 1, b"k".as_ptr(), 1, b"d".as_ptr(), 1), THING_ERR_NULL);
        assert_eq!(thing_host_purge_records(ptr::null_mut(), b"p".as_ptr(), 1, b"s".as_ptr(), 1), THING_ERR_NULL);
        assert_eq!(thing_host_show_surface(ptr::null_mut(), b"p".as_ptr(), 1, b"k".as_ptr(), 1), THING_ERR_NULL);
        assert_eq!(thing_host_clear_surface(ptr::null_mut()), THING_ERR_NULL);
        assert_eq!(thing_host_push_input(ptr::null_mut(), &make_input(THING_INPUT_POINTER_CANCEL)), THING_ERR_NULL);
        assert_eq!(thing_host_confirm(ptr::null_mut(), 1, 0), THING_ERR_NULL);
        assert_eq!(thing_host_confirming(ptr::null_mut(), &mut conf), THING_ERR_NULL);
        assert_eq!(thing_host_resume(ptr::null_mut(), b"x".as_ptr(), 1, 0), THING_ERR_NULL);
        assert_eq!(thing_host_frame(ptr::null_mut(), 0, 100.0, 100.0, 1.0, &mut fv), THING_ERR_NULL);

        // Non-null host with NULL out/slice pointers populates thing_host_last_error.
        assert_eq!(thing_host_register_font(host, b"abc".as_ptr(), 3, 400.0, 100.0, 0.0, ptr::null_mut()), THING_ERR_NULL);
        assert!(host_err(host).contains("out_font_id"));
        assert_eq!(thing_host_register_font(host, ptr::null(), 3, 400.0, 100.0, 0.0, &mut fid), THING_ERR_NULL);
        assert!(host_err(host).contains("bytes_ptr"));
        assert_eq!(thing_host_push_input(host, ptr::null()), THING_ERR_NULL);
        assert!(!host_err(host).is_empty());
        assert_eq!(thing_host_confirming(host, ptr::null_mut()), THING_ERR_NULL);
        assert!(!host_err(host).is_empty());
        assert_eq!(thing_host_frame(host, 0, 100.0, 100.0, 1.0, ptr::null_mut()), THING_ERR_NULL);
        assert!(!host_err(host).is_empty());
        assert_eq!(thing_host_set_theme(host, ptr::null(), 1, ptr::null(), 0, -1.0), THING_ERR_NULL);
        assert!(!host_err(host).is_empty());
        assert_eq!(thing_host_register_schema(host, b"s".as_ptr(), 1, ptr::null(), 1), THING_ERR_NULL);
        assert!(!host_err(host).is_empty());

        // Invalid fonts & non-finite axes.
        assert_eq!(thing_host_register_font(host, b"not a font".as_ptr(), 10, 400.0, 100.0, 0.0, &mut fid), THING_ERR_INVALID_FONT);
        assert!(!host_err(host).is_empty());
        let font = font_bytes("UbuntuSansMono.ttf");
        assert_eq!(thing_host_register_font(host, font.as_ptr(), font.len() as u32, f32::NAN, 100.0, 0.0, &mut fid), THING_ERR_INVALID_ARG);
        assert!(!host_err(host).is_empty());
        assert_eq!(thing_host_register_font(host, font.as_ptr(), font.len() as u32, 400.0, f32::INFINITY, 0.0, &mut fid), THING_ERR_INVALID_ARG);
        assert!(!host_err(host).is_empty());

        // Invalid UTF-8.
        let bad_utf8 = [0xFFu8, 0xFE];
        assert_eq!(thing_host_show_surface(host, bad_utf8.as_ptr(), 2, b"k".as_ptr(), 1), THING_ERR_INVALID_UTF8);
        assert!(!host_err(host).is_empty());
        assert_eq!(thing_host_register_schema(host, bad_utf8.as_ptr(), 2, ptr::null(), 0), THING_ERR_INVALID_UTF8);
        assert!(!host_err(host).is_empty());
        assert_eq!(thing_host_register_schema(host, ptr::null(), 0, ptr::null(), 0), THING_ERR_INVALID_ARG);
        assert!(!host_err(host).is_empty());
        let bad_member = ThingStateMember { name_ptr: ptr::null(), name_len: 0, slot: 0 };
        assert_eq!(thing_host_register_schema(host, b"s".as_ptr(), 1, &bad_member, 1), THING_ERR_INVALID_ARG);
        assert!(!host_err(host).is_empty());

        // Invalid theme values.
        assert_eq!(thing_host_set_theme(host, ptr::null(), 0, ptr::null(), 0, f32::NAN), THING_ERR_INVALID_ARG);
        let bad_style = ThingThemeStyle {
            name_ptr: b"body".as_ptr(),
            name_len: 4,
            color: ThingRgba { r: 255, g: 255, b: 255, a: 255 },
            has_font: 0,
            font_id: 0,
            size: 0.0,
            bold: 0,
            italic: 0,
            underline: 0,
        };
        assert_eq!(thing_host_set_theme(host, ptr::null(), 0, &bad_style, 1, -1.0), THING_ERR_INVALID_ARG);

        // Invalid input enums, coordinates, UTF-8, key_code.
        assert_eq!(thing_host_push_input(host, &make_input(99)), THING_ERR_INVALID_ARG);
        let mut bad_ptr = make_input(THING_INPUT_POINTER_MOVE);
        bad_ptr.x = f32::NAN;
        assert_eq!(thing_host_push_input(host, &bad_ptr), THING_ERR_INVALID_ARG);
        let mut bad_btn = make_input(THING_INPUT_POINTER_DOWN);
        bad_btn.button = 9;
        assert_eq!(thing_host_push_input(host, &bad_btn), THING_ERR_INVALID_ARG);
        let mut bad_mod = make_input(THING_INPUT_KEY);
        bad_mod.key_kind = THING_KEY_ENTER;
        bad_mod.modifiers = 0x100;
        assert_eq!(thing_host_push_input(host, &bad_mod), THING_ERR_INVALID_ARG);
        let mut bad_unit = make_input(THING_INPUT_WHEEL);
        bad_unit.wheel_unit = 5;
        assert_eq!(thing_host_push_input(host, &bad_unit), THING_ERR_INVALID_ARG);
        let mut bad_char = make_input(THING_INPUT_KEY);
        bad_char.key_kind = THING_KEY_CHAR;
        bad_char.key_code = 0xD800;
        assert_eq!(thing_host_push_input(host, &bad_char), THING_ERR_INVALID_ARG);
        let mut bad_fkey = make_input(THING_INPUT_KEY);
        bad_fkey.key_kind = THING_KEY_F;
        bad_fkey.key_code = 0;
        assert_eq!(thing_host_push_input(host, &bad_fkey), THING_ERR_INVALID_ARG);
        let mut bad_txt = make_input(THING_INPUT_TEXT);
        bad_txt.text_ptr = bad_utf8.as_ptr();
        bad_txt.text_len = 2;
        assert_eq!(thing_host_push_input(host, &bad_txt), THING_ERR_INVALID_UTF8);

        // Malformed / trailing / empty / over-nested resume tokens.
        assert_eq!(thing_host_resume(host, ptr::null(), 0, 0), THING_ERR_CODEC);
        assert!(!host_err(host).is_empty());
        assert_eq!(thing_host_resume(host, b"\xc1".as_ptr(), 1, 0), THING_ERR_CODEC);
        let mut with_trailing = rmp_serde::to_vec(&("s", "cmd", "src", Vec::<String>::new())).unwrap();
        with_trailing.push(0x00);
        assert_eq!(thing_host_resume(host, with_trailing.as_ptr(), with_trailing.len() as u32, 0), THING_ERR_CODEC);
        let deep = vec![0x91u8; 300];
        assert_eq!(thing_host_resume(host, deep.as_ptr(), deep.len() as u32, 0), THING_ERR_CODEC);

        // Non-finite viewport/scale.
        assert_eq!(thing_host_frame(host, 0, f32::NAN, 100.0, 1.0, &mut fv), THING_ERR_INVALID_ARG);
        assert!(fv.is_null());
        assert_eq!(thing_host_frame(host, 0, 100.0, f32::NAN, 1.0, &mut fv), THING_ERR_INVALID_ARG);
        assert!(fv.is_null());
        assert_eq!(thing_host_frame(host, 0, 100.0, 100.0, f32::NAN, &mut fv), THING_ERR_INVALID_ARG);
        assert!(fv.is_null());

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
        assert_eq!(unsafe { thing_host_create(label.as_ptr(), label.len() as u32, 0, &mut host) }, THING_OK);
        let wrapped = SendHost(host);
        std::thread::spawn(move || {
            let wrapped = wrapped;
            let host = wrapped.0;
            let mut f0 = 99u32;
            let mut f1 = 99u32;
            assert_eq!(
                unsafe { thing_host_register_font(host, first_font.as_ptr(), first_font.len() as u32, 400.0, 100.0, 0.0, &mut f0) },
                THING_OK
            );
            assert_eq!(
                unsafe { thing_host_register_font(host, second_font.as_ptr(), second_font.len() as u32, 700.0, 100.0, 0.0, &mut f1) },
                THING_OK
            );

            let doc = SurfaceDocument {
                provider_id: ProviderId::new(PROVIDER),
                label: seg(label),
                version: ver(1),
                title: label.into(),
                root: boxed("root", vec![text("t", label)]),
                commands: vec![],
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
                assert_eq!(thing_host_frame(host, 10, 320.0, 200.0, 1.0, &mut fv), THING_OK);
                let view = &*fv;
                let cmds = slice::from_raw_parts(view.commands_ptr, view.commands_len as usize);
                assert!(cmds.iter().any(|c| c.kind == THING_CMD_TEXT && c.len1 > 0 && c.off2 == 0));
                thing_host_destroy(host);
            }
            (f0, f1, label.to_string())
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
    let mut host = ptr::null_mut();
    unsafe {
        assert_eq!(thing_host_create(b"renderer.ffi".as_ptr(), 12, 5000, &mut host), THING_OK);

        let mut font_id = 99u32;
        assert_eq!(
            thing_host_register_font(host, mono.as_ptr(), mono.len() as u32, 400.0, 100.0, 0.0, &mut font_id),
            THING_OK
        );
        assert_eq!(font_id, 0);
        let mut font_id_1 = 99u32;
        assert_eq!(
            thing_host_register_font(host, var.as_ptr(), var.len() as u32, 400.0, 100.0, 0.0, &mut font_id_1),
            THING_OK
        );
        assert_eq!(font_id_1, 1);

        let color_name = b"thing.surface";
        let color = ThingThemeColor {
            name_ptr: color_name.as_ptr(),
            name_len: color_name.len() as u32,
            color: ThingRgba { r: 16, g: 18, b: 24, a: 255 },
        };
        let style_name = b"thing.text";
        let style_entry = ThingThemeStyle {
            name_ptr: style_name.as_ptr(),
            name_len: style_name.len() as u32,
            color: ThingRgba { r: 240, g: 242, b: 250, a: 255 },
            has_font: 1,
            font_id: 1,
            size: 20.0,
            bold: 0,
            italic: 0,
            underline: 0,
        };
        assert_eq!(thing_host_set_theme(host, &color, 1, &style_entry, 1, 8.0), THING_OK);

        // Register schema and admit provider state via MessagePack (with Series for Plot).
        let m_title = b"Title";
        let m_count = b"Count";
        let m_choice = b"Choice";
        let m_series = b"Series";
        let members = [
            ThingStateMember { name_ptr: m_title.as_ptr(), name_len: m_title.len() as u32, slot: 0 },
            ThingStateMember { name_ptr: m_count.as_ptr(), name_len: m_count.len() as u32, slot: 1 },
            ThingStateMember { name_ptr: m_choice.as_ptr(), name_len: m_choice.len() as u32, slot: 2 },
            ThingStateMember { name_ptr: m_series.as_ptr(), name_len: m_series.len() as u32, slot: 3 },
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
            provider_id: ProviderId::new(PROVIDER),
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

        let bound_title = TextSource::Bound(Bind {
            source: StateSource::Record(StateRef {
                provider: Some(ProviderId::new(PROVIDER)),
                schema: SchemaId::new(STATE_SCHEMA),
                key: RecordKey::new("state-1"),
            }),
            member: path(&["Title"]),
            format: None,
        });
        let series_bind = Bind {
            source: StateSource::Record(StateRef {
                provider: Some(ProviderId::new(PROVIDER)),
                schema: SchemaId::new(STATE_SCHEMA),
                key: RecordKey::new("state-1"),
            }),
            member: path(&["Series"]),
            format: None,
        };
        let mut panel_style = style();
        panel_style.size = Size2 { width: px(200.0), height: px(36.0) };
        panel_style.margin = edges(px(0.0));
        panel_style.padding = edges(px(4.0));
        panel_style.gap = size2(px(0.0), px(0.0));
        panel_style.grow = 0.0;
        panel_style.overflow = Overflow::Clip;
        let panel_box = Node::Box(BoxNode {
            common: common("panel"),
            style: panel_style,
            paint: Paint {
                background: Some(solid(ColorRef::Rgba(Rgba { r: 30, g: 40, b: 50, a: 255 }))),
                border: Some(Border {
                    fill: solid(ColorRef::Rgba(Rgba { r: 200, g: 100, b: 50, a: 255 })),
                    width: 2.0,
                }),
                radii: radii(6.0),
                shadow: None,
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
            })],
        });
        let mut root_style = style();
        root_style.size = Size2 { width: px(480.0), height: px(500.0) };
        root_style.padding = edges(px(8.0));
        root_style.margin = edges(px(0.0));
        root_style.gap = size2(px(4.0), px(4.0));
        root_style.align_items = ItemAlign::Start;
        root_style.justify_content = ContentAlign::Start;
        let doc = SurfaceDocument {
            provider_id: ProviderId::new(PROVIDER),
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
                    }),
                    Node::TextInput(TextInputNode {
                        common: common("ti"),
                        input_kind: InputKind::Text,
                        placeholder: lit_text(""),
                        initial: lit_text("hello"),
                        multiline: false,
                        submit: command("submit_text"),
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
                                provider: Some(ProviderId::new(PROVIDER)),
                                schema: SchemaId::new(STATE_SCHEMA),
                                key: RecordKey::new("state-1"),
                            }),
                            member: path(&["Choice"]),
                            format: None,
                        },
                        on_change: command("pick_opt"),
                    }),
                    Node::Button(ButtonNode {
                        common: common("btn"),
                        content: vec![text("btn-txt", "Send")],
                        on_activate: command("do_action"),
                        enabled: lit_bool(true),
                    }),
                    Node::Button(ButtonNode {
                        common: common("btn-ext"),
                        content: vec![text("btn-ext-txt", "Ext")],
                        on_activate: command("open_ext"),
                        enabled: lit_bool(true),
                    }),
                    Node::Embed(EmbedNode {
                        common: common("emb"),
                        slot_kind: "canvas".into(),
                        slot_id: "c1".into(),
                        width: 40.0,
                        height: 20.0,
                    }),
                    Node::Image(ImageNode {
                        common: common("img"),
                        catalog: "icons".into(),
                        asset: "logo".into(),
                        fit: ImageFit::Unscaled,
                        alt: lit_text("Icon"),
                    }),
                    Node::Plot(PlotNode {
                        common: common("plot-area"),
                        series: series_bind.clone(),
                        mark: PlotMark::Area,
                        x_min: None,
                        x_max: None,
                        y_min: None,
                        y_max: None,
                    }),
                    Node::Plot(PlotNode {
                        common: common("plot-line"),
                        series: series_bind,
                        mark: PlotMark::Line,
                        x_min: None,
                        x_max: None,
                        y_min: None,
                        y_max: None,
                    }),
                    Node::Box(BoxNode {
                        common: common("scroll-box"),
                        style: BoxStyle {
                            size: Size2 { width: px(100.0), height: px(20.0) },
                            margin: edges(px(0.0)),
                            padding: edges(px(0.0)),
                            gap: size2(px(0.0), px(0.0)),
                            shrink: 0.0,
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
                                shrink: 0.0,
                                ..style()
                            },
                            paint: Paint {
                                background: Some(solid(ColorRef::Rgba(Rgba { r: 12, g: 34, b: 56, a: 255 }))),
                                border: None,
                                radii: radii(0.0),
                                shadow: None,
                            },
                            role: Role::Group,
                            children: vec![],
                        })],
                    }),
                ],
            }),
            commands: vec![
                CommandDecl {
                    id: CommandId::new("submit_text"),
                    payload_schema: SchemaId::new("gamecult.thing.test.submit.v1"),
                    captures: vec![nid("ti")],
                    confirm: None,
                },
                CommandDecl {
                    id: CommandId::new("pick_opt"),
                    payload_schema: SchemaId::new("gamecult.thing.test.pick.v1"),
                    captures: vec![],
                    confirm: None,
                },
                CommandDecl {
                    id: CommandId::new("do_action"),
                    payload_schema: SchemaId::new("gamecult.thing.test.action.v1"),
                    captures: vec![nid("ti")],
                    confirm: Some("Proceed?".into()),
                },
                CommandDecl {
                    id: CommandId::new("open_ext"),
                    payload_schema: SchemaId::new("gamecult.thing.test.ext.v1"),
                    captures: vec![],
                    confirm: None,
                },
            ],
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

        let mut fv: *const ThingFrameView = ptr::null();
        assert_eq!(thing_host_frame(host, 1000, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        let v1 = &*fv;
        assert!(v1.commands_len > 0);
        assert!(v1.glyphs_len > 0);
        assert!(v1.points_len > 0);
        assert_eq!(v1.effects_len, 0);
        assert!(v1.effects_ptr.is_null(), "empty arena pointer must be NULL");
        assert_eq!(v1.outbound_len, 0);
        assert!(v1.outbound_ptr.is_null());
        // ThemeTokenUnknown (code 18) emitted once for "unknown.style" on node "title-txt".
        assert!(v1.diagnostics_len >= 1);
        let v1_diags = slice::from_raw_parts(v1.diagnostics_ptr, v1.diagnostics_len as usize);
        let tok_diag = v1_diags.iter().find(|d| d.code == 18).expect("ThemeTokenUnknown diagnostic");
        assert_eq!(tok_diag.has_node, 1);
        assert_eq!(span_str(v1, tok_diag.node), "title-txt");
        assert_eq!(span_str(v1, tok_diag.surface), doc_key);

        let cmds1 = slice::from_raw_parts(v1.commands_ptr, v1.commands_len as usize);
        let glyphs1 = slice::from_raw_parts(v1.glyphs_ptr, v1.glyphs_len as usize);
        let points1 = slice::from_raw_parts(v1.points_ptr, v1.points_len as usize);

        // Verify FillRect (panel).
        let fill0 = cmds1.iter().find(|c| c.kind == THING_CMD_FILL_RECT).unwrap();
        assert_eq!(fill0.color, ThingRgba { r: 30, g: 40, b: 50, a: 255 });
        assert!(fill0.x > 0.0 && fill0.y > 0.0 && fill0.w > 0.0 && fill0.h > 0.0);
        assert!((fill0.radius_or_size - 6.0).abs() < 0.01);

        // Verify StrokeRect (panel border).
        let strokes: Vec<_> = cmds1.iter().filter(|c| c.kind == THING_CMD_STROKE_RECT).collect();
        let panel_stroke = strokes[0];
        assert_eq!(panel_stroke.color, ThingRgba { r: 200, g: 100, b: 50, a: 255 });
        assert!(panel_stroke.x > 0.0 && panel_stroke.y > 0.0 && panel_stroke.w > 0.0 && panel_stroke.h > 0.0);
        assert!((panel_stroke.radius_or_size - 6.0).abs() < 0.01);
        assert!((panel_stroke.stroke_width - 2.0).abs() < 0.01);

        // Verify ClipPush and balanced ClipPop count.
        let clip_pushes = cmds1.iter().filter(|c| c.kind == THING_CMD_CLIP_PUSH).count();
        let clip_pops = cmds1.iter().filter(|c| c.kind == THING_CMD_CLIP_POP).count();
        assert!(clip_pushes >= 2 && clip_pushes == clip_pops);
        let clip0 = cmds1.iter().find(|c| c.kind == THING_CMD_CLIP_PUSH).unwrap();
        assert_eq!(clip0.kind, THING_CMD_CLIP_PUSH);
        assert!(clip0.x > 0.0 && clip0.y > 0.0 && clip0.w > 0.0 && clip0.h > 0.0);
        assert!((clip0.radius_or_size - 4.0).abs() < 0.01);

        // Verify Text commands (font_id=1, size=20.0, color=(240,242,250,255), second text has off1 > 0).
        let text_cmds: Vec<_> = cmds1.iter().filter(|c| c.kind == THING_CMD_TEXT).collect();
        assert!(text_cmds.len() >= 2);
        assert_eq!(text_cmds[0].color, ThingRgba { r: 240, g: 242, b: 250, a: 255 });
        assert_eq!(text_cmds[0].off1, 0);
        assert!(text_cmds[0].len1 > 0);
        assert_eq!(text_cmds[0].off2, 1);
        assert!((text_cmds[0].radius_or_size - 20.0).abs() < 0.01);
        assert!(text_cmds[0].x > 0.0 && text_cmds[0].y > 0.0);
        let g0 = &glyphs1[text_cmds[0].off1 as usize];
        assert!(g0.y > 0.0 && g0.y < 28.0, "baseline-relative Y-down glyph y={}", g0.y);
        assert!(text_cmds[2].off1 > 0, "later Text run must advance glyph offset");

        // Verify Embed, Image (with non-zero bytes offset), Polygon, Polyline (with non-zero points offset).
        let emb = cmds1.iter().find(|c| c.kind == THING_CMD_EMBED).unwrap();
        assert!(emb.x > 0.0 && emb.y > 0.0);
        assert!((emb.w - 40.0).abs() < 0.01 && (emb.h - 20.0).abs() < 0.01);
        assert_eq!(span_str(v1, ThingSpan { off: emb.off1, len: emb.len1 }), "canvas");
        assert_eq!(span_str(v1, ThingSpan { off: emb.off2, len: emb.len2 }), "c1");

        let img = cmds1.iter().find(|c| c.kind == THING_CMD_IMAGE).unwrap();
        assert!(img.x > 0.0 && img.y > 0.0 && img.w > 0.0 && img.h > 0.0);
        assert!(img.off1 > 0, "Image uri offset must advance past Embed strings");
        assert_eq!(span_str(v1, ThingSpan { off: img.off1, len: img.len1 }), "asset://icon.png");
        assert_eq!(span_str(v1, ThingSpan { off: img.off2, len: img.len2 }), "Icon");

        let area = cmds1.iter().find(|c| c.kind == THING_CMD_POLYGON).unwrap();
        assert_eq!(area.off1, 0);
        assert!(area.len1 >= 4);
        assert_ne!(area.color, ThingRgba::default());

        let poly = cmds1.iter().find(|c| c.kind == THING_CMD_POLYLINE).unwrap();
        assert_eq!(poly.off1, area.len1);
        assert_eq!(poly.len1, 3);
        assert!(poly.stroke_width > 0.0);
        assert_ne!(poly.color, ThingRgba::default());
        assert!(points1.len() >= (area.len1 + poly.len1) as usize);

        // Extract control coordinates from StrokeRect commands:
        // StrokeRect[0]=panel, StrokeRect[1]=TextInput, StrokeRect[2]=Select, StrokeRect[3]=btn, StrokeRect[4]=btn-ext
        let ti_cmd = *strokes[1];
        let sel_cmd = *strokes[2];
        let btn_cmd = *strokes[3];
        let ext_cmd = *strokes[4];

        // Hover over TextInput -> wants_pointer=1, cursor_shape=Text.
        let mut mv = make_input(THING_INPUT_POINTER_MOVE);
        mv.x = ti_cmd.x + 8.0;
        mv.y = ti_cmd.y + 8.0;
        assert_eq!(thing_host_push_input(host, &mv), THING_OK);
        assert_eq!(thing_host_frame(host, 1001, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        let v_hover = &*fv;
        assert_eq!(v_hover.wants_pointer, 1);
        assert_eq!(v_hover.wants_keyboard, 0);
        assert_eq!(v_hover.cursor_shape, THING_CURSOR_TEXT);

        // Click TextInput, type "!", select all (Ctrl+A), copy (Ctrl+C).
        let mut down = make_input(THING_INPUT_POINTER_DOWN);
        down.x = ti_cmd.x + 8.0;
        down.y = ti_cmd.y + 8.0;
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
        let mut ctrl_a = make_input(THING_INPUT_KEY);
        ctrl_a.key_kind = THING_KEY_CHAR;
        ctrl_a.key_code = 'a' as u32;
        ctrl_a.modifiers = THING_MOD_CTRL;
        let mut ctrl_c = make_input(THING_INPUT_KEY);
        ctrl_c.key_kind = THING_KEY_CHAR;
        ctrl_c.key_code = 'c' as u32;
        ctrl_c.modifiers = THING_MOD_CTRL;
        for ev in [down, up, end_key, txt, ctrl_a, ctrl_c] {
            assert_eq!(thing_host_push_input(host, &ev), THING_OK);
        }
        assert_eq!(thing_host_frame(host, 1002, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        let v_edit = &*fv;
        assert_eq!(v_edit.wants_keyboard, 1);
        assert_eq!(v_edit.has_clipboard, 1);
        assert_eq!(span_str(v_edit, v_edit.clipboard), "hello!");
        assert_eq!(v_edit.ime.active, 1);
        assert_eq!(v_edit.ime.multiline, 0);
        assert_eq!(span_str(v_edit, v_edit.ime.node), "ti");
        assert_eq!(span_str(v_edit, v_edit.ime.text), "hello!");
        assert_eq!((v_edit.ime.selection_start, v_edit.ime.selection_end), (0, 6));
        assert!(v_edit.ime.caret_w > 0.0 && v_edit.ime.caret_h > 0.0);

        // Collapse selection at end before IME preedit compose & cancel so "hello!" stays intact.
        assert_eq!(thing_host_push_input(host, &end_key), THING_OK);
        let mut cmp = make_input(THING_INPUT_COMPOSE);
        cmp.text_ptr = b"ka".as_ptr();
        cmp.text_len = 2;
        cmp.has_cursor = 1;
        cmp.cursor_start = 0;
        cmp.cursor_end = 2;
        assert_eq!(thing_host_push_input(host, &cmp), THING_OK);
        assert_eq!(thing_host_frame(host, 1003, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).ime.has_composition, 1);
        assert_eq!(((*fv).ime.composition_start, (*fv).ime.composition_end), (6, 8));
        assert!((*fv).ime.composition_start > 0 && (*fv).ime.composition_end > (*fv).ime.composition_start);
        let end_cmp = make_input(THING_INPUT_COMPOSE);
        assert_eq!(thing_host_push_input(host, &end_cmp), THING_OK);
        assert_eq!(thing_host_frame(host, 1004, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).ime.has_composition, 0);

        // THING_INPUT_FOCUS polarity: false clears active IME/window focus; true restores it.
        let mut blur = make_input(THING_INPUT_FOCUS);
        blur.focused = 0;
        assert_eq!(thing_host_push_input(host, &blur), THING_OK);
        assert_eq!(thing_host_frame(host, 1004, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).ime.active, 0);
        let mut unblur = make_input(THING_INPUT_FOCUS);
        unblur.focused = 1;
        assert_eq!(thing_host_push_input(host, &unblur), THING_OK);
        assert_eq!(thing_host_frame(host, 1004, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).ime.active, 1);

        // THING_INPUT_WHEEL positive dy scrolls the scrollable box downward (moving child FillRect upward).
        let scroll_color = ThingRgba { r: 12, g: 34, b: 56, a: 255 };
        let scroll_before = slice::from_raw_parts((*fv).commands_ptr, (*fv).commands_len as usize)
            .iter()
            .find(|c| c.kind == THING_CMD_FILL_RECT && c.color == scroll_color)
            .copied()
            .expect("scroll-inner fill");
        let mut wheel = make_input(THING_INPUT_WHEEL);
        wheel.x = scroll_before.x + 10.0;
        wheel.y = scroll_before.y + 4.0;
        wheel.dy = 12.0;
        wheel.wheel_unit = THING_WHEEL_UNITS;
        assert_eq!(thing_host_push_input(host, &wheel), THING_OK);
        assert_eq!(thing_host_frame(host, 1004, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        let scroll_after = slice::from_raw_parts((*fv).commands_ptr, (*fv).commands_len as usize)
            .iter()
            .find(|c| c.kind == THING_CMD_FILL_RECT && c.color == scroll_color)
            .copied()
            .expect("scroll-inner fill after wheel");
        assert!((scroll_before.y - scroll_after.y - 12.0).abs() < 0.01, "before={} after={}", scroll_before.y, scroll_after.y);

        // LayoutError::Frame (viewport_w = 0.0 and invalid scale) clears commands AND resets hints, then recovers.
        assert_eq!(thing_host_push_input(host, &mv), THING_OK);
        assert_eq!(thing_host_frame(host, 1004, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        assert!((*fv).commands_len > 0);
        assert_eq!(((*fv).wants_pointer, (*fv).wants_keyboard, (*fv).cursor_shape), (1, 1, THING_CURSOR_TEXT));

        assert_eq!(thing_host_frame(host, 1004, 0.0, 500.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).commands_len, 0);
        assert_eq!(((*fv).wants_pointer, (*fv).wants_keyboard, (*fv).cursor_shape), (0, 0, THING_CURSOR_DEFAULT));

        assert_eq!(thing_host_frame(host, 1004, 480.0, 500.0, 0.0, &mut fv), THING_OK);
        assert_eq!((*fv).commands_len, 0);
        assert_eq!(((*fv).wants_pointer, (*fv).wants_keyboard, (*fv).cursor_shape), (0, 0, THING_CURSOR_DEFAULT));

        assert_eq!(thing_host_frame(host, 1004, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        assert!((*fv).commands_len > 0);
        assert_eq!(((*fv).wants_pointer, (*fv).wants_keyboard, (*fv).cursor_shape), (1, 1, THING_CURSOR_TEXT));

        // Open Select chooser and pick "Beta" (second row).
        let mut s_down = make_input(THING_INPUT_POINTER_DOWN);
        s_down.x = sel_cmd.x + 8.0;
        s_down.y = sel_cmd.y + 8.0;
        let mut s_up = make_input(THING_INPUT_POINTER_UP);
        s_up.x = s_down.x;
        s_up.y = s_down.y;
        assert_eq!(thing_host_push_input(host, &s_down), THING_OK);
        assert_eq!(thing_host_push_input(host, &s_up), THING_OK);
        assert_eq!(thing_host_frame(host, 1005, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        let v_sel = &*fv;
        assert_eq!(v_sel.wants_pointer, 1);
        assert_eq!(v_sel.wants_keyboard, 1);
        // Highlighted row 0 has FillRect after select; row 1 ("Beta") sits 16px below row 0.
        let sel_cmds = slice::from_raw_parts(v_sel.commands_ptr, v_sel.commands_len as usize);
        let row0_fill = *sel_cmds.iter().rev().find(|c| c.kind == THING_CMD_FILL_RECT).unwrap();
        let mut r1_down = make_input(THING_INPUT_POINTER_DOWN);
        r1_down.x = row0_fill.x + 8.0;
        r1_down.y = row0_fill.y + row0_fill.h + 4.0;
        let mut r1_up = make_input(THING_INPUT_POINTER_UP);
        r1_up.x = r1_down.x;
        r1_up.y = r1_down.y;
        assert_eq!(thing_host_push_input(host, &r1_down), THING_OK);
        assert_eq!(thing_host_push_input(host, &r1_up), THING_OK);
        assert_eq!(thing_host_frame(host, 1006, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        let v_picked = &*fv;
        assert_eq!(v_picked.outbound_len, 1);
        let out_spans = slice::from_raw_parts(v_picked.outbound_ptr, v_picked.outbound_len as usize);
        let inv_pick: CommandInvocation = rmp_serde::from_slice(span_bytes(v_picked, out_spans[0])).unwrap();
        assert_eq!(inv_pick.command, CommandId::new("pick_opt"));

        // Click `btn` -> enters Confirming; reject first, then click again and accept.
        let mut b_down = make_input(THING_INPUT_POINTER_DOWN);
        b_down.x = btn_cmd.x + 8.0;
        b_down.y = btn_cmd.y + 8.0;
        let mut b_up = make_input(THING_INPUT_POINTER_UP);
        b_up.x = b_down.x;
        b_up.y = b_down.y;
        assert_eq!(thing_host_push_input(host, &b_down), THING_OK);
        assert_eq!(thing_host_push_input(host, &b_up), THING_OK);
        assert_eq!(thing_host_frame(host, 1007, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).is_confirming, 1);
        let mut conf = ThingConfirming::default();
        assert_eq!(thing_host_confirming(host, &mut conf), THING_OK);
        assert_eq!(conf.active, 1);
        assert!(!conf.surface_ptr.is_null());
        assert_eq!(std::str::from_utf8(slice::from_raw_parts(conf.surface_ptr, conf.surface_len as usize)).unwrap(), doc_key);
        assert_eq!(std::str::from_utf8(slice::from_raw_parts(conf.node_ptr, conf.node_len as usize)).unwrap(), "btn");
        assert_eq!(std::str::from_utf8(slice::from_raw_parts(conf.command_ptr, conf.command_len as usize)).unwrap(), "do_action");
        assert_eq!(std::str::from_utf8(slice::from_raw_parts(conf.text_ptr, conf.text_len as usize)).unwrap(), "Proceed?");

        assert_eq!(thing_host_confirm(host, 0, 1008), THING_OK);
        assert_eq!(thing_host_confirming(host, &mut conf), THING_OK);
        assert_eq!(conf.active, 0);
        assert!(conf.surface_ptr.is_null());

        assert_eq!(thing_host_push_input(host, &b_down), THING_OK);
        assert_eq!(thing_host_push_input(host, &b_up), THING_OK);
        assert_eq!(thing_host_frame(host, 1009, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        assert_eq!((*fv).is_confirming, 1);
        assert_eq!(thing_host_confirm(host, 1, 1010), THING_OK);
        assert_eq!(thing_host_frame(host, 1011, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        let v_act = &*fv;
        assert_eq!(v_act.is_confirming, 0);
        assert_eq!(v_act.has_next_wake, 1);
        // Earliest live invocation (`inv_pick` at t=1006) governs `next_wake_ms`.
        assert_eq!(v_act.next_wake_ms, 1006 + 5000);
        assert_eq!(v_act.outbound_len, 1);
        let inv_act_span = *slice::from_raw_parts(v_act.outbound_ptr, 1).first().unwrap();
        assert!(inv_act_span.off + inv_act_span.len <= v_act.bytes_len);
        let inv_act: CommandInvocation = rmp_serde::from_slice(span_bytes(v_act, inv_act_span)).unwrap();
        assert_eq!(inv_act.command, CommandId::new("do_action"));
        assert_eq!(inv_act.captured[0].node, nid("ti"));
        assert_eq!(inv_act.captured[0].value, InputValue::Text(TextValue { value: "hello!".into() }));

        // Admit CommandResult with OpenSurface effect.
        let res_surface = CommandResult::completed(
            &inv_act,
            Seq::FIRST,
            None,
            false,
            Some(Effect::OpenSurface(OpenSurfaceEffect { key: "thing:surface:provider.ffi.other".into() })),
        );
        let res_bytes = payload(&res_surface);
        let res_key = res_surface.record_key();
        assert_eq!(
            thing_host_admit_contract(
                host,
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
        assert_eq!(thing_host_frame(host, 1012, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        let v_eff1 = &*fv;
        assert_eq!(v_eff1.effects_len, 1);
        let eff1 = *v_eff1.effects_ptr;
        assert_eq!(eff1.kind, THING_EFFECT_OPEN_SURFACE);
        assert_eq!(span_str(v_eff1, eff1.target), "thing:surface:provider.ffi.other");
        assert_eq!(eff1.resume_bytes.len, 0);

        // Click `btn-ext`, admit OpenExternal result, and round-trip resume token!
        let mut e_down = make_input(THING_INPUT_POINTER_DOWN);
        e_down.x = ext_cmd.x + 8.0;
        e_down.y = ext_cmd.y + 8.0;
        let mut e_up = make_input(THING_INPUT_POINTER_UP);
        e_up.x = e_down.x;
        e_up.y = e_down.y;
        assert_eq!(thing_host_push_input(host, &e_down), THING_OK);
        assert_eq!(thing_host_push_input(host, &e_up), THING_OK);
        assert_eq!(thing_host_frame(host, 1013, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        let inv_ext_span = *slice::from_raw_parts((*fv).outbound_ptr, 1).first().unwrap();
        let inv_ext: CommandInvocation = rmp_serde::from_slice(span_bytes(&*fv, inv_ext_span)).unwrap();
        let res_ext = CommandResult::completed(
            &inv_ext,
            Seq::FIRST,
            None,
            false,
            Some(Effect::OpenExternal(OpenExternalEffect {
                url: "https://example.invalid/auth".into(),
                resume: CommandRef::Id(CommandIdRef { id: CommandId::new("pick_opt") }),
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
        assert_eq!(thing_host_frame(host, 1014, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        let v_eff2 = &*fv;
        assert_eq!(v_eff2.effects_len, 1);
        let eff2 = *v_eff2.effects_ptr;
        assert_eq!(eff2.kind, THING_EFFECT_OPEN_EXTERNAL);
        assert_eq!(span_str(v_eff2, eff2.target), "https://example.invalid/auth");
        assert!(eff2.resume_bytes.off + eff2.resume_bytes.len <= v_eff2.bytes_len);
        let resume_token = span_bytes(v_eff2, eff2.resume_bytes).to_vec();
        assert!(!resume_token.is_empty());

        assert_eq!(thing_host_resume(host, resume_token.as_ptr(), resume_token.len() as u32, 1015), THING_OK);
        assert_eq!(thing_host_frame(host, 1016, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        let v_resumed = &*fv;
        assert_eq!(v_resumed.outbound_len, 1);
        let inv_resumed: CommandInvocation = rmp_serde::from_slice(span_bytes(v_resumed, *v_resumed.outbound_ptr)).unwrap();
        assert_eq!(inv_resumed.command, CommandId::new("pick_opt"));

        // Refuse and delete state record, verify diagnostic, purge, and clear_surface.
        assert_eq!(
            thing_host_refuse_record(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                STATE_SCHEMA.as_ptr(),
                STATE_SCHEMA.len() as u32,
                b"state-1".as_ptr(),
                7,
                b"broken".as_ptr(),
                6,
            ),
            THING_OK
        );
        assert_eq!(thing_host_frame(host, 1017, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        let v_ref = &*fv;
        assert!(v_ref.diagnostics_len > 0);
        let diags = slice::from_raw_parts(v_ref.diagnostics_ptr, v_ref.diagnostics_len as usize);
        assert_eq!(diags[0].code, 0); // Code::DecodeRefused
        assert_eq!(diags[0].has_node, 1);
        assert_eq!(span_str(v_ref, diags[0].surface), doc_key);
        assert_eq!(span_str(v_ref, diags[0].detail), "broken");

        // Refusing SurfaceDocument itself emits DecodeRefused with has_node=0 and surface=doc_key.
        assert_eq!(
            thing_host_refuse_record(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                SurfaceDocument::SCHEMA_NAME.as_ptr(),
                SurfaceDocument::SCHEMA_NAME.len() as u32,
                doc_key.as_ptr(),
                doc_key.len() as u32,
                b"doc-broken".as_ptr(),
                10,
            ),
            THING_OK
        );
        assert_eq!(thing_host_frame(host, 1017, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        let v_doc_ref = &*fv;
        let doc_diags = slice::from_raw_parts(v_doc_ref.diagnostics_ptr, v_doc_ref.diagnostics_len as usize);
        let doc_ref_diag = doc_diags.iter().find(|d| d.code == 0 && d.has_node == 0).expect("surface DecodeRefused");
        assert_eq!(doc_ref_diag.node, ThingSpan::default());
        assert_eq!(span_str(v_doc_ref, doc_ref_diag.surface), doc_key);
        assert_eq!(span_str(v_doc_ref, doc_ref_diag.detail), "doc-broken");

        assert_eq!(
            thing_host_delete_record(
                host,
                PROVIDER.as_ptr(),
                PROVIDER.len() as u32,
                STATE_SCHEMA.as_ptr(),
                STATE_SCHEMA.len() as u32,
                b"state-1".as_ptr(),
                7,
            ),
            THING_OK
        );
        assert_eq!(
            thing_host_purge_records(host, PROVIDER.as_ptr(), PROVIDER.len() as u32, STATE_SCHEMA.as_ptr(), STATE_SCHEMA.len() as u32),
            THING_OK
        );
        assert_eq!(thing_host_clear_surface(host), THING_OK);
        assert_eq!(thing_host_frame(host, 1018, 480.0, 500.0, 1.0, &mut fv), THING_OK);
        let v_clr = &*fv;
        assert_eq!(v_clr.commands_len, 0);
        assert!(v_clr.commands_ptr.is_null());
        assert_eq!(v_clr.wants_pointer, 0);
        assert_eq!(v_clr.wants_keyboard, 0);
        assert_eq!(v_clr.cursor_shape, THING_CURSOR_DEFAULT);

        thing_host_destroy(host);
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
