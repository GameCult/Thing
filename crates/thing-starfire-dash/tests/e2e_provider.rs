//! End-to-end integration tests for `thing-starfire-dash`:
//! - `WidgetManifest` schema + ownership + validation
//! - Binary WebSocket handshake stream decoding into `RecordStore` + `Core`
//! - Full `thing-core` layout/IR + `thing-hbgpu::GpuFrameCompiler` rendering on all 3 cards
//! - `Active`/`All` filter toggle (`ButtonNode.active`) & `Hide Done` toggle without rebuilding `SurfaceDocument`
//! - `Host` vector gauge version bump + stale-click protection across cards
//! - Live loopback HTTP `/healthz` + WebSocket `/ws` and `/ws?mode=widgets` roundtrip

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use thing_contract::widget::{
    WIDGET_MANIFEST_KEY, WIDGET_MANIFEST_SCHEMA, decode_widget_manifest, validate_widget_manifest,
};
use thing_contract::wire::ws::{self, Frame};
use thing_contract::{
    CommandId, CommandInvocation, CommandRef, DatabaseEntry, Node, NodeId, Outcome, ProviderId,
    RecordKey, RecordPayload, SchemaId, TextSource, Version, wire,
};
use thing_core::layout::Metrics;
use thing_core::port::{Address, Record};
use thing_core::render::{RenderOp, balanced, validate};
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_hbgpu::{
    AtlasConfig, AtlasLayout, AtlasTexelFormat, GpuFrameCompiler, HbGpuAtlas, HbGpuEncoder,
    HbGpuMeasure,
};
use thing_starfire_dash::PROVIDER_ID;
use thing_starfire_dash::collect::demo::DemoGenerator;
use thing_starfire_dash::model::{AgentFilterMode, AgentsWidget, JobsWidget, WidgetId};
use thing_starfire_dash::provider::StarfireWidgetProvider;
use thing_starfire_dash::server::{ClientHub, serve_listener};
use thing_state::RecordStore;
use thing_testkit::ids::SeqIds;
use tungstenite::protocol::Role;
use tungstenite::{Message, WebSocket};

static UBUNTU_SANS: &[u8] = include_bytes!("../../../Resources/Fonts/UbuntuSans[wdth,wght].ttf");

fn new_hb_measure() -> HbGpuMeasure {
    let mut measure = HbGpuMeasure::new();
    measure
        .register_font(UBUNTU_SANS.to_vec(), 400.0, 100.0, 0.0)
        .expect("register bundled variable font");
    measure
}

fn apply_ws_frame(store: &mut RecordStore, core: &mut Core, bytes: &[u8]) {
    let frame = ws::decode(bytes).expect("valid ws frame");
    match frame {
        Frame::SchemaCatalog {
            schema_name,
            members,
        } => {
            store
                .register_schema(SchemaId::new(schema_name), members)
                .expect("register schema");
        }
        Frame::AdmitContract {
            provider_id,
            schema_name,
            record_key,
            stored_at,
            payload,
        } => {
            let addr = Address {
                provider: ProviderId::new(&provider_id),
                schema: SchemaId::new(&schema_name),
                key: RecordKey::new(&record_key),
            };
            store.admit_contract(addr, payload, &stored_at, |record| match record {
                Record::Surface(doc) => {
                    assert_eq!(doc.provider_id.as_str(), provider_id);
                    assert_eq!(doc.record_key(), record_key);
                    Ok(())
                }
                Record::Result(res) => {
                    assert_eq!(res.record_key(), record_key);
                    Ok(())
                }
                _ => Ok(()),
            });
        }
        Frame::AdmitState {
            provider_id,
            schema_name,
            record_key,
            payload,
        } => {
            let addr = Address {
                provider: ProviderId::new(provider_id),
                schema: SchemaId::new(schema_name),
                key: RecordKey::new(record_key),
            };
            store.admit_registered_state(addr, payload);
        }
        Frame::RemoveRecord {
            provider_id,
            schema_name,
            record_key,
        } => {
            let addr = Address {
                provider: ProviderId::new(provider_id),
                schema: SchemaId::new(schema_name),
                key: RecordKey::new(record_key),
            };
            store.remove(&addr);
        }
        Frame::MountSurface {
            provider_id,
            surface_key,
        } => {
            core.show(ProviderId::new(provider_id), RecordKey::new(surface_key));
        }
        Frame::CommandInvocation { .. } => panic!("unexpected inbound 0x10 frame"),
    }
}

