# 2. Build a Provider

A Thing **Provider** defines state types, builds a `SurfaceDocument` bound to those records, handles `CommandInvocation` requests, and serves binary WebSocket frames. All three provider runtimes—Rust (`thing-contract`), C# (`GameCult.Thing.Contract`), and TypeScript (`@gamecult/thing-contract`)—speak the exact same wire format.

In each example below, we build a live host monitor card with:

- Bound status text (`StatusLabel`) with ellipsis truncation (defaults to 1-line ellipsis when `max_lines` is omitted; add `.max_lines(n)` / `.MaxLines(n)` / `maxLines: n` for multi-line clamping) and formatted numeric output (`CpuPct`)
- A reactive CPU meter bar whose width and threshold color (`ThresholdColor`) bind directly to `CpuPct` without extra provider fields
- A `"Restart"` button sharing a surface `StyleClass` (`0` ms `:hover` / `:active` overrides, pointer cursor) with `.arg("primary")` and a 450 ms tooltip
- A `"restart"` command handler returning `CommandResult` (and pushing updated state via `StateHandle` in Rust)
- A WebSocket server that sends `0x01`/`0x02`/`0x03` once on connect and emits `0x03 AdmitState` only when state bytes change

## Rust (`thing-contract` with `feature = "serve"`)

Add `thing-contract` (with `serve`), `cultcache-rs`, and `serde` to `Cargo.toml`:

```toml
[dependencies]
anyhow = "1"
cultcache-rs = { git = "https://github.com/GameCult/CultLib.git", rev = "a24b1492d143876e34268ae70cf8c563592b42a4" }
serde = { version = "1", features = ["derive"] }
thing-contract = { git = "https://github.com/GameCult/Thing.git", branch = "main", features = ["serve"] }
```

`#[derive(DatabaseEntry, Fields)]` generates both CultCache MessagePack serialization and compile-time `FieldRef` constants (`HostMetrics::STATUS_LABEL`, `HostMetrics::CPU_PCT`, `HostMetrics::CPU_HISTORY`) plus `StateRecord::RECORD_SCHEMA`. Set `#[cultcache(type = "...", schema = "...")]` to the same schema string so `Bind` targets match `thing-state::RecordStore`.

