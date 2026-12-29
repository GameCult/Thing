//! `wgpu 30` surface management and headless offscreen texture readback over [`SlugRenderer`].

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result};
use thing_core::render::RenderCommand;
use thing_core::theme::Theme;
use winit::window::Window;

use crate::commands::EmbedEvent;
use crate::host::NativeHost;
use crate::slug::SlugRenderer;

fn srgb_to_linear(channel: u8) -> f64 {
    let c = f64::from(channel) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub fn is_transparent_alpha_mode(mode: wgpu::CompositeAlphaMode) -> bool {
    matches!(mode, wgpu::CompositeAlphaMode::PreMultiplied)
}

pub fn clear_color_for_theme(theme: &Theme, transparent: bool, format_is_srgb: bool) -> wgpu::Color {
    if transparent {
        return wgpu::Color::TRANSPARENT;
    }
    let bg = theme
        .color("thing.surface")
        .unwrap_or(thing_contract::Rgba {
            r: 0x1e,
            g: 0x1e,
            b: 0x2e,
            a: 0xff,
        });
    if format_is_srgb {
        wgpu::Color {
            r: srgb_to_linear(bg.r),
            g: srgb_to_linear(bg.g),
            b: srgb_to_linear(bg.b),
            a: f64::from(bg.a) / 255.0,
        }
    } else {
        wgpu::Color {
            r: f64::from(bg.r) / 255.0,
            g: f64::from(bg.g) / 255.0,
            b: f64::from(bg.b) / 255.0,
            a: f64::from(bg.a) / 255.0,
        }
    }
}

pub fn choose_present_mode(modes: &[wgpu::PresentMode]) -> wgpu::PresentMode {
    [
        wgpu::PresentMode::Mailbox,
        wgpu::PresentMode::FifoRelaxed,
        wgpu::PresentMode::Fifo,
    ]
    .into_iter()
    .find(|m| modes.contains(m))
    .unwrap_or_else(|| modes.first().copied().unwrap_or(wgpu::PresentMode::Fifo))
}

pub fn choose_alpha_mode(
    modes: &[wgpu::CompositeAlphaMode],
    transparent: bool,
) -> Result<wgpu::CompositeAlphaMode> {
    let preferred = if transparent {
        [
            wgpu::CompositeAlphaMode::PreMultiplied,
            wgpu::CompositeAlphaMode::Inherit,
            wgpu::CompositeAlphaMode::Opaque,
        ]
        .into_iter()
        .find(|m| modes.contains(m))
    } else {
        modes
            .iter()
            .copied()
            .find(|m| *m == wgpu::CompositeAlphaMode::Opaque)
    };
    preferred
        .or_else(|| modes.first().copied())
        .context("surface reported no supported alpha modes")
}

const MAX_CONSECUTIVE_RECONFIGURES: u8 = 3;

fn record_surface_reconfigure(
    consecutive_reconfigures: &mut u8,
    needs_configure: &mut bool,
    frame_presented: bool,
) -> SurfaceFrameOutcome {
    *consecutive_reconfigures = consecutive_reconfigures.saturating_add(1);
    if *consecutive_reconfigures >= MAX_CONSECUTIVE_RECONFIGURES {
        SurfaceFrameOutcome::RecreateDevice(
            "repeated surface suboptimal/lost/outdated".to_string(),
        )
    } else {
        *needs_configure = true;
        if frame_presented {
            SurfaceFrameOutcome::Suboptimal
        } else {
            SurfaceFrameOutcome::Reconfigure
        }
    }
}

fn configure_surface_checked(
    device: &wgpu::Device,
    surface: &wgpu::Surface<'_>,
    config: &wgpu::SurfaceConfiguration,
    device_lost: &AtomicBool,
) -> std::result::Result<(), String> {
    if device_lost.load(Ordering::Acquire) {
        return Err("GPU device already lost before surface configure".to_string());
    }
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    surface.configure(device, config);
    if let Some(err) = pollster::block_on(scope.pop()) {
        return Err(format!("wgpu surface configure error: {err}"));
    }
    if device_lost.load(Ordering::Acquire) {
        return Err("GPU device lost during surface configure".to_string());
    }
    Ok(())
}

pub struct GpuWindowState {
    pub surface: wgpu::Surface<'static>,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub config: wgpu::SurfaceConfiguration,
    pub renderer: SlugRenderer,
    pub transparent: bool,
    pub needs_configure: bool,
    pub consecutive_reconfigures: u8,
    pub device_lost: Arc<AtomicBool>,
}

fn create_surface_adapter_and_device(
    window: Arc<Window>,
    desc: wgpu::InstanceDescriptor,
) -> Result<(wgpu::Surface<'static>, wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::new(desc);
    let surface = instance
        .create_surface(window)
        .context("create wgpu surface")?;
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: Some(&surface),
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }))
    .map_err(|e| anyhow::anyhow!("no suitable GPU adapter found: {e}"))?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("thing-native-device"),
        required_features: wgpu::Features::empty(),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .context("request wgpu device")?;
    Ok((surface, adapter, device, queue))
}

