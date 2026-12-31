# 2. Build a Provider

A Thing **Provider** defines state types, builds a `SurfaceDocument` bound to those records, handles `CommandInvocation` requests, and serves binary WebSocket frames. All three provider runtimes—Rust (`thing-contract`), C# (`GameCult.Thing.Contract`), and TypeScript (`@gamecult/thing-contract`)—speak the exact same wire format.

In each example below, we build a live host monitor card with:

- Bound status text (`StatusLabel`)
- A reactive CPU meter bar whose width binds to `CpuPct` via `DimensionVal::Percent`
- A `"Restart"` button with 0 ms `:hover` and `:active` overrides, a pointer cursor, and a 450 ms tooltip
- A `"restart"` command handler returning `CommandResult`
- A WebSocket server that sends `0x01`/`0x02`/`0x03` once on connect and emits `0x03 AdmitState` only when state bytes change

## Rust (`thing-contract` with `feature = "serve"`)

Add `thing-contract` (with `serve`), `cultcache-rs`, and `serde` to `Cargo.toml`:

```toml
[dependencies]
anyhow = "1"
cultcache-rs = { git = "https://github.com/GameCult/CultLib.git", rev = "a24b1492d143876e34268ae70cf8c563592b42a4" }
serde = { version = "1", features = ["derive"] }
thing-contract = { git = "https://github.com/GameCult/Thing.git", branch = "feat/thing3", features = ["serve"] }
```

`#[derive(DatabaseEntry, Fields)]` generates both CultCache MessagePack serialization and compile-time `FieldRef` constants (`HostMetrics::STATUS_LABEL`, `HostMetrics::CPU_PCT`) plus `StateRecord::RECORD_SCHEMA`. Set `#[cultcache(type = "...", schema = "...")]` to the same schema string so `Bind` targets match `thing-state::RecordStore`.

```rust
use std::net::SocketAddr;
use std::time::Duration;
use thing_contract::authoring::{
    StateRef, Ui, box_, button, col, hex, pct, px, row, text,
};
use thing_contract::serve::{ServeConfig, serve_widget};
use thing_contract::{
    CommandResult, CursorIcon, DatabaseEntry, EMPTY_PAYLOAD_SCHEMA, Fields, Seq, Version,
    WidgetManifest, WidgetSpan,
};

#[derive(Clone, Debug, PartialEq, DatabaseEntry, Fields)]
#[cultcache(type = "demo.host.v1", schema = "demo.host.v1")]
struct HostMetrics {
    #[cultcache(key = 0)]
    cpu_pct: f64,
    #[cultcache(key = 1)]
    status_label: String,
}

fn main() -> anyhow::Result<()> {
    let metrics = StateRef::<HostMetrics>::new("main");

    let surface = Ui::surface("demo.provider", "host", 1, "Host Monitor")
        .command("restart", EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
        .root(
            col()
                .padding(px(12.0))
                .gap(px(8.0))
                .child(
                    row()
                        .gap(px(8.0))
                        .child(text(metrics.field(HostMetrics::STATUS_LABEL)).style_token("title"))
                        .child(
                            button("restart", text("Restart"))
                                .cursor(CursorIcon::Pointer)
                                .tooltip("Restart the monitored service")
                                .hover(|s| s.bg(hex("#1e293b")).cursor(CursorIcon::Pointer))
                                .active(|s| s.opacity(0.75)),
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
                                .bg(hex("#38bdf8"))
                                .radius(4.0),
                        ),
                ),
        )
        .into_provider_surface();

    let manifest = WidgetManifest::new("demo.provider", "Demo Provider")
        .add_card(&surface, WidgetSpan::s2x1())
        .map_err(anyhow::Error::msg)?;

    let initial = HostMetrics { cpu_pct: 24.5, status_label: "healthy".into() };
    let bind: SocketAddr = "127.0.0.1:18890".parse()?;
    let config = ServeConfig::new(bind, manifest, vec![surface.into_document()])
        .with_state("main", &initial)?;

    let server = serve_widget(config, |inv| match inv.command.as_str() {
        "restart" => CommandResult::completed(
            inv,
            Seq::first(),
            Some(Version::try_new(1).unwrap()),
            false,
            None,
        ),
        _ => CommandResult::denied(inv, Seq::first(), "unknown command", None),
    })?;

    println!("Serving Thing 3 provider on ws://{}", server.local_addr());

    std::thread::sleep(Duration::from_secs(2));
    server.push_state(
        "main",
        &HostMetrics { cpu_pct: 68.0, status_label: "busy".into() },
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

`serve_widget` refuses non-loopback addresses unless you call `.with_guard(|peer| ...)` on `ServeConfig`. Calling `server.push_state("main", &value)` emits `0x03 AdmitState` only when the serialized bytes differ from the previous send.

## C# (`netstandard2.1`, `GameCult.Thing.Contract`)

Mark state classes with `[CultDocument("schema", "schema")]`, `[MessagePackObject]`, and integer `[Key(n)]` properties. `StateRef.Of<T>` validates member expressions (`x => x.CpuPct`) against those attributes at setup time, and `ThingProvider` handles connect handshakes, byte-diffed `EmitAsync` updates, and incoming `0x10` commands.

```csharp
using System;
using System.Threading;
using System.Threading.Tasks;
using GameCult.Caching;
using GameCult.Thing.Contract;
using GameCult.Thing.Contract.Authoring;
using MessagePack;

