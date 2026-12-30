//! Per-panel Windows 11 frosted-glass backdrop compositor (`Windows.UI.Composition`) and
//! platform-independent `RenderIr` glass panel extraction.

use thing_core::layout::Rect;
use thing_core::render::{Affine2D, FillPaint, RenderIr, RenderOp};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BackdropPanel {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub radius: f32,
}

const MIN_PANEL_LOGICAL_W: f32 = 60.0;
const MIN_PANEL_LOGICAL_H: f32 = 32.0;
const MIN_GLASS_ALPHA: f32 = 0.05;
const MAX_GLASS_ALPHA: f32 = 0.96;

fn fill_max_alpha(ir: &RenderIr, fill: FillPaint) -> f32 {
    match fill {
        FillPaint::Solid(c) => f32::from(c.a) / 255.0,
        FillPaint::Gradient(g_idx) => ir
            .gradient(g_idx)
            .and_then(|g| ir.stops(g.stops))
            .map(|stops| {
                stops
                    .iter()
                    .map(|s| f32::from(s.color.a) / 255.0)
                    .fold(0.0_f32, f32::max)
            })
            .unwrap_or(0.0),
    }
}

fn transform_rect_aabb(xform: Affine2D, rect: Rect) -> Option<(f32, f32, f32, f32)> {
    let corners = [
        xform.transform_point((rect.x, rect.y)),
        xform.transform_point((rect.x + rect.w, rect.y)),
        xform.transform_point((rect.x, rect.y + rect.h)),
        xform.transform_point((rect.x + rect.w, rect.y + rect.h)),
    ];
    let min_x = corners.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
    let min_y = corners.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
    let max_x = corners.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
    let max_y = corners.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
    if min_x.is_finite() && min_y.is_finite() && max_x.is_finite() && max_y.is_finite() {
        Some((min_x, min_y, max_x, max_y))
    } else {
        None
    }
}

fn contains_panel(outer: &BackdropPanel, inner: &BackdropPanel, tol: f32) -> bool {
    inner.x >= outer.x - tol
        && inner.y >= outer.y - tol
        && inner.x + inner.w <= outer.x + outer.w + tol
        && inner.y + inner.h <= outer.y + outer.h + tol
}