impl GpuWindowState {
    pub fn new(window: Arc<Window>, transparent: bool, asset_dir: Option<PathBuf>) -> Result<Self> {
        let size = window.inner_size();
        let width = size.width.max(1);
        let height = size.height.max(1);

        let (surface, adapter, device, queue) = {
            #[cfg(target_os = "windows")]
            if transparent {
                let dx12_desc = wgpu::InstanceDescriptor {
                    backends: wgpu::Backends::DX12,
                    backend_options: wgpu::BackendOptions {
                        dx12: wgpu::Dx12BackendOptions {
                            presentation_system: wgpu::wgt::Dx12SwapchainKind::DxgiFromVisual,
                            ..wgpu::Dx12BackendOptions::from_env_or_default()
                        },
                        ..wgpu::BackendOptions::from_env_or_default()
                    },
                    ..wgpu::InstanceDescriptor::new_with_display_handle(Box::new(window.clone()))
                };
                match create_surface_adapter_and_device(window.clone(), dx12_desc) {
                    Ok(quad) => quad,
                    Err(err) => {
                        log::warn!(
                            "DX12 DxgiFromVisual surface/adapter/device failed ({err}); falling back to default wgpu instance"
                        );
                        create_surface_adapter_and_device(
                            window.clone(),
                            wgpu::InstanceDescriptor::new_with_display_handle(Box::new(window)),
                        )?
                    }
                }
            } else {
                create_surface_adapter_and_device(
                    window.clone(),
                    wgpu::InstanceDescriptor::new_with_display_handle(Box::new(window)),
                )?
            }

            #[cfg(not(target_os = "windows"))]
            {
                create_surface_adapter_and_device(
                    window.clone(),
                    wgpu::InstanceDescriptor::new_with_display_handle(Box::new(window)),
                )?
            }
        };

        let device_lost = Arc::new(AtomicBool::new(false));
        {
            let lost = Arc::clone(&device_lost);
            device.set_device_lost_callback(move |reason, message| {
                log::warn!("wgpu device lost ({reason:?}): {message}");
                lost.store(true, Ordering::Release);
            });
        }
        {
            let lost = Arc::clone(&device_lost);
            device.on_uncaptured_error(Arc::new(move |err| {
                log::error!("wgpu uncaptured error: {err}");
                lost.store(true, Ordering::Release);
            }));
        }

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| {
                matches!(
                    f,
                    wgpu::TextureFormat::Bgra8UnormSrgb | wgpu::TextureFormat::Rgba8UnormSrgb
                )
            })
            .or_else(|| caps.formats.iter().copied().find(|f| f.is_srgb()))
            .or_else(|| caps.formats.first().copied())
            .context("surface reported no supported texture formats")?;

        let alpha_mode = choose_alpha_mode(&caps.alpha_modes, transparent)?;

        let surface_transparent = transparent && is_transparent_alpha_mode(alpha_mode);
        let present_mode = choose_present_mode(&caps.present_modes);
        let info = adapter.get_info();
        log::info!(
            "wgpu adapter: {:?} (backend: {:?}, type: {:?}), present_mode: {:?}, alpha_mode: {:?}, surface_transparent: {}",
            info.name,
            info.backend,
            info.device_type,
            present_mode,
            alpha_mode,
            surface_transparent
        );

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width,
            height,
            present_mode,
            alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        configure_surface_checked(&device, &surface, &config, &device_lost)
            .map_err(|err| anyhow::anyhow!(err))?;

