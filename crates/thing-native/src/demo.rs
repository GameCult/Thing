//! Offline dense bento showcase built via typed `thing_contract::authoring` APIs
//! and admitted through `AnsuzHost::apply_ws_frame` (identical wire path to live WS).

use std::path::PathBuf;

use cultcache_rs::DatabaseEntry;
use thing_contract::authoring::{
    ButtonOptions, ColorToken, ProviderSurface, Reply, StateHandle, TextToken, auto, edges, px,
    size2,
};
use thing_contract::wire::{
    self, encode_asset_catalog, encode_result, encode_state, encode_surface, schema_members, ws,
};
use thing_contract::{
    AssetCatalog, AssetEntry, BoxStyle, ColorRef, CornerRadii, Count, FillPaint, ImageFit, Paint,
    PlotMark, ProviderId, Rgba, Segment, SolidFill, ThingFields, Version,
};
use thing_core::theme::Theme;

use crate::host::AnsuzHost;

const DEMO_STORED_AT: &str = "2026-12-28T00:00:00Z";

static EMBEDDED_UI_FONT: &[u8] =
    include_bytes!("../../../Resources/Fonts/UbuntuSans[wdth,wght].ttf");
static EMBEDDED_MONO_FONT: &[u8] =
    include_bytes!("../../../Resources/Fonts/UbuntuSansMono.ttf");

#[derive(Clone, Debug, PartialEq, DatabaseEntry, ThingFields)]
#[cultcache(type = "gamecult.thing.demo.telemetry.v1", schema = "gamecult.thing.demo.telemetry.v1")]
pub struct DemoTelemetry {
    #[cultcache(key = 0)]
    pub headline: String,
    #[cultcache(key = 1)]
    pub status: String,
    #[cultcache(key = 2)]
    pub search: String,
    #[cultcache(key = 3)]
    pub live_mode: bool,
    #[cultcache(key = 4)]
    #[thing(no_inspect)]
    pub traffic_series: Vec<f64>,
    #[cultcache(key = 5)]
    #[thing(no_inspect)]
    pub forge_series: Vec<f64>,
    #[cultcache(key = 6)]
    #[thing(no_inspect)]
    pub lobby_series: Vec<f64>,
}

pub struct DemoState {
    pub surface: ProviderSurface<DemoTelemetry>,
    pub telemetry: DemoTelemetry,
}

fn demo_tile_data_uri() -> String {
    let mut png_bytes = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut png_bytes, 4, 4);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().expect("png header");
        let mut rgba = Vec::with_capacity(4 * 4 * 4);
        for y in 0..4u8 {
            for x in 0..4u8 {
                let checker = (x + y) % 2 == 0;
                if checker {
                    rgba.extend_from_slice(&[0x7c, 0x9c, 0xff, 0xff]);
                } else {
                    rgba.extend_from_slice(&[0x28, 0x2a, 0x3e, 0xff]);
                }
            }
        }
        writer.write_image_data(&rgba).expect("png data");
    }
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut b64 = String::new();
    for chunk in png_bytes.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = *chunk.get(1).unwrap_or(&0) as usize;
        let b2 = *chunk.get(2).unwrap_or(&0) as usize;
        let n = (b0 << 16) | (b1 << 8) | b2;
        b64.push(TBL[(n >> 18) & 63] as char);
        b64.push(TBL[(n >> 12) & 63] as char);
        b64.push(if chunk.len() > 1 { TBL[(n >> 6) & 63] as char } else { '=' });
        b64.push(if chunk.len() > 2 { TBL[n & 63] as char } else { '=' });
    }
    format!("data:image/png;base64,{b64}")
}

pub fn register_fonts(host: &mut AnsuzHost, font_paths: &[PathBuf]) -> Result<(), String> {
    let title_font_id = if !font_paths.is_empty() {
        for path in font_paths {
            let bytes = std::fs::read(path)
                .map_err(|e| format!("failed to read font {}: {e}", path.display()))?;
            host.register_font(bytes, 400.0, 100.0, 0.0)?;
        }
        if font_paths.len() > 1 { 1 } else { 0 }
    } else {
        host.register_font(EMBEDDED_UI_FONT.to_vec(), 400.0, 100.0, 0.0)?;
        host.register_font(EMBEDDED_UI_FONT.to_vec(), 700.0, 87.5, 0.0)?;
        host.register_font(EMBEDDED_MONO_FONT.to_vec(), 400.0, 100.0, 0.0)?;
        1
    };

    let mut theme = Theme::std();
    if let Some(title) = theme.text.get_mut("title") {
        title.font = Some(thing_core::layout::FontId(title_font_id));
    }
    theme.colors.insert(
        "thing.surface".into(),
        Rgba { r: 0x16, g: 0x18, b: 0x24, a: 0xd8 },
    );
    host.set_theme(theme);
    Ok(())
}

