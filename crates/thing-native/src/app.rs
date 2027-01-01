//! `winit 0.30.13` `ApplicationHandler` desktop widget host with demand-driven `ControlFlow::Wait`.

use std::io::Write;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use log::{Level, LevelFilter, Metadata, Record};
use thing_core::input::{HostHints, ImeRequest, InputEvent};
use thing_core::time::Timestamp;
#[cfg(target_os = "windows")]
use winit::platform::windows::WindowAttributesExtWindows;
#[cfg(target_os = "windows")]
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WinitKey, NamedKey};
use winit::window::{Window, WindowAttributes, WindowId, WindowLevel};

#[cfg(target_os = "windows")]
use crate::backdrop::BackdropCompositor;
use crate::cli::CliOptions;
use crate::commands::{
    WidgetChromeState, WidgetControl, confirm_bar_contains, widget_chrome_hit_test,
};
use crate::demo::{self, DemoState};
use crate::gpu::{GpuWindowState, SurfaceFrameOutcome};
use crate::host::{AnsuzHost, NativeFrame};
use crate::input::{
    HostAction, KeyInput, WIDGET_DRAG_TOP_PX, cursor_shape_to_winit, physical_to_logical,
    resize_direction_to_cursor, translate_ime, translate_key, translate_modifiers,
    translate_mouse_button, translate_wheel, widget_resize_direction,
    widget_should_drag_window_in_region,
};
use crate::mosaic::{HOST_HEADER_BOTTOM, ProvidersConfig};
use crate::ws_client::{NativeEvent, NativeEventKind};

const ANSUZ_ICON_PNG: &[u8] = include_bytes!("../../../Resources/Icons/ansuz-256.png");
const ANSUZ_ICON_ICO: &[u8] = include_bytes!("../../../Resources/Icons/ansuz.ico");
const GPU_RECOVERY_WINDOW: Duration = Duration::from_secs(60);
const GPU_RECOVERY_MAX_ATTEMPTS: usize = 5;
const GPU_RECOVERY_BACKOFF: Duration = Duration::from_secs(1);

fn decode_rgba_png(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let img = crate::commands::decode_png_rgba(bytes)?;
    Some((img.rgba, img.width, img.height))
}

fn extract_ico_png_frame(ico: &[u8], target_w: u8, target_h: u8) -> Option<&[u8]> {
    if ico.len() < 6 {
        return None;
    }
    let reserved = u16::from_le_bytes([ico[0], ico[1]]);
    let ico_type = u16::from_le_bytes([ico[2], ico[3]]);
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    if reserved != 0 || ico_type != 1 || ico.len() < 6 + count * 16 {
        return None;
    }
    for i in 0..count {
        let base = 6 + i * 16;
        let w = ico[base];
        let h = ico[base + 1];
        let size = u32::from_le_bytes([ico[base + 8], ico[base + 9], ico[base + 10], ico[base + 11]]) as usize;
        let offset = u32::from_le_bytes([ico[base + 12], ico[base + 13], ico[base + 14], ico[base + 15]]) as usize;
        if w == target_w && h == target_h {
            let end = offset.checked_add(size)?;
            let slice = ico.get(offset..end)?;
            if slice.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
                return Some(slice);
            }
        }
    }
    None
}

#[cfg(any(target_os = "windows", test))]
fn load_ansuz_taskbar_icon() -> Option<winit::window::Icon> {
    let (rgba, width, height) = decode_rgba_png(ANSUZ_ICON_PNG)?;
    winit::window::Icon::from_rgba(rgba, width, height).ok()
}

fn load_ansuz_window_icon() -> Option<winit::window::Icon> {
    let (rgba, width, height) = extract_ico_png_frame(ANSUZ_ICON_ICO, 32, 32)
        .and_then(decode_rgba_png)
        .or_else(|| decode_rgba_png(ANSUZ_ICON_PNG))?;
    winit::window::Icon::from_rgba(rgba, width, height).ok()
}

#[derive(Debug)]
struct GpuRecoveryTracker {
    attempts: Vec<Instant>,
    window: Duration,
    max_attempts: usize,
}

impl Default for GpuRecoveryTracker {
    fn default() -> Self {
        Self {
            attempts: Vec::new(),
            window: GPU_RECOVERY_WINDOW,
            max_attempts: GPU_RECOVERY_MAX_ATTEMPTS,
        }
    }
}

#[cfg(test)]
enum RecoveryOutcome<T, E> {
    Exhausted,
    Recovered(T),
    Failed(E),
}

impl GpuRecoveryTracker {
    fn record_attempt(&mut self, now: Instant) -> bool {
        self.attempts
            .retain(|&ts| now.saturating_duration_since(ts) <= self.window);
        if self.attempts.len() >= self.max_attempts {
            return false;
        }
        self.attempts.push(now);
        true
    }

    #[cfg(test)]
    fn attempt<T, E>(
        &mut self,
        now: Instant,
        create: impl FnOnce() -> std::result::Result<T, E>,
    ) -> RecoveryOutcome<T, E> {
        if !self.record_attempt(now) {
            return RecoveryOutcome::Exhausted;
        }
        match create() {
            Ok(val) => RecoveryOutcome::Recovered(val),
            Err(err) => RecoveryOutcome::Failed(err),
        }
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn plan_control_flow(
    now_wall: i64,
    now_mono: Instant,
    next_wake: &mut Option<Timestamp>,
    gpu_retry_at: &mut Option<Instant>,
    dirty: &mut bool,
) -> (bool, Option<Duration>) {
    if let Some(wake) = *next_wake {
        if now_wall >= wake.0 {
            *dirty = true;
            *next_wake = None;
        }
    }
    if let Some(retry) = *gpu_retry_at {
        if now_mono >= retry {
            *dirty = true;
            *gpu_retry_at = None;
        }
    }
    let request_redraw = std::mem::take(dirty);
    let wall_wait =
        next_wake.map(|wake| Duration::from_millis((wake.0 - now_wall).max(1) as u64));
    let retry_wait = gpu_retry_at.map(|retry| {
        retry
            .saturating_duration_since(now_mono)
            .max(Duration::from_millis(1))
    });
    let wait_until = match (wall_wait, retry_wait) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) | (None, Some(a)) => Some(a),
        (None, None) => None,
    };
    (request_redraw, wait_until)
}

fn merge_demo_followup(first: NativeFrame, updated: NativeFrame) -> NativeFrame {
    let mut merged = updated;
    let mut effects = first.effects;
    effects.extend(std::mem::take(&mut merged.effects));
    merged.effects = effects;
    merged.clipboard = merged.clipboard.take().or(first.clipboard);
    merged
}

fn apply_cursor_left(
    widget_mode: bool,
    mouse_buttons: &mut u32,
    widget_chrome: &mut WidgetChromeInteraction,
    host: &mut AnsuzHost,
    dirty: &mut bool,
) {
    if host.pointer_capture().is_none() {
        *mouse_buttons = 0;
    }
    if widget_mode {
        let had_hover = widget_chrome.hovered.take().is_some();
        let had_press = widget_chrome.pressed.take().is_some();
        if had_hover || had_press {
            *dirty = true;
        }
    }
    if host.on_cursor_left() {
        *dirty = true;
    }
}

fn apply_focus_change(
    focused: bool,
    widget_mode: bool,
    widget_chrome: &mut WidgetChromeInteraction,
    host: &mut AnsuzHost,
    dirty: &mut bool,
) {
    if !focused {
        widget_chrome.pressed = None;
        if widget_mode {
            widget_chrome.hovered = None;
        }
    }
    host.on_window_focus(focused);
    *dirty = true;
}

fn mouse_button_mask(button: MouseButton) -> u32 {
    match button {
        MouseButton::Left => 1,
        MouseButton::Right => 2,
        MouseButton::Middle => 4,
        _ => 0,
    }
}