        let mut renderer = SlugRenderer::new(&device, &queue, format);
        if device_lost.load(Ordering::Acquire) {
            anyhow::bail!("GPU device lost during renderer initialization");
        }
        renderer.set_asset_dir(asset_dir);
        Ok(Self {
            surface,
            device,
            queue,
            config,
            renderer,
            transparent: surface_transparent,
            needs_configure: false,
            consecutive_reconfigures: 0,
            device_lost,
        })
    }

    pub fn resize(&mut self, width_px: u32, height_px: u32) {
        if width_px == 0 || height_px == 0 {
            return;
        }
        if self.config.width == width_px && self.config.height == height_px {
            return;
        }
        self.config.width = width_px;
        self.config.height = height_px;
        self.needs_configure = true;
    }

    pub fn reconfigure(&mut self) {
        self.needs_configure = true;
    }

    pub fn render_frame(
        &mut self,
        host: &NativeHost,
        commands: &[RenderCommand],
        dpr: f32,
        on_embed: Option<&mut dyn FnMut(EmbedEvent)>,
    ) -> SurfaceFrameOutcome {
        if self.device_lost.load(Ordering::Acquire) {
            return SurfaceFrameOutcome::RecreateDevice("GPU device lost".into());
        }
        if self.needs_configure {
            if let Err(err) = configure_surface_checked(
                &self.device,
                &self.surface,
                &self.config,
                &self.device_lost,
            ) {
                return SurfaceFrameOutcome::RecreateDevice(err);
            }
            self.needs_configure = false;
        }
        let (frame, suboptimal) = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(tex) => (tex, false),
            wgpu::CurrentSurfaceTexture::Suboptimal(tex) => (tex, true),
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return SurfaceFrameOutcome::Skipped;
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                return record_surface_reconfigure(
                    &mut self.consecutive_reconfigures,
                    &mut self.needs_configure,
                    false,
                );
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                return SurfaceFrameOutcome::RecreateDevice(
                    "wgpu surface validation failure".to_string(),
                );
            }
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        self.renderer.prepare_and_upload(
            &self.device,
            &self.queue,
            host,
            commands,
            self.config.width,
            self.config.height,
            dpr,
            on_embed,
        );

        let clear = clear_color_for_theme(
            host.theme(),
            self.transparent,
            self.config.format.is_srgb(),
        );
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("thing_native_frame"),
            });
        self.renderer.record_pass(&mut encoder, &view, clear);
        self.queue.submit([encoder.finish()]);
        if self.device_lost.load(Ordering::Acquire) {
            drop(frame);
            return SurfaceFrameOutcome::RecreateDevice("GPU device lost during submit".into());
        }
        self.queue.present(frame);
        if self.device_lost.load(Ordering::Acquire) {
            return SurfaceFrameOutcome::RecreateDevice("GPU device lost during present".into());
        }
        if suboptimal {
            record_surface_reconfigure(
                &mut self.consecutive_reconfigures,
                &mut self.needs_configure,
                true,
            )
        } else {
            self.consecutive_reconfigures = 0;
            SurfaceFrameOutcome::Presented
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SurfaceFrameOutcome {
    Presented,
    Skipped,
    Reconfigure,
    Suboptimal,
    RecreateDevice(String),
}

/// Render `commands` to an offscreen `Rgba8UnormSrgb` texture and read back RGBA8 bytes.
/// Used for headless smoke verification without a window system.
pub fn render_offscreen_rgba(
    host: &NativeHost,
    commands: &[RenderCommand],
    width_px: u32,
    height_px: u32,
    dpr: f32,
    transparent: bool,
) -> Result<Option<Vec<u8>>> {
    let w = width_px.max(1);
    let h = height_px.max(1);
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    })) else {
        return Ok(None);
    };

    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("thing-native-offscreen"),
        required_features: wgpu::Features::empty(),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .context("request offscreen wgpu device")?;

    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("offscreen_target"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());

    let mut renderer = SlugRenderer::new(&device, &queue, format);
    renderer.prepare_and_upload(&device, &queue, host, commands, w, h, dpr, None);

    let clear = clear_color_for_theme(host.theme(), transparent, format.is_srgb());
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("offscreen_encoder"),
    });
    renderer.record_pass(&mut encoder, &view, clear);

    let bytes_per_row = (w * 4).next_multiple_of(256);
    let read_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("offscreen_readback"),
        size: u64::from(bytes_per_row) * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &read_buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );

    queue.submit([encoder.finish()]);
    read_buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    let mapped = read_buf
        .slice(..)
        .get_mapped_range()
        .context("map offscreen readback buffer")?;
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h as usize {
        let src_off = y * bytes_per_row as usize;
        let dst_off = y * (w as usize * 4);
        out[dst_off..dst_off + w as usize * 4]
            .copy_from_slice(&mapped[src_off..src_off + w as usize * 4]);
    }
    drop(mapped);
    read_buf.unmap();
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;

    #[test]
    fn offscreen_smoke_renders_demo_when_adapter_present() {
        let mut host = NativeHost::new("renderer.native", 15_000);
        demo::install_demo(&mut host, &[]).expect("install demo");
        let frame = host.frame(1_767_225_600_000, 640.0, 480.0, 1.0).unwrap();
        assert!(!frame.commands.is_empty());

        if let Some(rgba) =
            render_offscreen_rgba(&host, &frame.commands, 640, 480, 1.0, false).unwrap()
        {
            assert_eq!(rgba.len(), 640 * 480 * 4);
            let non_bg = rgba
                .chunks_exact(4)
                .filter(|px| px[0] != 0x1e || px[1] != 0x1e || px[2] != 0x2e)
                .count();
            assert!(non_bg > 1000, "expected rendered demo pixels, got {non_bg}");
        }
    }

    #[test]
    fn offscreen_clip_depth_40_and_degenerate_sdfs_when_adapter_present() {
        use thing_contract::Rgba;
        use thing_core::layout::Rect;

        let host = NativeHost::new("renderer.native", 15_000);
        let mut cmds = Vec::new();
        cmds.push(RenderCommand::ClipPush {
            rect: Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 },
            radius: 40.0,
        });
        for _ in 0..39 {
            cmds.push(RenderCommand::ClipPush {
                rect: Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 },
                radius: 0.0,
            });
        }
        cmds.push(RenderCommand::FillRect {
            rect: Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 },
            radius: 0.0,
            color: Rgba { r: 255, g: 255, b: 255, a: 255 },
        });
        for _ in 0..40 {
            cmds.push(RenderCommand::ClipPop);
        }

        // Degenerate shapes at (150, 20) must leave background untouched.
        cmds.push(RenderCommand::FillRect {
            rect: Rect { x: 150.0, y: 20.0, w: 0.0, h: 0.0 },
            radius: 0.0,
            color: Rgba { r: 255, g: 0, b: 0, a: 255 },
        });
        cmds.push(RenderCommand::StrokeRect {
            rect: Rect { x: 150.0, y: 50.0, w: 20.0, h: 20.0 },
            radius: 0.0,
            width: 0.0,
            color: Rgba { r: 0, g: 0, b: 255, a: 255 },
        });
        cmds.push(RenderCommand::Polyline {
            points: vec![(120.0, 90.0), (180.0, 90.0)],
            width: 0.0,
            color: Rgba { r: 255, g: 255, b: 0, a: 255 },
        });
        cmds.push(RenderCommand::Polygon {
            points: vec![(120.0, 10.0), (180.0, 70.0), (180.0, 10.0), (120.0, 70.0)],
            color: Rgba { r: 0, g: 255, b: 0, a: 255 },
        });

        if let Some(rgba) = render_offscreen_rgba(&host, &cmds, 200, 120, 1.0, false).unwrap() {
            let px = |x: usize, y: usize| -> [u8; 4] {
                let i = (y * 200 + x) * 4;
                [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
            };
            // Corner (2,2) is clipped by outer rounded ClipPush(radius=40) at depth 40.
            assert_eq!(px(2, 2), [0x1e, 0x1e, 0x2e, 0xff]);
            // Center (50,50) is white inside all 40 clips.
            assert_eq!(px(50, 50), [255, 255, 255, 255]);
            // Degenerate SDFs and bowtie must leave right half at background color.
            assert_eq!(px(150, 20), [0x1e, 0x1e, 0x2e, 0xff]);
            assert_eq!(px(150, 50), [0x1e, 0x1e, 0x2e, 0xff]);
            assert_eq!(px(150, 90), [0x1e, 0x1e, 0x2e, 0xff]);
            assert_eq!(px(150, 12), [0x1e, 0x1e, 0x2e, 0xff]);
        }
    }

    #[test]
    fn choose_present_mode_prefers_mailbox_then_fifo_relaxed_then_fifo_then_first() {
        assert_eq!(
            choose_present_mode(&[
                wgpu::PresentMode::Fifo,
                wgpu::PresentMode::FifoRelaxed,
                wgpu::PresentMode::Mailbox,
                wgpu::PresentMode::Immediate,
            ]),
            wgpu::PresentMode::Mailbox
        );
        assert_eq!(
            choose_present_mode(&[wgpu::PresentMode::Fifo, wgpu::PresentMode::FifoRelaxed]),
            wgpu::PresentMode::FifoRelaxed
        );
        assert_eq!(
            choose_present_mode(&[wgpu::PresentMode::Immediate, wgpu::PresentMode::Fifo]),
            wgpu::PresentMode::Fifo
        );
        assert_eq!(
            choose_present_mode(&[wgpu::PresentMode::Immediate]),
            wgpu::PresentMode::Immediate
        );
        assert_eq!(choose_present_mode(&[]), wgpu::PresentMode::Fifo);
    }

    #[test]
    fn choose_alpha_mode_rejects_empty_and_preserves_preference() {
        assert!(choose_alpha_mode(&[], true).is_err());
        assert!(choose_alpha_mode(&[], false).is_err());
        assert_eq!(
            choose_alpha_mode(
                &[
                    wgpu::CompositeAlphaMode::Opaque,
                    wgpu::CompositeAlphaMode::PreMultiplied,
                ],
                true,
            )
            .unwrap(),
            wgpu::CompositeAlphaMode::PreMultiplied
        );
        assert_eq!(
            choose_alpha_mode(
                &[
                    wgpu::CompositeAlphaMode::PostMultiplied,
                    wgpu::CompositeAlphaMode::Opaque,
                ],
                false,
            )
            .unwrap(),
            wgpu::CompositeAlphaMode::Opaque
        );
        assert_eq!(
            choose_alpha_mode(&[wgpu::CompositeAlphaMode::PostMultiplied], false).unwrap(),
            wgpu::CompositeAlphaMode::PostMultiplied
        );
    }

    #[test]
    fn transparent_alpha_mode_and_clear_color_guard_against_opaque_black() {
        assert!(is_transparent_alpha_mode(wgpu::CompositeAlphaMode::PreMultiplied));
        assert!(!is_transparent_alpha_mode(wgpu::CompositeAlphaMode::PostMultiplied));
        assert!(!is_transparent_alpha_mode(wgpu::CompositeAlphaMode::Opaque));
        assert!(!is_transparent_alpha_mode(wgpu::CompositeAlphaMode::Inherit));
        assert!(!is_transparent_alpha_mode(wgpu::CompositeAlphaMode::Auto));

        let theme = Theme::std();
        assert_eq!(clear_color_for_theme(&theme, true, true), wgpu::Color::TRANSPARENT);
        assert_eq!(clear_color_for_theme(&theme, true, false), wgpu::Color::TRANSPARENT);

        let surface_linear = clear_color_for_theme(&theme, false, true);
        assert!((surface_linear.a - 1.0).abs() < 1e-6);
        assert!(surface_linear.b > surface_linear.r && surface_linear.r > 0.0);

        let surface_srgb_false = clear_color_for_theme(&theme, false, false);
        assert!((surface_srgb_false.r - f64::from(0x1e) / 255.0).abs() < 1e-6);
        assert!((surface_srgb_false.g - f64::from(0x1e) / 255.0).abs() < 1e-6);
        assert!((surface_srgb_false.b - f64::from(0x2e) / 255.0).abs() < 1e-6);
        assert!((surface_srgb_false.a - 1.0).abs() < 1e-6);
    }

    #[test]
    fn consecutive_surface_reconfigures_escalate_to_recreate_device() {
        let mut count = 0;
        let mut needs_configure = false;
        assert_eq!(
            record_surface_reconfigure(&mut count, &mut needs_configure, false),
            SurfaceFrameOutcome::Reconfigure
        );
        assert_eq!(count, 1);
        assert!(needs_configure);

        needs_configure = false;
        assert_eq!(
            record_surface_reconfigure(&mut count, &mut needs_configure, true),
            SurfaceFrameOutcome::Suboptimal
        );
        assert_eq!(count, 2);
        assert!(needs_configure);

        assert!(matches!(
            record_surface_reconfigure(&mut count, &mut needs_configure, true),
            SurfaceFrameOutcome::RecreateDevice(_)
        ));
        assert_eq!(count, 3);

        // Reset on Presented restores Suboptimal/Reconfigure path.
        count = 0;
        needs_configure = false;
        assert_eq!(
            record_surface_reconfigure(&mut count, &mut needs_configure, false),
            SurfaceFrameOutcome::Reconfigure
        );
        assert_eq!(count, 1);
        assert!(needs_configure);
    }
}