pub fn install_demo(host: &mut AnsuzHost, font_paths: &[PathBuf]) -> Result<DemoState, String> {
    register_fonts(host, font_paths)?;
    install_demo_surfaces(host)
}

pub fn install_demo_surfaces(host: &mut AnsuzHost) -> Result<DemoState, String> {

    let provider = ProviderId::new("ygg.demo");
    let state_handle = StateHandle::<DemoTelemetry>::new("live");
    let telemetry = DemoTelemetry {
        headline: "Yggdrasil WireGuard Telemetry".into(),
        status: "10.77.0.1 nominal • 42.1k req/min".into(),
        search: String::new(),
        live_mode: true,
        traffic_series: vec![22.0, 38.0, 51.0, 44.0, 68.0, 74.0, 83.0, 79.0, 91.0, 88.0],
        forge_series: vec![12.0, 18.0, 29.0, 24.0, 35.0, 42.0, 39.0, 47.0],
        lobby_series: vec![14.0, 28.0, 33.0, 45.0, 52.0, 61.0, 58.0, 64.0],
    };

    let surface = ProviderSurface::<DemoTelemetry>::build(
        provider.clone(),
        Segment::new("bento").unwrap(),
        Version::new(1).unwrap(),
        "Thing Native Bento Showcase",
        |ui| {
            let mut bento_style = BoxStyle::default();
            bento_style.size = size2(
                thing_contract::Dimension::Percent(thing_contract::Scalar { value: 100.0 }),
                thing_contract::Dimension::Percent(thing_contract::Scalar { value: 100.0 }),
            );
            bento_style.padding = edges(px(12.0));
            bento_style.gap = size2(px(10.0), px(10.0));
            bento_style.grid_auto_fill_min = px(185.0);
            bento_style.grid_auto_rows = px(136.0);
            bento_style.overflow = thing_contract::Overflow::Scroll;

            let bento_paint = Paint {
                background: Some(FillPaint::Solid(SolidFill {
                    color: ColorToken::Surface.into_color_ref(),
                })),
                border: None,
                radii: CornerRadii::uniform(6.0),
                shadow: None,
            };
            ui.bento_styled(bento_style, bento_paint, |ui| {
                // 2x1 hero status + deploy confirm action
                ui.card_span(2, 1, |ui| {
                    ui.title(state_handle.field(DemoTelemetry::HEADLINE));
                    ui.text(state_handle.field(DemoTelemetry::STATUS));
                    ui.button_with(
                        ButtonOptions::new("Deploy Snapshot")
                            .confirm("Apply demo configuration snapshot?"),
                        (),
                        |ctx, ()| {
                            ctx.status = "Snapshot deployed (confirmed)".into();
                            Reply::ok()
                        },
                    );
                });

                // 2x2 dense traffic plot
                ui.card_span(2, 2, |ui| {
                    ui.text_styled("Website Traffic (req/s)", TextToken::Title, false, Some(Count::new(1).unwrap()), false);
                    ui.plot_bounds(
                        state_handle.field(DemoTelemetry::TRAFFIC_SERIES),
                        PlotMark::Area,
                        None,
                        None,
                        Some(0.0),
                        Some(100.0),
                    );
                });

                // 1x2 tall Forgejo bar chart
                ui.card_span(1, 2, |ui| {
                    ui.text("Forgejo Push/Pull");
                    ui.plot_bounds(
                        state_handle.field(DemoTelemetry::FORGE_SERIES),
                        PlotMark::Bar,
                        None,
                        None,
                        Some(0.0),
                        Some(60.0),
                    );
                });

                // 1x1 live toggle + filter input
                ui.card(|ui| {
                    ui.text("Controls");
                    ui.field_on_change(state_handle.field(DemoTelemetry::LIVE_MODE), |ctx, val| {
                        ctx.live_mode = val;
                        ctx.status = if val {
                            "Live stream active".into()
                        } else {
                            "Stream paused".into()
                        };
                        Reply::ok()
                    });
                    ui.field_on_change(state_handle.field(DemoTelemetry::SEARCH), |ctx, val| {
                        ctx.search = val;
                        Reply::ok()
                    });
                });

                // 1x1 game lobby line sparkline
                ui.card(|ui| {
                    ui.text("Game Lobby Players");
                    ui.plot_bounds(
                        state_handle.field(DemoTelemetry::LOBBY_SERIES),
                        PlotMark::Line,
                        None,
                        None,
                        Some(0.0),
                        Some(80.0),
                    );
                });

                // 1x1 PNG data-URI image tile
                ui.card(|ui| {
                    ui.text("Node Tile");
                    ui.image("demo", "badge", ImageFit::Contain, "Node badge");
                });

                // 1x1 Embed placeholder tile
                ui.card(|ui| {
                    ui.text("Viewport Slot");
                    ui.embed("gl.viewport", "lobby", 140.0, 64.0);
                });

                // 1x1 ASN summary tile
                ui.card(|ui| {
                    ui.text("Origin ASN");
                    ui.text("NL • AS13335 • AS24940");
                    ui.text("WG 10.77.0.1:17873");
                });
            });
        },
    );

    let mut frames = Vec::new();
    frames.push(
        ws::encode(&ws::Frame::SchemaCatalog {
            schema_name: DemoTelemetry::SCHEMA_NAME.into(),
            members: schema_members::<DemoTelemetry>(),
        })
        .map_err(|e| e.to_string())?,
    );

    let (state_key, state_payload) =
        encode_state("live", &telemetry).map_err(|e| e.to_string())?;
    frames.push(
        ws::encode(&ws::Frame::AdmitState {
            provider_id: provider.as_str().into(),
            schema_name: DemoTelemetry::SCHEMA_NAME.into(),
            record_key: state_key,
            payload: state_payload,
        })
        .map_err(|e| e.to_string())?,
    );

    let catalog = AssetCatalog {
        provider_id: provider.clone(),
        catalog_id: Segment::new("demo").unwrap(),
        version: Version::new(1).unwrap(),
        assets: vec![AssetEntry {
            id: "badge".into(),
            media_type: "image/png".into(),
            uri: demo_tile_data_uri(),
            width: Count::new(48).unwrap(),
            height: Count::new(48).unwrap(),
        }],
    };
    let (cat_key, cat_payload) = encode_asset_catalog(&catalog).map_err(|e| e.to_string())?;
    frames.push(
        ws::encode(&ws::Frame::AdmitContract {
            provider_id: provider.as_str().into(),
            schema_name: AssetCatalog::SCHEMA_NAME.into(),
            record_key: cat_key,
            stored_at: DEMO_STORED_AT.into(),
            payload: cat_payload,
        })
        .map_err(|e| e.to_string())?,
    );

    let (surf_key, surf_payload) =
        encode_surface(surface.document()).map_err(|e| e.to_string())?;
    frames.push(
        ws::encode(&ws::Frame::AdmitContract {
            provider_id: provider.as_str().into(),
            schema_name: thing_contract::SurfaceDocument::SCHEMA_NAME.into(),
            record_key: surf_key.clone(),
            stored_at: DEMO_STORED_AT.into(),
            payload: surf_payload,
        })
        .map_err(|e| e.to_string())?,
    );
    frames.push(
        ws::encode(&ws::Frame::MountSurface {
            provider_id: provider.as_str().into(),
            surface_key: surf_key,
        })
        .map_err(|e| e.to_string())?,
    );

    for f in frames {
        host.apply_ws_frame(&f)?;
    }

    let _ = ColorRef::Rgba(Rgba { r: 0, g: 0, b: 0, a: 0 });
    let _ = auto();
    Ok(DemoState { surface, telemetry })
}