/// Extract deduplicated translucent glass panel rects in physical pixels from `ir`.
///
/// Selects non-shadow `RenderOp::FillRect` operations with translucent alpha
/// (`0.05 < max_alpha < 0.96`), logical bounds `>= 60×32`, and visible clipped area,
/// skipping nested wells contained inside an outer glass panel so card gaps stay unblurred.
pub fn collect_backdrop_panels(ir: &RenderIr, dpr: f32) -> Vec<BackdropPanel> {
    let dpr_safe = if dpr.is_finite() && dpr > 0.0 { dpr } else { 1.0 };

    let mut transform_stack: Vec<Affine2D> = Vec::new();
    let mut current_transform = Affine2D::IDENTITY;

    // `None` = unclipped; `Some(Rect { w: 0, h: 0, .. })` = clipped empty.
    let mut clip_stack: Vec<Option<Rect>> = Vec::new();
    let mut current_clip: Option<Rect> = None;

    let mut opacity_stack: Vec<f32> = Vec::new();
    let mut current_opacity: f32 = 1.0;

    let mut panels: Vec<BackdropPanel> = Vec::new();

    for &op in &ir.ops {
        match op {
            RenderOp::TransformPush { matrix } => {
                transform_stack.push(current_transform);
                current_transform = matrix.then(current_transform);
            }
            RenderOp::TransformPop => {
                current_transform = transform_stack.pop().unwrap_or(Affine2D::IDENTITY);
            }
            RenderOp::OpacityPush { alpha } => {
                opacity_stack.push(current_opacity);
                let a = if alpha.is_finite() {
                    alpha.clamp(0.0, 1.0)
                } else {
                    1.0
                };
                current_opacity *= a;
            }
            RenderOp::OpacityPop => {
                current_opacity = opacity_stack.pop().unwrap_or(1.0);
            }
            RenderOp::ClipPush { rect, .. } => {
                clip_stack.push(current_clip);
                let next = match current_clip {
                    Some(c) if c.w <= 0.0 || c.h <= 0.0 => Some(c),
                    prev => match transform_rect_aabb(current_transform, rect) {
                        Some((x0, y0, x1, y1)) => {
                            let (ix0, iy0, ix1, iy1) = match prev {
                                Some(p) => (
                                    x0.max(p.x),
                                    y0.max(p.y),
                                    x1.min(p.x + p.w),
                                    y1.min(p.y + p.h),
                                ),
                                None => (x0, y0, x1, y1),
                            };
                            Some(Rect {
                                x: ix0,
                                y: iy0,
                                w: (ix1 - ix0).max(0.0),
                                h: (iy1 - iy0).max(0.0),
                            })
                        }
                        None => Some(Rect {
                            x: 0.0,
                            y: 0.0,
                            w: 0.0,
                            h: 0.0,
                        }),
                    },
                };
                current_clip = next;
            }
            RenderOp::ClipPop => {
                current_clip = clip_stack.pop().unwrap_or(None);
            }
            RenderOp::FillRect {
                rect,
                radii,
                fill,
                shadow: _,
            } => {
                if rect.w <= 0.0 || rect.h <= 0.0 {
                    continue;
                }
                let max_alpha = fill_max_alpha(ir, fill) * current_opacity;
                if !(max_alpha > MIN_GLASS_ALPHA && max_alpha < MAX_GLASS_ALPHA) {
                    continue;
                }
                let Some((mut x0, mut y0, mut x1, mut y1)) =
                    transform_rect_aabb(current_transform, rect)
                else {
                    continue;
                };
                if let Some(clip) = current_clip {
                    if clip.w <= 0.0 || clip.h <= 0.0 {
                        continue;
                    }
                    x0 = x0.max(clip.x);
                    y0 = y0.max(clip.y);
                    x1 = x1.min(clip.x + clip.w);
                    y1 = y1.min(clip.y + clip.h);
                }
                let lw = x1 - x0;
                let lh = y1 - y0;
                if lw < MIN_PANEL_LOGICAL_W || lh < MIN_PANEL_LOGICAL_H {
                    continue;
                }

                let sx = current_transform.a.hypot(current_transform.b);
                let sy = current_transform.c.hypot(current_transform.d);
                let scale = 0.5 * (sx + sy);
                let avg_r = 0.25 * (radii.tl + radii.tr + radii.br + radii.bl) * scale;

                let pw = lw * dpr_safe;
                let ph = lh * dpr_safe;
                let candidate = BackdropPanel {
                    x: x0 * dpr_safe,
                    y: y0 * dpr_safe,
                    w: pw,
                    h: ph,
                    radius: (avg_r * dpr_safe).clamp(0.0, 0.5 * pw.min(ph)),
                };
                let tol = 1.0 * dpr_safe;
                if panels.iter().any(|existing| contains_panel(existing, &candidate, tol)) {
                    continue;
                }
                panels.retain(|existing| !contains_panel(&candidate, existing, tol));
                panels.push(candidate);
            }
            _ => {}
        }
    }

    panels
}

#[cfg(target_os = "windows")]
mod win {
    use std::ffi::c_void;
    use std::sync::Mutex;

    use anyhow::{Context, Result};
    use windows::Foundation::{IPropertyValue, PropertyValue};
    use windows::Graphics::Effects::{
        IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl,
    };
    use windows::System::{DispatcherQueue, DispatcherQueueController};
    use windows::UI::Composition::Desktop::DesktopWindowTarget;
    use windows::UI::Composition::{
        CompositionEffectBrush, CompositionEffectSourceParameter, CompositionStretch,
        CompositionSurfaceBrush, Compositor, ContainerVisual, ICompositionSurface, SpriteVisual,
    };
    use windows::Win32::Foundation::{CloseHandle, E_INVALIDARG, HANDLE, HWND};
    use windows::Win32::Graphics::Direct2D::Common::D2D1_BORDER_MODE_HARD;
    use windows::Win32::Graphics::Direct2D::{
        CLSID_D2D1GaussianBlur, D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED,
        D2D1_GAUSSIANBLUR_PROP_BORDER_MODE, D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION,
        D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION,
    };
    use windows::Win32::Graphics::DirectComposition::DCompositionCreateSurfaceHandle;
    use windows::Win32::System::WinRT::Composition::{
        ICompositorDesktopInterop, ICompositorInterop,
    };
    use windows::Win32::System::WinRT::Graphics::Direct2D::{
        GRAPHICS_EFFECT_PROPERTY_MAPPING, GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT,
        IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl,
    };
    use windows::Win32::System::WinRT::{
        CreateDispatcherQueueController, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT,
        DispatcherQueueOptions,
    };
    use windows::core::{GUID, HSTRING, Interface, PCWSTR, implement};
    use windows_numerics::{Vector2, Vector3};