```rust
use std::net::SocketAddr;
use std::time::Duration;
use thing_contract::authoring::{
    StateRef, Ui, box_, button, col, hex, linear_grad, pct, plot, px, row, text,
};
use thing_contract::serve::{ServeConfig, serve_widget_with_state};
use thing_contract::{
    CommandResult, CursorIcon, DatabaseEntry, EMPTY_PAYLOAD_SCHEMA, Fields, PlotMark, Seq,
    Version, WidgetManifest, WidgetSpan,
};

#[derive(Clone, Debug, PartialEq, DatabaseEntry, Fields)]
#[cultcache(type = "demo.host.v1", schema = "demo.host.v1")]
struct HostMetrics {
    #[cultcache(key = 0)]
    cpu_pct: f64,
    #[cultcache(key = 1)]
    status_label: String,
    #[cultcache(key = 2)]
    cpu_history: Vec<f64>,
}

fn main() -> anyhow::Result<()> {
    let metrics = StateRef::<HostMetrics>::new("main");

    let surface = Ui::surface("demo.provider", "host", 1, "Host Monitor")
        .style_class("action-btn", |c| {
            c.cursor(CursorIcon::Pointer)
                .hover(|s| s.bg(hex("#1e293b")))
                .active(|s| s.opacity(0.75))
        })
        .command("restart", EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
        .root(
            col()
                .padding(px(12.0))
                .gap(px(8.0))
                .child(
                    row()
                        .gap(px(8.0))
                        .child(
                            text(metrics.field(HostMetrics::STATUS_LABEL))
                                .style_token("title")
                                .ellipsis(true),
                        )
                        .child(text(
                            metrics
                                .field(HostMetrics::CPU_PCT)
                                .number_format(1, false, Some("%")),
                        ))
                        .child(
                            button("restart", text("Restart"))
                                .arg("primary")
                                .style_class("action-btn")
                                .tooltip("Restart the monitored service"),
                        ),
                )
                .child(
                    box_()
                        .width(pct(100.0))
                        .height(px(10.0))
                        .bg(hex("#0f172a"))
                        .radius(4.0)
                        .child(
                            box_()
                                .width(pct(metrics.field(HostMetrics::CPU_PCT)))
                                .height(px(10.0))
                                .bg(metrics.field(HostMetrics::CPU_PCT).threshold_color(
                                    hex("#38bdf8"),
                                    [(75.0, hex("#f59e0b")), (90.0, hex("#ef4444"))],
                                ))
                                .radius(4.0),
                        ),
                )
                .child(
                    plot(metrics.field(HostMetrics::CPU_HISTORY), PlotMark::Area)
                        .height(px(40.0))
                        .stroke_paint(hex("#38bdf8"))
                        .fill_paint(linear_grad(
                            0.0,
                            0.0,
                            0.0,
                            1.0,
                            [(0.0, hex("#38bdf866")), (1.0, hex("#38bdf800"))],
                        )),
                ),
        )
        .into_provider_surface();

    let manifest = WidgetManifest::new("demo.provider", "Demo Provider")
        .add_card(&surface, WidgetSpan::s2x1())
        .map_err(anyhow::Error::msg)?;

    let initial = HostMetrics {
        cpu_pct: 24.5,
        status_label: "healthy".into(),
        cpu_history: vec![18.0, 21.0, 24.5],
    };
    let bind: SocketAddr = "127.0.0.1:18890".parse()?;
    let config = ServeConfig::new(bind, manifest, vec![surface.into_document()])
        .with_state("main", &initial)?;

    let server = serve_widget_with_state(config, |inv, state| match inv.command.as_str() {
        "restart" => {
            let mode = inv.arg.as_deref().unwrap_or("default");
            let _ = state.push_state(
                "main",
                &HostMetrics {
                    cpu_pct: 12.0,
                    status_label: format!("restarting ({mode})"),
                    cpu_history: vec![24.5, 18.0, 12.0],
                },
            );
            CommandResult::completed(
                inv,
                Seq::first(),
                Some(Version::try_new(1).unwrap()),
                false,
                None,
            )
        }
        _ => CommandResult::denied(inv, Seq::first(), "unknown command", None),
    })?;

    println!("Serving Thing 3 provider on ws://{}", server.local_addr());

    std::thread::sleep(Duration::from_secs(2));
    server.push_state(
        "main",
        &HostMetrics {
            cpu_pct: 68.0,
            status_label: "busy".into(),
            cpu_history: vec![18.0, 24.5, 68.0],
        },
    )?;

    // `server.join()` signals shutdown and waits for the accept thread to exit.
    // Wait for operator input before shutting down so the server stays up for clients.
    println!("Press Enter to stop");
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    server.join();
    Ok(())
}
```

`serve_widget` and `serve_widget_with_state` enforce exact `ws_path` matching (default `/ws`, configurable via `.ws_path(...)`; other paths return `404`), run `on_command` concurrently *across* clients (each client has its own thread; no global handler lock) and serially *per* client on that client's WebSocket loop—keep handlers fast/non-blocking (spawn heavy work onto a background thread and push updates via `StateHandle`)—and refuse non-loopback addresses unless you call `.with_guard(|peer| ...)` on `ServeConfig`. Built-in protections cap concurrent connections at `DEFAULT_MAX_CLIENTS` (`64`, returning `503 Service Unavailable` when full), enforce a 5 s total HTTP upgrade header deadline, run server-side WebSocket ping/pong keepalive (`ping_interval = 30 s`, `pong_timeout = 60 s`, configurable via `.with_keepalive(ping_interval, pong_timeout)`), evict slow consumers exceeding `16 MiB` or `256` queued frames with close `1008`, validate `Host` against the bound address/port (binding a specific interface IP such as `10.77.0.1:18890` accepts that IP automatically, whereas wildcard `0.0.0.0` / `::` binds restrict `Host` to loopback by default unless non-loopback hosts are explicitly listed in `allowed_origins`) to block DNS rebinding, and enforce strict CSWSH `Origin` checks on upgrade: absent `Origin` headers (native clients) and exact same-`Host` `Origin` headers (matching `http` scheme, host, and effective port) are allowed, `.allowed_origins(vec!["http://localhost:5173".into()])` permits additional exact `http://` / `https://` origins (such as a Vite dev server on another port or a TLS reverse proxy `https://dash.example.com`), and all other, cross-port loopback, or duplicate `Origin` headers are rejected with `403 Forbidden`. Calling `server.push_state("main", &value)` (or `state.push_state(...)` inside the command handler) preserves causal FIFO ordering—`0x03 AdmitState` is guaranteed to arrive before `0x02 AdmitContract(CommandResult)` so `clear_drafts: true` never flashes a stale draft—and emits only when the serialized bytes differ from the previous send. Use `server.remove_state(schema, key)` / `state.remove_state(schema, key)` to retract a state record (`0x04 RemoveRecord`, rejecting `WidgetManifest` and Thing contract schemas) and `server.update_surface(surface)` / `state.update_surface(surface)` to publish or replace a `SurfaceDocument` live (`0x02 AdmitContract`). On `text(...)`, `.ellipsis(true)` defaults to 1-line ellipsis when `.max_lines(...)` is omitted (even with default `wrap = true`); pass `.max_lines(n)` for multi-line clamping.