[CultDocument("demo.host.v1", "demo.host.v1")]
[MessagePackObject]
public sealed class HostMetrics
{
    [Key(0)]
    public double CpuPct { get; set; }

    [Key(1)]
    public string StatusLabel { get; set; } = "healthy";
}

public static class Program
{
    public static async Task Main()
    {
        var metrics = StateRef.Of<HostMetrics>("demo.provider", "main");

        var surface = Ui.Surface("demo.provider", "host", 1, "Host Monitor", ui =>
        {
            ui.Command("restart");

            ui.Col(c =>
            {
                c.Row(r =>
                {
                    r.Text(metrics.Bind(x => x.StatusLabel), "title");
                    r.Button("Restart", "restart")
                     .Cursor(CursorIcon.Pointer)
                     .Tooltip("Restart the monitored service")
                     .Hover(s => s.Bg(Rgba.Hex("#1e293b")).Cursor(CursorIcon.Pointer))
                     .Active(s => s.Opacity(0.75));
                }).Gap(8);

                c.Box(b =>
                {
                    b.Box()
                     .Width(Val.Pct(metrics.Bind(x => x.CpuPct)))
                     .Height(10)
                     .Bg(Rgba.Hex("#38bdf8"))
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

`ThingProvider.ServeAsync(string httpPrefix, CancellationToken)` accepts only explicit loopback `HttpListener` prefixes (such as `http://127.0.0.1:18890/ws/`). If you host WebSockets inside ASP.NET Core or another custom server, pass the accepted `WebSocket` directly to `provider.ServeAsync(ws, ct)`.

## TypeScript (`@gamecult/thing-contract`)

`@gamecult/thing-contract/authoring` includes `ui.state`, `bind`, `ui.surface`, `ui.manifest`, and `serveWidget` implemented directly over Node's built-in `node:http` and `node:crypto` modules with zero external WebSocket dependencies. In `ui.state`, `fields` (`["CpuPct", "StatusLabel"]`) defines the positional MessagePack slot order sent to decoders—reordering entries in `fields` breaks wire compatibility with existing consumers.

```ts
import { CommandResult } from "@gamecult/thing-contract";
import { bind, hex, pct, serveWidget, ui } from "@gamecult/thing-contract/authoring";

interface HostMetrics {
  readonly CpuPct: number;
  readonly StatusLabel: string;
}

const metrics = ui.state<HostMetrics>("demo.host.v1", "main", {
  provider: "demo.provider",
  fields: ["CpuPct", "StatusLabel"],
});

const surface = ui.surface({
  providerId: "demo.provider",
  label: "host",
  version: 1,
  title: "Host Monitor",
  commands: ["restart"],
  root: ui.col({ padding: 12, gap: 8 }, [
    ui.row({ gap: 8 }, [
      ui.text(bind(metrics, "StatusLabel"), { styleToken: "title" }),
      ui.button("Restart", "restart", {
        cursor: "pointer",
        tooltip: "Restart the monitored service",
        hover: { bg: hex("#1e293b"), cursor: "pointer" },
        active: { opacity: 0.75 },
      }),
    ]),
    ui.box({ width: pct(100), height: 10, bg: hex("#0f172a"), radius: 4 }, [
      ui.box({ width: pct(bind(metrics, "CpuPct")), height: 10, bg: hex("#38bdf8"), radius: 4 }),
    ]),
  ]),
});

const manifest = ui.manifest({
  providerId: "demo.provider",
  displayName: "Demo Provider",
  cards: [{ surface, span: [2, 1] }],
});

const server = await serveWidget({
  providerId: "demo.provider",
  bind: { host: "127.0.0.1", port: 18890 },
  path: "/ws",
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
```

By default, `serveWidget` refuses non-loopback hosts unless `allowNonLoopback: true` is set explicitly.

## Multi-provider widget cards (`WidgetManifest` and `/ws?mode=widgets`)

Multi-provider desktop launchers such as `ansuz` (and `thing-native --config providers.toml`) display cards from multiple providers in a bento grid. When connecting in widget mode, the host opens `/ws?mode=widgets` and looks for a `WidgetManifest` published as `0x03 AdmitState` under schema `gamecult.thing3.widget_manifest.v1` and record key `"thing:widgets"`.

Each `WidgetDescriptor` declares:

- `id` and `title`: card identifier and header title
- `surfaceKey`: `thing:surface:<provider_id>.<label>` owned by the same `provider_id` as the manifest
- `span`: `WidgetSpan` with `cols` and `rows` each in `1..=6`
- `order`: sort priority inside the provider's section
- `allowedModalKeys`: surface keys owned by the provider that may promote to modal dialogs via `HostEffect::OpenSurface`

`serve_widget`, `ThingProvider`, and `serveWidget` emit `WidgetManifest` unconditionally regardless of the WebSocket URL query string. Multi-mode providers (such as `thing-yggdrasil-dash` and `thing-starfire-dash`) inspect the `/ws?mode=widgets` query parameter to switch between full-surface mode and widget-card mode. Point `ansuz` at one or more providers with a `providers.toml` file:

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

- **Reactive colors and positioning:** Bind `ColorVal` (`bg`, `border`, or `PathNode` `fill` / `stroke_paint`) to a `#RRGGBB` or `#RRGGBBAA` string field, and bind `BoxStyle.inset` (`top`, `right`, `bottom`, `left`) paired with `Position::Absolute` or `Position::Relative` for drag ghosts or positioned markers.
- **Reactive vector `PathNode`:** Combine `fill` and `stroke` (`stroke_paint`) on one `PathNode`, and bind `PathArc.end_rad` or `PathRoundedRect` radii to live telemetry. Leave `cache_key` as `None` whenever `PathNode.ops` contains reactive `Val::Bind` or `Val::Param` slots.
- **Form controls:** `ToggleNode`, `SliderNode`, `TextInputNode`, and `SelectNode` manage local `Drafts` automatically and send `CommandInvocation`s with `captured` values on submit or change.
- **Lists (`RepeatNode`) and templates (`CompositionDocument`):** `RepeatNode` iterates over a `CollectionSource` (`Records` prefix or `Member` array) keyed by `key_member`, and `UseNode` expands published `CompositionDocument` templates with typed `ParamDecl` arguments and `SlotNode` placeholders.