    use super::BackdropPanel;

    const GAUSSIAN_BLUR_STDDEV: f32 = 18.0;
    const COMPOSITIONOBJECT_ALL_ACCESS: u32 = 0x0003;

    struct OwnedSurfaceHandle(HANDLE);

    impl Drop for OwnedSurfaceHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct QuantizedPanel {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        radius: i32,
    }

    impl QuantizedPanel {
        fn from_panel(p: &BackdropPanel) -> Self {
            let q = |v: f32| -> i32 {
                if v.is_finite() {
                    (v * 2.0)
                        .round()
                        .clamp(i32::MIN as f32 * 0.5, i32::MAX as f32 * 0.5) as i32
                } else {
                    0
                }
            };
            Self {
                x: q(p.x),
                y: q(p.y),
                w: q(p.w).max(0),
                h: q(p.h).max(0),
                radius: q(p.radius).max(0),
            }
        }
    }

    #[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
    struct GaussianBlurEffect {
        name: Mutex<HSTRING>,
        blur_amount: f32,
        border_mode: u32,
        optimization: u32,
        source: CompositionEffectSourceParameter,
    }

    impl IGraphicsEffectSource_Impl for GaussianBlurEffect_Impl {}

    impl IGraphicsEffect_Impl for GaussianBlurEffect_Impl {
        fn Name(&self) -> windows::core::Result<HSTRING> {
            Ok(self
                .name
                .lock()
                .map(|g| g.clone())
                .unwrap_or_else(|_| HSTRING::new()))
        }

        fn SetName(&self, name: &HSTRING) -> windows::core::Result<()> {
            if let Ok(mut guard) = self.name.lock() {
                *guard = name.clone();
            }
            Ok(())
        }
    }

    impl IGraphicsEffectD2D1Interop_Impl for GaussianBlurEffect_Impl {
        fn GetEffectId(&self) -> windows::core::Result<GUID> {
            Ok(CLSID_D2D1GaussianBlur)
        }

        fn GetNamedPropertyMapping(
            &self,
            name: &PCWSTR,
            index: *mut u32,
            mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
        ) -> windows::core::Result<()> {
            let prop_name = unsafe { name.to_string() }.unwrap_or_default();
            if prop_name == "BlurAmount" || prop_name == "StandardDeviation" {
                if !index.is_null() {
                    unsafe { *index = D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32 };
                }
                if !mapping.is_null() {
                    unsafe { *mapping = GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT };
                }
                Ok(())
            } else {
                Err(windows::core::Error::from(E_INVALIDARG))
            }
        }

        fn GetPropertyCount(&self) -> windows::core::Result<u32> {
            Ok(3)
        }

        fn GetProperty(&self, index: u32) -> windows::core::Result<IPropertyValue> {
            let inspectable = match index {
                x if x == D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32 => {
                    PropertyValue::CreateSingle(self.blur_amount)?
                }
                x if x == D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION.0 as u32 => {
                    PropertyValue::CreateUInt32(self.optimization)?
                }
                x if x == D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32 => {
                    PropertyValue::CreateUInt32(self.border_mode)?
                }
                _ => return Err(windows::core::Error::from(E_INVALIDARG)),
            };
            inspectable.cast()
        }

        fn GetSource(&self, index: u32) -> windows::core::Result<IGraphicsEffectSource> {
            if index == 0 {
                self.source.cast()
            } else {
                Err(windows::core::Error::from(E_INVALIDARG))
            }
        }

        fn GetSourceCount(&self) -> windows::core::Result<u32> {
            Ok(1)
        }
    }