fn update_mouse_buttons(mouse_buttons: &mut u32, state: ElementState, button: MouseButton) {
    let mask = mouse_button_mask(button);
    match state {
        ElementState::Pressed => *mouse_buttons |= mask,
        ElementState::Released => *mouse_buttons &= !mask,
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_cursor_move(
    logical: (f32, f32),
    viewport: (f32, f32),
    widget_mode: bool,
    buttons: u32,
    modifiers: thing_core::input::Modifiers,
    cursor_logical: &mut Option<(f32, f32)>,
    widget_chrome: &mut WidgetChromeInteraction,
    last_hints: &mut HostHints,
    host: &mut AnsuzHost,
    dirty: &mut bool,
) -> HostHints {
    *cursor_logical = Some(logical);
    let over_chrome = if widget_mode {
        let (changed, hovered) = widget_chrome.on_pointer_move(logical, viewport);
        if changed {
            *dirty = true;
        }
        hovered.is_some()
    } else {
        false
    };
    let (hints, host_dirty) = host.on_pointer_move(logical, viewport, buttons, modifiers, over_chrome);
    if host_dirty {
        *dirty = true;
    }
    if !over_chrome {
        *last_hints = hints;
        hints
    } else {
        *last_hints
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MouseOutcome {
    None,
    DragResize(winit::window::ResizeDirection),
    DragWindow,
    WidgetAction(WidgetControlAction),
}

#[allow(clippy::too_many_arguments)]
fn apply_mouse_input(
    pos: (f32, f32),
    viewport: (f32, f32),
    state: ElementState,
    button: MouseButton,
    widget_mode: bool,
    is_confirming: bool,
    modifiers: thing_core::input::Modifiers,
    always_on_top: &mut bool,
    widget_chrome: &mut WidgetChromeInteraction,
    host: &mut AnsuzHost,
    dirty: &mut bool,
) -> MouseOutcome {
    let captured_button = host.captured_button();
    let releasing_captured = state == ElementState::Released
        && translate_mouse_button(button).is_some_and(|b| captured_button == Some(b));
    let capture_active_non_release = captured_button.is_some() && !releasing_captured;

    if widget_mode {
        if !capture_active_non_release
            && state == ElementState::Pressed
            && button == MouseButton::Left
            && let Some(dir) = widget_resize_direction(pos, viewport)
        {
            return MouseOutcome::DragResize(dir);
        }
        if !(capture_active_non_release && state == ElementState::Pressed) {
            let (intercepted, action) = widget_chrome.on_mouse_input(
                pos,
                viewport,
                state,
                button,
                always_on_top,
                releasing_captured,
            );
            if intercepted {
                if let Some(action) = action {
                    if action != WidgetControlAction::Exit {
                        *dirty = true;
                    }
                    return MouseOutcome::WidgetAction(action);
                }
                *dirty = true;
                return MouseOutcome::None;
            }
        } else if widget_chrome_hit_test(pos, viewport).is_some() {
            return MouseOutcome::None;
        }
        if !capture_active_non_release
            && state == ElementState::Pressed
            && button == MouseButton::Left
            && !host.has_modal()
        {
            let hints = host.host_hints(Some(pos));
            let drag_top = if host.show_host_header() {
                HOST_HEADER_BOTTOM
            } else {
                WIDGET_DRAG_TOP_PX
            };
            if widget_should_drag_window_in_region(pos, modifiers, hints, drag_top) {
                return MouseOutcome::DragWindow;
            }
        }
    }
    if is_confirming && confirm_bar_contains(pos, viewport) && !releasing_captured {
        return MouseOutcome::None;
    }
    if let Some(btn) = translate_mouse_button(button) {
        match state {
            ElementState::Pressed => {
                if host.on_pointer_down(pos, viewport, btn, modifiers) {
                    *dirty = true;
                }
            }
            ElementState::Released => {
                let over_overlay = (widget_mode && widget_chrome_hit_test(pos, viewport).is_some())
                    || (is_confirming && confirm_bar_contains(pos, viewport));
                let overlay_for_active = releasing_captured && over_overlay;
                if host.on_pointer_up(pos, viewport, btn, modifiers, overlay_for_active) {
                    *dirty = true;
                }
            }
        }
    }
    MouseOutcome::None
}

#[cfg(target_os = "windows")]
mod win_shell {
    use std::ffi::c_void;
    use std::mem::ManuallyDrop;

    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, PROPERTYKEY, WPARAM};
    use windows::Win32::Storage::EnhancedStorage::{
        PKEY_AppUserModel_ID, PKEY_AppUserModel_RelaunchCommand,
        PKEY_AppUserModel_RelaunchDisplayNameResource, PKEY_AppUserModel_RelaunchIconResource,
    };
    use windows::Win32::System::Com::StructuredStorage::{
        PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Variant::VT_LPWSTR;
    use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
    use windows::Win32::UI::Shell::{SHStrDupW, SetCurrentProcessExplicitAppUserModelID};
    #[cfg(target_pointer_width = "64")]
    use windows::Win32::UI::WindowsAndMessaging::SetClassLongPtrW;
    #[cfg(target_pointer_width = "32")]
    use windows::Win32::UI::WindowsAndMessaging::SetClassLongW;
    use windows::Win32::UI::WindowsAndMessaging::{
        GCLP_HICON, GCLP_HICONSM, GetSystemMetrics, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_SHARED,
        LoadImageW, SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON, SendMessageW, WM_SETICON,
    };
    use windows::core::{HSTRING, PCWSTR};

    fn propvar_from_str(value: &str) -> windows::core::Result<PROPVARIANT> {
        let wide = HSTRING::from(value);
        let pwsz = unsafe { SHStrDupW(&wide)? };
        Ok(PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_LPWSTR,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: PROPVARIANT_0_0_0 { pwszVal: pwsz },
                }),
            },
        })
    }

    pub fn set_process_app_id(app_id: &str) {
        let wide = HSTRING::from(app_id);
        match unsafe { SetCurrentProcessExplicitAppUserModelID(&wide) } {
            Ok(()) => log::info!("SetCurrentProcessExplicitAppUserModelID({app_id}) succeeded"),
            Err(err) => {
                log::warn!("SetCurrentProcessExplicitAppUserModelID({app_id}) failed: {err}")
            }
        }
    }

    pub fn apply_window_app_user_model_properties(
        hwnd_raw: *mut c_void,
        app_id: &str,
        title: &str,
        use_pe_icon: bool,
    ) {
        let hwnd = HWND(hwnd_raw);
        let exe_path = match std::env::current_exe() {
            Ok(p) => p,
            Err(err) => {
                log::warn!(
                    "std::env::current_exe failed; skipping window AppUserModel properties: {err}"
                );
                return;
            }
        };
        let exe_str = exe_path.to_string_lossy();
        let relaunch_cmd = format!("\"{exe_str}\"");
        let relaunch_icon = use_pe_icon.then(|| format!("{exe_str},-1"));

        let store: IPropertyStore = match unsafe { SHGetPropertyStoreForWindow(hwnd) } {
            Ok(s) => s,
            Err(err) => {
                log::warn!("SHGetPropertyStoreForWindow failed: {err}");
                return;
            }
        };

        let mut props: Vec<(&str, &PROPERTYKEY, &str)> = vec![
            ("PKEY_AppUserModel_ID", &PKEY_AppUserModel_ID, app_id),
            (
                "PKEY_AppUserModel_RelaunchCommand",
                &PKEY_AppUserModel_RelaunchCommand,
                &relaunch_cmd,
            ),
            (
                "PKEY_AppUserModel_RelaunchDisplayNameResource",
                &PKEY_AppUserModel_RelaunchDisplayNameResource,
                title,
            ),
        ];
        if let Some(ref icon) = relaunch_icon {
            props.push((
                "PKEY_AppUserModel_RelaunchIconResource",
                &PKEY_AppUserModel_RelaunchIconResource,
                icon,
            ));
        }

        for (name, key, value) in props {
            match propvar_from_str(value) {
                Ok(propvar) => {
                    if let Err(err) = unsafe { store.SetValue(key, &propvar) } {
                        log::warn!("IPropertyStore::SetValue({name}) failed: {err}");
                    }
                }
                Err(err) => {
                    log::warn!("propvar_from_str({name}) failed: {err}");
                }
            }
        }

        match unsafe { store.Commit() } {
            Ok(()) => log::info!(
                "window AppUserModel properties committed (id={app_id}, relaunch={relaunch_cmd}, icon={})",
                relaunch_icon.as_deref().unwrap_or("<none>")
            ),
            Err(err) => log::warn!("IPropertyStore::Commit failed: {err}"),
        }
    }

    pub fn clear_window_app_user_model_properties(hwnd_raw: *mut c_void) {
        let hwnd = HWND(hwnd_raw);
        let store: IPropertyStore = match unsafe { SHGetPropertyStoreForWindow(hwnd) } {
            Ok(s) => s,
            Err(err) => {
                log::warn!("SHGetPropertyStoreForWindow failed on exit: {err}");
                return;
            }
        };
        let empty = PROPVARIANT::default();
        for (name, key) in [
            ("PKEY_AppUserModel_ID", &PKEY_AppUserModel_ID),
            (
                "PKEY_AppUserModel_RelaunchCommand",
                &PKEY_AppUserModel_RelaunchCommand,
            ),
            (
                "PKEY_AppUserModel_RelaunchDisplayNameResource",
                &PKEY_AppUserModel_RelaunchDisplayNameResource,
            ),
            (
                "PKEY_AppUserModel_RelaunchIconResource",
                &PKEY_AppUserModel_RelaunchIconResource,
            ),
        ] {
            if let Err(err) = unsafe { store.SetValue(key, &empty) } {
                log::warn!("IPropertyStore::SetValue({name}, VT_EMPTY) failed on exit: {err}");
            }
        }
        if let Err(err) = unsafe { store.Commit() } {
            log::warn!("IPropertyStore::Commit failed on exit: {err}");
        }
    }

    pub fn apply_window_and_class_icons(hwnd_raw: *mut c_void) {
        let hwnd = HWND(hwnd_raw);
        let hmodule = match unsafe { GetModuleHandleW(None) } {
            Ok(m) => m,
            Err(err) => {
                log::warn!("GetModuleHandleW(None) failed; skipping PE icon binding: {err}");
                return;
            }
        };
        let hinst: HINSTANCE = hmodule.into();
        let res_id = PCWSTR(1 as *const u16);

        let big_w = unsafe { GetSystemMetrics(SM_CXICON) }.max(32);
        let big_h = unsafe { GetSystemMetrics(SM_CYICON) }.max(32);
        let small_w = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
        let small_h = unsafe { GetSystemMetrics(SM_CYSMICON) }.max(16);

        for (label, icon_kind, class_idx, cx, cy) in [
            ("big", ICON_BIG, GCLP_HICON, big_w, big_h),
            ("small", ICON_SMALL, GCLP_HICONSM, small_w, small_h),
        ] {
            match unsafe { LoadImageW(Some(hinst), res_id, IMAGE_ICON, cx, cy, LR_SHARED) } {
                Ok(handle) if !handle.is_invalid() => {
                    let icon_ptr = handle.0 as isize;
                    unsafe {
                        let _ = SendMessageW(
                            hwnd,
                            WM_SETICON,
                            Some(WPARAM(icon_kind as usize)),
                            Some(LPARAM(icon_ptr)),
                        );
                        #[cfg(target_pointer_width = "64")]
                        let _ = SetClassLongPtrW(hwnd, class_idx, icon_ptr);
                        #[cfg(target_pointer_width = "32")]
                        let _ = SetClassLongW(hwnd, class_idx, icon_ptr as i32);
                    }
                }
                Ok(_) => log::warn!("LoadImageW({label}) returned invalid handle"),
                Err(err) => log::warn!("LoadImageW({label}) failed: {err}"),
            }
        }
    }
}

struct StderrLogger {
    max_level: LevelFilter,
}

impl log::Log for StderrLogger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= self.max_level
    }

    fn log(&self, record: &Record<'_>) {
        if self.enabled(record.metadata()) {
            let mut stderr = std::io::stderr().lock();
            let _ = writeln!(
                stderr,
                "[{} {}] {}",
                record.level(),
                record.target(),
                record.args()
            );
        }
    }

    fn flush(&self) {
        let _ = std::io::stderr().flush();
    }
}

pub fn init_logger() {
    let level = match std::env::var("RUST_LOG")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "off" => LevelFilter::Off,
        "error" => LevelFilter::Error,
        "info" => LevelFilter::Info,
        "debug" => LevelFilter::Debug,
        "trace" => LevelFilter::Trace,
        _ => LevelFilter::Warn,
    };
    let logger = Box::leak(Box::new(StderrLogger { max_level: level }));
    let _ = log::set_logger(logger);
    log::set_max_level(if level == LevelFilter::Off {
        LevelFilter::Off
    } else {
        let _ = Level::Error;
        level
    });
}