## C# (`netstandard2.1`, `GameCult.Thing.Contract`)

Mark state classes with `[CultDocument("schema", "schema")]`, `[MessagePackObject]`, and integer `[Key(n)]` properties. `StateRef.Of<T>` produces typed `Bind<T>` references validated against those attributes, and untyped `Bind` implicit conversions are rejected at compile time (so binding a `double` directly to `Text(...)` without `.FormatNumber(...)` fails to compile). `ThingProvider` handles connect handshakes, byte-diffed `EmitAsync` updates, and incoming `0x10` commands.

```csharp
using System;
using System.Threading;
using System.Threading.Tasks;
using GameCult.Caching;
using GameCult.Thing.Contract;
using GameCult.Thing.Contract.Authoring;
using MessagePack;
using Rgba = GameCult.Thing.Contract.Authoring.Rgba;

[CultDocument("demo.host.v1", "demo.host.v1")]
[MessagePackObject]
public sealed class HostMetrics
{
    [Key(0)]
    public double CpuPct { get; set; }

    [Key(1)]
    public string StatusLabel { get; set; } = "healthy";

    [Key(2)]
    public bool IsRestarting { get; set; }
}

public static class Program
{
    public static async Task Main()
    {
        var metrics = StateRef.Of<HostMetrics>("demo.provider", "main");

        var surface = Ui.Surface("demo.provider", "host", 1, "Host Monitor", ui =>
        {
            ui.StyleClass("action-btn", s => s
                .Cursor(CursorIcon.Pointer)
                .Hover(h => h.Bg(Rgba.Hex("#1e293b")))
                .Active(a => a.Opacity(0.75)));
            ui.Command("restart");

            ui.Col(c =>
            {
                c.Row(r =>
                {
                    r.Text(metrics.Bind(x => x.StatusLabel), "title").Ellipsis(true);
                    r.Text(metrics.Bind(x => x.CpuPct).FormatNumber(1, percent: false, unit: "%"));
                    r.Button("Restart", "restart")
                     .Arg("primary")
                     .StyleClass("action-btn")
                     .Selected(metrics.Bind(x => x.IsRestarting))
                     .SelectedStyle(s => s.Border(1, Rgba.Hex("#38bdf8")))
                     .Tooltip("Restart the monitored service");
                }).Gap(8);

                c.Box(b =>
                {
                    b.Box()
                     .Width(Val.Pct(metrics.Bind(x => x.CpuPct).MapRange(0.0, 100.0, 0.0, 100.0)))
                     .Height(10)
                     .Bg(metrics.Bind(x => x.CpuPct).ThresholdColor(
                         Rgba.Hex("#38bdf8"),
                         (75.0, Rgba.Hex("#f59e0b")),
                         (90.0, Rgba.Hex("#ef4444"))))
                     .Radius(4);
                }).Width(Val.Pct(100))
                  .Height(10)
                  .Bg(Rgba.Hex("#0f172a"))
                  .Radius(4);
            }).Padding(12).Gap(8);
        });

        var provider = new ThingProvider("demo.provider", "Demo Provider")
            .AddSurface(surface)
            .AddCard(surface, WidgetSpan.S2X1)
            .AddState(metrics, new HostMetrics { CpuPct = 24.5, StatusLabel = "healthy" })
            .OnCommand(inv => inv.Command == "restart"
                ? CommandResult.Completed(inv, 1, surface.Version, clearDrafts: false, effect: null)
                : CommandResult.Denied(inv, 1, "unknown command", node: null));

        using var cts = new CancellationTokenSource();
        var serverTask = provider.ServeAsync("http://127.0.0.1:18890/ws/", cts.Token);

        await Task.Delay(2000, cts.Token);
        await provider.EmitAsync(
            metrics,
            new HostMetrics { CpuPct = 68.0, StatusLabel = "busy" },
            cts.Token);

        await serverTask;
    }
}
```