    pub struct BackdropCompositor {
        // Drop order is load-bearing: child visuals, brushes, composition surface,
        // and window target drop before `compositor`; `surface_handle` closes after
        // `compositor` (and after `gpu::wgpu::Surface` in `NativeApp`);
        // `_dispatcher_queue` drops last.
        last_panels: Vec<QuantizedPanel>,
        logged_first_panels: bool,
        blur_brush: CompositionEffectBrush,
        _surface_brush: CompositionSurfaceBrush,
        _composition_surface: ICompositionSurface,
        _content_visual: SpriteVisual,
        backdrop_layer: ContainerVisual,
        _root: ContainerVisual,
        _target: DesktopWindowTarget,
        compositor: Compositor,
        surface_handle: OwnedSurfaceHandle,
        _dispatcher_queue: Option<DispatcherQueueController>,
    }

    impl BackdropCompositor {
        pub fn new(hwnd_raw: *mut c_void) -> Result<Self> {
            if hwnd_raw.is_null() {
                anyhow::bail!("null HWND");
            }
            let hwnd = HWND(hwnd_raw);

            let dispatcher_queue = if DispatcherQueue::GetForCurrentThread().is_ok() {
                None
            } else {
                let options = DispatcherQueueOptions {
                    dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
                    threadType: DQTYPE_THREAD_CURRENT,
                    apartmentType: DQTAT_COM_NONE,
                };
                Some(
                    unsafe { CreateDispatcherQueueController(options) }
                        .context("CreateDispatcherQueueController")?,
                )
            };

            let compositor = Compositor::new().context("Compositor::new")?;
            let desktop_interop: ICompositorDesktopInterop =
                compositor.cast().context("cast ICompositorDesktopInterop")?;
            let target = unsafe { desktop_interop.CreateDesktopWindowTarget(hwnd, false) }
                .context("CreateDesktopWindowTarget")?;

            let root = compositor
                .CreateContainerVisual()
                .context("CreateContainerVisual(root)")?;
            root.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })
                .context("root SetRelativeSizeAdjustment")?;
            target.SetRoot(&root).context("target SetRoot")?;