fn contains_literal(node: &Node, text: &str) -> bool {
    match node {
        Node::Text(t) => matches!(&t.content, TextSource::Literal(l) if l.value == text),
        Node::Box(b) => b.children.iter().any(|c| contains_literal(c, text)),
        Node::Button(b) => b.content.iter().any(|c| contains_literal(c, text)),
        Node::Repeat(r) => contains_literal(&r.template, text),
        Node::Overlay(o) => o.children.iter().any(|c| contains_literal(c, text)),
        _ => false,
    }
}

fn find_button_cmd(node: &Node, label: &str) -> Option<CommandId> {
    match node {
        Node::Button(b) => {
            if contains_literal(node, label) {
                if let CommandRef::Id(id_ref) = &b.on_activate {
                    return Some(id_ref.id.clone());
                }
            }
            None
        }
        Node::Box(b) => b.children.iter().find_map(|c| find_button_cmd(c, label)),
        Node::Repeat(r) => find_button_cmd(&r.template, label),
        Node::Overlay(o) => o.children.iter().find_map(|c| find_button_cmd(c, label)),
        _ => None,
    }
}

fn make_ws_cmd(surface_key: &str, version: Version, command: CommandId, seq: usize) -> Vec<u8> {
    let inv = CommandInvocation {
        invocation_id: format!("00000000-0000-4000-8000-{seq:012}"),
        surface_key: surface_key.to_string(),
        surface_version: version,
        command,
        payload: RecordPayload {
            schema: SchemaId::new("gamecult.thing.empty.v1"),
            bytes: vec![0x90],
        },
        captured: Vec::new(),
        client: "renderer.e2e.starfire".to_string(),
        issued_at: "2026-12-30T18:15:00Z".to_string(),
        delegation: None,
        source: NodeId::new("src"),
        items: Vec::new(),
    };
    let (_, payload) = wire::encode_invocation(&inv).unwrap();
    ws::encode(&Frame::CommandInvocation {
        provider_id: PROVIDER_ID.to_string(),
        payload,
    })
    .unwrap()
}