`ThingProvider.ServeAsync(string httpPrefix, CancellationToken, IReadOnlyCollection<string>? allowedOrigins = null, int? maxClients = null)` accepts only explicit loopback `HttpListener` prefixes (such as `http://127.0.0.1:18890/ws/`), offloads `AcceptWebSocketAsync` off the accept loop with a 5 s handshake timeout, and enforces exact `wsPath` matching (rejecting subpaths like `/ws/extra` with `404`). `OnCommand` runs concurrently *across* clients and serially *per* client on that client's receive loop, so keep handlers fast/non-blocking (offload heavy work to a background task and push updates via `EmitAsync`). Configure `provider.MaxClients` (default `64`; excess upgrades receive `503 Service Unavailable`), `provider.KeepAliveIntervalMs` (default `30_000` ms WebSocket protocol keep-alive Pings combined with the `5_000` ms outbound send timeout; use `ServeAsync(WebSocket, ...)` behind ASP.NET Core / Kestrel for native `KeepAliveTimeout`), `provider.FrameAssemblyTimeoutMs` (default `15_000` ms partial-frame assembly timeout applied only while assembling multi-fragment messages so healthy idle viewers survive indefinitely; incoming messages are also capped at `1024` fragments with close `1009`), and `provider.AllowedOrigins` (validates `Host` against the loopback host/bound port plus explicit `AllowedOrigins` hostnames to prevent DNS rebinding; absent `Origin` or exact same-`Host` `Origin` matching scheme, host, and effective port is allowed by default; cross-port loopback or cross-origin browsers such as a Vite dev server `http://localhost:5173` require explicit entries in `AllowedOrigins`, otherwise returning `403 Forbidden`) either as properties or via the optional `ServeAsync` parameters. Slow consumers exceeding `16 MiB` or `256` queued outbound frames are evicted with close `1008`, `EmitAsync` called inside `OnCommand` delivers `0x03 AdmitState` before `0x02 AdmitContract(CommandResult)` in causal FIFO order, `RemoveStateAsync` retracts a state record (`0x04 RemoveRecord`, rejecting `gamecult.thing3.widget_manifest.v1`), and `UpdateSurfaceAsync(surface, ct)` publishes or replaces a `SurfaceDocument` live (`0x02 AdmitContract`). `.Ellipsis(true)` defaults to 1-line ellipsis when `.MaxLines(...)` is omitted (even with default `wrap: true`); add `.MaxLines(n)` for multi-line clamping. If you host WebSockets inside ASP.NET Core or another custom server, pass the accepted `WebSocket` directly to `provider.ServeAsync(ws, ct)` (or `provider.ServeAsync(ws, widgetMode: true, ct)` to omit `0x05 MountSurface`).

## TypeScript (`@gamecult/thing-contract`)

`@gamecult/thing-contract/authoring` includes `ui.state`, `TypedBind<T>`, `ValueTransform` helpers (`thresholdColor`, `mapRange`, `gt`, `eqStr`), `ui.surface`, `ui.manifest`, and `serveWidget` implemented directly over Node's built-in `node:http` and `node:crypto` modules with zero external WebSocket dependencies. `ui.state` requires an explicit `FieldType` map (`fields: { CpuPct: "f64", StatusLabel: "string" }`), `members`, or `codec`—the legacy array form and runtime sample inference are retired, and `serveWidget` strictly validates unknown or missing record fields plus command `surfaceKey` ownership.