            let backdrop_layer = compositor
                .CreateContainerVisual()
                .context("CreateContainerVisual(backdrop_layer)")?;
            backdrop_layer
                .SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })
                .context("backdrop_layer SetRelativeSizeAdjustment")?;

            let raw_handle = unsafe {
                DCompositionCreateSurfaceHandle(COMPOSITIONOBJECT_ALL_ACCESS, None)
            }
            .context("DCompositionCreateSurfaceHandle")?;
            if raw_handle.is_invalid() {
                anyhow::bail!("DCompositionCreateSurfaceHandle returned invalid handle");
            }
            let surface_handle = OwnedSurfaceHandle(raw_handle);

            let compositor_interop: ICompositorInterop =
                compositor.cast().context("cast ICompositorInterop")?;
            let composition_surface = unsafe {
                compositor_interop.CreateCompositionSurfaceForHandle(surface_handle.0)
            }
            .context("CreateCompositionSurfaceForHandle")?;
            let surface_brush = compositor
                .CreateSurfaceBrushWithSurface(&composition_surface)
                .context("CreateSurfaceBrushWithSurface")?;
            surface_brush
                .SetStretch(CompositionStretch::None)
                .context("surface_brush SetStretch")?;
            surface_brush
                .SetHorizontalAlignmentRatio(0.0)
                .context("surface_brush SetHorizontalAlignmentRatio")?;
            surface_brush
                .SetVerticalAlignmentRatio(0.0)
                .context("surface_brush SetVerticalAlignmentRatio")?;

            let content_visual = compositor
                .CreateSpriteVisual()
                .context("CreateSpriteVisual(content_visual)")?;
            content_visual
                .SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })
                .context("content_visual SetRelativeSizeAdjustment")?;
            content_visual
                .SetBrush(&surface_brush)
                .context("content_visual SetBrush")?;

            let root_children = root.Children().context("root.Children")?;
            root_children
                .InsertAtBottom(&backdrop_layer)
                .context("InsertAtBottom(backdrop_layer)")?;
            root_children
                .InsertAtTop(&content_visual)
                .context("InsertAtTop(content_visual)")?;

            let host_backdrop = compositor
                .CreateHostBackdropBrush()
                .context("CreateHostBackdropBrush")?;
            let source_name = HSTRING::from("Backdrop");
            let source_param = CompositionEffectSourceParameter::Create(&source_name)
                .context("CompositionEffectSourceParameter::Create")?;
            let effect: IGraphicsEffect = GaussianBlurEffect {
                name: Mutex::new(HSTRING::from("AnsuzHostBackdropBlur")),
                blur_amount: GAUSSIAN_BLUR_STDDEV,
                border_mode: D2D1_BORDER_MODE_HARD.0 as u32,
                optimization: D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED.0 as u32,
                source: source_param,
            }
            .into();
            let factory = compositor
                .CreateEffectFactory(&effect)
                .context("CreateEffectFactory")?;
            let blur_brush = factory.CreateBrush().context("CreateBrush")?;
            blur_brush
                .SetSourceParameter(&source_name, &host_backdrop)
                .context("SetSourceParameter")?;

            log::info!(
                "BackdropCompositor initialized cleanly (blur_std_dev: {GAUSSIAN_BLUR_STDDEV:.1}, path: DCompositionCreateSurfaceHandle)"
            );

            Ok(Self {
                last_panels: Vec::new(),
                logged_first_panels: false,
                blur_brush,
                _surface_brush: surface_brush,
                _composition_surface: composition_surface,
                _content_visual: content_visual,
                backdrop_layer,
                _root: root,
                _target: target,
                compositor,
                surface_handle,
                _dispatcher_queue: dispatcher_queue,
            })
        }

        pub fn surface_handle(&self) -> *mut c_void {
            self.surface_handle.0.0
        }

        pub fn sync_panels(&mut self, panels: &[BackdropPanel]) {
            let quantized: Vec<QuantizedPanel> =
                panels.iter().map(QuantizedPanel::from_panel).collect();
            if quantized == self.last_panels {
                return;
            }
            self.last_panels = quantized;

            let Ok(children) = self.backdrop_layer.Children() else {
                log::warn!("BackdropCompositor sync_panels: backdrop_layer.Children() failed");
                return;
            };
            let _ = children.RemoveAll();

            let mut added = 0usize;
            for p in panels {
                let w = p.w.max(1.0);
                let h = p.h.max(1.0);
                let visual = match self.compositor.CreateSpriteVisual() {
                    Ok(v) => v,
                    Err(err) => {
                        log::warn!("BackdropCompositor CreateSpriteVisual failed: {err}");
                        continue;
                    }
                };
                if let Err(err) = visual
                    .SetBrush(&self.blur_brush)
                    .and_then(|()| {
                        visual.SetOffset(Vector3 {
                            X: p.x,
                            Y: p.y,
                            Z: 0.0,
                        })
                    })
                    .and_then(|()| visual.SetSize(Vector2 { X: w, Y: h }))
                {
                    log::warn!("BackdropCompositor panel visual setup failed: {err}");
                    continue;
                }
                if p.radius > 0.0 {
                    if let Ok(geo) = self.compositor.CreateRoundedRectangleGeometry() {
                        let r = p.radius.min(0.5 * w.min(h));
                        if geo.SetSize(Vector2 { X: w, Y: h }).is_ok()
                            && geo.SetCornerRadius(Vector2 { X: r, Y: r }).is_ok()
                        {
                            if let Ok(clip) =
                                self.compositor.CreateGeometricClipWithGeometry(&geo)
                            {
                                let _ = visual.SetClip(&clip);
                            }
                        }
                    }
                }
                match children.InsertAtTop(&visual) {
                    Ok(()) => added += 1,
                    Err(err) => {
                        log::warn!("BackdropCompositor InsertAtTop failed: {err}");
                    }
                }
            }
            if added > 0 && !self.logged_first_panels {
                self.logged_first_panels = true;
                log::info!("BackdropCompositor sync_panels applied {added} glass panel(s)");
            } else if panels.is_empty() {
                log::debug!("BackdropCompositor sync_panels: 0 glass panels extracted");
            }
        }
    }
}

#[cfg(target_os = "windows")]
pub use win::BackdropCompositor;

#[cfg(test)]
mod tests {
    use super::*;
    use thing_contract::Rgba;
    use thing_core::render::{CornerRadii, Gradient, GradientKind, GradientStop};

