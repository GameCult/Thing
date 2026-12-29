//! `winit 0.30.13` `ApplicationHandler` desktop widget host with demand-driven `ControlFlow::Wait`.

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use thing_core::command::HostEffect;
use thing_core::input::{HostHints, InputEvent};
use thing_core::time::Timestamp;
#[cfg(target_os = "windows")]
use winit::platform::windows::WindowAttributesExtWindows;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowAttributes, WindowId, WindowLevel};

use crate::cli::CliOptions;
use crate::commands::{
    WidgetChromeState, WidgetControl, confirm_bar_commands, confirm_bar_contains,
    widget_chrome_commands, widget_chrome_hit_test,
};
use crate::demo::{self, DemoState};
use crate::gpu::{GpuWindowState, SurfaceFrameOutcome};
use crate::host::{NativeFrame, NativeHost};
use crate::input::{
    HostAction, KeyInput, cursor_shape_to_winit, physical_to_logical, resize_direction_to_cursor,
    translate_ime, translate_key, translate_modifiers, translate_mouse_button, translate_wheel,
    widget_resize_direction, widget_should_drag_window,
};
use crate::ws_client::{NativeEvent, WsHandle};

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn plan_control_flow(
    now: i64,
    next_wake: &mut Option<Timestamp>,
    dirty: &mut bool,
) -> (bool, Option<Duration>) {
    if let Some(wake) = *next_wake {
        if now >= wake.0 {
            *dirty = true;
            *next_wake = None;
        }
    }
    let request_redraw = std::mem::take(dirty);
    let wait_until = next_wake.map(|wake| Duration::from_millis((wake.0 - now).max(1) as u64));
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

pub fn run(opts: CliOptions) -> Result<()> {
    let event_loop = EventLoop::<NativeEvent>::with_user_event().build()?;
    let proxy = event_loop.create_proxy();
    let mut app = NativeApp::new(opts, proxy);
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
    ) -> (bool, Option<WidgetControlAction>) {
        let hit = widget_chrome_hit_test(pos, viewport);
        match (state, button) {
            (ElementState::Pressed, MouseButton::Left) => {
                if let Some(ctrl) = hit {
                    self.pressed = Some(ctrl);
                    return (true, None);
                }
                (false, None)
            }
            (ElementState::Released, MouseButton::Left) => {
                let Some(pressed) = self.pressed.take() else {
                    return (hit.is_some(), None);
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
            _ => (hit.is_some(), None),
        }
    }
}

struct NativeApp {
    opts: CliOptions,
    proxy: EventLoopProxy<NativeEvent>,
    window: Option<Arc<Window>>,
    gpu: Option<GpuWindowState>,
    host: NativeHost,
    demo: Option<DemoState>,
    ws: Option<WsHandle>,
    clipboard: Option<arboard::Clipboard>,
    modifiers: thing_core::input::Modifiers,
    cursor_logical: Option<(f32, f32)>,
    scale_factor: f64,
    decorated: bool,
    always_on_top: bool,
    widget_chrome: WidgetChromeInteraction,
    ime_allowed: bool,
    last_hints: HostHints,
    is_confirming: bool,
    next_wake: Option<Timestamp>,
    dirty: bool,
    fatal_error: Option<anyhow::Error>,
}

impl NativeApp {
    fn new(opts: CliOptions, proxy: EventLoopProxy<NativeEvent>) -> Self {
        let decorated = !opts.widget;
        let always_on_top = opts.always_on_top;
        Self {
            opts,
            proxy,
            window: None,
            gpu: None,
            host: NativeHost::new("renderer.native", 15_000),
            demo: None,
            ws: None,
            clipboard: arboard::Clipboard::new().ok(),
            modifiers: Default::default(),
            cursor_logical: None,
            scale_factor: 1.0,
            decorated,
            always_on_top,
            widget_chrome: WidgetChromeInteraction::default(),
            ime_allowed: false,
            last_hints: HostHints::default(),
            is_confirming: false,
            next_wake: None,
            dirty: true,
            fatal_error: None,
        }
    }

    fn reset_session_state(&mut self) {
        self.host.reset_store();
        self.is_confirming = false;
        self.next_wake = None;
        self.last_hints = HostHints::default();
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

    fn update_cursor(&self, window: &Window, hints: HostHints) {
        let size = self.logical_size(window);
        if self.opts.widget {
            if let Some(pos) = self.cursor_logical {
                if let Some(dir) = widget_resize_direction(pos, size) {
                    window.set_cursor(resize_direction_to_cursor(dir));
                    return;
                }
                if widget_chrome_hit_test(pos, size).is_some() {
                    window.set_cursor(winit::window::CursorIcon::Pointer);
                    return;
                }
            }
        }
        if self.is_confirming {
            if let Some(pos) = self.cursor_logical {
                if confirm_bar_contains(pos, size) {
                    window.set_cursor(winit::window::CursorIcon::Default);
                    return;
                }
            }
        }
        window.set_cursor(cursor_shape_to_winit(hints.cursor_shape));
    }

    fn init_session(&mut self) -> Result<()> {
        if let Some(url) = self.opts.url.clone() {
            demo::register_fonts(&mut self.host, &self.opts.fonts)
                .map_err(|e| anyhow::anyhow!(e))?;
            let ws = WsHandle::spawn(url, self.proxy.clone())
                .map_err(|e| anyhow::anyhow!(e))?;
            self.host.set_outbound_sender(Some(ws.outbound_sender()));
            self.ws = Some(ws);
        } else {
            let demo_state = demo::install_demo(&mut self.host, &self.opts.fonts)
                .map_err(|e| anyhow::anyhow!(e))?;
            self.demo = Some(demo_state);
        }
        if self.opts.opacity < 1.0 {
            let mut theme = self.host.theme().clone();
            if let Some(bg) = theme.colors.get_mut("thing.surface") {
                bg.a = ((f32::from(bg.a)) * self.opts.opacity).round().clamp(0.0, 255.0) as u8;
            }
            self.host.set_theme(theme);
        }
        Ok(())
    }
}

impl ApplicationHandler<NativeEvent> for NativeApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let transparent = self.opts.widget || self.opts.acrylic || self.opts.opacity < 1.0;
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
            .with_window_level(level);

        if let (Some(x), Some(y)) = (self.opts.x, self.opts.y) {
            attrs = attrs.with_position(LogicalPosition::new(x, y));
        }

        #[cfg(target_os = "windows")]
        {
            attrs = attrs.with_skip_taskbar(self.opts.skip_taskbar);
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

        #[cfg(target_os = "windows")]
        if self.opts.acrylic {
            if let Err(err) = window_vibrancy::apply_acrylic(&*window, Some((22, 24, 36, 170))) {
                log::warn!("apply_acrylic unsupported or failed (falling back): {err}");
            }
        }

        self.scale_factor = window.scale_factor();
        match GpuWindowState::new(window.clone(), transparent, self.opts.asset_dir.clone()) {
            Ok(gpu) => self.gpu = Some(gpu),
            Err(err) => {
                log::error!("failed to initialize GPU renderer: {err}");
                self.fatal_error = Some(err.context("initialize GPU renderer"));
                event_loop.exit();
                return;
            }
        }

        if let Err(err) = self.init_session() {
            log::error!("failed to initialize host session: {err}");
            self.fatal_error = Some(err.context("initialize host session"));
            event_loop.exit();
            return;
        }

        self.window = Some(window);
        self.dirty = true;
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: NativeEvent) {
        match event {
            NativeEvent::WsConnected => {
                self.reset_session_state();
            }
            NativeEvent::WsFrame(bytes) => match self.host.apply_ws_frame(&bytes) {
                Ok(mutated) => {
                    if mutated {
                        self.dirty = true;
                    }
                }
                Err(err) => log::warn!("refused WS frame: {err}"),
            },
            NativeEvent::WsDisconnected(reason) => {
                log::info!("WS disconnected: {reason}");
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
                if let Some(gpu) = &mut self.gpu {
                    gpu.resize(size.width, size.height);
                }
                self.dirty = true;
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale_factor = scale_factor;
                if let Some(gpu) = &mut self.gpu {
                    gpu.reconfigure();
                }
                self.dirty = true;
            }
            WindowEvent::Focused(focused) => {
                self.host.push_event(InputEvent::Focus(focused));
                self.dirty = true;
            }
            WindowEvent::ModifiersChanged(mods) => {
                self.modifiers = translate_modifiers(mods.state());
            }
            WindowEvent::CursorLeft { .. } => {
                if self.opts.widget
                    && (self.widget_chrome.hovered.take().is_some()
                        || self.widget_chrome.pressed.take().is_some())
                {
                    self.dirty = true;
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let logical = physical_to_logical(position, self.scale_factor);
                self.cursor_logical = Some(logical);
                let size = self.logical_size(&window);
                let over_chrome = if self.opts.widget {
                    let (changed, hovered) = self.widget_chrome.on_pointer_move(logical, size);
                    if changed {
                        self.dirty = true;
                    }
                    hovered.is_some()
                } else {
                    false
                };
                if over_chrome {
                    self.update_cursor(&window, self.last_hints);
                    self.host.push_event(InputEvent::PointerMove {
                        at: (-1.0, -1.0),
                        modifiers: self.modifiers,
                    });
                } else {
                    let hints = self.host.host_hints(Some(logical));
                    self.last_hints = hints;
                    self.update_cursor(&window, hints);
                    self.host.push_event(InputEvent::PointerMove {
                        at: logical,
                        modifiers: self.modifiers,
                    });
                }
                self.dirty = true;
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let pos = self.cursor_logical.unwrap_or((0.0, 0.0));
                let size = self.logical_size(&window);
                if self.opts.widget {
                    if state == ElementState::Pressed
                        && button == MouseButton::Left
                        && let Some(dir) = widget_resize_direction(pos, size)
                    {
                        let _ = window.drag_resize_window(dir);
                        return;
                    }
                    let (intercepted, action) = self.widget_chrome.on_mouse_input(
                        pos,
                        size,
                        state,
                        button,
                        &mut self.always_on_top,
                    );
                    if intercepted {
                        if let Some(action) = action {
                            match action {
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
                                    return;
                                }
                            }
                        }
                        self.dirty = true;
                        return;
                    }
                    if state == ElementState::Pressed && button == MouseButton::Left {
                        let hints = self.host.host_hints(Some(pos));
                        if widget_should_drag_window(pos, self.modifiers, hints) {
                            let _ = window.drag_window();
                            return;
                        }
                    }
                }
                if self.is_confirming && confirm_bar_contains(pos, size) {
                    return;
                }
                if let Some(btn) = translate_mouse_button(button) {
                    let ev = match state {
                        ElementState::Pressed => InputEvent::PointerDown {
                            at: pos,
                            button: btn,
                            modifiers: self.modifiers,
                        },
                        ElementState::Released => InputEvent::PointerUp {
                            at: pos,
                            button: btn,
                            modifiers: self.modifiers,
                        },
                    };
                    self.host.push_event(ev);
                    self.dirty = true;
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let pos = self.cursor_logical.unwrap_or((0.0, 0.0));
                let ev = translate_wheel(pos, delta, self.scale_factor, self.modifiers);
                self.host.push_event(ev);
                self.dirty = true;
            }
            WindowEvent::KeyboardInput { event, .. } => {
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
                        if let Some(ws) = &self.ws {
                            ws.request_reconnect();
                        } else {
                            self.reset_session_state();
                            if let Ok(demo_state) =
                                demo::install_demo(&mut self.host, &self.opts.fonts)
                            {
                                self.demo = Some(demo_state);
                            }
                        }
                    }
                    Some(HostAction::Paste) => {
                        if let Some(cb) = &mut self.clipboard {
                            if let Ok(text) = cb.get_text() {
                                if !text.is_empty() {
                                    self.host.push_event(InputEvent::Text(text));
                                    self.dirty = true;
                                }
                            }
                        }
                    }
                    Some(HostAction::ConfirmAccept) => {
                        self.host.confirm(true, now_ms());
                        self.dirty = true;
                    }
                    Some(HostAction::ConfirmCancel) => {
                        self.host.confirm(false, now_ms());
                        self.dirty = true;
                    }
                    None => {
                        if !tr.events.is_empty() {
                            self.host.push_events(tr.events);
                            self.dirty = true;
                        }
                    }
                }
            }
            WindowEvent::Ime(ime) => {
                if let Some(ev) = translate_ime(ime) {
                    self.host.push_event(ev);
                    self.dirty = true;
                }
            }
            WindowEvent::RedrawRequested => {
                let (lw, lh) = self.logical_size(&window);
                let scale = if self.scale_factor.is_finite() && self.scale_factor > 0.0 {
                    self.scale_factor as f32
                } else {
                    1.0
                };
                let mut frame = match self.host.frame(now_ms(), lw, lh, scale) {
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
                        if let Ok(updated) = self.host.frame(now_ms(), lw, lh, scale) {
                            frame = merge_demo_followup(frame, updated);
                        }
                    }
                }

                self.last_hints = self.host.host_hints(self.cursor_logical);
                self.is_confirming = frame.confirming.is_some();
                self.next_wake = frame.next_wake;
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

                for effect in frame.effects {
                    if let HostEffect::OpenSurface { key } = effect {
                        if self.host.show_surface_key(&key).is_ok() {
                            self.dirty = true;
                        }
                    }
                }

                let mut commands = frame.commands;
                if self.opts.widget {
                    let chrome = widget_chrome_commands(
                        lw,
                        lh,
                        WidgetChromeState {
                            pinned: self.always_on_top,
                            maximized: window.is_maximized(),
                            hovered: self.widget_chrome.hovered,
                        },
                        self.host.theme(),
                        |req, w| self.host.measure_text(req, w),
                    );
                    commands.extend(chrome);
                }
                if let Some(confirm) = &frame.confirming {
                    let bar = confirm_bar_commands(
                        lw,
                        lh,
                        &confirm.text,
                        self.host.theme(),
                        |req, w| self.host.measure_text(req, w),
                    );
                    commands.extend(bar);
                }

                if let Some(gpu) = &mut self.gpu {
                    match gpu.render_frame(&self.host, &commands, scale, None) {
                        SurfaceFrameOutcome::Presented | SurfaceFrameOutcome::Skipped => {}
                        SurfaceFrameOutcome::Reconfigure => {
                            gpu.reconfigure();
                            window.request_redraw();
                        }
                        SurfaceFrameOutcome::Fatal(msg) => {
                            log::error!("fatal GPU surface error: {msg}");
                            self.fatal_error = Some(anyhow::anyhow!("fatal GPU surface error: {msg}"));
                            event_loop.exit();
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let (request_redraw, wait_until) =
            plan_control_flow(now_ms(), &mut self.next_wake, &mut self.dirty);
        if request_redraw {
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
        match wait_until {
            Some(dur) => {
                event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + dur));
            }
            None => {
                event_loop.set_control_flow(ControlFlow::Wait);
            }
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.clipboard = None;
        if let Some(mut ws) = self.ws.take() {
            ws.shutdown();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use thing_core::input::HostHints;

    #[test]
    fn control_flow_clears_past_next_wake_without_zero_ms_spin() {
        let mut wake = Some(Timestamp(1000));
        let mut dirty = false;
        // Expired wake triggers one redraw, clears next_wake, and returns Wait (None).
        let (redraw, wait) = plan_control_flow(1050, &mut wake, &mut dirty);
        assert!(redraw);
        assert!(wait.is_none());
        assert!(wake.is_none());
        assert!(!dirty);

        // Next idle iteration with no redraw stays in Wait.
        let (redraw2, wait2) = plan_control_flow(1050, &mut wake, &mut dirty);
        assert!(!redraw2);
        assert!(wait2.is_none());

        // Future wake preserves WaitUntil >= 1ms.
        let mut future_wake = Some(Timestamp(2000));
        let (redraw3, wait3) = plan_control_flow(1500, &mut future_wake, &mut dirty);
        assert!(!redraw3);
        assert_eq!(wait3, Some(Duration::from_millis(500)));
        assert_eq!(future_wake, Some(Timestamp(2000)));
    }

    #[test]
    fn merge_demo_followup_preserves_first_frame_clipboard_and_effects() {
        let first = NativeFrame {
            commands: Vec::new(),
            diagnostics: Vec::new(),
            next_wake: None,
            outbound_frames: Vec::new(),
            effects: vec![HostEffect::OpenSurface {
                key: "thing:surface:ygg.demo.one".into(),
            }],
            ime: None,
            clipboard: Some("copied-token".into()),
            hints: HostHints::default(),
            confirming: None,
        };
        let second = NativeFrame {
            commands: Vec::new(),
            diagnostics: Vec::new(),
            next_wake: Some(Timestamp(5000)),
            outbound_frames: Vec::new(),
            effects: vec![HostEffect::OpenSurface {
                key: "thing:surface:ygg.demo.two".into(),
            }],
            ime: None,
            clipboard: None,
            hints: HostHints::default(),
            confirming: None,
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
        );
        assert!(intercept_down);
        assert_eq!(act_down, None);
        let (intercept_up, act_up) = chrome.on_mouse_input(
            center(0),
            (1280.0, 760.0),
            ElementState::Released,
            MouseButton::Left,
            &mut pinned,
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
            );
            assert!(d);
            let (u, act) = chrome.on_mouse_input(
                center(idx),
                (1280.0, 760.0),
                ElementState::Released,
                MouseButton::Left,
                &mut pinned,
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
        );
        assert!(d);
        let (u, act) = chrome.on_mouse_input(
            (400.0, 400.0),
            (1280.0, 760.0),
            ElementState::Released,
            MouseButton::Left,
            &mut pinned,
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
        );
        assert!(!outside);
        assert_eq!(act, None);
    }
}