```ts
import { CommandResult } from "@gamecult/thing-contract";
import {
  bind,
  formatNumber,
  hex,
  pct,
  serveWidget,
  thresholdColor,
  ui,
} from "@gamecult/thing-contract/authoring";

interface HostMetrics {
  readonly CpuPct: number;
  readonly StatusLabel: string;
}

const metrics = ui.state<HostMetrics>("demo.host.v1", "main", {
  provider: "demo.provider",
  fields: { CpuPct: "f64", StatusLabel: "string" },
});

const surface = ui.surface({
  providerId: "demo.provider",
  label: "host",
  version: 1,
  title: "Host Monitor",
  styles: {
    "action-btn": {
      base: { cursor: "pointer" },
      hover: { bg: hex("#1e293b") },
      active: { opacity: 0.75 },
    },
  },
  commands: ["restart"],
  root: ui.col({ padding: 12, gap: 8 }, [
    ui.row({ gap: 8 }, [
      ui.text(bind(metrics, "StatusLabel"), { styleToken: "title", ellipsis: true }),
      ui.text(formatNumber(bind(metrics, "CpuPct"), 1, false, "%")),
      ui.button("Restart", "restart", {
        arg: "primary",
        styleClass: "action-btn",
        tooltip: "Restart the monitored service",
      }),
    ]),
    ui.box({ width: pct(100), height: 10, bg: hex("#0f172a"), radius: 4 }, [
      ui.box({
        width: pct(bind(metrics, "CpuPct")),
        height: 10,
        bg: thresholdColor(bind(metrics, "CpuPct"), "#38bdf8", [
          [75, "#f59e0b"],
          [90, "#ef4444"],
        ]),
        radius: 4,
      }),
    ]),
  ]),
});

const manifest = ui.manifest({
  providerId: "demo.provider",
  displayName: "Demo Provider",
  cards: [{ surface, span: [2, 1] }],
});

async function main() {
  const server = await serveWidget({
    providerId: "demo.provider",
    bind: { host: "127.0.0.1", port: 18890 },
    path: "/ws",
    maxClients: 64,
    // allowedOrigins: ["http://localhost:5173"], // required for cross-port browser origins (e.g. Vite dev server)
    surface,
    manifest,
    states: [
      { ref: metrics, initial: { CpuPct: 24.5, StatusLabel: "healthy" } },
    ],
    onCommand: (inv) =>
      inv.command === "restart"
        ? CommandResult.completed(inv, 1, surface.version, false, null)
        : CommandResult.denied(inv, 1, "unknown command", null),
    poll: {
      intervalMs: 2000,
      tick: (emit) => {
        emit(metrics, { CpuPct: 68.0, StatusLabel: "busy" });
      },
    },
  });

  console.log(`Serving Thing 3 provider on ${server.url}`);
}

main().catch(console.error);
```

By default, `serveWidget` refuses non-loopback hosts unless `allowNonLoopback: true` is set explicitly, enforces exact `path` matching (default `/ws`, returning `404` on mismatches), caps concurrent WebSockets at `maxClients` (default `64`, returning `503 Service Unavailable` when full), evicts slow consumers exceeding `16 MiB` or `256` queued outbound messages with close `1008`, caps total fragments per message at `1024`, runs server-side WebSocket ping/pong keepalive (`pingIntervalMs: 30_000`, `pongTimeoutMs: 60_000`) and per-frame assembly timeout (`frameTimeoutMs: 15_000`), enforces RFC 6455 upgrade headers (`Sec-WebSocket-Version: 13`, `Connection: Upgrade`, and a 16-byte base64 `Sec-WebSocket-Key`), validates `Host` against the bound address/port (plus explicit `allowedOrigins` hostnames) to block DNS rebinding, and allows absent `Origin` headers or exact same-`Host` `Origin` headers (`http://` scheme, exact host, and effective port) plus any exact entries listed in `allowedOrigins` (such as `"http://localhost:5173"` for a Vite dev server), returning `403 Forbidden` otherwise (including cross-port loopback origins). `onCommand` runs concurrently across clients and asynchronously per client (up to 16 in-flight commands per connection), though synchronous CPU-bound work still blocks the Node event loop—offload heavy compute and push updates via `emit(...)`. Calling `emit(...)` inside `onCommand` guarantees causal FIFO ordering (`0x03 AdmitState` arrives before `0x02 AdmitContract(CommandResult)`), `removeState` retracts a state record (`0x04 RemoveRecord`, rejecting `gamecult.thing3.widget_manifest.v1`), and `updateSurface(surface)` publishes or replaces a `SurfaceDocument` live (`0x02 AdmitContract`). On `ui.text(...)`, `{ ellipsis: true }` defaults to 1-line ellipsis when `maxLines` is omitted (even with default `wrap: true`); pass `maxLines: n` for multi-line clamping.

## Inline rich text (`TextSpan` / `rich_text` / `RichText` / `richText`)

`TextNode.spans` renders mixed inline styles (per-span `style_token`, `color`, `bold`, `italic`, `underline`) with full cross-span Unicode bidirectional reordering, line wrapping, and ellipsis clamping:

