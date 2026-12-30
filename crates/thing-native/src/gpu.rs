//! `wgpu 30` surface management and headless offscreen texture readback over [`HbGpuWgpuRenderer`].

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result};
use thing_core::render::RenderIr;
use thing_core::theme::Theme;
use winit::window::Window;

use crate::commands::EmbedEvent;
use crate::hbgpu_wgpu::HbGpuWgpuRenderer;
use crate::host::NativeHost;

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
    pub renderer: HbGpuWgpuRenderer,
    pub transparent: bool,
    pub uses_composition_visual: bool,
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
    request_adapter_and_device(&instance, surface)
}

fn request_adapter_and_device(
    instance: &wgpu::Instance,
    surface: wgpu::Surface<'static>,
) -> Result<(wgpu::Surface<'static>, wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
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

#[cfg(target_os = "windows")]
fn create_composition_visual_surface_adapter_and_device(
    window: Arc<Window>,
    visual_ptr: *mut std::ffi::c_void,
) -> Result<(wgpu::Surface<'static>, wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
    let dx12_desc = wgpu::InstanceDescriptor {
        backends: wgpu::Backends::DX12,
        backend_options: wgpu::BackendOptions {
            dx12: wgpu::Dx12BackendOptions::from_env_or_default(),
            ..wgpu::BackendOptions::from_env_or_default()
        },
        ..wgpu::InstanceDescriptor::new_with_display_handle(Box::new(window))
    };
    let instance = wgpu::Instance::new(dx12_desc);
    // Safety: caller guarantees `visual_ptr` is a valid `IDCompositionVisual` pointer that
    // outlives this call (`create_surface_unsafe` increments COM refcount internally).
    let surface = unsafe {
        instance
            .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::CompositionVisual(visual_ptr))
            .context("create wgpu CompositionVisual surface")?
    };
    request_adapter_and_device(&instance, surface)
}

impl GpuWindowState {
    #[cfg_attr(not(target_os = "windows"), allow(unused_variables))]
    pub fn new(
        window: Arc<Window>,
        transparent: bool,
        asset_dir: Option<PathBuf>,
        composition_visual: Option<*mut std::ffi::c_void>,
        on_commit: Option<&dyn Fn()>,
    ) -> Result<Self> {
        let size = window.inner_size();
        let width = size.width.max(1);
        let height = size.height.max(1);

        let ((surface, adapter, device, queue), uses_composition_visual) = {
            #[cfg(target_os = "windows")]
            if let Some(visual_ptr) = composition_visual {
                match create_composition_visual_surface_adapter_and_device(
                    window.clone(),
                    visual_ptr,
                ) {
                    Ok(quad) => (quad, true),
                    Err(err) => {
                        log::warn!(
                            "CompositionVisual surface/adapter/device failed ({err}); falling back to default wgpu surface"
                        );
                        (
                            create_surface_adapter_and_device(
                                window.clone(),
                                wgpu::InstanceDescriptor::new_with_display_handle(Box::new(window)),
                            )?,
                            false,
                        )
                    }
                }
            } else if transparent {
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
                    Ok(quad) => (quad, false),
                    Err(err) => {
                        log::warn!(
                            "DX12 DxgiFromVisual surface/adapter/device failed ({err}); falling back to default wgpu instance"
                        );
                        (
                            create_surface_adapter_and_device(
                                window.clone(),
                                wgpu::InstanceDescriptor::new_with_display_handle(Box::new(window)),
                            )?,
                            false,
                        )
                    }
                }
            } else {
                (
                    create_surface_adapter_and_device(
                        window.clone(),
                        wgpu::InstanceDescriptor::new_with_display_handle(Box::new(window)),
                    )?,
                    false,
                )
            }

            #[cfg(not(target_os = "windows"))]
            {
                (
                    create_surface_adapter_and_device(
                        window.clone(),
                        wgpu::InstanceDescriptor::new_with_display_handle(Box::new(window)),
                    )?,
                    false,
                )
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
        if uses_composition_visual {
            if let Some(commit) = on_commit {
                commit();
            }
        }

        let mut renderer = HbGpuWgpuRenderer::new(&device, &queue, format);
        renderer.set_device_lost(Arc::clone(&device_lost));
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
            uses_composition_visual,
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
        host: &mut NativeHost,
        ir: &RenderIr,
        dpr: f32,
        on_embed: Option<&mut dyn FnMut(EmbedEvent)>,
        on_commit: Option<&dyn Fn()>,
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
            if self.uses_composition_visual {
                if let Some(commit) = on_commit {
                    commit();
                }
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
            ir,
            self.config.width,
            self.config.height,
            dpr,
            on_embed,
        );
        if self.device_lost.load(Ordering::Acquire) {
            drop(frame);
            return SurfaceFrameOutcome::RecreateDevice(
                "GPU device lost during frame upload".into(),
            );
        }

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
        self.renderer.mark_submitted(&self.queue);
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

/// Render `ir` to an offscreen `Rgba8UnormSrgb` texture and read back RGBA8 bytes.
/// Used for headless smoke verification without a window system.
pub fn render_offscreen_rgba(
    host: &mut NativeHost,
    ir: &RenderIr,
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

    let mut renderer = HbGpuWgpuRenderer::new(&device, &queue, format);
    renderer.prepare_and_upload(&device, &queue, host, ir, w, h, dpr, None);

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
    renderer.mark_submitted(&queue);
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
        assert!(!frame.ir.ops.is_empty());

        if let Some(rgba) =
            render_offscreen_rgba(&mut host, &frame.ir, 640, 480, 1.0, false).unwrap()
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
        use thing_core::render::{CornerRadii, FillPaint, RenderOp, StrokeCap, StrokeJoin};

        let mut host = NativeHost::new("renderer.native", 15_000);
        let mut ir = RenderIr::default();
        ir.push_op(RenderOp::ClipPush {
            rect: Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 },
            radii: CornerRadii::uniform(40.0),
        });
        for _ in 0..39 {
            ir.push_op(RenderOp::ClipPush {
                rect: Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 },
                radii: CornerRadii::ZERO,
            });
        }
        ir.push_op(RenderOp::FillRect {
            rect: Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 },
            radii: CornerRadii::ZERO,
            fill: FillPaint::Solid(Rgba { r: 255, g: 255, b: 255, a: 255 }),
            shadow: None,
        });
        for _ in 0..40 {
            ir.push_op(RenderOp::ClipPop);
        }