#[test]
fn e2e_manifest_hbgpu_render_and_filter_toggles() {
    let mut demo = DemoGenerator::new();
    let initial = demo.next_source(1_798_650_000);
    let mut provider = StarfireWidgetProvider::new(initial).unwrap();

    validate_widget_manifest(PROVIDER_ID, WIDGET_MANIFEST_KEY, provider.manifest()).unwrap();

    let mut store = RecordStore::new();
    let mut core = Core::new(
        Config::new(Metrics::Pixels, "renderer.e2e.starfire"),
        Box::new(new_hb_measure()),
    );
    let mut ids = SeqIds::new();

    let frames = provider.snapshot_frames().unwrap();
    assert_eq!(frames.len(), 11);

    let mut manifest_bytes = None;
    for bytes in &frames {
        if let Ok(Frame::AdmitState {
            provider_id,
            schema_name,
            record_key,
            payload,
        }) = ws::decode(bytes)
        {
            if schema_name == WIDGET_MANIFEST_SCHEMA && record_key == WIDGET_MANIFEST_KEY {
                manifest_bytes = Some((provider_id, record_key, payload));
            }
        }
        apply_ws_frame(&mut store, &mut core, bytes);
    }

    let (prov_id, rec_key, payload) = manifest_bytes.expect("widget manifest AdmitState");
    let manifest = decode_widget_manifest(&payload).unwrap();
    validate_widget_manifest(&prov_id, &rec_key, &manifest).unwrap();
    assert_eq!(manifest.widgets.len(), 3);

    // Render every card at both canonical Ansuz cell size and 1280x760-scaled cell size.
    for desc in &manifest.widgets {
        for (scale_w, scale_h) in [(246.0f32, 219.0f32), (256.0f32, 232.0f32)] {
            let vp = (f32::from(desc.span.cols) * scale_w, f32::from(desc.span.rows) * scale_h);
            let mut card_core = Core::new(
                Config::new(Metrics::Pixels, "renderer.e2e.starfire.card"),
                Box::new(new_hb_measure()),
            );
            card_core.show(
                ProviderId::new(PROVIDER_ID),
                RecordKey::new(&desc.surface_key),
            );
            let out = card_core.frame(
                FrameInput {
                    now: Timestamp(1_798_650_000_000),
                    viewport: vp,
                    scale: 1.0,
                    events: vec![],
                },
                Ports {
                    state: &mut store,
                    ids: &mut ids,
                },
            );
            assert!(
                out.diagnostics.is_empty(),
                "card {} ({:?}) diagnostics: {:?}",
                desc.id,
                vp,
                out.diagnostics
            );
            assert_eq!(validate(&out.ir), Ok(()));
            assert!(balanced(&out.ir));

            // Ensure no text runs extend outside the card viewport.
            for op in &out.ir.ops {
                if let RenderOp::Text { origin, .. } = op {
                    assert!(
                        origin.0 >= -1.0 && origin.0 <= vp.0 + 1.0 && origin.1 >= -1.0 && origin.1 <= vp.1 + 1.0,
                        "card {} text origin {:?} outside viewport {:?}",
                        desc.id,
                        origin,
                        vp
                    );
                }
            }

            let mut gpu_measure = new_hb_measure();
            let mut enc = HbGpuEncoder::new().expect("HbGpuEncoder");
            let mut atlas = HbGpuAtlas::new(AtlasConfig {
                total_texels: 262_144,
                persistent_texels: 131_072,
                reset_watermark_texels: 114_688,
                layout: AtlasLayout::Linear,
                texel_format: AtlasTexelFormat::Rgba32I,
            })
            .expect("HbGpuAtlas");
            let mut compiler = GpuFrameCompiler::new();
            let compiled = compiler
                .compile(&out.ir, &mut gpu_measure, &mut enc, &mut atlas, 1, 0)
                .unwrap_or_else(|e| panic!("card {} GpuFrameCompiler failed: {e}", desc.id));
            assert!(!compiled.frame.instances.is_empty());
        }
    }

    // 1. Agents Active -> All toggle uses ButtonNode.active without rebuilding SurfaceDocument
    let agents_surf = provider.card_surface(WidgetId::Agents);
    let agents_ver = agents_surf.version();
    let cmd_all = find_button_cmd(&agents_surf.document().root, "All").expect("All button");
    let cmd_active = find_button_cmd(&agents_surf.document().root, "Active").expect("Active button");

    assert_eq!(provider.agent_filter(), AgentFilterMode::Active);
    assert!(provider.snapshot().agents.filter_active);
    assert!(!provider.snapshot().agents.filter_all);
    assert_eq!(provider.snapshot().agents.rows.len(), 4);

    let d1 = provider
        .handle_invocation_frame(&make_ws_cmd(&agents_surf.surface_key(), agents_ver, cmd_all, 1))
        .unwrap();
    assert_eq!(d1.broadcasts.len(), 1);
    assert!(matches!(
        ws::decode(&d1.broadcasts[0]).unwrap(),
        Frame::AdmitState { schema_name, .. } if schema_name == AgentsWidget::SCHEMA_NAME
    ));
    assert_eq!(provider.agent_filter(), AgentFilterMode::All);
    assert!(!provider.snapshot().agents.filter_active);
    assert!(provider.snapshot().agents.filter_all);
    assert_eq!(provider.snapshot().agents.rows.len(), 6);

    // Toggle back to Active
    let d2 = provider
        .handle_invocation_frame(&make_ws_cmd(
            &provider.card_surface(WidgetId::Agents).surface_key(),
            agents_ver,
            cmd_active,
            2,
        ))
        .unwrap();
    assert_eq!(provider.agent_filter(), AgentFilterMode::Active);
    assert_eq!(d2.broadcasts.len(), 1);

    // 2. Jobs Hide Done toggle without SurfaceDocument rebuild
    let jobs_surf = provider.card_surface(WidgetId::Jobs);
    let jobs_ver = jobs_surf.version();
    let cmd_hide_done =
        find_button_cmd(&jobs_surf.document().root, "Hide Done").expect("Hide Done button");
    assert!(!provider.hide_done());
    assert_eq!(provider.snapshot().jobs.rows.len(), 4);

    let d3 = provider
        .handle_invocation_frame(&make_ws_cmd(
            &jobs_surf.surface_key(),
            jobs_ver,
            cmd_hide_done,
            3,
        ))
        .unwrap();
    assert_eq!(d3.broadcasts.len(), 1);
    assert!(matches!(
        ws::decode(&d3.broadcasts[0]).unwrap(),
        Frame::AdmitState { schema_name, .. } if schema_name == JobsWidget::SCHEMA_NAME
    ));
    assert!(provider.hide_done());
    assert_eq!(provider.snapshot().jobs.rows.len(), 3);

    // 3. Apply a new source that changes Host RAM % -> bumps Host SurfaceDocument version only,
    //    while Agents & Jobs remain at version 1 and still accept commands cleanly.
    let mut updated = demo.next_source(1_798_650_003);
    updated.host.ram_pct = 88;
    let host_frames = provider.apply_source(updated).unwrap();
    assert!(host_frames.iter().any(|b| {
        matches!(
            ws::decode(b).unwrap(),
            Frame::AdmitContract { record_key, .. } if record_key == "thing:surface:starfire.dash.host"
        )
    }));
    assert_eq!(provider.card_surface(WidgetId::Host).version().get(), 2);
    assert_eq!(provider.card_surface(WidgetId::Agents).version().get(), 1);

    // Prior Agents button click at version 1 still succeeds!
    let d4 = provider
        .handle_invocation_frame(&make_ws_cmd(
            &provider.card_surface(WidgetId::Agents).surface_key(),
            agents_ver,
            find_button_cmd(&provider.card_surface(WidgetId::Agents).document().root, "All")
                .unwrap(),
            4,
        ))
        .unwrap();
    let Frame::AdmitContract { payload: res_payload, .. } = ws::decode(&d4.reply).unwrap() else {
        panic!("expected CommandResult AdmitContract");
    };
    let decoded_res = wire::decode_result(&res_payload).unwrap();
    assert!(matches!(decoded_res.outcome(), Outcome::Completed(_)));
}