- **Rust:** `rich_text([text_span("Host ").bold(true), text_span(metrics.field(HostMetrics::STATUS_LABEL)).color(hex("#38bdf8")).underline(true)]).ellipsis(true)` (or `.spans(...)` / `.span(...)` on `text(...)`).
- **C#:** `c.RichText(new[] { TextSpan.Of("Host ", bold: true), TextSpan.Bind(metrics.Bind(x => x.StatusLabel), color: Rgba.Hex("#38bdf8"), underline: true) }, ellipsis: true)` (or `.Spans(...)` on `Text(...)`).
- **TypeScript:** `ui.richText([ui.textSpan("Host ", { bold: true }), ui.textSpan(bind(metrics, "StatusLabel"), { color: "#38bdf8", underline: true })], { ellipsis: true })` (or `{ spans: [...] }` on `ui.text(...)`).

## Game UI patterns: live input, floating markers, and 0 ms drag-to-3D

Interactive game HUDs and tool overlays combine coalesced `Lane::LiveValue` controls (`on_change` / `on_scrub`), post-Taffy `translate` + `z_order` (zero Taffy relayout), client-owned drag ghosts (`DragConfig`), and rich `tooltip_node` subtrees:

```rust
use thing_contract::authoring::{StateRef, Ui, box_, col, drag, hex, px, slider, text, text_input};
use thing_contract::{
    DRAG_EVENT_SCHEMA, DatabaseEntry, EMPTY_PAYLOAD_SCHEMA, Fields, Position, decode_drag_event,
};

#[derive(Clone, Debug, PartialEq, DatabaseEntry, Fields)]
#[cultcache(type = "demo.hud.v1", schema = "demo.hud.v1")]
struct HudState {
    #[cultcache(key = 0)]
    marker_x: f64,
    #[cultcache(key = 1)]
    marker_y: f64,
    #[cultcache(key = 2)]
    marker_z: f64,
    #[cultcache(key = 3)]
    fov: f64,
}

fn hud_surface(hud: &StateRef<HudState>) -> thing_contract::SurfaceDocument {
    Ui::surface("demo.hud", "hud", 1, "Game HUD")
        .command("live_filter", EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
        .command("submit_filter", EMPTY_PAYLOAD_SCHEMA, vec!["inv-search".into()])
        .command("preview_fov", EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
        .command("commit_fov", EMPTY_PAYLOAD_SCHEMA, vec!["fov-slider".into()])
        .command("drag_start", DRAG_EVENT_SCHEMA, Vec::<String>::new())
        .command("drop_item", DRAG_EVENT_SCHEMA, Vec::<String>::new())
        .root(
            box_()
                .child(
                    col()
                        .padding(px(8.0))
                        .gap(px(6.0))
                        .child(
                            text_input("", "submit_filter")
                                .id("inv-search")
                                .placeholder("Search inventory...")
                                .on_change("live_filter"),
                        )
                        .child(
                            slider(60.0, 110.0, 1.0, hud.field(HudState::FOV), "commit_fov")
                                .id("fov-slider")
                                .on_scrub("preview_fov"),
                        )
                        .child(
                            box_()
                                .padding(px(8.0))
                                .bg(hex("#1e293b"))
                                .drag(
                                    drag("item:iron_sword", "drop_item")
                                        .hide_off_surface(true)
                                        .on_drag_start("drag_start"),
                                )
                                .dragging(|s| s.opacity(0.45))
                                .tooltip_node(
                                    col()
                                        .padding(px(6.0))
                                        .bg(hex("#0f172a"))
                                        .child(text("Iron Sword"))
                                        .child(text("12 DMG")),
                                )
                                .child(text("Iron Sword")),
                        ),
                )
                .child(
                    box_()
                        .position(Position::Absolute)
                        .translate(hud.field(HudState::MARKER_X), hud.field(HudState::MARKER_Y))
                        .z_order(hud.field(HudState::MARKER_Z))
                        .child(text("Target")),
                ),
        )
        .build()
}

fn handle_drag_command(inv: &thing_contract::CommandInvocation) {
    if let Ok(ev) = decode_drag_event(&inv.payload) {
        let _ = (ev.phase, ev.payload, ev.over_surface, ev.surface_x, ev.surface_y);
    }
}
```

## Multi-provider widget cards (`WidgetManifest` and `/ws?mode=widgets`)

