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
use crate::commands::confirm_bar_commands;
use crate::demo::{self, DemoState};
use crate::gpu::{GpuWindowState, SurfaceFrameOutcome};
use crate::host::NativeHost;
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

pub fn run(opts: CliOptions) -> Result<()> {
    let event_loop = EventLoop::<NativeEvent>::with_user_event().build()?;
    let proxy = event_loop.create_proxy();
    let mut app = NativeApp::new(opts, proxy);
    event_loop.run_app(&mut app)?;
    Ok(())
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
    ime_allowed: bool,
    last_hints: HostHints,
    is_confirming: bool,
    next_wake: Option<Timestamp>,
    dirty: bool,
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
            ime_allowed: false,
            last_hints: HostHints::default(),
            is_confirming: false,
            next_wake: None,
            dirty: true,
        }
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

    fn update_cursor(&self, window: &Window) {
        if self.opts.widget {
            if let Some(pos) = self.cursor_logical {
                let size = self.logical_size(window);
                if let Some(dir) =
                    widget_resize_direction(pos, size, self.last_hints.wants_pointer)
                {
                    window.set_cursor(resize_direction_to_cursor(dir));
                    return;
                }
            }
        }
        window.set_cursor(cursor_shape_to_winit(self.last_hints.cursor_shape));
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
        match GpuWindowState::new(window.clone(), transparent) {
            Ok(gpu) => self.gpu = Some(gpu),
            Err(err) => {
                log::error!("failed to initialize GPU renderer: {err}");
                event_loop.exit();
                return;
            }
        }

        if let Err(err) = self.init_session() {
            log::error!("failed to initialize host session: {err}");
            event_loop.exit();
            return;
        }

        self.window = Some(window);
        self.dirty = true;
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: NativeEvent) {
        match event {
            NativeEvent::WsConnected => {
                self.host.reset_store();
                self.dirty = true;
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
            WindowEvent::CursorMoved { position, .. } => {
                let logical = physical_to_logical(position, self.scale_factor);
                self.cursor_logical = Some(logical);
                self.update_cursor(&window);
                self.host.push_event(InputEvent::PointerMove {
                    at: logical,
                    modifiers: self.modifiers,
                });
                self.dirty = true;
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let pos = self.cursor_logical.unwrap_or((0.0, 0.0));
                if self.opts.widget
                    && state == ElementState::Pressed
                    && button == MouseButton::Left
                {
                    let size = self.logical_size(&window);
                    if let Some(dir) =
                        widget_resize_direction(pos, size, self.last_hints.wants_pointer)
                    {
                        let _ = window.drag_resize_window(dir);
                        return;
                    }
                    if widget_should_drag_window(pos, self.modifiers, self.last_hints.wants_pointer)
                    {
                        let _ = window.drag_window();
                        return;
                    }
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
                    }
                    Some(HostAction::ReconnectOrReset) => {
                        if let Some(ws) = &self.ws {
                            ws.request_reconnect();
                        } else {
                            self.host.reset_store();
                            if let Ok(demo_state) =
                                demo::install_demo(&mut self.host, &self.opts.fonts)
                            {
                                self.demo = Some(demo_state);
                            }
                            self.dirty = true;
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
                        return;
                    }
                };
                if let Some(demo) = &mut self.demo {
                    if !frame.outbound_frames.is_empty() {
                        demo.process_outbound(&mut self.host, &frame.outbound_frames);
                        if let Ok(updated) = self.host.frame(now_ms(), lw, lh, scale) {
                            frame = updated;
                        }
                    }
                }

                self.last_hints = frame.hints;
                self.is_confirming = frame.confirming.is_some();
                self.next_wake = frame.next_wake;
                self.update_cursor(&window);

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
                            event_loop.exit();
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = now_ms();
        if let Some(wake) = self.next_wake {
            if now >= wake.0 {
                self.dirty = true;
            }
        }
        if self.dirty {
            self.dirty = false;
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
        match self.next_wake {
            Some(wake) => {
                let remaining_ms = (wake.0 - now).max(0) as u64;
                event_loop.set_control_flow(ControlFlow::WaitUntil(
                    Instant::now() + Duration::from_millis(remaining_ms),
                ));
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