#[test]
fn e2e_http_healthz_and_ws_endpoints_roundtrip() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let source = DemoGenerator::new().next_source(1_798_650_000);
    let provider = Arc::new(Mutex::new(StarfireWidgetProvider::new(source).unwrap()));
    let hub = Arc::new(ClientHub::new());
    let shutdown = Arc::new(AtomicBool::new(false));

    let prov_c = Arc::clone(&provider);
    let hub_c = Arc::clone(&hub);
    let shut_c = Arc::clone(&shutdown);
    let handle = thread::spawn(move || {
        let _ = serve_listener(listener, prov_c, hub_c, shut_c);
    });

    // 1. GET /healthz -> 200 OK "ok\n"
    let mut http = TcpStream::connect(addr).unwrap();
    http.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    http.write_all(b"GET /healthz HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
        .unwrap();
    let mut http_resp = String::new();
    let _ = http.read_to_string(&mut http_resp);
    assert!(http_resp.starts_with("HTTP/1.1 200 OK"));
    assert!(http_resp.ends_with("ok\n"));

    // 2. Both /ws and /ws?mode=widgets emit all 11 WidgetManifest + Surface + State frames
    for path in ["/ws", "/ws?mode=widgets"] {
        let sock = ws_upgrade(addr, path);
        let mut ws = WebSocket::from_raw_socket(sock, Role::Client, None);
        for i in 0..11 {
            let msg = ws.read().unwrap_or_else(|e| panic!("{path} frame {i}: {e}"));
            assert!(matches!(msg, Message::Binary(_)));
        }
        let _ = ws.close(None);
    }

    shutdown.store(true, Ordering::Relaxed);
    let _ = handle.join();
}

fn ws_upgrade(addr: SocketAddr, path: &str) -> TcpStream {
    let mut sock = TcpStream::connect(addr).unwrap();
    sock.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    sock.set_write_timeout(Some(Duration::from_secs(3))).unwrap();
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    sock.write_all(req.as_bytes()).unwrap();
    sock.flush().unwrap();

    let mut resp = Vec::new();
    let mut b = [0u8; 1];
    while !resp.ends_with(b"\r\n\r\n") {
        let n = sock.read(&mut b).unwrap();
        assert!(n > 0, "unexpected EOF during 101 handshake");
        resp.push(b[0]);
    }
    let resp_str = std::str::from_utf8(&resp).unwrap();
    assert!(resp_str.starts_with("HTTP/1.1 101 "), "got {resp_str}");
    sock
}