    #[test]
    fn collect_backdrop_panels_selects_translucent_cards_and_skips_nested_wells() {
        let mut ir = RenderIr::default();

        // 1. Opaque rect should be skipped (alpha == 1.0 >= 0.96).
        ir.push_op(RenderOp::FillRect {
            rect: Rect { x: 0.0, y: 0.0, w: 300.0, h: 100.0 },
            radii: CornerRadii::uniform(12.0),
            fill: FillPaint::Solid(Rgba { r: 10, g: 14, b: 28, a: 255 }),
            shadow: None,
        });

        // 2. Tiny badge (< 60x32) should be skipped.
        ir.push_op(RenderOp::FillRect {
            rect: Rect { x: 10.0, y: 10.0, w: 48.0, h: 24.0 },
            radii: CornerRadii::uniform(6.0),
            fill: FillPaint::Solid(Rgba { r: 20, g: 30, b: 50, a: 180 }),
            shadow: None,
        });

        // 3. Header bar gradient (alpha 184..204) -> kept!
        let header_stops = ir.push_stops(&[
            GradientStop { offset: 0.0, color: Rgba { r: 14, g: 20, b: 38, a: 184 } },
            GradientStop { offset: 1.0, color: Rgba { r: 8, g: 11, b: 22, a: 204 } },
        ]);
        let header_grad = ir.push_gradient(Gradient {
            kind: GradientKind::Linear { start: (0.0, 0.0), end: (0.0, 60.0) },
            stops: header_stops,
        });
        ir.push_op(RenderOp::FillRect {
            rect: Rect { x: 12.0, y: 12.0, w: 1256.0, h: 48.0 },
            radii: CornerRadii::uniform(14.0),
            fill: FillPaint::Gradient(header_grad),
            shadow: None,
        });

        // 4. Glass bento card + nested KPI well -> outer card kept, nested well deduplicated.
        ir.push_op(RenderOp::FillRect {
            rect: Rect { x: 12.0, y: 70.0, w: 496.0, h: 438.0 },
            radii: CornerRadii::uniform(14.0),
            fill: FillPaint::Gradient(header_grad),
            shadow: None,
        });
        ir.push_op(RenderOp::FillRect {
            rect: Rect { x: 24.0, y: 110.0, w: 110.0, h: 44.0 },
            radii: CornerRadii::uniform(8.0),
            fill: FillPaint::Solid(Rgba { r: 6, g: 9, b: 19, a: 185 }),
            shadow: None,
        });

        // 5. Clipped-out panel -> skipped.
        ir.push_op(RenderOp::ClipPush {
            rect: Rect { x: 0.0, y: 0.0, w: 1280.0, h: 520.0 },
            radii: CornerRadii::ZERO,
        });
        ir.push_op(RenderOp::FillRect {
            rect: Rect { x: 12.0, y: 600.0, w: 300.0, h: 120.0 },
            radii: CornerRadii::uniform(14.0),
            fill: FillPaint::Solid(Rgba { r: 10, g: 14, b: 28, a: 190 }),
            shadow: None,
        });
        ir.push_op(RenderOp::ClipPop);

        let panels = collect_backdrop_panels(&ir, 1.5);
        assert_eq!(panels.len(), 2);
        assert_eq!(
            panels[0],
            BackdropPanel {
                x: 18.0,
                y: 18.0,
                w: 1884.0,
                h: 72.0,
                radius: 21.0,
            }
        );
        assert_eq!(
            panels[1],
            BackdropPanel {
                x: 18.0,
                y: 105.0,
                w: 744.0,
                h: 657.0,
                radius: 21.0,
            }
        );
    }