        // Degenerate zero-size rect must leave background untouched.
        ir.push_op(RenderOp::FillRect {
            rect: Rect { x: 150.0, y: 20.0, w: 0.0, h: 0.0 },
            radii: CornerRadii::ZERO,
            fill: FillPaint::Solid(Rgba { r: 255, g: 0, b: 0, a: 255 }),
            shadow: None,
        });
        let poly_pts = ir.push_points(&[(120.0, 90.0), (120.0, 90.0)]);
        ir.push_op(RenderOp::Polyline {
            points: poly_pts,
            width: 2.0,
            cap: StrokeCap::Butt,
            join: StrokeJoin::Miter,
            color: Rgba { r: 255, g: 255, b: 0, a: 255 },
        });

        if let Some(rgba) = render_offscreen_rgba(&mut host, &ir, 200, 120, 1.0, false).unwrap() {
            let px = |x: usize, y: usize| -> [u8; 4] {
                let i = (y * 200 + x) * 4;
                [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
            };
            // Corner (2,2) is clipped by outer rounded ClipPush(radius=40) at depth 40.
            assert_eq!(px(2, 2), [0x1e, 0x1e, 0x2e, 0xff]);
            // Center (50,50) is white inside all 40 clips.
            assert_eq!(px(50, 50), [255, 255, 255, 255]);
            // Degenerate SDFs leave right half at background color.
            assert_eq!(px(150, 20), [0x1e, 0x1e, 0x2e, 0xff]);
            assert_eq!(px(150, 90), [0x1e, 0x1e, 0x2e, 0xff]);
        }
    }