pub fn run(opts: CliOptions) -> Result<()> {
    #[cfg(target_os = "windows")]
    if let Some(ref app_id) = opts.app_id {
        win_shell::set_process_app_id(app_id);
    }

    let host = if opts.demo {
        AnsuzHost::new_demo("renderer.native", 15_000)
    } else if let Some(url) = &opts.url {
        AnsuzHost::new_single_url("renderer.native", 15_000, url.clone())
            .map_err(|e| anyhow::anyhow!(e))?
    } else if let Some(cfg) = opts.providers.clone() {
        AnsuzHost::new_providers("renderer.native", 15_000, cfg)
    } else if let Some(path) = &opts.config {
        let cfg = ProvidersConfig::from_file(path).map_err(|e| anyhow::anyhow!(e))?;
        AnsuzHost::new_providers("renderer.native", 15_000, cfg)
    } else {
        AnsuzHost::new_demo("renderer.native", 15_000)
    };

    let event_loop = EventLoop::<NativeEvent>::with_user_event().build()?;
    let proxy = event_loop.create_proxy();
    let mut app = NativeApp::new(opts, host, proxy);
    event_loop.run_app(&mut app)?;
    if let Some(err) = app.fatal_error.take() {
        return Err(err);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WidgetControlAction {
    SetAlwaysOnTop(bool),
    Minimize,
    ToggleMaximize,
    Exit,
}

#[derive(Default)]
struct WidgetChromeInteraction {
    hovered: Option<WidgetControl>,
    pressed: Option<WidgetControl>,
}

impl WidgetChromeInteraction {
    fn on_pointer_move(
        &mut self,
        pos: (f32, f32),
        viewport: (f32, f32),
    ) -> (bool, Option<WidgetControl>) {
        let next = widget_chrome_hit_test(pos, viewport);
        let changed = next != self.hovered;
        self.hovered = next;
        (changed, next)
    }

    fn on_mouse_input(
        &mut self,
        pos: (f32, f32),
        viewport: (f32, f32),
        state: ElementState,
        button: MouseButton,
        always_on_top: &mut bool,
        core_press_active: bool,
    ) -> (bool, Option<WidgetControlAction>) {
        let hit = widget_chrome_hit_test(pos, viewport);
        match (state, button) {
            (ElementState::Pressed, MouseButton::Left) => {
                if let Some(ctrl) = hit {
                    self.pressed = Some(ctrl);
                    return (true, None);
                }
                self.pressed = None;
                (false, None)
            }
            (ElementState::Released, MouseButton::Left) => {
                let Some(pressed) = self.pressed.take() else {
                    return (hit.is_some() && !core_press_active, None);
                };
                if hit == Some(pressed) {
                    let action = match pressed {
                        WidgetControl::Pin => {
                            *always_on_top = !*always_on_top;
                            WidgetControlAction::SetAlwaysOnTop(*always_on_top)
                        }
                        WidgetControl::Minimize => WidgetControlAction::Minimize,
                        WidgetControl::Maximize => WidgetControlAction::ToggleMaximize,
                        WidgetControl::Close => WidgetControlAction::Exit,
                    };
                    return (true, Some(action));
                }
                (true, None)
            }
            (ElementState::Released, _) => (hit.is_some() && !core_press_active, None),
            _ => (hit.is_some(), None),
        }
    }
}

struct NativeApp {
    opts: CliOptions,
    proxy: EventLoopProxy<NativeEvent>,
    // Drop order is load-bearing: `gpu` (wgpu::Surface) must drop before `backdrop`
    // (surface_handle + DesktopWindowTarget) which must drop before `window` (HWND).
    gpu: Option<GpuWindowState>,
    #[cfg(target_os = "windows")]
    backdrop: Option<BackdropCompositor>,
    window: Option<Arc<Window>>,
    host: AnsuzHost,
    demo: Option<DemoState>,
    clipboard: Option<arboard::Clipboard>,
    modifiers: thing_core::input::Modifiers,
    mouse_buttons: u32,
    cursor_logical: Option<(f32, f32)>,
    scale_factor: f64,
    decorated: bool,
    always_on_top: bool,
    widget_chrome: WidgetChromeInteraction,
    last_cursor: Option<winit::window::CursorIcon>,
    ime_allowed: bool,
    last_modal_ime: Option<ImeRequest>,
    modal_ime_composing: bool,
    last_hints: HostHints,
    is_confirming: bool,
    next_wake: Option<Timestamp>,
    gpu_recovery: GpuRecoveryTracker,
    gpu_retry_at: Option<Instant>,
    dirty: bool,
    fatal_error: Option<anyhow::Error>,
}

impl NativeApp {
    fn new(opts: CliOptions, host: AnsuzHost, proxy: EventLoopProxy<NativeEvent>) -> Self {
        let decorated = !opts.widget;
        let always_on_top = opts.always_on_top;
        Self {
            opts,
            proxy,
            gpu: None,
            #[cfg(target_os = "windows")]
            backdrop: None,
            window: None,
            host,
            demo: None,
            clipboard: arboard::Clipboard::new().ok(),
            modifiers: Default::default(),
            mouse_buttons: 0,
            cursor_logical: None,
            scale_factor: 1.0,
            decorated,
            always_on_top,
            widget_chrome: WidgetChromeInteraction::default(),
            last_cursor: None,
            ime_allowed: false,
            last_modal_ime: None,
            modal_ime_composing: false,
            last_hints: HostHints::default(),
            is_confirming: false,
            next_wake: None,
            gpu_recovery: GpuRecoveryTracker::default(),
            gpu_retry_at: None,
            dirty: true,
            fatal_error: None,
        }
    }

    fn transparent(&self) -> bool {
        self.opts.widget || self.opts.acrylic || self.opts.opacity < 1.0
    }

    fn reset_demo_ui_state(&mut self) {
        self.is_confirming = self.host.is_confirming();
        self.next_wake = None;
        self.last_hints = HostHints::default();
        self.mouse_buttons = 0;
        self.widget_chrome.pressed = None;
        if !self.host.has_modal() {
            self.last_modal_ime = None;
            self.modal_ime_composing = false;
        }
        if self.ime_allowed {
            self.ime_allowed = false;
            if let Some(window) = &self.window {
                window.set_ime_allowed(false);
            }
        }
        self.dirty = true;
    }

    fn logical_size(&self, window: &Window) -> (f32, f32) {
        let phys = window.inner_size();
        let s = if self.scale_factor.is_finite() && self.scale_factor > 0.0 {
            self.scale_factor
        } else {
            1.0
        };
        (
            ((phys.width as f64 / s) as f32).max(1.0),
            ((phys.height as f64 / s) as f32).max(1.0),
        )
    }

    fn desired_cursor(&self, size: (f32, f32), hints: HostHints) -> winit::window::CursorIcon {
        if self.opts.widget {
            if let Some(pos) = self.cursor_logical {
                if let Some(dir) = widget_resize_direction(pos, size) {
                    return resize_direction_to_cursor(dir);
                }
                if widget_chrome_hit_test(pos, size).is_some() {
                    return winit::window::CursorIcon::Pointer;
                }
            }
        }
        if self.is_confirming {
            if let Some(pos) = self.cursor_logical {
                if confirm_bar_contains(pos, size) {
                    return winit::window::CursorIcon::Default;
                }
            }
        }
        cursor_shape_to_winit(hints.cursor_shape)
    }

    fn update_cursor(&mut self, window: &Window, hints: HostHints) {
        let size = self.logical_size(window);
        let icon = self.desired_cursor(size, hints);
        if self.last_cursor != Some(icon) {
            self.last_cursor = Some(icon);
            window.set_cursor(icon);
        }
    }

    fn init_session(&mut self) -> Result<()> {
        if self.host.is_demo() {
            let demo_state = demo::install_demo(&mut self.host, &self.opts.fonts)
                .map_err(|e| anyhow::anyhow!(e))?;
            self.demo = Some(demo_state);
        } else {
            demo::register_fonts(&mut self.host, &self.opts.fonts)
                .map_err(|e| anyhow::anyhow!(e))?;
            self.host
                .spawn_all_ws(self.proxy.clone())
                .map_err(|e| anyhow::anyhow!(e))?;
        }
        if self.opts.opacity < 1.0 {
            let mut theme = self.host.theme().clone();
            if let Some(bg) = theme.colors.get_mut("thing.surface") {
                bg.a = crate::commands::ch(
                    ((f32::from(bg.a.get())) * self.opts.opacity)
                        .round()
                        .clamp(0.0, 255.0) as u8,
                );
            }
            self.host.set_theme(theme);
        }
        Ok(())
    }

    fn init_gpu_with_backdrop_fallback(&mut self, window: &Arc<Window>) -> Result<GpuWindowState> {
        let transparent = self.transparent();
        let asset_dir = self.opts.asset_dir.clone();
        #[cfg(target_os = "windows")]
        if let Some(handle) = self.backdrop.as_ref().map(|b| b.surface_handle()) {
            match GpuWindowState::new(window.clone(), transparent, asset_dir.clone(), Some(handle))
            {
                Ok(gpu) => return Ok(gpu),
                Err(err) => {
                    // Release DesktopWindowTarget + surface_handle BEFORE retrying DxgiFromVisual.
                    self.backdrop = None;
                    log::warn!(
                        "wgpu SurfaceHandle initialization failed ({err}); falling back to window_vibrancy::apply_acrylic and standard wgpu surface"
                    );
                    if self.opts.acrylic {
                        if let Err(v_err) =
                            window_vibrancy::apply_acrylic(&**window, Some((22, 24, 36, 170)))
                        {
                            log::warn!("apply_acrylic fallback failed: {v_err}");
                        }
                    }
                }
            }
        }
        GpuWindowState::new(window.clone(), transparent, asset_dir, None)
    }

    fn try_recover_gpu_device(
        &mut self,
        window: &Arc<Window>,
        event_loop: &ActiveEventLoop,
        reason: &str,
    ) -> bool {
        let now = Instant::now();
        // Drop any dead DX12 swapchain/device cleanly before recreating, while keeping
        // `self.backdrop` alive so we never collide on `CreateDesktopWindowTarget`.
        self.gpu = None;

        if !self.gpu_recovery.record_attempt(now) {
            log::error!("GPU device recovery exhausted ({reason})");
            self.fatal_error = Some(anyhow::anyhow!(
                "GPU device recovery exhausted ({reason})"
            ));
            event_loop.exit();
            return false;
        }

        match self.init_gpu_with_backdrop_fallback(window) {
            Ok(new_gpu) => {
                self.gpu = Some(new_gpu);
                self.gpu_retry_at = None;
                log::warn!("recreated GPU device ({reason})");
                true
            }
            Err(err) => {
                log::warn!("GPU device recreate failed ({reason}: {err}); retrying in 1s");
                self.gpu_retry_at = Some(now + GPU_RECOVERY_BACKOFF);
                false
            }
        }
    }
}

impl ApplicationHandler<NativeEvent> for NativeApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() || self.fatal_error.is_some() {
            return;
        }
        let transparent = self.transparent();
        let window_icon = if self.opts.use_ansuz_icon {
            load_ansuz_window_icon()
        } else {
            None
        };
        #[cfg(target_os = "windows")]
        let taskbar_icon = if self.opts.use_ansuz_icon {
            load_ansuz_taskbar_icon()
        } else {
            None
        };
        let level = if self.opts.always_on_top {
            WindowLevel::AlwaysOnTop
        } else if self.opts.always_on_bottom {
            WindowLevel::AlwaysOnBottom
        } else {
            WindowLevel::Normal
        };

        let mut attrs = WindowAttributes::default()
            .with_title(self.opts.title.clone())
            .with_inner_size(LogicalSize::new(self.opts.width, self.opts.height))
            .with_decorations(self.decorated)
            .with_transparent(transparent)
            .with_window_level(level)
            .with_window_icon(window_icon);

        if let (Some(x), Some(y)) = (self.opts.x, self.opts.y) {
            attrs = attrs.with_position(LogicalPosition::new(x, y));
        }

        #[cfg(target_os = "windows")]
        {
            attrs = attrs
                .with_visible(false)
                .with_taskbar_icon(taskbar_icon)
                .with_skip_taskbar(self.opts.skip_taskbar)
                .with_no_redirection_bitmap(transparent);
        }

        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(err) => {
                log::error!("failed to create window: {err}");
                self.fatal_error = Some(anyhow::anyhow!("failed to create window: {err}"));
                event_loop.exit();
                return;
            }
        };
        // Store the window before attaching BackdropCompositor / GpuWindowState so error exits
        // and panic unwinds always follow NativeApp's `gpu -> backdrop -> window` field drop order.
        self.window = Some(Arc::clone(&window));

        #[cfg(target_os = "windows")]
        let hwnd_raw = window.window_handle().ok().and_then(|wh| match wh.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get() as *mut std::ffi::c_void),
            _ => None,
        });

        #[cfg(target_os = "windows")]
        if let Some(raw) = hwnd_raw {
            if let Some(ref app_id) = self.opts.app_id {
                win_shell::apply_window_app_user_model_properties(
                    raw,
                    app_id,
                    &self.opts.title,
                    self.opts.use_ansuz_icon,
                );
            }
            if self.opts.use_ansuz_icon {
                win_shell::apply_window_and_class_icons(raw);
            }
        } else if self.opts.app_id.is_some() || self.opts.use_ansuz_icon {
            log::warn!("missing Win32 HWND; skipping AppUserModelID and class icon setup");
        }

        #[cfg(target_os = "windows")]
        if self.opts.acrylic {
            match hwnd_raw
                .ok_or_else(|| anyhow::anyhow!("missing Win32 HWND"))
                .and_then(BackdropCompositor::new)
            {
                Ok(bc) => {
                    self.backdrop = Some(bc);
                }
                Err(err) => {
                    log::warn!(
                        "per-panel Composition backdrop unsupported or failed ({err}); falling back to window_vibrancy::apply_acrylic"
                    );
                    if let Err(v_err) =
                        window_vibrancy::apply_acrylic(&*window, Some((22, 24, 36, 170)))
                    {
                        log::warn!("apply_acrylic unsupported or failed (falling back): {v_err}");
                    }
                }
            }
        }

        self.scale_factor = window.scale_factor();
        match self.init_gpu_with_backdrop_fallback(&window) {
            Ok(gpu) => {
                self.gpu = Some(gpu);
            }
            Err(err) => {
                log::error!("failed to initialize GPU renderer: {err}");
                self.gpu = None;
                #[cfg(target_os = "windows")]
                {
                    self.backdrop = None;
                }
                self.window = None;
                self.dirty = false;
                self.fatal_error = Some(err.context("initialize GPU renderer"));
                event_loop.exit();
                return;
            }
        }

        if let Err(err) = self.init_session() {
            log::error!("failed to initialize host session: {err}");
            self.gpu = None;
            #[cfg(target_os = "windows")]
            {
                self.backdrop = None;
            }
            self.window = None;
            self.dirty = false;
            self.fatal_error = Some(err.context("initialize host session"));
            event_loop.exit();
            return;
        }

        #[cfg(target_os = "windows")]
        window.set_visible(true);

        self.dirty = true;
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: NativeEvent) {
        if let NativeEventKind::WsDisconnected(ref reason) = event.kind {
            log::info!("WS conn {} disconnected: {reason}", event.conn_id);
        }
        let effect = self.host.on_ws_event(event.conn_id, event.kind);
        if effect.dirty {
            self.dirty = true;
        }
        if effect.closed_modal {
            self.last_modal_ime = None;
            self.modal_ime_composing = false;
        }
        self.is_confirming = self.host.is_confirming();
        if effect.cleared_ime {
            self.last_hints = self.host.host_hints(self.cursor_logical);
            if self.ime_allowed {
                self.ime_allowed = false;
                if let Some(window) = &self.window {
                    window.set_ime_allowed(false);
                }
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(window) = self.window.clone() else {
            return;
        };

        match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                if size.width == 0 || size.height == 0 {
                    return;
                }
                if let Some(gpu) = &mut self.gpu {
                    gpu.resize(size.width, size.height);
                }
                self.dirty = true;
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale_factor = scale_factor;
                let phys = window.inner_size();
                if phys.width > 0 && phys.height > 0 {
                    if let Some(gpu) = &mut self.gpu {
                        gpu.resize(phys.width, phys.height);
                        gpu.reconfigure();
                    }
                    self.dirty = true;
                }
            }
            WindowEvent::Focused(focused) => {
                if !focused {
                    self.modal_ime_composing = false;
                    self.mouse_buttons = 0;
                }
                apply_focus_change(
                    focused,
                    self.opts.widget,
                    &mut self.widget_chrome,
                    &mut self.host,
                    &mut self.dirty,
                );
            }
            WindowEvent::ModifiersChanged(mods) => {
                self.modifiers = translate_modifiers(mods.state());
            }
            WindowEvent::CursorLeft { .. } => {
                apply_cursor_left(
                    self.opts.widget,
                    &mut self.mouse_buttons,
                    &mut self.widget_chrome,
                    &mut self.host,
                    &mut self.dirty,
                );
            }
            WindowEvent::CursorMoved { position, .. } => {
                let logical = physical_to_logical(position, self.scale_factor);
                let size = self.logical_size(&window);
                let hints = apply_cursor_move(
                    logical,
                    size,
                    self.opts.widget,
                    self.mouse_buttons,
                    self.modifiers,
                    &mut self.cursor_logical,
                    &mut self.widget_chrome,
                    &mut self.last_hints,
                    &mut self.host,
                    &mut self.dirty,
                );
                self.update_cursor(&window, hints);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                update_mouse_buttons(&mut self.mouse_buttons, state, button);
                let pos = self.cursor_logical.unwrap_or((0.0, 0.0));
                let size = self.logical_size(&window);
                match apply_mouse_input(
                    pos,
                    size,
                    state,
                    button,
                    self.opts.widget,
                    self.is_confirming,
                    self.modifiers,
                    &mut self.always_on_top,
                    &mut self.widget_chrome,
                    &mut self.host,
                    &mut self.dirty,
                ) {
                    MouseOutcome::None => {}
                    MouseOutcome::DragResize(dir) => {
                        let _ = window.drag_resize_window(dir);
                    }
                    MouseOutcome::DragWindow => {
                        let _ = window.drag_window();
                    }
                    MouseOutcome::WidgetAction(action) => match action {
                        WidgetControlAction::SetAlwaysOnTop(pinned) => {
                            let level = if pinned {
                                WindowLevel::AlwaysOnTop
                            } else if self.opts.always_on_bottom {
                                WindowLevel::AlwaysOnBottom
                            } else {
                                WindowLevel::Normal
                            };
                            window.set_window_level(level);
                        }
                        WidgetControlAction::Minimize => {
                            window.set_minimized(true);
                        }
                        WidgetControlAction::ToggleMaximize => {
                            window.set_maximized(!window.is_maximized());
                        }
                        WidgetControlAction::Exit => {
                            event_loop.exit();
                        }
                    },
                }
                if !self.host.has_modal() {
                    self.last_modal_ime = None;
                    self.modal_ime_composing = false;
                }
                self.is_confirming = self.host.is_confirming();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let pos = self.cursor_logical.unwrap_or((0.0, 0.0));
                let size = self.logical_size(&window);
                let scale = self.scale_factor;
                let mods = self.modifiers;
                if self
                    .host
                    .on_wheel(pos, size, |local| translate_wheel(local, delta, scale, mods))
                {
                    self.dirty = true;
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed
                    && !event.repeat
                    && event.logical_key == WinitKey::Named(NamedKey::Escape)
                    && !self.modifiers.ctrl
                    && !self.modifiers.alt
                    && !self.modifiers.meta
                    && self.host.can_escape_close_modal(
                        self.modal_ime_composing,
                        self.last_modal_ime.as_ref(),
                    )
                {
                    self.host.close_modal();
                    self.last_modal_ime = None;
                    self.modal_ime_composing = false;
                    self.is_confirming = self.host.is_confirming();
                    self.dirty = true;
                    return;
                }
                let tr = translate_key(
                    KeyInput::from(&event),
                    self.modifiers,
                    self.is_confirming,
                );
                match tr.host_action {
                    Some(HostAction::Exit) => {
                        event_loop.exit();
                        return;
                    }
                    Some(HostAction::ToggleDecorations) => {
                        self.decorated = !self.decorated;
                        window.set_decorations(self.decorated);
                    }
                    Some(HostAction::ToggleAlwaysOnTop) => {
                        self.always_on_top = !self.always_on_top;
                        let level = if self.always_on_top {
                            WindowLevel::AlwaysOnTop
                        } else if self.opts.always_on_bottom {
                            WindowLevel::AlwaysOnBottom
                        } else {
                            WindowLevel::Normal
                        };
                        window.set_window_level(level);
                        self.dirty = true;
                    }
                    Some(HostAction::ReconnectOrReset) => {
                        if self.host.is_demo() {
                            self.host.reset_demo();
                            self.reset_demo_ui_state();
                            if let Ok(demo_state) = demo::install_demo_surfaces(&mut self.host) {
                                self.demo = Some(demo_state);
                            }
                        } else {
                            self.host.request_reconnect_all();
                        }
                    }
                    Some(HostAction::Paste) => {
                        if let Some(cb) = &mut self.clipboard {
                            if let Ok(text) = cb.get_text() {
                                if !text.is_empty()
                                    && self.host.push_input_to_focus(InputEvent::Text(text))
                                {
                                    self.dirty = true;
                                }
                            }
                        }
                    }
                    Some(HostAction::ConfirmAccept) => {
                        if self.host.confirm(true, now_ms()) {
                            self.dirty = true;
                        }
                    }
                    Some(HostAction::ConfirmCancel) => {
                        if self.host.confirm(false, now_ms()) {
                            self.dirty = true;
                        }
                    }
                    Some(HostAction::FocusNextTile) => {
                        if self.host.cycle_focus(false) {
                            self.dirty = true;
                        }
                    }
                    Some(HostAction::FocusPrevTile) => {
                        if self.host.cycle_focus(true) {
                            self.dirty = true;
                        }
                    }
                    None => {
                        if !tr.events.is_empty() && self.host.push_inputs_to_focus(tr.events) {
                            self.dirty = true;
                        }
                    }
                }
            }
            WindowEvent::Ime(ime) => {
                match &ime {
                    winit::event::Ime::Preedit(text, _) => {
                        self.modal_ime_composing = self.host.has_modal() && !text.is_empty();
                    }
                    winit::event::Ime::Commit(_) | winit::event::Ime::Disabled => {
                        self.modal_ime_composing = false;
                    }
                    winit::event::Ime::Enabled => {}
                }
                if let Some(ev) = translate_ime(ime) {
                    if self.host.push_input_to_focus(ev) {
                        self.dirty = true;
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                let phys = window.inner_size();
                if phys.width == 0 || phys.height == 0 {
                    return;
                }
                if self.gpu.is_none() {
                    let now = Instant::now();
                    if let Some(retry_at) = self.gpu_retry_at {
                        if now < retry_at {
                            return;
                        }
                        self.gpu_retry_at = None;
                    }
                    if !self.try_recover_gpu_device(&window, event_loop, "scheduled retry") {
                        return;
                    }
                }
                let (lw, lh) = self.logical_size(&window);
                let scale = if self.scale_factor.is_finite() && self.scale_factor > 0.0 {
                    self.scale_factor as f32
                } else {
                    1.0
                };
                let chrome_state = WidgetChromeState {
                    pinned: self.always_on_top,
                    maximized: window.is_maximized(),
                    hovered: self.widget_chrome.hovered,
                };
                let mut frame = match self.host.frame_with_chrome(
                    now_ms(),
                    lw,
                    lh,
                    scale,
                    self.opts.widget,
                    chrome_state,
                ) {
                    Ok(f) => f,
                    Err(err) => {
                        log::error!("Core::frame error: {err}");
                        self.next_wake = None;
                        return;
                    }
                };
                if let Some(demo) = &mut self.demo {
                    if !frame.outbound_frames.is_empty() {
                        demo.process_outbound(&mut self.host, &frame.outbound_frames);
                        if let Ok(updated) = self.host.frame_with_chrome(
                            now_ms(),
                            lw,
                            lh,
                            scale,
                            self.opts.widget,
                            chrome_state,
                        ) {
                            frame = merge_demo_followup(frame, updated);
                        }
                    }
                }

                self.last_hints = self.host.host_hints(self.cursor_logical);
                self.is_confirming = frame.confirming.is_some();
                self.next_wake = frame.next_wake;
                self.last_modal_ime = if self.host.has_modal() {
                    frame.ime.clone()
                } else {
                    None
                };
                self.modal_ime_composing = self.host.has_modal()
                    && frame
                        .ime
                        .as_ref()
                        .is_some_and(|i| i.window.composition.is_some());
                self.update_cursor(&window, self.last_hints);

                let wants_ime = frame.ime.is_some();
                if wants_ime != self.ime_allowed {
                    self.ime_allowed = wants_ime;
                    window.set_ime_allowed(wants_ime);
                }
                if let Some(ime) = &frame.ime {
                    window.set_ime_cursor_area(
                        LogicalPosition::new(ime.caret.x, ime.caret.y),
                        LogicalSize::new(ime.caret.w.max(1.0), ime.caret.h.max(1.0)),
                    );
                }

                if let Some(text) = frame.clipboard {
                    if let Some(cb) = &mut self.clipboard {
                        let _ = cb.set_text(text);
                    }
                }

                if self.host.handle_effects(&frame.effects) {
                    self.is_confirming = self.host.is_confirming();
                    self.dirty = true;
                }

                #[cfg(target_os = "windows")]
                if let Some(backdrop) = &mut self.backdrop {
                    backdrop.sync_panels(&frame.backdrop_panels);
                }

                let ir = &frame.ir;
                let outcome = self.gpu.as_mut().map(|gpu| {
                    self.host.with_measure_mut(|measure, theme| {
                        gpu.render_frame(measure, theme, ir, scale, None)
                    })
                });
                match outcome {
                    Some(
                        SurfaceFrameOutcome::Presented
                        | SurfaceFrameOutcome::Skipped
                        | SurfaceFrameOutcome::Suboptimal,
                    )
                    | None => {}
                    Some(SurfaceFrameOutcome::Reconfigure) => {
                        if let Some(gpu) = &mut self.gpu {
                            gpu.reconfigure();
                        }
                        window.request_redraw();
                    }
                    Some(SurfaceFrameOutcome::RecreateDevice(reason)) => {
                        if self.try_recover_gpu_device(&window, event_loop, &reason) {
                            self.dirty = true;
                            window.request_redraw();
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now_mono = Instant::now();
        let (request_redraw, wait_until) = plan_control_flow(
            now_ms(),
            now_mono,
            &mut self.next_wake,
            &mut self.gpu_retry_at,
            &mut self.dirty,
        );
        if request_redraw {
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
        match wait_until {
            Some(dur) => {
                event_loop.set_control_flow(ControlFlow::WaitUntil(now_mono + dur));
            }
            None => {
                event_loop.set_control_flow(ControlFlow::Wait);
            }
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        #[cfg(target_os = "windows")]
        if self.opts.app_id.is_some()
            && let Some(window) = &self.window
            && let Ok(wh) = window.window_handle()
            && let RawWindowHandle::Win32(h) = wh.as_raw()
        {
            win_shell::clear_window_app_user_model_properties(
                h.hwnd.get() as *mut std::ffi::c_void,
            );
        }
        self.gpu = None;
        #[cfg(target_os = "windows")]
        {
            self.backdrop = None;
        }
        self.clipboard = None;
        self.host.shutdown_all_ws();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use thing_core::input::HostHints;

    #[test]
    fn control_flow_clears_past_next_wake_without_zero_ms_spin() {
        let mut wake = Some(Timestamp(1000));
        let mut gpu_retry = None;
        let mut dirty = false;
        let mono = Instant::now();
        // Expired wake triggers one redraw, clears next_wake, and returns Wait (None).
        let (redraw, wait) = plan_control_flow(1050, mono, &mut wake, &mut gpu_retry, &mut dirty);
        assert!(redraw);
        assert!(wait.is_none());
        assert!(wake.is_none());
        assert!(!dirty);

        // Next idle iteration with no redraw stays in Wait.
        let (redraw2, wait2) = plan_control_flow(1050, mono, &mut wake, &mut gpu_retry, &mut dirty);
        assert!(!redraw2);
        assert!(wait2.is_none());

        // Future wake preserves WaitUntil >= 1ms.
        let mut future_wake = Some(Timestamp(2000));
        let (redraw3, wait3) =
            plan_control_flow(1500, mono, &mut future_wake, &mut gpu_retry, &mut dirty);
        assert!(!redraw3);
        assert_eq!(wait3, Some(Duration::from_millis(500)));
        assert_eq!(future_wake, Some(Timestamp(2000)));
    }

    #[test]
    fn control_flow_wakes_on_gpu_retry_at() {
        let t0 = Instant::now();
        let mut next_wake = Some(Timestamp(5000));
        let mut gpu_retry = Some(t0 + Duration::from_millis(800));
        let mut dirty = false;

        let (redraw, wait) = plan_control_flow(1200, t0, &mut next_wake, &mut gpu_retry, &mut dirty);
        assert!(!redraw);
        assert_eq!(wait, Some(Duration::from_millis(800)));
        assert!(gpu_retry.is_some());

        let (redraw2, wait2) = plan_control_flow(
            2000,
            t0 + Duration::from_millis(800),
            &mut next_wake,
            &mut gpu_retry,
            &mut dirty,
        );
        assert!(redraw2);
        assert!(gpu_retry.is_none());
        assert_eq!(wait2, Some(Duration::from_millis(3000)));
        assert!(!dirty);
    }

    #[test]
    fn gpu_recovery_tracker_allows_strictly_five_attempts_and_rejects_sixth() {
        let mut tracker = GpuRecoveryTracker::default();
        let t0 = Instant::now();
        let mut calls = 0usize;

        for i in 0..5 {
            let res = tracker.attempt(t0 + Duration::from_secs(i), || -> Result<(), &'static str> {
                calls += 1;
                if i % 2 == 0 {
                    Err("device lost")
                } else {
                    Ok(())
                }
            });
            assert!(
                !matches!(res, RecoveryOutcome::Exhausted),
                "attempt {i} within budget must execute"
            );
        }
        assert_eq!(calls, 5, "strictly 5 recreate attempts must be invoked");

        // 6th attempt within the 60s window must fail closed BEFORE invoking creator closure.
        let sixth = tracker.attempt(t0 + Duration::from_secs(5), || -> Result<(), &'static str> {
            calls += 1;
            Ok(())
        });
        assert!(matches!(sixth, RecoveryOutcome::Exhausted));
        assert_eq!(calls, 5, "6th attempt must be rejected before recreate");

        // At exact 60s boundary (<= window), oldest attempt is still active -> still rejected.
        let boundary = tracker.attempt(t0 + Duration::from_secs(60), || -> Result<(), &'static str> {
            calls += 1;
            Ok(())
        });
        assert!(matches!(boundary, RecoveryOutcome::Exhausted));
        assert_eq!(calls, 5);

        // Once the oldest attempt expires (> 60s), recovery is allowed again.
        let after_window = tracker.attempt(
            t0 + Duration::from_secs(60) + Duration::from_millis(1),
            || -> Result<(), &'static str> {
                calls += 1;
                Ok(())
            },
        );
        assert!(matches!(after_window, RecoveryOutcome::Recovered(())));
        assert_eq!(calls, 6);
    }

    #[test]
    fn ansuz_icon_png_and_ico_window_icon_decode_cleanly() {
        let (rgba, width, height) =
            decode_rgba_png(ANSUZ_ICON_PNG).expect("decode embedded Ansuz 256x256 PNG");
        assert_eq!(width, 256);
        assert_eq!(height, 256);
        assert_eq!(rgba.len(), 256 * 256 * 4);
        assert_eq!(rgba[3], 0, "corner (0,0) must remain transparent");

        let center = (128 * 256 + 128) * 4;
        let r = rgba[center];
        let g = rgba[center + 1];
        let b = rgba[center + 2];
        let a = rgba[center + 3];
        assert_eq!(a, 255, "center (128,128) must be opaque");
        assert!(
            r.max(g).max(b) > 80,
            "center pixel ({r},{g},{b},{a}) must not be dark/blank"
        );
        assert!(load_ansuz_taskbar_icon().is_some());

        let ico_32 = extract_ico_png_frame(ANSUZ_ICON_ICO, 32, 32)
            .expect("32x32 PNG frame inside ansuz.ico");
        let (rgba32, w32, h32) = decode_rgba_png(ico_32).expect("decode 32x32 icon PNG");
        assert_eq!((w32, h32), (32, 32));
        assert_eq!(rgba32.len(), 32 * 32 * 4);
        assert_eq!(rgba32[3], 0, "32x32 corner (0,0) must remain transparent");
        let c32 = (16 * 32 + 16) * 4;
        assert_eq!(rgba32[c32 + 3], 255, "32x32 center must be opaque");
        assert!(load_ansuz_window_icon().is_some());
    }

    #[test]
    fn merge_demo_followup_preserves_first_frame_clipboard_and_effects() {
        use thing_core::render::RenderIr;

        let first = NativeFrame {
            ir: RenderIr::default(),
            backdrop_panels: Vec::new(),
            diagnostics: Vec::new(),
            next_wake: None,
            outbound_frames: Vec::new(),
            effects: vec![(
                1,
                thing_core::command::HostEffect::OpenSurface {
                    key: "thing:surface:ygg.demo.one".into(),
                },
            )],
            ime: None,
            clipboard: Some("copied-token".into()),
            hints: HostHints::default(),
            confirming: None,
            show_host_header: false,
        };
        let second = NativeFrame {
            ir: RenderIr::default(),
            backdrop_panels: Vec::new(),
            diagnostics: Vec::new(),
            next_wake: Some(Timestamp(5000)),
            outbound_frames: Vec::new(),
            effects: vec![(
                1,
                thing_core::command::HostEffect::OpenSurface {
                    key: "thing:surface:ygg.demo.two".into(),
                },
            )],
            ime: None,
            clipboard: None,
            hints: HostHints::default(),
            confirming: None,
            show_host_header: false,
        };
        let merged = merge_demo_followup(first, second);
        assert_eq!(merged.clipboard.as_deref(), Some("copied-token"));
        assert_eq!(merged.effects.len(), 2);
        assert_eq!(merged.next_wake, Some(Timestamp(5000)));
    }

    #[test]
    fn widget_chrome_click_intercepts_and_dispatches_all_four_controls() {
        use crate::commands::widget_chrome_buttons;

        let buttons = widget_chrome_buttons(1280.0, 760.0).unwrap();
        let center = |idx: usize| {
            let r = buttons[idx].rect;
            (r.x + r.w * 0.5, r.y + r.h * 0.5)
        };

        let mut chrome = WidgetChromeInteraction::default();
        let mut pinned = false;

        // Hover over Pin
        let (changed, hovered) = chrome.on_pointer_move(center(0), (1280.0, 760.0));
        assert!(changed);
        assert_eq!(hovered, Some(WidgetControl::Pin));

        // Press & release Pin toggles always_on_top and swallows both events.
        let (intercept_down, act_down) = chrome.on_mouse_input(
            center(0),
            (1280.0, 760.0),
            ElementState::Pressed,
            MouseButton::Left,
            &mut pinned,
            false,
        );
        assert!(intercept_down);
        assert_eq!(act_down, None);
        let (intercept_up, act_up) = chrome.on_mouse_input(
            center(0),
            (1280.0, 760.0),
            ElementState::Released,
            MouseButton::Left,
            &mut pinned,
            false,
        );
        assert!(intercept_up);
        assert_eq!(act_up, Some(WidgetControlAction::SetAlwaysOnTop(true)));
        assert!(pinned);

        // Minimize, Maximize, Close dispatch expected actions.
        for (idx, expected) in [
            (1, WidgetControlAction::Minimize),
            (2, WidgetControlAction::ToggleMaximize),
            (3, WidgetControlAction::Exit),
        ] {
            let (d, _) = chrome.on_mouse_input(
                center(idx),
                (1280.0, 760.0),
                ElementState::Pressed,
                MouseButton::Left,
                &mut pinned,
                false,
            );
            assert!(d);
            let (u, act) = chrome.on_mouse_input(
                center(idx),
                (1280.0, 760.0),
                ElementState::Released,
                MouseButton::Left,
                &mut pinned,
                false,
            );
            assert!(u);
            assert_eq!(act, Some(expected));
        }

        // Pressing Pin then releasing outside swallows Release without firing action.
        let (d, _) = chrome.on_mouse_input(
            center(0),
            (1280.0, 760.0),
            ElementState::Pressed,
            MouseButton::Left,
            &mut pinned,
            false,
        );
        assert!(d);
        let (u, act) = chrome.on_mouse_input(
            (400.0, 400.0),
            (1280.0, 760.0),
            ElementState::Released,
            MouseButton::Left,
            &mut pinned,
            false,
        );
        assert!(u);
        assert_eq!(act, None);
        assert!(pinned);

        // Clicking outside chrome does not intercept.
        let (outside, act) = chrome.on_mouse_input(
            (400.0, 400.0),
            (1280.0, 760.0),
            ElementState::Pressed,
            MouseButton::Left,
            &mut pinned,
            false,
        );
        assert!(!outside);
        assert_eq!(act, None);
    }

    fn mount_slider_and_button_host() -> AnsuzHost {
        use thing_contract::{
            BoxNode, ButtonNode, CommandDecl, DatabaseEntry, EMPTY_PAYLOAD_SCHEMA, Node, Role,
            Segment, SliderNode, SurfaceDocument, Version, wire,
        };
        use thing_testkit::{build, store};

        let mut host =
            AnsuzHost::new_single_url("renderer.native", 15_000, "ws://127.0.0.1:1/ws".into())
                .unwrap();
        host.register_font(
            include_bytes!("../../../Resources/Fonts/UbuntuSans[wdth,wght].ttf").to_vec(),
            400.0,
            100.0,
            0.0,
        )
        .unwrap();
        host.on_ws_event(1, NativeEventKind::WsConnected);

        let doc = SurfaceDocument {
            provider_id: String::from("ygg.dash"),
            label: Segment::try_new("test").unwrap(),
            version: Version::try_new(1).unwrap(),
            title: "Test".into(),
            commands: vec![
                CommandDecl {
                    id: String::from("set"),
                    payload_schema: String::from(EMPTY_PAYLOAD_SCHEMA),
                    captures: vec![],
                    confirm: None,
                },
                CommandDecl {
                    id: String::from("run"),
                    payload_schema: String::from(EMPTY_PAYLOAD_SCHEMA),
                    captures: vec![],
                    confirm: Some("Confirm?".into()),
                },
            ],
            root: Node::Box(BoxNode {
                common: build::common(&build::nid("root")),
                style: build::style(),
                paint: build::plain_paint(),
                role: Role::Region,
                children: vec![
                    Node::Slider(SliderNode {
                        common: build::common(&build::nid("sl")),
                        value: build::val_f64(0.0),
                        min: build::fin(0.0),
                        max: build::fin(100.0),
                        step: build::non_neg(1.0),
                        commit: build::command("set"),
                        on_scrub: None,
                    }),
                    Node::Button(ButtonNode {
                        common: build::common(&build::nid("go")),
                        content: vec![build::text("go-label", "Go")],
                        on_activate: build::command("run"),
                        enabled: build::lit_bool(true),
                        active: None,
                        tooltip_node: None,
                        arg: None,
                    }),
                ],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            shortcuts: vec![],
            styles: None,
        };
        let (key, payload) = wire::encode_surface(&doc).unwrap();
        let admit = thing_contract::wire::ws::encode(&thing_contract::wire::ws::Frame::AdmitContract {
            provider_id: "ygg.dash".into(),
            schema_name: SurfaceDocument::SCHEMA_NAME.into(),
            record_key: key.clone(),
            stored_at: store::PINNED_CLOCK.into(),
            payload,
        })
        .unwrap();
        let mount = thing_contract::wire::ws::encode(&thing_contract::wire::ws::Frame::MountSurface {
            provider_id: "ygg.dash".into(),
            surface_key: key,
        })
        .unwrap();
        host.apply_ws_frame(&admit).unwrap();
        host.apply_ws_frame(&mount).unwrap();
        host.frame(100, 1280.0, 760.0, 1.0).unwrap();
        host
    }

    #[test]
    fn idle_cursor_move_skips_redraw_while_chrome_hover_and_active_drag_mark_dirty() {
        use crate::commands::widget_chrome_buttons;
        use thing_core::input::PointerButton;

        let buttons = widget_chrome_buttons(1280.0, 760.0).unwrap();
        let pin_center = (
            buttons[0].rect.x + buttons[0].rect.w * 0.5,
            buttons[0].rect.y + buttons[0].rect.h * 0.5,
        );
        let pin_edge = (
            buttons[0].rect.x + 1.0,
            buttons[0].rect.y + 1.0,
        );

        let mut host = mount_slider_and_button_host();
        let mut cursor_logical = None;
        let mut chrome = WidgetChromeInteraction::default();
        let mut last_hints = HostHints::default();
        let mut dirty = false;
        let mods = thing_core::input::Modifiers::default();

        // Uncaptured move over card: updates cursor_logical, marks dirty, and queues PointerMove.
        apply_cursor_move(
            (300.0, 300.0),
            (1280.0, 760.0),
            true,
            0,
            mods,
            &mut cursor_logical,
            &mut chrome,
            &mut last_hints,
            &mut host,
            &mut dirty,
        );
        assert_eq!(cursor_logical, Some((300.0, 300.0)));
        assert!(dirty);
        assert_eq!(
            host.providers()[0].cards[0].pending_events(),
            &[InputEvent::PointerMove {
                at: (300.0, 300.0),
                buttons: 0,
                modifiers: mods,
            }]
        );
        host.frame(105, 1280.0, 760.0, 1.0).unwrap();

        // Idle move into widget chrome button: hover transition marks dirty and emits CursorLeft to card.
        dirty = false;
        apply_cursor_move(
            pin_center,
            (1280.0, 760.0),
            true,
            0,
            mods,
            &mut cursor_logical,
            &mut chrome,
            &mut last_hints,
            &mut host,
            &mut dirty,
        );
        assert!(dirty);
        assert_eq!(
            host.providers()[0].cards[0].pending_events(),
            &[InputEvent::CursorLeft]
        );
        host.frame(106, 1280.0, 760.0, 1.0).unwrap();

        // Idle move within the SAME chrome button: hover unchanged, does NOT mark dirty.
        dirty = false;
        apply_cursor_move(
            pin_edge,
            (1280.0, 760.0),
            true,
            0,
            mods,
            &mut cursor_logical,
            &mut chrome,
            &mut last_hints,
            &mut host,
            &mut dirty,
        );
        assert!(!dirty);
        assert!(host.providers()[0].cards[0].pending_events().is_empty());

        // Leaving chrome button back onto card: hover transition marks dirty and emits PointerMove.
        apply_cursor_move(
            (400.0, 400.0),
            (1280.0, 760.0),
            true,
            0,
            mods,
            &mut cursor_logical,
            &mut chrome,
            &mut last_hints,
            &mut host,
            &mut dirty,
        );
        assert!(dirty);
        assert_eq!(
            host.providers()[0].cards[0].pending_events(),
            &[InputEvent::PointerMove {
                at: (400.0, 400.0),
                buttons: 0,
                modifiers: mods,
            }]
        );
        host.frame(107, 1280.0, 760.0, 1.0).unwrap();

        // Start a real Core press on the slider at (40, 10) and drain it into Core.
        assert!(host.on_pointer_down((40.0, 10.0), (1280.0, 760.0), PointerButton::Primary, mods));
        host.frame(110, 1280.0, 760.0, 1.0).unwrap();
        assert!(host.has_active_press());

        // Active primary-button drag: marks dirty and pushes PointerMove with buttons=1.
        dirty = false;
        apply_cursor_move(
            (410.0, 410.0),
            (1280.0, 760.0),
            true,
            1,
            mods,
            &mut cursor_logical,
            &mut chrome,
            &mut last_hints,
            &mut host,
            &mut dirty,
        );
        assert!(dirty);
        assert_eq!(
            host.providers()[0].cards[0].pending_events(),
            &[InputEvent::PointerMove { at: (410.0, 410.0), buttons: 1, modifiers: mods }]
        );

        // Active drag crossing over chrome still forwards real coordinates (never rewritten to (-1, -1)).
        dirty = false;
        apply_cursor_move(
            pin_center,
            (1280.0, 760.0),
            true,
            1,
            mods,
            &mut cursor_logical,
            &mut chrome,
            &mut last_hints,
            &mut host,
            &mut dirty,
        );
        assert!(dirty);
        assert_eq!(
            host.providers()[0].cards[0].pending_events(),
            &[InputEvent::PointerMove { at: pin_center, buttons: 1, modifiers: mods }]
        );
    }

    #[test]
    fn content_press_released_over_widget_chrome_or_confirm_bar_never_strands_core() {
        use crate::commands::widget_chrome_buttons;

        let buttons = widget_chrome_buttons(1280.0, 760.0).unwrap();
        let pin_center = (
            buttons[0].rect.x + buttons[0].rect.w * 0.5,
            buttons[0].rect.y + buttons[0].rect.h * 0.5,
        );

        let mut host = mount_slider_and_button_host();
        let mut chrome = WidgetChromeInteraction::default();
        let mut always_on_top = false;
        let mut dirty = false;
        let mods = thing_core::input::Modifiers::default();

        // (a) Content press on slider -> frame -> drag onto widget chrome -> release.
        // Release must NOT be swallowed by widget_chrome; PointerUp reaches Core and clears press.
        let out_down = apply_mouse_input(
            (40.0, 10.0),
            (1280.0, 760.0),
            ElementState::Pressed,
            MouseButton::Left,
            true,
            false,
            mods,
            &mut always_on_top,
            &mut chrome,
            &mut host,
            &mut dirty,
        );
        assert_eq!(out_down, MouseOutcome::None);
        host.frame(110, 1280.0, 760.0, 1.0).unwrap();
        assert!(host.has_active_press(), "slider press must be active in Core");

        dirty = false;
        let out_up = apply_mouse_input(
            pin_center,
            (1280.0, 760.0),
            ElementState::Released,
            MouseButton::Left,
            true,
            false,
            mods,
            &mut always_on_top,
            &mut chrome,
            &mut host,
            &mut dirty,
        );
        assert_eq!(out_up, MouseOutcome::None);
        assert!(!always_on_top, "releasing content drag over Pin must not toggle Pin");
        assert!(dirty, "release over chrome during active Core press must mark dirty");
        assert!(!host.has_active_press());
        let f_commit = host.frame(120, 1280.0, 760.0, 1.0).unwrap();
        assert!(!host.has_active_press(), "Core must not remain stranded after release");
        assert_eq!(f_commit.outbound_frames.len(), 1, "slider drag must commit on release");

        // (b) Content press on slider -> frame -> drag onto confirm bar -> release.
        // Confirm bar must NOT swallow release when Core has an active press.
        let mut host = mount_slider_and_button_host();
        let _ = apply_mouse_input(
            (40.0, 10.0),
            (1280.0, 760.0),
            ElementState::Pressed,
            MouseButton::Left,
            false,
            true,
            mods,
            &mut always_on_top,
            &mut chrome,
            &mut host,
            &mut dirty,
        );
        host.frame(130, 1280.0, 760.0, 1.0).unwrap();
        assert!(host.has_active_press());

        let confirm_pos = (640.0, 745.0);
        assert!(confirm_bar_contains(confirm_pos, (1280.0, 760.0)));
        dirty = false;
        let out_confirm_up = apply_mouse_input(
            confirm_pos,
            (1280.0, 760.0),
            ElementState::Released,
            MouseButton::Left,
            false,
            true,
            mods,
            &mut always_on_top,
            &mut chrome,
            &mut host,
            &mut dirty,
        );
        assert_eq!(out_confirm_up, MouseOutcome::None);
        assert!(dirty, "release over confirm bar during active Core press must mark dirty");
        assert!(!host.has_active_press());
        let f_confirm_commit = host.frame(140, 1280.0, 760.0, 1.0).unwrap();
        assert!(!host.has_active_press());
        assert_eq!(f_confirm_commit.outbound_frames.len(), 1);
    }

    #[test]
    fn widget_chrome_press_clears_on_cursor_left_focus_loss_and_content_press() {
        use crate::commands::widget_chrome_buttons;
        use thing_core::input::PointerButton;

        let buttons = widget_chrome_buttons(1280.0, 760.0).unwrap();
        let close_center = (
            buttons[3].rect.x + buttons[3].rect.w * 0.5,
            buttons[3].rect.y + buttons[3].rect.h * 0.5,
        );
        let viewport = (1280.0, 760.0);
        let mods = thing_core::input::Modifiers::default();

        // 1. Hover + press Close chrome button, then CursorLeft must clear BOTH hovered and pressed.
        let mut host = mount_slider_and_button_host();
        let mut cursor_logical = None;
        let mut chrome = WidgetChromeInteraction::default();
        let mut last_hints = HostHints::default();
        let mut always_on_top = false;
        let mut dirty = false;

        apply_cursor_move(
            close_center,
            viewport,
            true,
            0,
            mods,
            &mut cursor_logical,
            &mut chrome,
            &mut last_hints,
            &mut host,
            &mut dirty,
        );
        assert_eq!(chrome.hovered, Some(WidgetControl::Close));

        let out_down = apply_mouse_input(
            close_center,
            viewport,
            ElementState::Pressed,
            MouseButton::Left,
            true,
            false,
            mods,
            &mut always_on_top,
            &mut chrome,
            &mut host,
            &mut dirty,
        );
        assert_eq!(out_down, MouseOutcome::None);
        assert_eq!(chrome.pressed, Some(WidgetControl::Close));

        let mut mouse_buttons = 0u32;
        dirty = false;
        apply_cursor_left(true, &mut mouse_buttons, &mut chrome, &mut host, &mut dirty);
        assert!(dirty);
        assert_eq!(chrome.hovered, None);
        assert_eq!(chrome.pressed, None);

        // Focus loss also clears both hovered and pressed.
        apply_cursor_move(
            close_center,
            viewport,
            true,
            0,
            mods,
            &mut cursor_logical,
            &mut chrome,
            &mut last_hints,
            &mut host,
            &mut dirty,
        );
        let _ = apply_mouse_input(
            close_center,
            viewport,
            ElementState::Pressed,
            MouseButton::Left,
            true,
            false,
            mods,
            &mut always_on_top,
            &mut chrome,
            &mut host,
            &mut dirty,
        );
        assert_eq!(chrome.hovered, Some(WidgetControl::Close));
        assert_eq!(chrome.pressed, Some(WidgetControl::Close));
        apply_focus_change(false, true, &mut chrome, &mut host, &mut dirty);
        assert_eq!(chrome.hovered, None);
        assert_eq!(chrome.pressed, None);

        // 2. Press Close, then press content without CursorLeft, then release on Close:
        // WidgetControlAction::Exit must NOT fire and PointerUp reaches Core cleanly.
        let mut host = mount_slider_and_button_host();
        let mut chrome = WidgetChromeInteraction::default();
        let _ = apply_mouse_input(
            close_center,
            viewport,
            ElementState::Pressed,
            MouseButton::Left,
            true,
            false,
            mods,
            &mut always_on_top,
            &mut chrome,
            &mut host,
            &mut dirty,
        );
        assert_eq!(chrome.pressed, Some(WidgetControl::Close));

        let out_content_down = apply_mouse_input(
            (40.0, 10.0),
            viewport,
            ElementState::Pressed,
            MouseButton::Left,
            true,
            false,
            mods,
            &mut always_on_top,
            &mut chrome,
            &mut host,
            &mut dirty,
        );
        assert_eq!(out_content_down, MouseOutcome::None);
        assert_eq!(chrome.pressed, None, "content press must clear stale chrome press");
        host.frame(110, viewport.0, viewport.1, 1.0).unwrap();
        assert!(host.has_active_press());

        let out_release_on_close = apply_mouse_input(
            close_center,
            viewport,
            ElementState::Released,
            MouseButton::Left,
            true,
            false,
            mods,
            &mut always_on_top,
            &mut chrome,
            &mut host,
            &mut dirty,
        );
        assert_eq!(
            out_release_on_close,
            MouseOutcome::None,
            "stale Close press must not fire WidgetControlAction::Exit"
        );
        assert_eq!(
            host.providers()[0].cards[0].pending_events(),
            &[InputEvent::PointerUp {
                at: (-1.0, -1.0),
                button: PointerButton::Primary,
                modifiers: mods,
            }]
        );
        host.frame(120, viewport.0, viewport.1, 1.0).unwrap();
        assert!(!host.has_active_press());
    }

    #[test]
    fn content_press_released_over_overlay_emits_off_surface_pointer_up() {
        use crate::commands::widget_chrome_buttons;
        use thing_core::input::PointerButton;

        let buttons = widget_chrome_buttons(1280.0, 760.0).unwrap();
        let pin_center = (
            buttons[0].rect.x + buttons[0].rect.w * 0.5,
            buttons[0].rect.y + buttons[0].rect.h * 0.5,
        );
        let viewport = (1280.0, 760.0);
        let mods = thing_core::input::Modifiers::default();

        // (a) Released over widget chrome emits PointerUp at (-1.0, -1.0) rather than raw pos.
        let mut host = mount_slider_and_button_host();
        let mut chrome = WidgetChromeInteraction::default();
        let mut always_on_top = false;
        let mut dirty = false;

        let _ = apply_mouse_input(
            (40.0, 10.0),
            viewport,
            ElementState::Pressed,
            MouseButton::Left,
            true,
            false,
            mods,
            &mut always_on_top,
            &mut chrome,
            &mut host,
            &mut dirty,
        );
        host.frame(110, viewport.0, viewport.1, 1.0).unwrap();
        assert!(host.has_active_press());

        let _ = apply_mouse_input(
            pin_center,
            viewport,
            ElementState::Released,
            MouseButton::Left,
            true,
            false,
            mods,
            &mut always_on_top,
            &mut chrome,
            &mut host,
            &mut dirty,
        );
        assert_eq!(
            host.providers()[0].cards[0].pending_events(),
            &[InputEvent::PointerUp {
                at: (-1.0, -1.0),
                button: PointerButton::Primary,
                modifiers: mods,
            }]
        );

        // (b) Released over confirm bar emits PointerUp at (-1.0, -1.0) rather than raw pos.
        let mut host = mount_slider_and_button_host();
        let _ = apply_mouse_input(
            (40.0, 10.0),
            viewport,
            ElementState::Pressed,
            MouseButton::Left,
            false,
            true,
            mods,
            &mut always_on_top,
            &mut chrome,
            &mut host,
            &mut dirty,
        );
        host.frame(120, viewport.0, viewport.1, 1.0).unwrap();
        assert!(host.has_active_press());

        let confirm_pos = (640.0, 745.0);
        assert!(confirm_bar_contains(confirm_pos, viewport));
        let _ = apply_mouse_input(
            confirm_pos,
            viewport,
            ElementState::Released,
            MouseButton::Left,
            false,
            true,
            mods,
            &mut always_on_top,
            &mut chrome,
            &mut host,
            &mut dirty,
        );
        assert_eq!(
            host.providers()[0].cards[0].pending_events(),
            &[InputEvent::PointerUp {
                at: (-1.0, -1.0),
                button: PointerButton::Primary,
                modifiers: mods,
            }]
        );
    }

    #[test]
    fn header_drag_works_at_y36_when_host_header_is_shown() {
        use crate::mosaic::{GridConfig, ProviderConfig, ProvidersConfig};
        use thing_contract::WidgetSpan;

        let mut single = mount_slider_and_button_host();
        let mut chrome = WidgetChromeInteraction::default();
        let mut always_on_top = false;
        let mut dirty = false;
        let mods = thing_core::input::Modifiers::default();

        // Single-provider no-manifest fallback: show_host_header == false -> y=36 does NOT drag.
        assert!(!single.show_host_header());
        let out_single = apply_mouse_input(
            (300.0, 36.0),
            (1280.0, 760.0),
            ElementState::Pressed,
            MouseButton::Left,
            true,
            false,
            mods,
            &mut always_on_top,
            &mut chrome,
            &mut single,
            &mut dirty,
        );
        assert_eq!(out_single, MouseOutcome::None);

        // Multi-provider host: show_host_header == true -> empty header area at y=36 drags window.
        let cfg = ProvidersConfig {
            grid: GridConfig::default(),
            providers: vec![
                ProviderConfig {
                    id: "a".into(),
                    label: "A".into(),
                    url: "ws://10.0.0.1/ws".into(),
                    order: 0,
                    enabled: true,
                    default_span: WidgetSpan::s2x1(),
                },
                ProviderConfig {
                    id: "b".into(),
                    label: "B".into(),
                    url: "ws://10.0.0.2/ws".into(),
                    order: 1,
                    enabled: true,
                    default_span: WidgetSpan::s2x1(),
                },
            ],
        };
        let mut multi = AnsuzHost::new_providers("renderer.native", 15_000, cfg);
        assert!(multi.show_host_header());
        let out_multi = apply_mouse_input(
            (600.0, 36.0),
            (1280.0, 760.0),
            ElementState::Pressed,
            MouseButton::Left,
            true,
            false,
            mods,
            &mut always_on_top,
            &mut chrome,
            &mut multi,
            &mut dirty,
        );
        assert_eq!(out_multi, MouseOutcome::DragWindow);
    }

    #[test]
    fn widget_chrome_allows_non_primary_release_during_capture_but_blocks_new_presses() {
        use crate::commands::widget_chrome_buttons;

        let buttons = widget_chrome_buttons(1280.0, 760.0).unwrap();
        let pin_center = (
            buttons[0].rect.x + buttons[0].rect.w * 0.5,
            buttons[0].rect.y + buttons[0].rect.h * 0.5,
        );
        let viewport = (1280.0, 760.0);
        let mut chrome = WidgetChromeInteraction::default();
        let mut pinned = false;

        // Middle and Right Released bypass chrome when core_press_active is true.
        assert_eq!(
            chrome.on_mouse_input(
                pin_center,
                viewport,
                ElementState::Released,
                MouseButton::Middle,
                &mut pinned,
                true,
            ),
            (false, None)
        );
        assert_eq!(
            chrome.on_mouse_input(
                pin_center,
                viewport,
                ElementState::Released,
                MouseButton::Right,
                &mut pinned,
                true,
            ),
            (false, None)
        );

        // Middle and Right Released are swallowed when core_press_active is false.
        assert_eq!(
            chrome.on_mouse_input(
                pin_center,
                viewport,
                ElementState::Released,
                MouseButton::Middle,
                &mut pinned,
                false,
            ),
            (true, None)
        );
        assert_eq!(
            chrome.on_mouse_input(
                pin_center,
                viewport,
                ElementState::Released,
                MouseButton::Right,
                &mut pinned,
                false,
            ),
            (true, None)
        );

        // Pressed events on chrome NEVER leak through even when core_press_active is true.
        for btn in [MouseButton::Left, MouseButton::Middle, MouseButton::Right] {
            let (intercepted, action) = chrome.on_mouse_input(
                pin_center,
                viewport,
                ElementState::Pressed,
                btn,
                &mut pinned,
                true,
            );
            assert!(
                intercepted,
                "Pressed({btn:?}) on chrome must be intercepted even during active press"
            );
            assert_eq!(action, None);
        }
    }

    #[test]
    fn non_primary_capture_and_pointer_handler_release_over_chrome_preserve_real_coords() {
        use crate::commands::widget_chrome_buttons;
        use thing_contract::{
            BoxNode, CommandDecl, DatabaseEntry, Node, PointerEventPayload, Role, Segment,
            SurfaceDocument, Version, wire,
        };
        use thing_core::input::PointerButton;
        use thing_testkit::{build, store};

        let mut host =
            AnsuzHost::new_single_url("renderer.native", 15_000, "ws://127.0.0.1:1/ws".into())
                .unwrap();
        host.register_font(
            include_bytes!("../../../Resources/Fonts/UbuntuSans[wdth,wght].ttf").to_vec(),
            400.0,
            100.0,
            0.0,
        )
        .unwrap();
        host.on_ws_event(1, NativeEventKind::WsConnected);

        let doc = SurfaceDocument {
            provider_id: String::from("ygg.dash"),
            label: Segment::try_new("canvas").unwrap(),
            version: Version::try_new(1).unwrap(),
            title: "Canvas".into(),
            commands: vec![CommandDecl {
                id: String::from("ptr"),
                payload_schema: String::from(PointerEventPayload::SCHEMA_NAME),
                captures: vec![],
                confirm: None,
            }],
            root: Node::Box(BoxNode {
                common: build::common(&build::nid("canvas")),
                style: thing_contract::BoxStyle {
                    size: build::size2(build::px(1280.0), build::px(760.0)),
                    ..build::style()
                },
                paint: build::plain_paint(),
                role: Role::Region,
                children: vec![],
                on_pointer: Some(build::command("ptr")),
                on_wheel: None,
                tooltip_node: None,
            }),
            shortcuts: vec![],
            styles: None,
        };
        let (key, payload) = wire::encode_surface(&doc).unwrap();
        host.apply_ws_frame(
            &thing_contract::wire::ws::encode(&thing_contract::wire::ws::Frame::AdmitContract {
                provider_id: "ygg.dash".into(),
                schema_name: SurfaceDocument::SCHEMA_NAME.into(),
                record_key: key.clone(),
                stored_at: store::PINNED_CLOCK.into(),
                payload,
            })
            .unwrap(),
        )
        .unwrap();
        host.apply_ws_frame(
            &thing_contract::wire::ws::encode(&thing_contract::wire::ws::Frame::MountSurface {
                provider_id: "ygg.dash".into(),
                surface_key: key,
            })
            .unwrap(),
        )
        .unwrap();
        let viewport = (1280.0, 760.0);
        host.frame(100, viewport.0, viewport.1, 1.0).unwrap();

        let buttons = widget_chrome_buttons(viewport.0, viewport.1).unwrap();
        let pin_center = (
            buttons[0].rect.x + buttons[0].rect.w * 0.5,
            buttons[0].rect.y + buttons[0].rect.h * 0.5,
        );
        let mods = thing_core::input::Modifiers::default();
        let mut chrome = WidgetChromeInteraction::default();
        let mut always_on_top = false;
        let mut dirty = false;

        // Same-frame Primary Down + Move + Up over widget chrome on an on_pointer canvas
        // MUST keep real coordinates (never (-1, -1)) via pending_pointer_handler_press!
        let _ = apply_mouse_input(
            (100.0, 100.0),
            viewport,
            ElementState::Pressed,
            MouseButton::Left,
            true,
            false,
            mods,
            &mut always_on_top,
            &mut chrome,
            &mut host,
            &mut dirty,
        );
        assert_eq!(host.captured_button(), Some(PointerButton::Primary));
        let (_, _) = host.on_pointer_move(pin_center, viewport, 1, mods, true);
        let _ = apply_mouse_input(
            pin_center,
            viewport,
            ElementState::Released,
            MouseButton::Left,
            true,
            false,
            mods,
            &mut always_on_top,
            &mut chrome,
            &mut host,
            &mut dirty,
        );
        assert_eq!(
            host.providers()[0].cards[0].pending_events(),
            &[
                InputEvent::PointerDown {
                    at: (100.0, 100.0),
                    button: PointerButton::Primary,
                    modifiers: mods,
                },
                InputEvent::PointerMove {
                    at: pin_center,
                    buttons: 1,
                    modifiers: mods,
                },
                InputEvent::PointerUp {
                    at: pin_center,
                    button: PointerButton::Primary,
                    modifiers: mods,
                },
            ]
        );
        host.frame(110, viewport.0, viewport.1, 1.0).unwrap();
        assert_eq!(host.captured_button(), None);

        // Middle drag released over chrome bypasses chrome via releasing_captured and preserves
        // real coordinates; unrelated Left release over chrome does NOT drop Middle capture.
        let _ = apply_mouse_input(
            (120.0, 120.0),
            viewport,
            ElementState::Pressed,
            MouseButton::Middle,
            true,
            false,
            mods,
            &mut always_on_top,
            &mut chrome,
            &mut host,
            &mut dirty,
        );
        host.frame(120, viewport.0, viewport.1, 1.0).unwrap();
        assert_eq!(host.captured_button(), Some(PointerButton::Middle));

        // Unrelated Left release over chrome is intercepted and does NOT drop Middle capture.
        let _ = apply_mouse_input(
            pin_center,
            viewport,
            ElementState::Released,
            MouseButton::Left,
            true,
            false,
            mods,
            &mut always_on_top,
            &mut chrome,
            &mut host,
            &mut dirty,
        );
        assert_eq!(host.captured_button(), Some(PointerButton::Middle));
        assert!(host.providers()[0].cards[0].pending_events().is_empty());

        // Matching Middle release over chrome bypasses chrome and delivers real pin_center coords.
        let _ = apply_mouse_input(
            pin_center,
            viewport,
            ElementState::Released,
            MouseButton::Middle,
            true,
            false,
            mods,
            &mut always_on_top,
            &mut chrome,
            &mut host,
            &mut dirty,
        );
        assert_eq!(host.captured_button(), None);
        assert_eq!(
            host.providers()[0].cards[0].pending_events(),
            &[InputEvent::PointerUp {
                at: pin_center,
                button: PointerButton::Middle,
                modifiers: mods,
            }]
        );

        // Mid-drag Left Pressed over resize border, widget chrome button, and drag strip MUST NOT
        // trigger DragResize, widget_chrome.pressed, or DragWindow while capture is active!
        host.frame(130, viewport.0, viewport.1, 1.0).unwrap();
        let _ = apply_mouse_input(
            (120.0, 120.0),
            viewport,
            ElementState::Pressed,
            MouseButton::Middle,
            true,
            false,
            mods,
            &mut always_on_top,
            &mut chrome,
            &mut host,
            &mut dirty,
        );
        host.frame(140, viewport.0, viewport.1, 1.0).unwrap();
        assert_eq!(host.captured_button(), Some(PointerButton::Middle));

        let resize_pos = (1.0, 1.0);
        assert!(widget_resize_direction(resize_pos, viewport).is_some());
        assert_eq!(
            apply_mouse_input(
                resize_pos,
                viewport,
                ElementState::Pressed,
                MouseButton::Left,
                true,
                false,
                mods,
                &mut always_on_top,
                &mut chrome,
                &mut host,
                &mut dirty,
            ),
            MouseOutcome::None
        );
        assert_eq!(
            apply_mouse_input(
                pin_center,
                viewport,
                ElementState::Pressed,
                MouseButton::Left,
                true,
                false,
                mods,
                &mut always_on_top,
                &mut chrome,
                &mut host,
                &mut dirty,
            ),
            MouseOutcome::None
        );
        assert_eq!(chrome.pressed, None, "widget chrome MUST NOT arm pressed mid-drag");
        assert_eq!(
            apply_mouse_input(
                (400.0, 12.0),
                viewport,
                ElementState::Pressed,
                MouseButton::Left,
                true,
                false,
                mods,
                &mut always_on_top,
                &mut chrome,
                &mut host,
                &mut dirty,
            ),
            MouseOutcome::None
        );
        assert_eq!(host.captured_button(), Some(PointerButton::Middle));
        assert!(host.providers()[0].cards[0].pending_events().is_empty());
    }

    #[test]
    fn update_mouse_buttons_tracks_primary_secondary_middle_masks() {
        let mut buttons = 0u32;
        update_mouse_buttons(&mut buttons, ElementState::Pressed, MouseButton::Left);
        assert_eq!(buttons, 1);
        update_mouse_buttons(&mut buttons, ElementState::Pressed, MouseButton::Right);
        assert_eq!(buttons, 1 | 2);
        update_mouse_buttons(&mut buttons, ElementState::Pressed, MouseButton::Middle);
        assert_eq!(buttons, 1 | 2 | 4);
        update_mouse_buttons(&mut buttons, ElementState::Released, MouseButton::Right);
        assert_eq!(buttons, 1 | 4);
        update_mouse_buttons(&mut buttons, ElementState::Released, MouseButton::Left);
        assert_eq!(buttons, 4);
        update_mouse_buttons(&mut buttons, ElementState::Released, MouseButton::Middle);
        assert_eq!(buttons, 0);
    }

    #[test]
    fn cursor_left_preserves_mouse_buttons_during_capture_and_clears_when_uncaptured() {
        let mut host = mount_slider_and_button_host();
        let viewport = (1280.0, 760.0);
        let mods = thing_core::input::Modifiers::default();
        let mut chrome = WidgetChromeInteraction::default();
        let mut cursor_logical = None;
        let mut last_hints = HostHints::default();
        let mut always_on_top = false;
        let mut dirty = false;
        let mut mouse_buttons = 1u32;

        // Uncaptured: CursorLeft clears mouse_buttons.
        apply_cursor_left(true, &mut mouse_buttons, &mut chrome, &mut host, &mut dirty);
        assert_eq!(mouse_buttons, 0);

        // Captured drag on slider: CursorLeft preserves mouse_buttons so continued drag keeps buttons=1.
        update_mouse_buttons(&mut mouse_buttons, ElementState::Pressed, MouseButton::Left);
        assert_eq!(mouse_buttons, 1);
        let _ = apply_mouse_input(
            (40.0, 10.0),
            viewport,
            ElementState::Pressed,
            MouseButton::Left,
            true,
            false,
            mods,
            &mut always_on_top,
            &mut chrome,
            &mut host,
            &mut dirty,
        );
        assert!(host.pointer_capture().is_some());

        dirty = false;
        apply_cursor_left(true, &mut mouse_buttons, &mut chrome, &mut host, &mut dirty);
        assert_eq!(mouse_buttons, 1, "active pointer capture must preserve mouse_buttons across CursorLeft");

        apply_cursor_move(
            (120.0, 20.0),
            viewport,
            true,
            mouse_buttons,
            mods,
            &mut cursor_logical,
            &mut chrome,
            &mut last_hints,
            &mut host,
            &mut dirty,
        );
        assert_eq!(
            host.providers()[0].cards[0].pending_events().last(),
            Some(&InputEvent::PointerMove {
                at: (120.0, 20.0),
                buttons: 1,
                modifiers: mods,
            })
        );
    }
}