impl DemoState {
    /// Handle local outbound `0x10` frames emitted during `--demo` mode so buttons, toggles,
    /// and confirm dialogs complete through the exact `ws::Frame` admission path.
    pub fn process_outbound(&mut self, host: &mut AnsuzHost, outbound_frames: &[(u64, Vec<u8>)]) {
        for (conn_id, raw) in outbound_frames {
            let Ok(ws::Frame::CommandInvocation { provider_id, payload }) = ws::decode(raw) else {
                continue;
            };
            let Ok(inv) = wire::decode_invocation(&payload) else {
                continue;
            };
            let result = self.surface.handle_invocation(&mut self.telemetry, &inv);
            if let Ok((res_key, res_payload)) = encode_result(&result) {
                if let Ok(frame) = ws::encode(&ws::Frame::AdmitContract {
                    provider_id: provider_id.clone(),
                    schema_name: thing_contract::CommandResult::SCHEMA_NAME.into(),
                    record_key: res_key,
                    stored_at: DEMO_STORED_AT.into(),
                    payload: res_payload,
                }) {
                    let _ = host.apply_ws_frame_for(*conn_id, &frame);
                }
            }
            if let Ok((state_key, state_payload)) = encode_state("live", &self.telemetry) {
                if let Ok(frame) = ws::encode(&ws::Frame::AdmitState {
                    provider_id,
                    schema_name: DemoTelemetry::SCHEMA_NAME.into(),
                    record_key: state_key,
                    payload: state_payload,
                }) {
                    let _ = host.apply_ws_frame_for(*conn_id, &frame);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_installs_and_renders_dense_bento_ir() {
        use thing_core::render::RenderOp;

        let mut host = AnsuzHost::new_demo("renderer.native", 15_000);
        let _demo = install_demo(&mut host, &[]).expect("install demo");
        let frame = host.frame(1_767_225_600_000, 960.0, 640.0, 1.0).unwrap();
        assert!(frame.diagnostics.is_empty(), "diagnostics: {:?}", frame.diagnostics);
        assert!(frame.ir.ops.len() > 20);
        assert!(frame.ir.ops.iter().any(|op| matches!(op, RenderOp::Image { .. })));
        assert!(frame.ir.ops.iter().any(|op| matches!(op, RenderOp::Polygon { .. })));
        assert!(frame.ir.ops.iter().any(|op| matches!(op, RenderOp::Polyline { .. })));
        assert!(frame.ir.ops.iter().any(|op| matches!(op, RenderOp::Embed { .. })));
    }

    #[test]
    fn register_fonts_with_override_keeps_title_font_and_translucent_surface() {
        let mut host = AnsuzHost::new_demo("renderer.native", 15_000);
        let dir = std::env::temp_dir().join(format!("thing_native_font_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let font_path = dir.join("ui.ttf");
        std::fs::write(&font_path, EMBEDDED_UI_FONT).unwrap();

        register_fonts(&mut host, &[font_path]).unwrap();
        assert_eq!(
            host.theme().text.get("title").and_then(|s| s.font),
            Some(thing_core::layout::FontId(0))
        );
        assert_eq!(
            host.theme().colors.get("thing.surface").map(|c| c.a),
            Some(0xd8)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn widget_edges_and_drag_work_over_scroll_root() {
        use thing_core::input::{CursorShape, Modifiers};
        use winit::window::ResizeDirection;

        use crate::input::{widget_resize_direction, widget_should_drag_window};

        let mut host = AnsuzHost::new_demo("renderer.native", 15_000);
        let _demo = install_demo(&mut host, &[]).expect("install demo");
        // Small viewport forces root Overflow::Scroll to overflow (max_scroll > 0 -> wants_pointer = true).
        host.frame(1_767_225_600_000, 640.0, 320.0, 1.0).unwrap();

        let edge_hints = host.host_hints(Some((2.0, 160.0)));
        assert!(edge_hints.wants_pointer);
        assert_eq!(
            widget_resize_direction((2.0, 160.0), (640.0, 320.0)),
            Some(ResizeDirection::West)
        );

        let top_hints = host.host_hints(Some((320.0, 8.0)));
        assert!(top_hints.wants_pointer);
        assert_eq!(top_hints.cursor_shape, CursorShape::Default);
        assert!(widget_should_drag_window((320.0, 8.0), Modifiers::default(), top_hints));

        let body_hints = host.host_hints(Some((100.0, 150.0)));
        assert!(body_hints.wants_pointer);
        assert!(!widget_should_drag_window((100.0, 150.0), Modifiers::default(), body_hints));
        assert!(widget_should_drag_window(
            (100.0, 150.0),
            Modifiers { alt: true, ..Default::default() },
            body_hints,
        ));
    }
}