    #[test]
    fn collect_backdrop_panels_extracts_exact_7_ansuz_bento_panels_without_wells_or_chrome() {
        use crate::commands::{WidgetChromeState, widget_chrome_ops};
        use thing_core::layout::Measure;
        use thing_core::theme::Theme;
        use thing_hbgpu::HbGpuMeasure;

        let mut ir = RenderIr::default();

        let glass_stops = ir.push_stops(&[
            GradientStop { offset: 0.0, color: Rgba { r: 14, g: 20, b: 38, a: 184 } },
            GradientStop { offset: 1.0, color: Rgba { r: 8, g: 11, b: 22, a: 204 } },
        ]);
        let header_grad = ir.push_gradient(Gradient {
            kind: GradientKind::Linear { start: (0.0, 0.0), end: (0.0, 60.0) },
            stops: glass_stops,
        });
        let card_grad = ir.push_gradient(Gradient {
            kind: GradientKind::Linear { start: (0.0, 0.0), end: (0.0, 1080.0) },
            stops: glass_stops,
        });

        // 1. Header bar (full width, 48px high)
        ir.push_op(RenderOp::FillRect {
            rect: Rect { x: 12.0, y: 12.0, w: 1256.0, h: 48.0 },
            radii: CornerRadii::uniform(14.0),
            fill: FillPaint::Gradient(header_grad),
            shadow: None,
        });

        // 2-7. 6 canonical bento cards in the 5x3 grid, each with a 2px accent bar,
        // nested KPI wells (>= 60x32), a plot well, and service chips.
        let canonical_cards = [
            Rect { x: 12.0, y: 70.0, w: 496.0, h: 438.0 },   // Traffic (2x2)
            Rect { x: 518.0, y: 70.0, w: 243.0, h: 438.0 },  // Mind (1x2)
            Rect { x: 771.0, y: 70.0, w: 497.0, h: 214.0 },  // Origins (2x1)
            Rect { x: 771.0, y: 294.0, w: 497.0, h: 214.0 }, // Forge (2x1)
            Rect { x: 12.0, y: 518.0, w: 496.0, h: 214.0 },  // Games (2x1)
            Rect { x: 518.0, y: 518.0, w: 750.0, h: 214.0 }, // Host (3x1)
        ];

        for card in canonical_cards {
            ir.push_op(RenderOp::FillRect {
                rect: card,
                radii: CornerRadii::uniform(14.0),
                fill: FillPaint::Gradient(card_grad),
                shadow: None,
            });
            // 2px opaque top semantic accent bar -> filtered by alpha >= 0.96 & height < 32
            ir.push_op(RenderOp::FillRect {
                rect: Rect { x: card.x, y: card.y, w: card.w, h: 2.0 },
                radii: CornerRadii::ZERO,
                fill: FillPaint::Solid(Rgba { r: 56, g: 189, b: 248, a: 255 }),
                shadow: None,
            });
            // Nested KPI wells (large enough to pass size filter on their own, must be deduplicated)
            ir.push_op(RenderOp::FillRect {
                rect: Rect { x: card.x + 10.0, y: card.y + 38.0, w: 108.0, h: 44.0 },
                radii: CornerRadii::uniform(8.0),
                fill: FillPaint::Solid(Rgba { r: 6, g: 9, b: 19, a: 185 }),
                shadow: None,
            });
            ir.push_op(RenderOp::FillRect {
                rect: Rect { x: card.x + 124.0, y: card.y + 38.0, w: 108.0, h: 44.0 },
                radii: CornerRadii::uniform(8.0),
                fill: FillPaint::Solid(Rgba { r: 6, g: 9, b: 19, a: 185 }),
                shadow: None,
            });
            // Nested plot well
            ir.push_op(RenderOp::FillRect {
                rect: Rect {
                    x: card.x + 10.0,
                    y: card.y + 90.0,
                    w: card.w - 20.0,
                    h: (card.h - 102.0).max(40.0),
                },
                radii: CornerRadii::uniform(8.0),
                fill: FillPaint::Solid(Rgba { r: 6, g: 9, b: 19, a: 195 }),
                shadow: None,
            });
        }

        // Overlay real widget chrome pills ([Pin] [-] [Max] [Close]) on top-right.
        let mut measure = HbGpuMeasure::new();
        let theme = Theme::std();
        measure.set_theme(&theme);
        widget_chrome_ops(
            &mut ir,
            1280.0,
            744.0,
            WidgetChromeState::default(),
            &theme,
            |req, w| measure.text(req, w),
        );

        let expected_logical = [
            Rect { x: 12.0, y: 12.0, w: 1256.0, h: 48.0 },
            canonical_cards[0],
            canonical_cards[1],
            canonical_cards[2],
            canonical_cards[3],
            canonical_cards[4],
            canonical_cards[5],
        ];

        for dpr in [1.0_f32, 1.5_f32] {
            let panels = collect_backdrop_panels(&ir, dpr);
            assert_eq!(
                panels.len(),
                7,
                "expected exact 7 panels (1 header + 6 cards) at dpr={dpr}, got {panels:?}"
            );
            for (panel, expected) in panels.iter().zip(expected_logical.iter()) {
                assert_eq!(
                    *panel,
                    BackdropPanel {
                        x: expected.x * dpr,
                        y: expected.y * dpr,
                        w: expected.w * dpr,
                        h: expected.h * dpr,
                        radius: 14.0 * dpr,
                    }
                );
            }
        }
    }
}