    #[test]
    fn offscreen_renders_rounded_gradient_rects_and_drop_shadows_when_adapter_present() {
        use thing_contract::Rgba;
        use thing_core::layout::Rect;
        use thing_core::render::{
            CornerRadii, DropShadow, FillPaint, Gradient, GradientKind, GradientStop, RenderOp,
        };

        let mut host = NativeHost::new("renderer.native", 15_000);
        let mut ir = RenderIr::default();

        // 1. Solid rounded rect with per-corner radii and drop shadow
        let shadow = ir.push_shadow(DropShadow {
            offset: (6.0, 6.0),
            blur_px: 4.0,
            color: Rgba { r: 0, g: 0, b: 0, a: 220 },
        });
        ir.push_op(RenderOp::FillRect {
            rect: Rect { x: 20.0, y: 20.0, w: 60.0, h: 60.0 },
            radii: CornerRadii { tl: 24.0, tr: 2.0, br: 12.0, bl: 2.0 },
            fill: FillPaint::Solid(Rgba { r: 40, g: 180, b: 255, a: 255 }),
            shadow: Some(shadow),
        });

        // 2. Linear gradient rect (red -> green -> blue)
        let lin_stops = ir.push_stops(&[
            GradientStop { offset: 0.0, color: Rgba { r: 255, g: 0, b: 0, a: 255 } },
            GradientStop { offset: 0.5, color: Rgba { r: 0, g: 255, b: 0, a: 255 } },
            GradientStop { offset: 1.0, color: Rgba { r: 0, g: 0, b: 255, a: 255 } },
        ]);
        let lin_grad = ir.push_gradient(Gradient {
            kind: GradientKind::Linear { start: (100.0, 20.0), end: (220.0, 20.0) },
            stops: lin_stops,
        });
        ir.push_op(RenderOp::FillRect {
            rect: Rect { x: 100.0, y: 20.0, w: 120.0, h: 60.0 },
            radii: CornerRadii::uniform(6.0),
            fill: FillPaint::Gradient(lin_grad),
            shadow: None,
        });

        // 3. Radial gradient rect (white center -> orange edge)
        let rad_stops = ir.push_stops(&[
            GradientStop { offset: 0.0, color: Rgba { r: 255, g: 255, b: 255, a: 255 } },
            GradientStop { offset: 1.0, color: Rgba { r: 255, g: 100, b: 20, a: 255 } },
        ]);
        let rad_grad = ir.push_gradient(Gradient {
            kind: GradientKind::Radial { center: (160.0, 140.0), radius: 40.0 },
            stops: rad_stops,
        });
        ir.push_op(RenderOp::FillRect {
            rect: Rect { x: 120.0, y: 100.0, w: 80.0, h: 80.0 },
            radii: CornerRadii::uniform(10.0),
            fill: FillPaint::Gradient(rad_grad),
            shadow: None,
        });

        if let Some(rgba) = render_offscreen_rgba(&mut host, &ir, 260, 200, 1.0, false).unwrap() {
            let px = |x: usize, y: usize| -> [u8; 4] {
                let i = (y * 260 + x) * 4;
                [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
            };
            // Top-left corner (22, 22) is outside tl=24 rounded rect, still background.
            assert_eq!(px(22, 22), [0x1e, 0x1e, 0x2e, 0xff]);
            // Inside solid rect (50, 50) is bright cyan.
            let solid_px = px(50, 50);
            assert!(solid_px[2] > 230 && solid_px[1] > 160 && solid_px[0] < 60, "got {solid_px:?}");
            // Drop shadow below-right at (82, 82) is darkened below background (0x1e, 0x1e, 0x2e).
            let shadow_px = px(82, 82);
            assert!(shadow_px[2] < 0x2e, "expected darkened shadow at (82,82), got {shadow_px:?}");
            // Linear gradient left vs middle vs right are distinct (red, green, blue).
            let lin_l = px(108, 50);
            let lin_m = px(160, 50);
            let lin_r = px(212, 50);
            assert!(lin_l[0] > 200 && lin_l[2] < 40, "lin_l={lin_l:?}");
            assert!(lin_m[1] > 200 && lin_m[0] < 40, "lin_m={lin_m:?}");
            assert!(lin_r[2] > 200 && lin_r[0] < 40, "lin_r={lin_r:?}");
            // Radial gradient center is bright white, mid is warm peach, outer edge is orange.
            let rad_c = px(160, 140);
            let rad_m = px(180, 140);
            let rad_e = px(199, 140);
            assert!(rad_c[0] > 240 && rad_c[1] > 240 && rad_c[2] > 240, "rad_c={rad_c:?}");
            assert!(rad_c[2] > rad_m[2] && rad_m[2] > rad_e[2], "c={rad_c:?} m={rad_m:?} e={rad_e:?}");
            assert!(rad_e[0] > 220 && rad_e[2] < 60, "rad_e={rad_e:?}");
        }
    }

    #[test]
    fn offscreen_renders_path_arc_and_polygon_via_hbgpu_draw_when_adapter_present() {
        use std::f32::consts::PI;
        use thing_contract::Rgba;
        use thing_core::render::{CornerRadii, FillPaint, PathOp, RenderOp};

        let mut host = NativeHost::new("renderer.native", 15_000);
        let mut ir = RenderIr::default();

        let arc_ops = ir.push_path_ops(&[PathOp::Arc {
            cx: 60.0,
            cy: 60.0,
            radius: 36.0,
            start_rad: 0.0,
            end_rad: PI,
            stroke_width: 8.0,
        }]);
        ir.push_op(RenderOp::Path {
            origin: (0.0, 0.0),
            ops: arc_ops,
            cache_key: Some(0xABCD_1234),
            fill: Some(FillPaint::Solid(Rgba { r: 80, g: 240, b: 140, a: 255 })),
            stroke: None,
            shadow: None,
        });

        let tri_pts = ir.push_points(&[(140.0, 20.0), (200.0, 100.0), (120.0, 100.0)]);
        ir.push_op(RenderOp::Polygon {
            points: tri_pts,
            fill: FillPaint::Solid(Rgba { r: 240, g: 120, b: 255, a: 255 }),
        });
        let _ = CornerRadii::ZERO;

        if let Some(rgba) = render_offscreen_rgba(&mut host, &ir, 220, 130, 1.0, false).unwrap() {
            let px = |x: usize, y: usize| -> [u8; 4] {
                let i = (y * 220 + x) * 4;
                [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
            };
            // Bottom of clockwise 0..PI Y-down arc at (60, 96) is green-dominant.
            let arc_px = px(60, 96);
            assert!(arc_px[1] > 200 && arc_px[0] < 120, "arc_px={arc_px:?}");
            // Center of arc (60, 60) remains background.
            assert_eq!(px(60, 60), [0x1e, 0x1e, 0x2e, 0xff]);
            // Inside triangle (150, 80) is magenta.
            let poly_px = px(150, 80);
            assert!(poly_px[0] > 200 && poly_px[2] > 200, "poly_px={poly_px:?}");
        }
    }

    #[test]
    fn offscreen_renders_text_glyphs_via_hbgpu_draw_when_adapter_present() {
        use thing_contract::{NodeId, Rgba};
        use thing_core::layout::{Run, TextRequest};
        use thing_core::render::{IrSpan, RenderOp, TextRunRef};

        let mut host = NativeHost::new("renderer.native", 15_000);
        host.register_font(
            include_bytes!("../../../Resources/Fonts/UbuntuSans[wdth,wght].ttf").to_vec(),
            700.0,
            100.0,
            0.0,
        )
        .unwrap();

        let node = NodeId::new("gpu-text-probe");
        let layout = host.measure_text(
            &TextRequest {
                node: &node,
                text: "HELLO",
                style_token: "thing.text",
                wrap: false,
                max_lines: Some(1),
                geometry: false,
                axes: &[],
                features: &[],
            },
            300.0,
        );
        let line = layout.lines.into_iter().next().expect("shaped line");
        let mut ir = RenderIr::default();
        if let Run::Glyphs { font, glyphs, .. } = line.run {
            let span = ir.push_glyphs(&glyphs);
            ir.push_op(RenderOp::Text {
                origin: (16.0, 16.0),
                run: TextRunRef::Glyphs {
                    font,
                    size: 32.0,
                    glyphs: span,
                    axes: IrSpan::EMPTY,
                    palette: None,
                },
                color: Rgba { r: 255, g: 255, b: 255, a: 255 },
                shadow: None,
            });
        }

        if let Some(rgba) = render_offscreen_rgba(&mut host, &ir, 240, 80, 1.0, false).unwrap() {
            let mut lit_inside = 0usize;
            for y in 12..60usize {
                for x in 12..180usize {
                    let i = (y * 240 + x) * 4;
                    if rgba[i] > 180 && rgba[i + 1] > 180 && rgba[i + 2] > 180 {
                        lit_inside += 1;
                    }
                }
            }
            assert!(lit_inside > 100, "expected crisp white glyph pixels, got {lit_inside}");
            // Far corner stays background.
        let i_far = (75 * 240 + 230) * 4;
        assert_eq!(
            [rgba[i_far], rgba[i_far + 1], rgba[i_far + 2], rgba[i_far + 3]],
            [0x1e, 0x1e, 0x2e, 0xff]
        );
        }
    }

    #[test]
    fn offscreen_renders_isotropic_gaussian_shadow_on_rounded_rect_path_and_rect() {
        use thing_contract::Rgba;
        use thing_core::layout::Rect;
        use thing_core::render::{CornerRadii, DropShadow, FillPaint, PathOp, RenderOp};

        let mut host = NativeHost::new("renderer.native", 15_000);
        let mut ir = RenderIr::default();

        let shadow = ir.push_shadow(DropShadow {
            offset: (0.0, 0.0),
            blur_px: 10.0,
            color: Rgba { r: 56, g: 189, b: 248, a: 230 },
        });

        // 1. Shadowed PathOp::RoundedRect (same path primitive used for Ansuz badge).
        let badge_ops = ir.push_path_ops(&[PathOp::RoundedRect {
            x: 32.0,
            y: 32.0,
            w: 48.0,
            h: 48.0,
            radii: CornerRadii::uniform(10.0),
            stroke_width: None,
        }]);
        ir.push_op(RenderOp::Path {
            origin: (0.0, 0.0),
            ops: badge_ops,
            cache_key: Some(0xBAD6_E001),
            fill: Some(FillPaint::Solid(Rgba { r: 16, g: 24, b: 48, a: 255 })),
            stroke: None,
            shadow: Some(shadow),
        });

        // 2. Shadowed RenderOp::FillRect (analytical Evan Wallace Gaussian rounded-box shadow).
        ir.push_op(RenderOp::FillRect {
            rect: Rect { x: 160.0, y: 32.0, w: 48.0, h: 48.0 },
            radii: CornerRadii::uniform(10.0),
            fill: FillPaint::Solid(Rgba { r: 16, g: 24, b: 48, a: 255 }),
            shadow: Some(shadow),
        });

        if let Some(rgba) = render_offscreen_rgba(&mut host, &ir, 240, 128, 1.0, true).unwrap() {
            let alpha = |x: usize, y: usize| -> u8 { rgba[(y * 240 + x) * 4 + 3] };

            // PathOp::RoundedRect corner arc center is (70, 70), r=10 => corner edge ~ (77.1, 77.1).
            // Old buggy Slug ramp left diagonal corner pixels outside [32..80, 32..80] at alpha == 0.
            let p_d78 = alpha(78, 78);
            let p_d80 = alpha(80, 80);
            let p_d82 = alpha(82, 82);
            let p_d86 = alpha(86, 86);
            assert!(p_d80 > 10 && p_d82 > 0, "expected smooth Gaussian corner glow at (80,80)={p_d80}, (82,82)={p_d82}");
            assert!(
                p_d78 > p_d80 && p_d80 > p_d82 && p_d82 > p_d86,
                "expected monotonic Gaussian decay along corner diagonal: {p_d78} -> {p_d80} -> {p_d82} -> {p_d86}"
            );
            assert_eq!(alpha(118, 118), 0, "far corner must stay transparent");

            // Isotropy check: SDF distance ~4px outside corner (80,80) vs ~4px outside straight edge (84,56).
            let p_corner_4 = alpha(80, 80);
            let p_edge_4 = alpha(84, 56);
            assert!(p_corner_4 > 20 && p_edge_4 > 20, "corner={p_corner_4} edge={p_edge_4}");
            assert!(
                u16::from(p_corner_4) * 3 >= u16::from(p_edge_4)
                    && p_corner_4 <= p_edge_4.saturating_add(20),
                "expected isotropic corner/edge Gaussian ratio without cross-axis spike: corner={p_corner_4}, edge={p_edge_4}"
            );

            // FillRect analytical 2D Gaussian rounded-box shadow at [160..208, 32..80].
            let r_d78 = alpha(206, 78);
            let r_d80 = alpha(208, 80);
            let r_d82 = alpha(210, 82);
            let r_d86 = alpha(214, 86);
            assert!(r_d80 > 10 && r_d82 > 0, "expected smooth FillRect Gaussian glow at (208,80)={r_d80}, (210,82)={r_d82}");
            assert!(
                r_d78 > r_d80 && r_d80 > r_d82 && r_d82 > r_d86,
                "expected monotonic FillRect Gaussian decay: {r_d78} -> {r_d80} -> {r_d82} -> {r_d86}"
            );
            assert_eq!(alpha(238, 120), 0, "far FillRect pixel must stay transparent");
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