Multi-provider desktop launchers such as `ansuz` (and `thing-native --config providers.toml`) display cards from multiple providers in a bento grid. When connecting in widget mode, the host opens `/ws?mode=widgets` and looks for a `WidgetManifest` published as `0x03 AdmitState` under schema `gamecult.thing3.widget_manifest.v1` and record key `"thing:widgets"`.

Each `WidgetDescriptor` declares:

- `id` and `title`: card identifier and header title
- `surfaceKey`: `thing:surface:<provider_id>.<label>` owned by the same `provider_id` as the manifest
- `span`: `WidgetSpan` with `cols` and `rows` each in `1..=6`
- `order`: sort priority inside the provider's section
- `allowedModalKeys`: surface keys owned by the provider that may promote to modal dialogs via `HostEffect::OpenSurface`

`serve_widget`, `ThingProvider`, and `serveWidget` emit `WidgetManifest` when configured and inspect the `?mode=widgets` query parameter: standard connections (such as `/ws` for `mountThingWeb` or `thing-native --url ws://.../ws`) automatically emit a trailing `0x05 MountSurface` for the primary surface (`surfaces[0]`), whereas `/ws?mode=widgets` (used by multi-provider bento hosts such as `ansuz`) omits `0x05 MountSurface`. Multi-mode providers (such as `thing-yggdrasil-dash`) also inspect `/ws?mode=widgets` to switch between full-surface mode and widget-card mode, while `thing-starfire-dash` is widget-only (`WidgetManifest` on all connections). `thing-native` and `ansuz` support both `ws://` (loopback/WireGuard) and `wss://` (TLS-terminated reverse proxies like Caddy/nginx), while the built-in minimal servers speak plain `ws://` by default (terminate TLS at your reverse proxy or WireGuard). Point `ansuz` at one or more providers with a `providers.toml` file:

```toml
[grid]
columns = 5
row_height_px = 214.0
gap_px = 10.0

[[provider]]
id = "demo"
label = "Demo Host"
url = "ws://127.0.0.1:18890/ws?mode=widgets"
default_span = [2, 1]
order = 0
```

Then run:

```sh
cargo run -p thing-native --bin ansuz -- --config providers.toml
```

## Further node types to explore

Beyond `BoxNode`, `TextNode`, and `ButtonNode`, the same `Ui` / `ui` builders expose:

- **Reactive colors, transforms, and positioning:** Bind `ColorVal` (`bg`, `border`, or `PathNode` `fill` / `stroke_paint`) to a `#RRGGBB` or `#RRGGBBAA` string field or `threshold_color` transform, use `translate(x, y)` + `z_order` for zero-relayout HUD markers, or bind `BoxStyle.inset` (`top`, `right`, `bottom`, `left`) with `Position::Absolute` for edge-anchored layout overlays.
- **Charts (`PlotNode`):** Render `Line`, `Bar`, or 2-op gradient `Area` charts with normalized `ObjectBoundingBox` `[0..1]` gradients, optional `extra_series`, guides, glow, and peak markers.
- **Reactive vector `PathNode`:** Combine `fill` and `stroke` (`stroke_paint`) on one `PathNode`, use `PathOp::Line` with `StrokeCap::Round` for single-contour variable-width bitangent capsules, and bind `PathArc.end_rad` or `PathRoundedRect` radii to live telemetry. Leave `cache_key` as `None` whenever `PathNode.ops` contains reactive `Val::Bind` or `Val::Param` slots.
- **Form controls and rich tooltips:** `ToggleNode`, `SliderNode` (with `on_scrub`), `TextInputNode` (with `on_change`), and `SelectNode` manage local `Drafts` automatically, and `Box`, `Image`, `Button`, and `Path` support `tooltip_node` subtrees.
- **Images (`ImageNode` / `AssetCatalog`):** Inline `data:image/(png|jpeg|webp|gif|bmp);base64,...` URIs work identically across both `@gamecult/thing-web` and `thing-native`/`ansuz` (whereas `http(s)://` image URLs are browser-only by design so desktop hosts don't make ambient remote fetches; `thing-native` also supports local PNG/JPEG/WebP/GIF/BMP files confined under `--asset-dir`).
- **Lists (`RepeatNode`) and templates (`CompositionDocument`):** `RepeatNode` iterates over a `CollectionSource` (`Records` prefix or `Member` array) keyed by `key_member`, and `UseNode` expands published `CompositionDocument` templates with typed `ParamDecl` arguments and `SlotNode` placeholders.
