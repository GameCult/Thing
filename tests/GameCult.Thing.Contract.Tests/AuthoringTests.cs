using System.Collections.Immutable;
using System.Net;
using System.Net.Sockets;
using System.Net.WebSockets;
using GameCult.Caching;
using GameCult.Caching.MessagePack;
using GameCult.Thing.Contract.Authoring;
using GameCult.Thing.Contract.Wire;
using MessagePack;

namespace GameCult.Thing.Contract.Tests
{
    using Rgba = GameCult.Thing.Contract.Authoring.Rgba;

public sealed class AuthoringTests
{
    [CultDocument("ygg.host.v1", "ygg.host.v1")]
    [MessagePackObject]
    public sealed class HostTelemetry : IEquatable<HostTelemetry>
    {
        [Key(0)]
        public double CpuPct { get; set; }

        [Key(1)]
        public string BarHex { get; set; } = "#38bdf8";

        [Key(2)]
        public string StatusLabel { get; set; } = "healthy";

        [Key(3)]
        public double ArcEnd { get; set; }

        [Key(4)]
        public double TopPx { get; set; }

        [IgnoreMember]
        public string InternalOnly { get; set; } = "ignored";

        public bool Equals(HostTelemetry? other)
        {
            if (other is null) return false;
            return CpuPct.Equals(other.CpuPct)
                && string.Equals(BarHex, other.BarHex, StringComparison.Ordinal)
                && string.Equals(StatusLabel, other.StatusLabel, StringComparison.Ordinal)
                && ArcEnd.Equals(other.ArcEnd)
                && TopPx.Equals(other.TopPx);
        }

        public override bool Equals(object? obj) => Equals(obj as HostTelemetry);
        public override int GetHashCode() => HashCode.Combine(CpuPct, BarHex, StatusLabel, ArcEnd, TopPx);
    }

    [MessagePackObject]
    public sealed class PlainTelemetry
    {
        [Key(0)]
        public int ActiveWorkers { get; set; }

        public int UnkeyedProp { get; set; }
    }

    [MessagePackObject(keyAsPropertyName: true)]
    public sealed class KeyAsPropertyTelemetry
    {
        public int Count { get; set; }
    }

    [MessagePackObject]
    public sealed class GenericCollectionTelemetry
    {
        [Key(0)]
        public ImmutableArray<string> Tags { get; set; } = ImmutableArray<string>.Empty;

        [Key(1)]
        public int[] Counts { get; set; } = Array.Empty<int>();
    }

    [Test]
    public void StateRefAndValConversionsRejectInvalidExpressionsAndHex()
    {
        var host = StateRef.Of<HostTelemetry>("ygg.dash", "host:main");
        Assert.That(host.SchemaName, Is.EqualTo("ygg.host.v1"));
        Assert.That(host.RecordKey, Is.EqualTo("host:main"));

        var bind = host.Bind(x => x.CpuPct);
        Assert.That(bind.Member.Steps, Is.EqualTo(ImmutableArray.Create<MemberStep>(new MemberName("CpuPct"))));

        var plain = StateRef.Of<PlainTelemetry>("ygg.dash", "plain:main", "ygg.plain.v1");
        Assert.That(plain.Bind(x => x.ActiveWorkers).Member.Steps[0], Is.EqualTo(new MemberName("ActiveWorkers")));

        Assert.Throws<InvalidOperationException>(() => StateRef.Of<PlainTelemetry>("ygg.dash", "plain:main"));
        Assert.Throws<ArgumentException>(() => host.Bind(x => x.InternalOnly));
        Assert.Throws<ArgumentException>(() => plain.Bind(x => x.UnkeyedProp));
        var propNamed = StateRef.Of<KeyAsPropertyTelemetry>("ygg.dash", "k:main", "ygg.k.v1");
        Assert.Throws<ArgumentException>(() => propNamed.Bind(x => x.Count));
        Assert.Throws<ArgumentException>(() => host.Bind(_ => 42.0));

        var hex = Rgba.Hex("#38bdf8");
        Assert.That((hex.R, hex.G, hex.B, hex.A), Is.EqualTo((56, 189, 248, 255)));
        var hexAlpha = Rgba.Hex("#38bdf880");
        Assert.That(hexAlpha.A, Is.EqualTo(128));

        Assert.Throws<ArgumentException>(() => Rgba.Hex("38bdf8"));
        Assert.Throws<ArgumentException>(() => Rgba.Hex("#123"));
        Assert.Throws<ArgumentException>(() => Rgba.Hex("#zzzzzz"));
    }

    [Test]
    public void AuthoringSurfaceAndCompositionEncodeAndDecodeCleanly()
    {
        var host = StateRef.Of<HostTelemetry>("ygg.dash", "host:main");

        var surface = Ui.Surface("ygg.dash", "host", 1, "Host Monitor", ui =>
        {
            ui.Command("restart", confirm: "Restart host?")
              .Shortcut("r", "restart", Ui.Modifiers(ctrl: true));

            ui.Col(c =>
            {
                c.Row(r =>
                {
                    r.Text(host.Bind(x => x.StatusLabel), "thing.heading")
                     .Tooltip("Current host status")
                     .Opacity(0.95);

                    r.Button("Restart", "restart")
                     .Cursor(CursorIcon.Pointer)
                     .Hover(s => s.Bg(Rgba.Hex("#1e293b")).Cursor(CursorIcon.Grabbing))
                     .Active(s => s.Opacity(0.75).Cursor(CursorIcon.Pointer))
                     .Focus(s => s.TextColor(Val.Token("thing.focus")))
                     .Disabled(s => s.Opacity(0.4).Cursor(CursorIcon.NotAllowed))
                     .DragOver(s => s.Border(2.0, Rgba.Hex("#38bdf8")).Cursor(CursorIcon.Move));
                }).Gap(8);

                c.Box(b =>
                {
                    b.Box()
                     .Width(Val.Pct(host.Bind(x => x.CpuPct)))
                     .Height(10)
                     .Bg(Rgba.Hex("#38bdf8"))
                     .Radius(4);
                }).Width(Val.Pct(100))
                  .Height(10)
                  .Bg(Rgba.Hex("#0f172a"))
                  .Inset(top: Val.Px(host.Bind(x => x.TopPx)), left: Val.Pct(10))
                  .HitMode(HitMode.DropTarget);

                c.Path(120, 120, p => p
                    .Fill(Rgba.Hex("#0f172a"))
                    .Stroke(3.0, Rgba.Hex("#38bdf8"), StrokeCap.Round, StrokeJoin.Miter, 4.0)
                    .Arc(60, 60, 42, -Math.PI / 2, host.Bind(x => x.ArcEnd), 6.0));
            }).Padding(12).Gap(8);
        });

        var modalSurface = Ui.Surface("ygg.dash", "inspector", 1, "Inspector", ui =>
        {
            ui.Col(c =>
            {
                c.Text("Details");
                c.Button("Ok", "close");
            });
        });
        var modalRoot = (BoxNode)modalSurface.Document.Root;
        Assert.That(((TextNode)modalRoot.Children[0]).StyleToken, Is.EqualTo("body"));
        Assert.That(((TextNode)((ButtonNode)modalRoot.Children[1]).Content[0]).StyleToken, Is.EqualTo("body"));

        var manifest = WidgetManifest.Create("ygg.dash", "Yggdrasil Dashboard")
            .AddCard(surface, WidgetSpan.S2X2)
            .AllowModal(modalSurface);
        manifest.ValidateOwnership("ygg.dash", WidgetManifest.CanonicalRecordKey);

        var registry = CultDocumentRegistry.ForTypes(new[]
        {
            typeof(SurfaceDocument),
            typeof(CompositionDocument),
            typeof(CommandInvocation),
            typeof(CommandResult),
            typeof(AssetCatalog),
            typeof(WidgetManifest),
        });

        var encoded = surface.EncodePayload();
        var decoded = (SurfaceDocument)CultDocumentMessagePackSerialization.DeserializeUntyped(
            typeof(SurfaceDocument), encoded, registry);
        Assert.That(decoded, Is.EqualTo(surface.Document));

        var comp = Ui.Composition("ygg.dash", "card", 1, new[]
        {
            Ui.Param("title", ParamKind.Text),
            Ui.Param("body", ParamKind.Slot),
        }, ui =>
        {
            ui.Col(c =>
            {
                c.Text(Val.Param("title"));
                c.Slot("body");
            });
        });
        var compBytes = CultDocumentMessagePackSerialization.SerializeUntyped(comp, typeof(CompositionDocument), registry);
        var compDecoded = CultDocumentMessagePackSerialization.DeserializeUntyped(typeof(CompositionDocument), compBytes, registry);
        Assert.That(compDecoded, Is.EqualTo(comp));
    }

    [Test]
    public void CrossRuntimeParitySurfaceMatchesDeterministicVectorBytes()
    {
        // Canonical shared surface also authored in packages/thing-contract/test/authoring.test.ts
        var host = StateRef.Of<HostTelemetry>("ygg.dash", "host:main");

        var surface = Ui.Surface("ygg.dash", "parity", 1, "Parity Card", ui =>
        {
            ui.Command("ping")
              .Shortcut("p", "ping", Ui.Modifiers(ctrl: true));

            ui.Col(c =>
            {
                c.Text(host.Bind(x => x.StatusLabel), "thing.heading")
                 .Tooltip("Service status")
                 .Cursor(CursorIcon.Pointer);

                c.Box()
                 .Width(Val.Pct(host.Bind(x => x.CpuPct)))
                 .Height(12)
                 .Bg(Rgba.Hex("#38bdf8"))
                 .Inset(top: 4, left: Val.Pct(5))
                 .HitMode(HitMode.DropTarget)
                 .Hover(s => s.Bg(Rgba.Hex("#1e293b")).Cursor(CursorIcon.Grabbing))
                 .Active(s => s.Opacity(0.75))
                 .DragOver(s => s.Border(2.0, Rgba.Hex("#38bdf8")));

                c.Path(120, 120, p => p
                    .Fill(Rgba.Hex("#0f172a"))
                    .Stroke(3.0, Rgba.Hex("#38bdf8"), StrokeCap.Round, StrokeJoin.Miter, 4.0)
                    .Arc(60, 60, 42, -1.5, host.Bind(x => x.ArcEnd), 6.0));
            }).Padding(12).Gap(8);
        });

        var bytes = surface.EncodePayload();
        var hex = Convert.ToHexString(bytes).ToLowerInvariant();
        const string expectedParityHex =
            "98a87967672e64617368a670617269747901ab50617269747920436172649200989da26e30920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0dc001a92009092019092009092920091920091cb4020000000000000920091920091cb402000000000000094920091920091cb4028000000000000920091920091cb4028000000000000920091920091cb4028000000000000920091920091cb402800000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920390920390929203909203909292039092039092009094c0c0c0c0920090920490920090920090920190cb0000000000000000cb3ff00000000000009203909090920090920390920390010194c0c094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c09200909392019b9da26e31920091c3920091cb3ff0000000000000c0920091ae5365727669636520737461747573920090920190c0c0c0c0c0c0920194920093a87967672e64617368ab7967672e686f73742e7631a9686f73743a6d61696e9191920091ab5374617475734c6162656cc0c0ad7468696e672e68656164696e67c3c0c29090c0c0c09200989da26e32920091c3920091cb3ff0000000000000c0c092029092009097999200919201941e293bccffc0c0c0c0c0c0c092069099c0c0c0c0cb3fe8000000000000c0c0c0c0c0c099c09292009192019438ccbdccf8ccffcb4000000000000000c0c0c0c0c0c0c0c0c0c0c0c0c0c0dc001a92009092019092009092920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920191920194920093a87967672e64617368ab7967672e686f73742e7631a9686f73743a6d61696e9191920091a6437075506374c0c0920091920091cb4028000000000000929203909203909292039092039092009094920091920091cb4010000000000000c0c0920191920091cb4014000000000000920090920490920090920090920190cb0000000000000000cb3ff0000000000000920390909092009092039092039001019492009192019438ccbdccf8ccffc094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c092009090c0c0c0920e9c9da26e33920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0cb405e000000000000cb405e00000000000091920996cb404e000000000000cb404e000000000000cb4045000000000000cbbff8000000000000920194920093a87967672e64617368ab7967672e686f73742e7631a9686f73743a6d61696e9191920091a6417263456e64c0c0920091cb4018000000000000c09200919201940f172accff94cb4008000000000000920290920090cb401000000000000092009192019438ccbdccf8ccffc0c0c0c0c0c0c09194a470696e67b867616d6563756c742e7468696e67332e656d7074792e763190c09194921091a17094c2c3c2c2a470696e67c2c0";
        Assert.That(hex, Is.EqualTo(expectedParityHex));
    }

    [Test]
    public void AuthoringDefaultsAndPathBuilderChainingMatchCrossLanguageSpec()
    {
        var surface = Ui.Surface("ygg.dash", "defaults", 1, "Defaults", ui =>
        {
            ui.Command("dismiss");
            ui.Col(c =>
            {
                c.Box(b =>
                {
                    b.Grid(g =>
                    {
                        g.Text("hello");
                    });
                });
                c.Overlay(Anchor.Viewport, "dismiss", o => o.Text("modal"));
                c.Path(40, 40, p => p
                    .Shadow(new DropShadow(1.0, 2.0, 3.0, Rgba.Hex("#000000")))
                    .Visible(true)
                    .Fill(Rgba.Hex("#38bdf8"))
                    .Tooltip("tip")
                    .Circle(20, 20, 10)
                    .Cursor(CursorIcon.Pointer));
            });
        });

        var root = (BoxNode)surface.Document.Root;
        Assert.That(root.Common.Id, Is.EqualTo("n0"));
        var box = (BoxNode)root.Children[0];
        Assert.That(box.Common.Id, Is.EqualTo("n1"));
        Assert.That(box.Style.Display, Is.EqualTo(Display.Flex));
        Assert.That(box.Style.Direction, Is.EqualTo(Direction.Column));
        Assert.That(box.Style.AlignContent, Is.EqualTo(ContentAlign.Auto));
        Assert.That((box.Style.GridColumnSpan, box.Style.GridRowSpan), Is.EqualTo((1, 1)));

        var grid = (BoxNode)box.Children[0];
        Assert.That(grid.Common.Id, Is.EqualTo("n2"));
        Assert.That(grid.Style.Display, Is.EqualTo(Display.Grid));
        Assert.That(grid.Style.Direction, Is.EqualTo(Direction.Row));
        Assert.That(grid.Style.AlignContent, Is.EqualTo(ContentAlign.Auto));
        Assert.That((grid.Style.GridColumnSpan, grid.Style.GridRowSpan), Is.EqualTo((1, 1)));

        var text = (TextNode)grid.Children[0];
        Assert.That(text.Common.Id, Is.EqualTo("n3"));
        Assert.That(text.Wrap, Is.True);

        var overlay = (OverlayNode)root.Children[1];
        Assert.That(overlay.Common.Id, Is.EqualTo("n4"));
        Assert.That(overlay.Modal, Is.True);
        Assert.That(((TextNode)overlay.Children[0]).Common.Id, Is.EqualTo("n5"));

        var path = (PathNode)root.Children[2];
        Assert.That(path.Common.Id, Is.EqualTo("n6"));
        Assert.That(path.Common.Cursor, Is.EqualTo(CursorIcon.Pointer));
        Assert.That(path.Shadow, Is.Not.Null);
        Assert.That(path.Fill, Is.Not.Null);
    }

    [Test]
    public async Task ThingProviderLiveLoopbackServesOnceByteDiffsAndRoutesCommands()
    {
        var host = StateRef.Of<HostTelemetry>("ygg.dash", "host:main");
        var surface = Ui.Surface("ygg.dash", "host", 1, "Host Monitor", ui =>
        {
            ui.Command("restart");
            ui.Col(c =>
            {
                c.Text(host.Bind(x => x.StatusLabel), "thing.heading");
                c.Button("Restart", "restart");
            });
        });

        var provider = new ThingProvider("ygg.dash", "Yggdrasil")
            .AddSurface(surface)
            .AddCard(surface, WidgetSpan.S2X1)
            .AddState(host, new HostTelemetry { CpuPct = 25.0, BarHex = "#38bdf8", StatusLabel = "ok", ArcEnd = 0.5, TopPx = 0.0 })
            .OnCommand(inv => CommandResult.Completed(inv, 1, surface.Version, true, null));

        // Refuse non-loopback or wildcard prefixes
        Assert.ThrowsAsync<ArgumentException>(async () => await provider.ServeAsync("http://*:9999/ws/"));
        Assert.ThrowsAsync<ArgumentException>(async () => await provider.ServeAsync("http://+:9999/ws/"));
        Assert.ThrowsAsync<ArgumentException>(async () => await provider.ServeAsync("http://0.0.0.0:9999/ws/"));
        Assert.ThrowsAsync<ArgumentException>(async () => await provider.ServeAsync("http://example.com:9999/ws/"));

        var port = AllocateLoopbackPort();
        var prefix = $"http://127.0.0.1:{port}/ws/";
        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(15));
        var serverTask = provider.ServeAsync(prefix, cts.Token);

        using var client = new ClientWebSocket();
        await client.ConnectAsync(new Uri($"ws://127.0.0.1:{port}/ws/"), cts.Token);

        // Initial burst: 0x01 WidgetManifest catalog + 0x01 HostTelemetry catalog + 0x02 SurfaceDocument + 0x03 WidgetManifest + 0x03 HostTelemetry + 0x05 MountSurface = 6 frames
        var initialFrames = new List<ThingWsFrame>();
        for (var i = 0; i < 6; i++)
        {
            initialFrames.Add(ThingWsFrame.Decode(await ReceiveBinaryAsync(client, cts.Token)));
        }

        Assert.That(initialFrames.OfType<SchemaCatalogWsFrame>().Count(), Is.EqualTo(2));
        Assert.That(initialFrames.OfType<AdmitContractWsFrame>().Count(), Is.EqualTo(1));
        Assert.That(initialFrames.OfType<AdmitStateWsFrame>().Count(), Is.EqualTo(2));
        var mountFrames = initialFrames.OfType<MountSurfaceWsFrame>().ToList();
        Assert.That(mountFrames.Count, Is.EqualTo(1));
        Assert.That(mountFrames[0].ProviderId, Is.EqualTo("ygg.dash"));
        Assert.That(mountFrames[0].SurfaceKey, Is.EqualTo(surface.RecordKey));

        // Telemetry update -> emits ONLY 0x03 AdmitState (0x02 count == 0)
        var emitted1 = await provider.EmitAsync(
            host,
            new HostTelemetry { CpuPct = 42.5, BarHex = "#38bdf8", StatusLabel = "busy", ArcEnd = 1.2, TopPx = 4.0 },
            cts.Token);
        Assert.That(emitted1, Is.True);

        var tickFrame = ThingWsFrame.Decode(await ReceiveBinaryAsync(client, cts.Token));
        Assert.That(tickFrame, Is.InstanceOf<AdmitStateWsFrame>());
        var stateTick = (AdmitStateWsFrame)tickFrame;
        Assert.That(stateTick.SchemaName, Is.EqualTo("ygg.host.v1"));
        Assert.That(stateTick.RecordKey, Is.EqualTo("host:main"));

        // Identical telemetry -> emits 0 frames! Prove by emitting identical then a sentinel change:
        // the very next frame received must be the sentinel (never the duplicate!).
        var emittedSame = await provider.EmitAsync(
            host,
            new HostTelemetry { CpuPct = 42.5, BarHex = "#38bdf8", StatusLabel = "busy", ArcEnd = 1.2, TopPx = 4.0 },
            cts.Token);
        Assert.That(emittedSame, Is.False);

        var emittedSentinel = await provider.EmitAsync(
            host,
            new HostTelemetry { CpuPct = 99.0, BarHex = "#f43f5e", StatusLabel = "hot", ArcEnd = 3.0, TopPx = 8.0 },
            cts.Token);
        Assert.That(emittedSentinel, Is.True);

        var sentinelFrame = (AdmitStateWsFrame)ThingWsFrame.Decode(await ReceiveBinaryAsync(client, cts.Token));
        var sentinelDecoded = (HostTelemetry)CultDocumentMessagePackSerialization.DeserializeUntyped(
            typeof(HostTelemetry),
            sentinelFrame.Payload.ToArray(),
            CultDocumentRegistry.ForTypes(new[] { typeof(HostTelemetry) }));
        Assert.That(sentinelDecoded.CpuPct, Is.EqualTo(99.0));

        // Client sends 0x10 CommandInvocation -> receives 0x02 CommandResult
        var invocation = new CommandInvocation(
            "inv-cut3b-1",
            surface.RecordKey,
            surface.Version,
            "restart",
            new RecordPayload(ThingKeys.EmptyPayloadSchema, new byte[] { 0x90 }),
            ImmutableArray<CapturedInput>.Empty,
            "test-client",
            "2026-12-31T19:30:00Z",
            null,
            "btn",
            ImmutableArray<string>.Empty);
        var invBytes = CultDocumentMessagePackSerialization.SerializeUntyped(
            invocation, typeof(CommandInvocation), CultDocumentRegistry.ForTypes(new[] { typeof(CommandInvocation) }));
        var wireInv = ThingWsFrame.Encode(new CommandInvocationWsFrame("ygg.dash", invBytes));
        await client.SendAsync(new ArraySegment<byte>(wireInv), WebSocketMessageType.Binary, true, cts.Token);

        var replyFrame = (AdmitContractWsFrame)ThingWsFrame.Decode(await ReceiveBinaryAsync(client, cts.Token));
        Assert.That(replyFrame.SchemaName, Is.EqualTo(CommandResult.SchemaName));
        Assert.That(replyFrame.RecordKey, Is.EqualTo("thing:result:inv-cut3b-1.1"));

        var result = (CommandResult)CultDocumentMessagePackSerialization.DeserializeUntyped(
            typeof(CommandResult),
            replyFrame.Payload.ToArray(),
            CultDocumentRegistry.ForTypes(new[] { typeof(CommandResult) }));
        Assert.That(result.InvocationId, Is.EqualTo("inv-cut3b-1"));
        Assert.That(result.Outcome, Is.InstanceOf<CompletedOutcome>());

        await client.CloseAsync(WebSocketCloseStatus.NormalClosure, "done", cts.Token);
        cts.Cancel();
        await serverTask;
    }

    [Test]
    public async Task ThingProviderResilienceNewSchemaCatalogCanonicalTypesBadClientAndMismatchedProvider()
    {
        var host = StateRef.Of<HostTelemetry>("ygg.dash", "host:main");
        var genericRef = StateRef.Of<GenericCollectionTelemetry>("ygg.dash", "tags:main", "ygg.tags.v1");
        var surface = Ui.Surface("ygg.dash", "host", 1, "Host", ui =>
        {
            ui.Command("ping");
            ui.Col(c => c.Text(host.Bind(x => x.StatusLabel)));
        });

        var provider = new ThingProvider("ygg.dash", "Yggdrasil")
            .AddSurface(surface)
            .AddState(host, new HostTelemetry { CpuPct = 10, BarHex = "#38bdf8", StatusLabel = "ok", ArcEnd = 0, TopPx = 0 })
            .OnCommand(inv => CommandResult.Completed(inv, 1, surface.Version, true, null));

        var propNamedProvider = new ThingProvider("ygg.dash");
        Assert.Throws<InvalidOperationException>(() =>
            propNamedProvider.RegisterStateSchema<KeyAsPropertyTelemetry>("ygg.k.v1"));

        var port = AllocateLoopbackPort();
        var prefix = $"http://127.0.0.1:{port}/ws/";
        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(15));
        var serverTask = provider.ServeAsync(prefix, cts.Token);

        using var goodClient = new ClientWebSocket();
        await goodClient.ConnectAsync(new Uri($"ws://127.0.0.1:{port}/ws/"), cts.Token);
        for (var i = 0; i < 6; i++)
        {
            await ReceiveBinaryAsync(goodClient, cts.Token);
        }

        // Bad client sends malformed [0xff] ThingWsFrame -> closed cleanly with ProtocolError without faulting server
        using var badClient = new ClientWebSocket();
        await badClient.ConnectAsync(new Uri($"ws://127.0.0.1:{port}/ws/"), cts.Token);
        for (var i = 0; i < 6; i++)
        {
            await ReceiveBinaryAsync(badClient, cts.Token);
        }

        await badClient.SendAsync(new ArraySegment<byte>(new byte[] { 0xff }), WebSocketMessageType.Binary, true, cts.Token);
        var closeBuf = new byte[128];
        var closeRes = await badClient.ReceiveAsync(new ArraySegment<byte>(closeBuf), cts.Token);
        Assert.That(closeRes.MessageType, Is.EqualTo(WebSocketMessageType.Close));
        Assert.That(closeRes.CloseStatus, Is.EqualTo(WebSocketCloseStatus.ProtocolError));

        // Second bad client sends 0x10 CommandInvocation with nil [0xc0] payload -> ProtocolError without faulting server
        using var nilClient = new ClientWebSocket();
        await nilClient.ConnectAsync(new Uri($"ws://127.0.0.1:{port}/ws/"), cts.Token);
        for (var i = 0; i < 6; i++)
        {
            await ReceiveBinaryAsync(nilClient, cts.Token);
        }

        await nilClient.SendAsync(
            new ArraySegment<byte>(ThingWsFrame.Encode(new CommandInvocationWsFrame("ygg.dash", new byte[] { 0xc0 }))),
            WebSocketMessageType.Binary, true, cts.Token);
        var nilCloseRes = await nilClient.ReceiveAsync(new ArraySegment<byte>(closeBuf), cts.Token);
        Assert.That(nilCloseRes.MessageType, Is.EqualTo(WebSocketMessageType.Close));
        Assert.That(nilCloseRes.CloseStatus, Is.EqualTo(WebSocketCloseStatus.ProtocolError));

        // Live new-schema emit sends 0x01 SchemaCatalog (canonical TypeName) BEFORE 0x03 AdmitState
        var emittedNew = await provider.EmitAsync(
            genericRef,
            new GenericCollectionTelemetry
            {
                Tags = ImmutableArray.Create("alpha", "beta"),
                Counts = new[] { 1, 2 },
            },
            cts.Token);
        Assert.That(emittedNew, Is.True);

        var newCat = (SchemaCatalogWsFrame)ThingWsFrame.Decode(await ReceiveBinaryAsync(goodClient, cts.Token));
        Assert.That(newCat.SchemaName, Is.EqualTo("ygg.tags.v1"));
        Assert.That(newCat.Members[0].TypeName, Is.EqualTo("System.Collections.Immutable.ImmutableArray<System.String>"));
        Assert.That(newCat.Members[1].TypeName, Is.EqualTo("System.Int32[]"));

        var newState = (AdmitStateWsFrame)ThingWsFrame.Decode(await ReceiveBinaryAsync(goodClient, cts.Token));
        Assert.That(newState.SchemaName, Is.EqualTo("ygg.tags.v1"));
        Assert.That(newState.RecordKey, Is.EqualTo("tags:main"));

        // Mismatched providerId on 0x10 and non-0x10 frame each close cleanly with ProtocolError (1002); goodClient stays healthy.
        var invReg = CultDocumentRegistry.ForTypes(new[] { typeof(CommandInvocation), typeof(CommandResult) });
        var evilInv = new CommandInvocation(
            "inv-evil", surface.RecordKey, surface.Version, "ping",
            new RecordPayload(ThingKeys.EmptyPayloadSchema, new byte[] { 0x90 }),
            ImmutableArray<CapturedInput>.Empty, "c", "2026-12-31T19:30:00Z", null, "btn", ImmutableArray<string>.Empty);
        var validInv = new CommandInvocation(
            "inv-good", surface.RecordKey, surface.Version, "ping",
            new RecordPayload(ThingKeys.EmptyPayloadSchema, new byte[] { 0x90 }),
            ImmutableArray<CapturedInput>.Empty, "c", "2026-12-31T19:30:00Z", null, "btn", ImmutableArray<string>.Empty);

        using var wrongPidClient = new ClientWebSocket();
        await wrongPidClient.ConnectAsync(new Uri($"ws://127.0.0.1:{port}/ws/"), cts.Token);
        for (var i = 0; i < 8; i++)
        {
            await ReceiveBinaryAsync(wrongPidClient, cts.Token);
        }

        await wrongPidClient.SendAsync(
            new ArraySegment<byte>(ThingWsFrame.Encode(new CommandInvocationWsFrame(
                "evil.other",
                CultDocumentMessagePackSerialization.SerializeUntyped(evilInv, typeof(CommandInvocation), invReg)))),
            WebSocketMessageType.Binary, true, cts.Token);
        var wrongPidClose = await wrongPidClient.ReceiveAsync(new ArraySegment<byte>(closeBuf), cts.Token);
        Assert.That(wrongPidClose.MessageType, Is.EqualTo(WebSocketMessageType.Close));
        Assert.That(wrongPidClose.CloseStatus, Is.EqualTo(WebSocketCloseStatus.ProtocolError));

        using var wrongTagClient = new ClientWebSocket();
        await wrongTagClient.ConnectAsync(new Uri($"ws://127.0.0.1:{port}/ws/"), cts.Token);
        for (var i = 0; i < 8; i++)
        {
            await ReceiveBinaryAsync(wrongTagClient, cts.Token);
        }

        await wrongTagClient.SendAsync(
            new ArraySegment<byte>(ThingWsFrame.Encode(new MountSurfaceWsFrame("ygg.dash", surface.RecordKey))),
            WebSocketMessageType.Binary, true, cts.Token);
        var wrongTagClose = await wrongTagClient.ReceiveAsync(new ArraySegment<byte>(closeBuf), cts.Token);
        Assert.That(wrongTagClose.MessageType, Is.EqualTo(WebSocketMessageType.Close));
        Assert.That(wrongTagClose.CloseStatus, Is.EqualTo(WebSocketCloseStatus.ProtocolError));

        await goodClient.SendAsync(
            new ArraySegment<byte>(ThingWsFrame.Encode(new CommandInvocationWsFrame(
                "ygg.dash",
                CultDocumentMessagePackSerialization.SerializeUntyped(validInv, typeof(CommandInvocation), invReg)))),
            WebSocketMessageType.Binary, true, cts.Token);

        var reply = (AdmitContractWsFrame)ThingWsFrame.Decode(await ReceiveBinaryAsync(goodClient, cts.Token));
        var decodedResult = (CommandResult)CultDocumentMessagePackSerialization.DeserializeUntyped(
            typeof(CommandResult), reply.Payload.ToArray(), invReg);
        Assert.That(decodedResult.InvocationId, Is.EqualTo("inv-good"));

        await goodClient.CloseAsync(WebSocketCloseStatus.NormalClosure, "done", cts.Token);
        cts.Cancel();
        await serverTask;
    }

    [Test]
    public async Task ThingProviderDeniesForeignOrUnpublishedSurfaceAndNormalizesPrefixWithoutTrailingSlash()
    {
        var host = StateRef.Of<HostTelemetry>("ygg.dash", "host:main");
        var surface = Ui.Surface("ygg.dash", "host", 1, "Host", ui =>
        {
            ui.Command("ping");
            ui.Col(c => c.Text(host.Bind(x => x.StatusLabel)));
        });

        var provider = new ThingProvider("ygg.dash", "Yggdrasil")
            .AddSurface(surface)
            .AddState(host, new HostTelemetry { CpuPct = 10, BarHex = "#38bdf8", StatusLabel = "ok", ArcEnd = 0, TopPx = 0 })
            .OnCommand(inv => CommandResult.Completed(inv, 1, surface.Version, true, null));

        var port = AllocateLoopbackPort();
        // Prefix WITHOUT trailing '/' must normalize automatically rather than throwing.
        var prefixNoSlash = $"http://127.0.0.1:{port}/ws";
        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(15));
        var serverTask = provider.ServeAsync(prefixNoSlash, cts.Token);

        using var client = new ClientWebSocket();
        await client.ConnectAsync(new Uri($"ws://127.0.0.1:{port}/ws/"), cts.Token);
        for (var i = 0; i < 6; i++)
        {
            await ReceiveBinaryAsync(client, cts.Token);
        }

        var invReg = CultDocumentRegistry.ForTypes(new[] { typeof(CommandInvocation), typeof(CommandResult) });
        var foreignInv = new CommandInvocation(
            "inv-foreign", "thing:surface:other.host", surface.Version, "ping",
            new RecordPayload(ThingKeys.EmptyPayloadSchema, new byte[] { 0x90 }),
            ImmutableArray<CapturedInput>.Empty, "c", "2026-12-31T19:30:00Z", null, "btn", ImmutableArray<string>.Empty);
        var unpubInv = new CommandInvocation(
            "inv-unpub", "thing:surface:ygg.dash.unpublished", surface.Version, "ping",
            new RecordPayload(ThingKeys.EmptyPayloadSchema, new byte[] { 0x90 }),
            ImmutableArray<CapturedInput>.Empty, "c", "2026-12-31T19:30:00Z", null, "btn", ImmutableArray<string>.Empty);

        foreach (var inv in new[] { foreignInv, unpubInv })
        {
            await client.SendAsync(
                new ArraySegment<byte>(ThingWsFrame.Encode(new CommandInvocationWsFrame(
                    "ygg.dash",
                    CultDocumentMessagePackSerialization.SerializeUntyped(inv, typeof(CommandInvocation), invReg)))),
                WebSocketMessageType.Binary, true, cts.Token);

            var reply = (AdmitContractWsFrame)ThingWsFrame.Decode(await ReceiveBinaryAsync(client, cts.Token));
            var decodedResult = (CommandResult)CultDocumentMessagePackSerialization.DeserializeUntyped(
                typeof(CommandResult), reply.Payload.ToArray(), invReg);
            Assert.That(decodedResult.InvocationId, Is.EqualTo(inv.InvocationId));
            Assert.That(decodedResult.Outcome, Is.InstanceOf<DeniedOutcome>());
        }

        await client.CloseAsync(WebSocketCloseStatus.NormalClosure, "done", cts.Token);
        cts.Cancel();
        await serverTask;
    }

    [Test]
    public async Task ThingProviderEnforcesCswshOriginAndMaxClientsWithSlotRecovery()
    {
        var surface = Ui.Surface("ygg.sec", "card", 1, "Sec", ui => ui.Col(c => c.Text("ok")));
        var provider = new ThingProvider("ygg.sec", "Sec")
            .AddSurface(surface);

        Assert.Throws<ArgumentOutOfRangeException>(() => provider.MaxClients = 0);

        var port = AllocateLoopbackPort();
        var prefix = $"http://127.0.0.1:{port}/ws/";
        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(15));
        var serverTask = provider.ServeAsync(
            prefix,
            cts.Token,
            allowedOrigins: new[] { "https://trusted.example", "https://port8443.example:8443", "http://localhost:5173" },
            maxClients: 2);

        // Exact wsPath check (subpaths and unrelated paths rejected with 404; /ws and /ws/ both match)
        Assert.That(await RawWsUpgradeStatusAsync(port, "/ws/extra"), Does.StartWith("HTTP/1.1 404"));
        Assert.That(await RawWsUpgradeStatusAsync(port, "/ws-evil"), Does.StartWith("HTTP/1.1 404"));
        Assert.That(await RawWsUpgradeStatusAsync(port, "/ws", $"http://127.0.0.1:{port}"), Does.StartWith("HTTP/1.1 101"));

        // CSWSH Origin checks (403 on disallowed/spoofed/duplicate/cross-port loopback, 101 on same-Host/allowed/absent)
        Assert.That(await RawWsUpgradeStatusAsync(port, "/ws/", "https://evil.example"), Does.StartWith("HTTP/1.1 403"));
        Assert.That(await RawWsUpgradeStatusAsync(port, "/ws/", "http://localhost.evil.com"), Does.StartWith("HTTP/1.1 403"));
        Assert.That(await RawWsUpgradeStatusAsync(port, "/ws/", "http://127.0.0.1.evil.com"), Does.StartWith("HTTP/1.1 403"));
        Assert.That(await RawWsUpgradeStatusAsync(port, "/ws/", "http://[::ffff:127.0.0.1]:3000"), Does.StartWith("HTTP/1.1 403"));
        Assert.That(await RawWsUpgradeStatusAsync(port, "/ws/", "http://0177.0.0.1:3000"), Does.StartWith("HTTP/1.1 403"));
        Assert.That(await RawWsUpgradeStatusAsync(port, "/ws/", "http://2130706433:3000"), Does.StartWith("HTTP/1.1 403"));
        Assert.That(await RawWsUpgradeStatusAsync(port, "/ws/", "http://localhost:3000/path"), Does.StartWith("HTTP/1.1 403"));
        Assert.That(await RawWsUpgradeStatusAsync(port, "/ws/", "http://user@localhost:3000"), Does.StartWith("HTTP/1.1 403"));
        Assert.That(await RawWsUpgradeStatusAsync(port, "/ws/", "null"), Does.StartWith("HTTP/1.1 403"));
        Assert.That(await RawWsUpgradeStatusAsync(port, "/ws/", "ws://localhost:3000"), Does.StartWith("HTTP/1.1 403"));
        Assert.That(await RawWsUpgradeStatusAsync(port, "/ws/", $"http://127.0.0.1:{port}", $"http://127.0.0.1:{port}"), Does.StartWith("HTTP/1.1 403"));
        // Cross-port / cross-host loopback and scheme mismatch rejected when not in allowedOrigins
        Assert.That(await RawWsUpgradeStatusAsync(port, "/ws/", "http://localhost:9999"), Does.StartWith("HTTP/1.1 403"));
        Assert.That(await RawWsUpgradeStatusAsync(port, "/ws/", "http://127.0.0.1:3000"), Does.StartWith("HTTP/1.1 403"));
        Assert.That(await RawWsUpgradeStatusAsync(port, "/ws/", "http://[::1]:3000"), Does.StartWith("HTTP/1.1 403"));
        Assert.That(await RawWsUpgradeStatusAsync(port, "/ws/", $"https://127.0.0.1:{port}"), Does.StartWith("HTTP/1.1 403"));

        Assert.That(await RawWsUpgradeStatusAsync(port, "/ws/", $"http://127.0.0.1:{port}"), Does.StartWith("HTTP/1.1 101"));
        Assert.That(await RawWsUpgradeStatusAsync(port, "/ws/", "http://localhost:5173"), Does.StartWith("HTTP/1.1 101"));
        Assert.That(await RawWsUpgradeStatusAsync(port, "/ws/", "https://trusted.example"), Does.StartWith("HTTP/1.1 101"));
        Assert.That(await RawWsUpgradeStatusAsync(port, "/ws/"), Does.StartWith("HTTP/1.1 101"));

        // DNS-rebinding Host validation: evil.com:PORT (with or without matching Origin) and wrong-port Host -> 403;
        // loopback aliases (localhost) at the bound port and explicit AllowedOrigins hostnames -> 101.
        Assert.That(await RawWsUpgradeStatusWithHostAsync(port, "/ws/", $"evil.com:{port}", $"http://evil.com:{port}"), Does.StartWith("HTTP/1.1 403"));
        Assert.That(await RawWsUpgradeStatusWithHostAsync(port, "/ws/", $"evil.com:{port}"), Does.StartWith("HTTP/1.1 403"));
        Assert.That(await RawWsUpgradeStatusWithHostAsync(port, "/ws/", $"127.0.0.1:{port + 1}", $"http://127.0.0.1:{port + 1}"), Does.StartWith("HTTP/1.1 403"));
        Assert.That(await RawWsUpgradeStatusWithHostAsync(port, "/ws/", $"localhost:{port}", $"http://localhost:{port}"), Does.StartWith("HTTP/1.1 101"));
        Assert.That(await RawWsUpgradeStatusWithHostAsync(port, "/ws/", "trusted.example", "https://trusted.example"), Does.StartWith("HTTP/1.1 101"));
        // Prevent https:// -> http:// downgrade and implicit :80 bypass on :8443 allowed origins.
        Assert.That(await RawWsUpgradeStatusWithHostAsync(port, "/ws/", "trusted.example", "http://trusted.example"), Does.StartWith("HTTP/1.1 403"));
        Assert.That(await RawWsUpgradeStatusWithHostAsync(port, "/ws/", $"trusted.example:{port}", $"http://trusted.example:{port}"), Does.StartWith("HTTP/1.1 403"));
        Assert.That(await RawWsUpgradeStatusWithHostAsync(port, "/ws/", "port8443.example"), Does.StartWith("HTTP/1.1 403"));
        Assert.That(await RawWsUpgradeStatusWithHostAsync(port, "/ws/", "port8443.example", "http://port8443.example"), Does.StartWith("HTTP/1.1 403"));
        Assert.That(await RawWsUpgradeStatusWithHostAsync(port, "/ws/", "port8443.example:8443", "https://port8443.example:8443"), Does.StartWith("HTTP/1.1 101"));

        // MaxClients (2): 3rd concurrent client gets 503 Service Unavailable; closing one recovers slot (101)
        await Task.Delay(50, cts.Token);
        using var c1 = new ClientWebSocket();
        await c1.ConnectAsync(new Uri($"ws://127.0.0.1:{port}/ws/"), cts.Token);
        using var c2 = new ClientWebSocket();
        await c2.ConnectAsync(new Uri($"ws://127.0.0.1:{port}/ws/"), cts.Token);

        Assert.That(await RawWsUpgradeStatusAsync(port, "/ws/"), Does.StartWith("HTTP/1.1 503"));

        await c1.CloseAsync(WebSocketCloseStatus.NormalClosure, "bye", cts.Token);
        var recovered = false;
        for (var attempt = 0; attempt < 20; attempt++)
        {
            var status = await RawWsUpgradeStatusAsync(port, "/ws/");
            if (status.StartsWith("HTTP/1.1 101", StringComparison.Ordinal))
            {
                recovered = true;
                break;
            }

            await Task.Delay(25, cts.Token);
        }

        Assert.That(recovered, Is.True, "closing one client must free a MaxClients slot");

        await c2.CloseAsync(WebSocketCloseStatus.NormalClosure, "bye", cts.Token);
        cts.Cancel();
        await serverTask;

        if (System.Net.Sockets.Socket.OSSupportsIPv6)
        {
            using var v6Listener = new TcpListener(IPAddress.IPv6Loopback, 0);
            v6Listener.Start();
            var v6Port = ((IPEndPoint)v6Listener.LocalEndpoint).Port;
            v6Listener.Stop();

            using var v6Cts = new CancellationTokenSource(TimeSpan.FromSeconds(10));
            var v6Task = provider.ServeAsync($"http://[::1]:{v6Port}/ws/", v6Cts.Token);
            Assert.That(
                await RawWsUpgradeStatusWithHostAsync(IPAddress.IPv6Loopback, v6Port, "/ws/", $"[::1]:{v6Port}", $"http://[::1]:{v6Port}"),
                Does.StartWith("HTTP/1.1 101"));
            Assert.That(
                await RawWsUpgradeStatusWithHostAsync(IPAddress.IPv6Loopback, v6Port, "/ws/", $"evil.com:{v6Port}", $"http://evil.com:{v6Port}"),
                Does.StartWith("HTTP/1.1 403"));
            v6Cts.Cancel();
            await v6Task;
        }
    }

    private static Task<string> RawWsUpgradeStatusAsync(int port, string path, params string[] origins) =>
        RawWsUpgradeStatusWithHostAsync(IPAddress.Loopback, port, path, $"127.0.0.1:{port}", origins);

    private static Task<string> RawWsUpgradeStatusWithHostAsync(int port, string path, string hostHeader, params string[] origins) =>
        RawWsUpgradeStatusWithHostAsync(IPAddress.Loopback, port, path, hostHeader, origins);

    private static async Task<string> RawWsUpgradeStatusWithHostAsync(IPAddress connectAddr, int port, string path, string hostHeader, params string[] origins)
    {
        using var tcp = new TcpClient(connectAddr.AddressFamily);
        await tcp.ConnectAsync(connectAddr, port);
        using var stream = tcp.GetStream();
        var sb = new System.Text.StringBuilder();
        sb.Append($"GET {path} HTTP/1.1\r\nHost: {hostHeader}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n");
        foreach (var origin in origins)
        {
            sb.Append($"Origin: {origin}\r\n");
        }

        sb.Append("\r\n");
        var reqBytes = System.Text.Encoding.ASCII.GetBytes(sb.ToString());
        await stream.WriteAsync(reqBytes, 0, reqBytes.Length);
        await stream.FlushAsync();

        var buf = new byte[1024];
        var read = await stream.ReadAsync(buf, 0, buf.Length);
        var text = System.Text.Encoding.ASCII.GetString(buf, 0, read);
        var lineEnd = text.IndexOf("\r\n", StringComparison.Ordinal);
        return lineEnd >= 0 ? text.Substring(0, lineEnd) : text;
    }

    private static int AllocateLoopbackPort()
    {
        using var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        return ((IPEndPoint)listener.LocalEndpoint).Port;
    }

    [CultDocument("aetheria.hud.v1", "aetheria.hud.v1")]
    [MessagePackObject]
    public sealed class HudTelemetry
    {
        [Key(0)]
        public double ScreenX { get; set; }

        [Key(1)]
        public double ScreenY { get; set; }

        [Key(2)]
        public double SortDepth { get; set; }

        [Key(3)]
        public string SearchQuery { get; set; } = string.Empty;

        [Key(4)]
        public double MasterVolume { get; set; }

        [Key(5)]
        public string ItemId { get; set; } = string.Empty;
    }

    [Test]
    public void H2bBridgeAuthoringDragEventAndThreeLanguageParityMatchDeterministicBytes()
    {
        var hud = StateRef.Of<HudTelemetry>("aetheria.hud", "hud:main");
        var surface = Ui.Surface("aetheria.hud", "h2b_parity", 1, "H2b Parity", ui =>
        {
            ui.Command("search.submit")
              .Command("search.change")
              .Command("vol.commit")
              .Command("vol.scrub")
              .Command("inv.drag_start", ThingKeys.DragEventSchema)
              .Command("inv.drop", ThingKeys.DragEventSchema)
              .Command("inv.drag_cancel", ThingKeys.DragEventSchema);

            ui.Col(c =>
            {
                c.Box()
                 .Position(Position.Absolute)
                 .Translate(hud.Bind(x => x.ScreenX), hud.Bind(x => x.ScreenY))
                 .ZOrder(hud.Bind(x => x.SortDepth))
                 .HitMode(HitMode.Ignore)
                 .Bg(Rgba.Hex("#0f172a"));

                c.TextInput(hud.Bind(x => x.SearchQuery), "search.submit")
                 .Placeholder("Search...")
                 .OnChange("search.change");

                c.Slider(0.0, 1.0, 0.01, hud.Bind(x => x.MasterVolume), "vol.commit")
                 .OnScrub("vol.scrub");

                c.Box()
                 .HitMode(HitMode.DropTarget)
                 .Dragging(s => s.Opacity(0.4))
                 .DragOver(s => s.Border(2.0, Rgba.Hex("#38bdf8")))
                 .Drag(new DragSpec(
                     payload: hud.Bind(x => x.ItemId),
                     hideOffSurface: true,
                     thresholdPx: 4.0,
                     ghostOpacity: 0.6,
                     onDragStart: "inv.drag_start",
                     onDrop: "inv.drop",
                     onCancel: "inv.drag_cancel"));
            });
        });

        var hex = Convert.ToHexString(surface.EncodePayload()).ToLowerInvariant();
        const string expectedH2bParityHex =
            "98ac61657468657269612e687564aa6832625f70617269747901aa483262205061726974799200989da26e30920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0dc001a92009092019092009092920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920390920390929203909203909292039092039092009094c0c0c0c0920090920490920090920090920190cb0000000000000000cb3ff00000000000009203909090920090920390920390010194c0c094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c0920090949200989da26e31920091c3920091cb3ff0000000000000c0c0920190920090c092920194920093ac61657468657269612e687564af61657468657269612e6875642e7631a86875643a6d61696e9191920091a753637265656e58c0c0920194920093ac61657468657269612e687564af61657468657269612e6875642e7631a86875643a6d61696e9191920091a753637265656e59c0c0920194920093ac61657468657269612e687564af61657468657269612e6875642e7631a86875643a6d61696e9191920091a9536f72744465707468c0c0c0c0c0dc001a92009092019092009092920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920390920390929203909203909292039092039092019094c0c0c0c0920090920490920090920090920190cb0000000000000000cb3ff000000000000092039090909200909203909203900101949200919201940f172accffc094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c092009090c0c0c092069a9da26e32920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0c2920090920091a95365617263682e2e2e920194920093ac61657468657269612e687564af61657468657269612e6875642e7631a86875643a6d61696e9191920091ab5365617263685175657279c0c0920091ad7365617263682e7375626d6974920091ad7365617263682e6368616e6765c0c0c09205989da26e33920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0cb0000000000000000cb3ff0000000000000cb3f847ae147ae147b920194920093ac61657468657269612e687564af61657468657269612e6875642e7631a86875643a6d61696e9191920091ac4d6173746572566f6c756d65c0c0920091aa766f6c2e636f6d6d6974920091a9766f6c2e7363727562c09200989da26e34920091c3920091cb3ff0000000000000c0c092029092009097c0c0c0c099c09292009192019438ccbdccf8ccffcb4000000000000000c0c0c0c0c0c0c099c0c0c0c0cb3fd999999999999ac0c0c0c0c0c0c097920194920093ac61657468657269612e687564af61657468657269612e6875642e7631a86875643a6d61696e9191920091a64974656d4964c0c0c3cb4010000000000000920091a8696e762e64726f70cb3fe3333333333333920091ae696e762e647261675f7374617274920091af696e762e647261675f63616e63656cc0c0dc001a92009092019092009092920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920390920390929203909203909292039092039092009094c0c0c0c0920090920490920090920090920190cb0000000000000000cb3ff00000000000009203909090920090920390920390010194c0c094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c092009090c0c0c0c0c0c09794ad7365617263682e7375626d6974b867616d6563756c742e7468696e67332e656d7074792e763190c094ad7365617263682e6368616e6765b867616d6563756c742e7468696e67332e656d7074792e763190c094aa766f6c2e636f6d6d6974b867616d6563756c742e7468696e67332e656d7074792e763190c094a9766f6c2e7363727562b867616d6563756c742e7468696e67332e656d7074792e763190c094ae696e762e647261675f7374617274bd67616d6563756c742e7468696e67332e647261675f6576656e742e763190c094a8696e762e64726f70bd67616d6563756c742e7468696e67332e647261675f6576656e742e763190c094af696e762e647261675f63616e63656cbd67616d6563756c742e7468696e67332e647261675f6576656e742e763190c090c0";
        Assert.That(hex, Is.EqualTo(expectedH2bParityHex));

        // Verify PathBuilder drag/dragging/translate/zOrder + Id/OnChange/OnScrub guards
        var pathSurface = Ui.Surface("aetheria.hud", "path_drag", 1, "Path Drag", ui =>
        {
            ui.Command("drop", ThingKeys.DragEventSchema);
            ui.Path(24, 24, p => p
                .Id("badge")
                .Translate(1.0, 2.0)
                .ZOrder(3.0)
                .Dragging(s => s.Opacity(0.5))
                .Drag("badge", "drop")
                .Circle(12, 12, 10));
        });
        var pathNode = (PathNode)pathSurface.Document.Root;
        Assert.That(pathNode.Common.Id, Is.EqualTo("badge"));
        Assert.That(pathNode.Common.Translate, Is.Not.Null);
        Assert.That(pathNode.Common.ZOrder, Is.Not.Null);
        Assert.That(pathNode.Common.Drag, Is.Not.Null);
        Assert.That(pathNode.Common.States?.Dragging, Is.Not.Null);

        // Verify DragEventPayload encode/decode & schema guards
        Assert.That(DragEventPayload.SchemaName, Is.EqualTo(ThingKeys.DragEventSchema));
        var dragEv = new DragEventPayload(
            DragPhase.Drop,
            "item:sword",
            140.0,
            40.0,
            true,
            new PointerHitTarget("drop_slot", ImmutableArray.Create("slot_0"), 100.0, 0.0, 40.0, 40.0, 100.0, 80.0),
            new KeyModifiers(true, false, false, false));
        var recordPayload = ThingWsFrame.EncodeDragEvent(dragEv);
        Assert.That(recordPayload.Schema, Is.EqualTo(ThingKeys.DragEventSchema));
        Assert.That(ThingWsFrame.DecodeDragEvent(recordPayload), Is.EqualTo(dragEv));
        Assert.That(DragEventPayload.Decode(recordPayload), Is.EqualTo(dragEv));
        Assert.Throws<ArgumentException>(() => ThingWsFrame.DecodeDragEvent(new RecordPayload("wrong.schema", recordPayload.Bytes)));
        Assert.Throws<ArgumentException>(() => ThingWsFrame.DecodeDragEvent(new RecordPayload(ThingKeys.DragEventSchema, Array.Empty<byte>())));
        var trailing = recordPayload.Bytes.ToArray().Concat(new byte[] { 0x00 }).ToArray();
        Assert.Throws<MessagePackSerializationException>(() => ThingWsFrame.DecodeDragEvent(new RecordPayload(ThingKeys.DragEventSchema, trailing)));
    }

    [Test]
    public void H2cTooltipNodeAuthoringAndRoundTripWorkOnBoxImageButtonAndPath()
    {
        var host = StateRef.Of<HostTelemetry>("ygg.dash", "host:main");
        var surface = Ui.Surface("ygg.dash", "h2c_tips", 1, "H2c Tooltips", ui =>
        {
            ui.Command("equip");
            ui.Col(c =>
            {
                c.Box().TooltipNode(t => t.Box(k =>
                {
                    k.Text("Box tip");
                    k.Text(host.Bind(x => x.StatusLabel));
                }));
                c.Image("icons", "sword", "Sword")
                 .TooltipNode(t => t.Text("Image tip"));
                c.Button("Equip", "equip")
                 .TooltipNode(t => t.Box(k => k.Text("Button tip")));
                c.Path(24, 24, p => p
                    .Circle(12, 12, 8)
                    .TooltipNode(t => t.Text("Path tip")));
                Assert.Throws<InvalidOperationException>(() =>
                    c.Text("Plain").TooltipNode(t => t.Text("Invalid")));
            });
        });

        var root = (BoxNode)surface.Document.Root;
        Assert.That(((BoxNode)root.Children[0]).TooltipNode, Is.InstanceOf<BoxNode>());
        Assert.That(((ImageNode)root.Children[1]).TooltipNode, Is.InstanceOf<TextNode>());
        Assert.That(((ButtonNode)root.Children[2]).TooltipNode, Is.InstanceOf<BoxNode>());
        Assert.That(((PathNode)root.Children[3]).TooltipNode, Is.InstanceOf<TextNode>());

        var registry = CultDocumentRegistry.ForTypes(new[]
        {
            typeof(SurfaceDocument),
            typeof(CompositionDocument),
            typeof(CommandInvocation),
            typeof(CommandResult),
            typeof(AssetCatalog),
            typeof(WidgetManifest),
        });
        var bytes = surface.EncodePayload();
        var decoded = (SurfaceDocument)CultDocumentMessagePackSerialization.DeserializeUntyped(
            typeof(SurfaceDocument), bytes, registry);
        Assert.That(decoded, Is.EqualTo(surface.Document));
    }

    [Test]
    public void H3aGradientUnitsAndPlotBuildersRoundTripCleanly()
    {
        var host = StateRef.Of<HostTelemetry>("ygg.dash", "host:main");
        var surface = Ui.Surface("ygg.dash", "h3a_parity", 1, "H3a Parity", ui =>
        {
            ui.Col(c =>
            {
                c.Plot(host.Bind(x => x.CpuPct), PlotMark.Area)
                    .Width(Val.Pct(100.0))
                    .Height(48.0)
                    .StrokePaint(Rgba.Hex("#38bdf8"))
                    .FillPaint(Ui.Linear(0.0, 0.0, 0.0, 1.0,
                        Ui.Stop(0.0, new Rgba(56, 189, 248, 140)),
                        Ui.Stop(1.0, new Rgba(56, 189, 248, 10))))
                    .StrokeWidth(2.0)
                    .Glow(0.0, 0.0, 5.0, new Rgba(56, 189, 248, 145))
                    .Guides(new Rgba(125, 211, 252, 28))
                    .PeakMarker(true)
                    .ExtraSeries(Ui.PlotSeries(
                        host.Bind(x => x.ArcEnd),
                        PlotMark.Line,
                        strokePaint: Rgba.Hex("#fbbf24"),
                        strokeWidth: 1.5));
            })
            .Bg(Ui.Linear(0.0, 0.0, 1.0, 1.0,
                Ui.Stop(0.0, Rgba.Hex("#0f172a")),
                Ui.Stop(1.0, Rgba.Hex("#1e293b"))))
            .Border(1.0, Ui.RadialUserSpace(0.5, 0.5, 0.5,
                Ui.Stop(0.0, Rgba.Hex("#38bdf8")),
                Ui.Stop(1.0, Rgba.Hex("#0ea5e9"))));
        });

        var root = (BoxNode)surface.Document.Root;
        var bgGrad = (Gradient)root.Paint.Background!;
        Assert.That(((LinearGradient)bgGrad.GradientKind).Units, Is.Null);
        var borderGrad = (Gradient)root.Paint.Border!.Fill;
        Assert.That(((RadialGradient)borderGrad.GradientKind).Units, Is.EqualTo(GradientUnits.UserSpace));

        var plt = (PlotNode)root.Children[0];
        Assert.That(plt.StrokePaint, Is.Not.Null);
        Assert.That(plt.FillPaint, Is.Not.Null);
        Assert.That(plt.StrokeWidth, Is.Not.Null);
        Assert.That(plt.Glow, Is.Not.Null);
        Assert.That(plt.GuideColor, Is.Not.Null);
        Assert.That(plt.PeakMarker, Is.True);
        Assert.That(plt.ExtraSeries.HasValue, Is.True);
        Assert.That(plt.ExtraSeries!.Value.Length, Is.EqualTo(1));

        var registry = CultDocumentRegistry.ForTypes(new[]
        {
            typeof(SurfaceDocument),
            typeof(CompositionDocument),
            typeof(CommandInvocation),
            typeof(CommandResult),
            typeof(AssetCatalog),
            typeof(WidgetManifest),
        });
        var bytes = surface.EncodePayload();
        var decoded = (SurfaceDocument)CultDocumentMessagePackSerialization.DeserializeUntyped(
            typeof(SurfaceDocument), bytes, registry);
        Assert.That(decoded, Is.EqualTo(surface.Document));
    }

    [Test]
    public void H3bStyleClassSelectedAndEllipsisRoundTripCleanly()
    {
        var host = StateRef.Of<HostTelemetry>("ygg.dash", "host:main");
        var surface = Ui.Surface("ygg.dash", "h3b_parity", 1, "H3b Parity", ui =>
        {
            ui.Command("select_tab");
            ui.StyleClass("tab-btn", c => c
                .Cursor(CursorIcon.Pointer)
                .Bg(Rgba.Hex("#0f172a"))
                .Radius(6.0)
                .Hover(s => s.Bg(Rgba.Hex("#1f3b5c")).Border(1.0, Rgba.Hex("#7dd3fc99")))
                .Selected(s => s.Bg(new Rgba(56, 189, 248, 36)).Border(1.0, new Rgba(125, 211, 252, 190)))
                .Active(s => s.Bg(Rgba.Hex("#0f2540"))));
            ui.Col(c =>
            {
                c.Button(b => b.Text(host.Bind(x => x.StatusLabel), wrap: false).Ellipsis(true), "select_tab")
                    .StyleClass("tab-btn")
                    .Selected(true)
                    .SelectedStyle(s => s.Opacity(0.9));
            });
        });

        Assert.That(surface.Document.Styles.HasValue, Is.True);
        Assert.That(surface.Document.Styles!.Value.Length, Is.EqualTo(1));
        var root = (BoxNode)surface.Document.Root;
        var btn = (ButtonNode)root.Children[0];
        Assert.That(btn.Common.StyleClass, Is.EqualTo("tab-btn"));
        Assert.That(btn.Common.Selected, Is.Not.Null);
        Assert.That(btn.Common.States?.Selected, Is.Not.Null);
        var lbl = (TextNode)btn.Content[0];
        Assert.That(lbl.Ellipsis, Is.True);

        var registry = CultDocumentRegistry.ForTypes(new[]
        {
            typeof(SurfaceDocument),
            typeof(CompositionDocument),
            typeof(CommandInvocation),
            typeof(CommandResult),
            typeof(AssetCatalog),
            typeof(WidgetManifest),
        });
        var bytes = surface.EncodePayload();
        var decoded = (SurfaceDocument)CultDocumentMessagePackSerialization.DeserializeUntyped(
            typeof(SurfaceDocument), bytes, registry);
        Assert.That(decoded, Is.EqualTo(surface.Document));
    }

    [CultDocument("demo.metrics.v1", "demo.metrics.v1")]
    [MessagePackObject]
    public sealed class ParityMetrics
    {
        [Key(0)]
        public string Name { get; set; } = string.Empty;

        [Key(1)]
        public double CpuPct { get; set; }

        [Key(2)]
        public double[] Samples { get; set; } = Array.Empty<double>();

        [Key(3)]
        public string Mode { get; set; } = "live";

        [Key(4)]
        public long AlertCount { get; set; }
    }

    [MessagePackObject]
    public sealed class NumericKindsTelemetry
    {
        [Key(0)]
        public double Dbl { get; set; }

        [Key(1)]
        public float Flt { get; set; }

        [Key(2)]
        public int IntVal { get; set; }

        [Key(3)]
        public long LongVal { get; set; }

        [Key(4)]
        public string Label { get; set; } = string.Empty;

        [Key(5)]
        public bool Flag { get; set; }
    }

    [Test]
    public void H3dTypedBindExtensionsFormatsTransformsAndButtonArgWorkAndDropUntypedImplicits()
    {
        // Structural guard: untyped Bind has no implicit conversion to any Val* / ColorVal / DimensionVal / FillPaint,
        // and DimensionVal has no implicit conversion from Bind<T> either.
        static bool HasImplicitFrom(Type target, Type source) =>
            target.GetMethods(System.Reflection.BindingFlags.Public | System.Reflection.BindingFlags.Static)
                .Any(m => m.Name == "op_Implicit" && m.GetParameters() is [{ ParameterType: var p }] && p == source);

        foreach (var target in new[]
        {
            typeof(ValString), typeof(ValBool), typeof(ValFiniteF64),
            typeof(ValOpacity), typeof(ColorVal), typeof(DimensionVal), typeof(FillPaint),
        })
        {
            Assert.That(HasImplicitFrom(target, typeof(Bind)), Is.False, $"{target.Name} must not accept untyped Bind");
        }
        Assert.That(HasImplicitFrom(typeof(DimensionVal), typeof(Bind<double>)), Is.False);
        Assert.That(HasImplicitFrom(typeof(DimensionVal), typeof(Bind<int>)), Is.False);

        var num = StateRef.Of<NumericKindsTelemetry>("demo.num", "num:1", "demo.num.v1");
        var dblBind = num.Field(x => x.Dbl);
        var fltBind = num.Bind(x => x.Flt);
        var intBind = num.Bind(x => x.IntVal);
        var longBind = num.Bind(x => x.LongVal);
        var strBind = num.Bind(x => x.Label);
        var boolBind = num.Bind(x => x.Flag);

        // Implicit Bind<T> -> Bind still works cleanly
        Bind rawDbl = dblBind;
        Assert.That(rawDbl.Member.Steps[0], Is.EqualTo(new MemberName("Dbl")));

        // Numeric Bind<T> -> ValFiniteF64, ValOpacity, Val.Px, Val.Pct, Val.Fr
        ValFiniteF64 vf1 = dblBind;
        ValFiniteF64 vf2 = fltBind;
        ValFiniteF64 vf3 = intBind;
        ValFiniteF64 vf4 = longBind;
        Assert.That(new[] { vf1, vf2, vf3, vf4 }, Has.All.InstanceOf<ValFiniteF64Bind>());

        ValOpacity op1 = dblBind;
        ValOpacity op2 = fltBind;
        ValOpacity op3 = intBind;
        ValOpacity op4 = longBind;
        Assert.That(new[] { op1, op2, op3, op4 }, Has.All.InstanceOf<ValOpacityBind>());

        Assert.That(Val.Px(intBind), Is.InstanceOf<DimensionValPx>());
        Assert.That(Val.Pct(fltBind), Is.InstanceOf<DimensionValPercent>());
        Assert.That(Val.Fr(longBind), Is.InstanceOf<DimensionValFr>());

        // String & color & bool conversions
        ValString vs1 = strBind;
        ValString vs2 = dblBind.FormatNumber(2, unit: "ms");
        ValString vs3 = intBind.Duration();
        ValString vs4 = longBind.Timestamp();
        ValString vs5 = strBind.Affix("[", "]");
        Assert.That(new[] { vs1, vs2, vs3, vs4, vs5 }, Has.All.InstanceOf<ValStringBind>());

        ColorVal cv1 = strBind.AsColor();
        ColorVal cv2 = strBind;
        FillPaint fp1 = strBind.AsColor();
        ValBool vb1 = boolBind;
        Assert.That(cv1, Is.InstanceOf<ColorValBind>());
        Assert.That(cv2, Is.InstanceOf<ColorValBind>());
        Assert.That(fp1, Is.InstanceOf<SolidFill>());
        Assert.That(vb1, Is.InstanceOf<ValBoolBind>());

        // Mutual exclusion between format and transform (note: dblBind.FormatNumber(1).MapRange(...) is also a compile error!)
        Assert.Throws<InvalidOperationException>(() => dblBind.MapRange(0, 1, 0, 10).FormatNumber(1));
        Assert.Throws<InvalidOperationException>(() => dblBind.MapRange(0, 1, 0, 10).Gt(5));
        Assert.Throws<ArgumentOutOfRangeException>(() => dblBind.MapRange(50.0, 50.0, 0.0, 1.0));
        Assert.Throws<ArgumentOutOfRangeException>(() => intBind.MapRange(10.0, 10.0, 0.0, 100.0));
        Assert.Throws<InvalidOperationException>(() => strBind.Affix("[", "]").AsColor());
        Assert.Throws<InvalidOperationException>(() => strBind.Affix("[", "]").Nested(x => x.Length));
        Assert.Throws<InvalidOperationException>(() => dblBind.ThresholdColor(Rgba.Hex("#000000")).Nested(r => r.R));

        // FormatNumber/NumberFormat/Duration/Timestamp are restricted to numeric Bind<T> (and Affix to string + numeric)
        static bool HasExtensionMethod(string name, Type receiverType) =>
            typeof(BindExtensions).GetMethods(System.Reflection.BindingFlags.Public | System.Reflection.BindingFlags.Static)
                .Any(m => m.Name == name && m.GetParameters() is [{ ParameterType: var p }, ..] && p == receiverType);

        foreach (var nonNumeric in new[] { typeof(Bind<bool>), typeof(Bind<string>) })
        {
            Assert.That(HasExtensionMethod("FormatNumber", nonNumeric), Is.False);
            Assert.That(HasExtensionMethod("NumberFormat", nonNumeric), Is.False);
            Assert.That(HasExtensionMethod("Duration", nonNumeric), Is.False);
            Assert.That(HasExtensionMethod("Timestamp", nonNumeric), Is.False);
        }
        Assert.That(HasExtensionMethod("Affix", typeof(Bind<bool>)), Is.False);
        Assert.That(HasExtensionMethod("Affix", typeof(Bind<string>)), Is.True);

        // All numeric compare ops + string eq/neq + Button.Arg validation
        var surface = Ui.Surface("demo.num", "h3d_ops", 1, "H3d Ops", ui =>
        {
            ui.Command("go");
            ui.Col(c =>
            {
                c.Box().Visible(fltBind.Gt(1.0));
                c.Box().Visible(intBind.Gte(2));
                c.Box().Visible(longBind.Lt(10));
                c.Box().Visible(dblBind.Lte(100.0));
                c.Box().Visible(intBind.EqNum(5));
                c.Box().Visible(longBind.NeqNum(0));
                c.Box().Visible(strBind.EqStr("ok"));
                c.Box().Visible(strBind.NeqStr("err"));
                c.Button("Go", "go").Arg(strBind);
                c.Repeat(StateRef.Records<NumericKindsTelemetry>("demo.num", "r:", "demo.num.v1"), "Id", r =>
                    r.Box(k =>
                    {
                        k.Text(Val.Item<NumericKindsTelemetry, double>(x => x.Dbl, 1, unit: " dmg"));
                    })
                     .Translate(Val.Item<NumericKindsTelemetry, double>(x => x.Dbl), Val.Item<double>("Flt"))
                     .ZOrder(Val.Item<NumericKindsTelemetry, int>(x => x.IntVal)));
                Assert.Throws<InvalidOperationException>(() => c.Text("nope").Arg("bad"));
            });
        });
        var root = (BoxNode)surface.Document.Root;
        Assert.That(((ButtonNode)root.Children[8]).Arg, Is.InstanceOf<ValStringBind>());
    }

    [Test]
    public void H3dCrossRuntimeParitySurfaceWithTransformsButtonArgStyleClassSelectedAndPlotMatchesBytes()
    {
        var metrics = StateRef.Of<ParityMetrics>("demo.dash", "metrics:main");
        var surface = Ui.Surface("demo.dash", "h3d_parity", 1, "H3d Parity", ui =>
        {
            ui.Command("set_mode");
            ui.StyleClass("pill", c => c
                .Cursor(CursorIcon.Pointer)
                .Bg(Rgba.Hex("#0f172a"))
                .Radius(6.0)
                .Hover(s => s.Bg(Rgba.Hex("#1f3b5c")))
                .Selected(s => s.Border(1.0, Rgba.Hex("#38bdf8"))));

            ui.Col(c =>
            {
                c.Text(metrics.Bind(x => x.Name), wrap: false).Ellipsis(true);
                c.Text(metrics.Bind(x => x.CpuPct).FormatNumber(1, false, "%"));
                c.Text(metrics.Bind(x => x.AlertCount).FormatNumber(0))
                 .Visible(metrics.Bind(x => x.AlertCount).Gt(0));
                c.Plot(metrics.Bind(x => x.Samples), PlotMark.Area)
                 .Width(Val.Pct(100.0))
                 .Height(Val.Px(40.0))
                 .StrokePaint(metrics.Bind(x => x.CpuPct).ThresholdColor(
                     Rgba.Hex("#38bdf8"),
                     (80.0, Rgba.Hex("#fbbf24")),
                     (95.0, Rgba.Hex("#fb7185"))))
                 .FillPaint(Ui.Linear(0.0, 0.0, 0.0, 1.0,
                     Ui.Stop(0.0, Rgba.Hex("#38bdf88c")),
                     Ui.Stop(1.0, Rgba.Hex("#38bdf80a"))))
                 .StrokeWidth(2.0)
                 .Glow(0.0, 0.0, 5.0, new Rgba(56, 189, 248, 145))
                 .Guides(new Rgba(125, 211, 252, 28))
                 .PeakMarker(true)
                 .ExtraSeries(Ui.PlotSeries(
                     metrics.Bind(x => x.Samples),
                     PlotMark.Line,
                     strokePaint: Rgba.Hex("#fbbf24"),
                     strokeWidth: 1.5));
                c.Button("Live", "set_mode")
                 .Arg("live")
                 .Selected(metrics.Bind(x => x.Mode).EqStr("live"))
                 .StyleClass("pill");
                c.Button("Muted", "set_mode")
                 .Arg("muted")
                 .Selected(metrics.Bind(x => x.Mode).NeqStr("live"))
                 .Visible(metrics.Bind(x => x.CpuPct).Lte(99.0))
                 .StyleClass("pill");
            }).Padding(12.0).Gap(8.0)
              .Width(Val.Px(metrics.Bind(x => x.CpuPct).MapRange(0.0, 100.0, 120.0, 360.0)));
        });

        var bytes = surface.EncodePayload();
        var registry = CultDocumentRegistry.ForTypes(new[]
        {
            typeof(SurfaceDocument),
            typeof(CompositionDocument),
            typeof(CommandInvocation),
            typeof(CommandResult),
            typeof(AssetCatalog),
            typeof(WidgetManifest),
        });
        var decoded = (SurfaceDocument)CultDocumentMessagePackSerialization.DeserializeUntyped(
            typeof(SurfaceDocument), bytes, registry);
        Assert.That(decoded, Is.EqualTo(surface.Document));

        var hex = Convert.ToHexString(bytes).ToLowerInvariant();
        const string expectedH3dParityHex =
            "98a964656d6f2e64617368aa6833645f70617269747901aa483364205061726974799200989da26e30920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0dc001a92009092019092009092920091920091cb4020000000000000920091920091cb402000000000000094920091920091cb4028000000000000920091920091cb4028000000000000920091920091cb4028000000000000920091920091cb402800000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920091920194920093a964656d6f2e64617368af64656d6f2e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a6437075506374c0920095cb0000000000000000cb4059000000000000cb405e000000000000cb4076800000000000c3920390929203909203909292039092039092009094c0c0c0c0920090920490920090920090920190cb0000000000000000cb3ff00000000000009203909090920090920390920390010194c0c094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c09200909692019b9da26e31920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920194920093a964656d6f2e64617368af64656d6f2e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a44e616d65c0c0a4626f6479c2c0c29090c0c3c092019b9da26e32920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920194920093a964656d6f2e64617368af64656d6f2e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a643707550637492009301c2a125c0a4626f6479c3c0c29090c0c0c092019b9da26e33920194920093a964656d6f2e64617368af64656d6f2e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091aa416c657274436f756e74c0920292920090cb0000000000000000920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920194920093a964656d6f2e64617368af64656d6f2e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091aa416c657274436f756e7492009300c2c0c0a4626f6479c3c0c29090c0c0c0920adc00129da26e34920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c094920093a964656d6f2e64617368af64656d6f2e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a753616d706c6573c0c0920290c0c0c0c0920191920091cb4059000000000000920091920091cb4044000000000000c0c0920091920294920093a964656d6f2e64617368af64656d6f2e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a6437075506374c09201929438ccbdccf8ccff9292cb405400000000000094ccfbccbf24ccff92cb4057c0000000000094ccfb71cc85ccff920192920095cb0000000000000000cb0000000000000000cb0000000000000000cb3ff0000000000000c09292cb000000000000000092019438ccbdccf8cc8c92cb3ff000000000000092019438ccbdccf80a920091cb400000000000000094920091cb0000000000000000920091cb0000000000000000920091cb401400000000000092019438ccbdccf8cc919201947dccd3ccfc1cc3919594920093a964656d6f2e64617368af64656d6f2e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a753616d706c6573c0c0920090920091920194ccfbccbf24ccffc0920091cb3ff80000000000009203979da26e35920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0920194920093a964656d6f2e64617368af64656d6f2e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a44d6f6465c0920392a46c697665c2a470696c6c9192019b9da26e36920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920091a44c697665a4626f6479c3c0c29090c0c0c0920091a87365745f6d6f6465920091c3c0c0920091a46c6976659203979da26e37920194920093a964656d6f2e64617368af64656d6f2e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a6437075506374c0920292920390cb4058c00000000000920091cb3ff0000000000000c0c0920090920090c0c0c0c0920194920093a964656d6f2e64617368af64656d6f2e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a44d6f6465c0920392a46c697665c3a470696c6c9192019b9da26e38920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920091a54d75746564a4626f6479c3c0c29090c0c0c0920091a87365745f6d6f6465920091c3c0c0920091a56d75746564c0c0c09194a87365745f6d6f6465b867616d6563756c742e7468696e67332e656d7074792e763190c0909193a470696c6c999200919201940f172accffc094cb4018000000000000cb4018000000000000cb4018000000000000cb4018000000000000c0c0c0c0c092019097999200919201941f3b5cccffc0c0c0c0c0c0c0c0c0c0c0c0c099c09292009192019438ccbdccf8ccffcb3ff0000000000000c0c0c0c0c0c0c0";
        Assert.That(hex, Is.EqualTo(expectedH3dParityHex));
    }

    [MessagePackObject]
    public sealed class BigBlobTelemetry
    {
        [Key(0)]
        public byte[] Data { get; set; } = Array.Empty<byte>();
    }

    [Test]
    public async Task ThingProviderOversizedEmitDoesNotPoisonCache()
    {
        var surface = Ui.Surface("ygg.atomic", "card", 1, "Atomic", ui => ui.Col(c => c.Text("ok")));
        var blobRef = StateRef.Of<BigBlobTelemetry>("ygg.atomic", "blob:1", "ygg.blob.v1");
        var hostRef = StateRef.Of<HostTelemetry>("ygg.atomic", "host:1");
        var initialHost = new HostTelemetry { CpuPct = 10.0, BarHex = "#38bdf8", StatusLabel = "init" };

        var provider = new ThingProvider("ygg.atomic", "Atomic")
            .AddSurface(surface)
            .AddState(hostRef, initialHost);

        // Oversized emit on existing key throws ThingWsFrameException without poisoning _statePayloads
        var oversizedHost = new HostTelemetry
        {
            CpuPct = 99.0,
            BarHex = "#38bdf8",
            StatusLabel = new string('x', ThingWsFrame.MaxFrameBytes),
        };
        Assert.ThrowsAsync<ThingWsFrameException>(async () =>
            await provider.EmitAsync(hostRef, oversizedHost));

        // Re-emitting initialHost still returns false (cache intact)
        Assert.That(await provider.EmitAsync(hostRef, initialHost), Is.False);

        // Oversized emit on brand-new schema throws ThingWsFrameException without poisoning _stateSchemas or _statePayloads
        var oversizedBlob = new BigBlobTelemetry { Data = new byte[ThingWsFrame.MaxFrameBytes] };
        Assert.ThrowsAsync<ThingWsFrameException>(async () =>
            await provider.EmitAsync(blobRef, oversizedBlob));

        var port = AllocateLoopbackPort();
        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(15));
        var serverTask = provider.ServeAsync($"http://127.0.0.1:{port}/ws/", cts.Token);

        using var client = new ClientWebSocket();
        await client.ConnectAsync(new Uri($"ws://127.0.0.1:{port}/ws/"), cts.Token);
        // Initial burst: manifest catalog + host catalog + surface contract + manifest state + host state + mount surface = 6 frames (zero BigBlob leaked!)
        for (var i = 0; i < 6; i++)
        {
            var f = ThingWsFrame.Decode(await ReceiveBinaryAsync(client, cts.Token));
            if (f is SchemaCatalogWsFrame cat)
            {
                Assert.That(cat.SchemaName, Is.Not.EqualTo("ygg.blob.v1"));
            }
        }

        // Subsequent small emit for blobRef must emit 0x01 SchemaCatalog + 0x03 AdmitState
        Assert.That(
            await provider.EmitAsync(blobRef, new BigBlobTelemetry { Data = new byte[] { 1, 2, 3 } }, cts.Token),
            Is.True);
        var blobCat = (SchemaCatalogWsFrame)ThingWsFrame.Decode(await ReceiveBinaryAsync(client, cts.Token));
        Assert.That(blobCat.SchemaName, Is.EqualTo("ygg.blob.v1"));
        var blobState = (AdmitStateWsFrame)ThingWsFrame.Decode(await ReceiveBinaryAsync(client, cts.Token));
        Assert.That(blobState.SchemaName, Is.EqualTo("ygg.blob.v1"));
        Assert.That(blobState.RecordKey, Is.EqualTo("blob:1"));

        await client.CloseAsync(WebSocketCloseStatus.NormalClosure, "done", cts.Token);
        cts.Cancel();
        await serverTask;
    }

    [Test]
    public async Task ThingProviderEmptySurfacesDeniesAllInvocations()
    {
        var handlerCalls = 0;
        var provider = new ThingProvider("ygg.empty", "Empty")
            .OnCommand(inv =>
            {
                Interlocked.Increment(ref handlerCalls);
                return CommandResult.Completed(inv, 1, 1, false, null);
            });

        var port = AllocateLoopbackPort();
        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(15));
        var serverTask = provider.ServeAsync($"http://127.0.0.1:{port}/ws/", cts.Token);

        using var client = new ClientWebSocket();
        await client.ConnectAsync(new Uri($"ws://127.0.0.1:{port}/ws/"), cts.Token);
        // Manifest catalog + manifest state = 2 frames
        for (var i = 0; i < 2; i++)
        {
            await ReceiveBinaryAsync(client, cts.Token);
        }

        var invReg = CultDocumentRegistry.ForTypes(new[] { typeof(CommandInvocation), typeof(CommandResult) });
        var inv = new CommandInvocation(
            "inv-empty-1", "thing:surface:ygg.empty.any", 1, "act",
            new RecordPayload(ThingKeys.EmptyPayloadSchema, new byte[] { 0x90 }),
            ImmutableArray<CapturedInput>.Empty, "c", "2026-12-31T19:30:00Z", null, "btn", ImmutableArray<string>.Empty);
        await client.SendAsync(
            new ArraySegment<byte>(ThingWsFrame.Encode(new CommandInvocationWsFrame(
                "ygg.empty",
                CultDocumentMessagePackSerialization.SerializeUntyped(inv, typeof(CommandInvocation), invReg)))),
            WebSocketMessageType.Binary, true, cts.Token);

        var reply = (AdmitContractWsFrame)ThingWsFrame.Decode(await ReceiveBinaryAsync(client, cts.Token));
        var decodedResult = (CommandResult)CultDocumentMessagePackSerialization.DeserializeUntyped(
            typeof(CommandResult), reply.Payload.ToArray(), invReg);
        Assert.That(decodedResult.InvocationId, Is.EqualTo("inv-empty-1"));
        Assert.That(decodedResult.Outcome, Is.InstanceOf<DeniedOutcome>());
        Assert.That(Volatile.Read(ref handlerCalls), Is.EqualTo(0));

        await client.CloseAsync(WebSocketCloseStatus.NormalClosure, "done", cts.Token);
        cts.Cancel();
        await serverTask;
    }

    [Test]
    public async Task ThingProviderConcurrentEmitAndRemoveStatePreserveWireAndSnapshotOrder()
    {
        var hostRef = StateRef.Of<HostTelemetry>("ygg.order", "host:main");
        var surface = Ui.Surface("ygg.order", "card", 1, "Order", ui => ui.Col(c => c.Text(hostRef.Bind(x => x.StatusLabel))));
        var provider = new ThingProvider("ygg.order", "Order")
            .AddSurface(surface)
            .RegisterStateSchema<HostTelemetry>();

        var port = AllocateLoopbackPort();
        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(15));
        var serverTask = provider.ServeAsync($"http://127.0.0.1:{port}/ws/", cts.Token);

        using var liveClient = new ClientWebSocket();
        await liveClient.ConnectAsync(new Uri($"ws://127.0.0.1:{port}/ws/"), cts.Token);
        // manifest catalog + host catalog + surface contract + manifest state + mount surface = 5 initial frames
        for (var i = 0; i < 5; i++)
        {
            await ReceiveBinaryAsync(liveClient, cts.Token);
        }

        // Track live wire state as frames arrive
        var sentinelRef = StateRef.Of<HostTelemetry>("ygg.order", "host:sentinel");
        byte[]? wireLatestPayload = null;
        var readerDone = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var readerTask = Task.Run(async () =>
        {
            try
            {
                while (!cts.Token.IsCancellationRequested)
                {
                    var bytes = await ReceiveBinaryAsync(liveClient, cts.Token);
                    var frame = ThingWsFrame.Decode(bytes);
                    if (frame is AdmitStateWsFrame admit)
                    {
                        if (admit.RecordKey == "host:sentinel")
                        {
                            break;
                        }
                        if (admit.RecordKey == "host:main")
                        {
                            wireLatestPayload = admit.Payload.ToArray();
                        }
                    }
                    else if (frame is RemoveRecordWsFrame rem && rem.RecordKey == "host:main")
                    {
                        wireLatestPayload = null;
                    }
                }
            }
            catch (OperationCanceledException)
            {
            }
            finally
            {
                readerDone.TrySetResult();
            }
        }, cts.Token);

        for (var i = 0; i < 40; i++)
        {
            var label = $"v-{i}";
            var emitTask = Task.Run(() => provider.EmitAsync(
                hostRef,
                new HostTelemetry { CpuPct = i, BarHex = "#38bdf8", StatusLabel = label },
                cts.Token), cts.Token);
            var removeTask = Task.Run(() => provider.RemoveStateAsync("ygg.host.v1", "host:main", cts.Token), cts.Token);
            await Task.WhenAll(emitTask, removeTask);
        }

        // Flush readerTask deterministically via sentinel emit before snapshotting
        await provider.EmitAsync(sentinelRef, new HostTelemetry { StatusLabel = "done" }, cts.Token);
        await readerDone.Task;

        // Connect a second client to read the authoritative snapshot from _statePayloads
        using var snapshotClient = new ClientWebSocket();
        await snapshotClient.ConnectAsync(new Uri($"ws://127.0.0.1:{port}/ws/"), cts.Token);
        var snapshotFrames = new List<ThingWsFrame>();
        // 6 fixed frames: 2 catalogs + 1 surface + 1 manifest + 1 sentinel + 1 MountSurface; optional host:main state
        for (var i = 0; i < 6; i++)
        {
            snapshotFrames.Add(ThingWsFrame.Decode(await ReceiveBinaryAsync(snapshotClient, cts.Token)));
        }
        using var probeCts = CancellationTokenSource.CreateLinkedTokenSource(cts.Token);
        probeCts.CancelAfter(100);
        try
        {
            snapshotFrames.Add(ThingWsFrame.Decode(await ReceiveBinaryAsync(snapshotClient, probeCts.Token)));
        }
        catch (OperationCanceledException)
        {
        }

        var snapshotHost = snapshotFrames.OfType<AdmitStateWsFrame>().FirstOrDefault(f => f.RecordKey == "host:main");
        if (snapshotHost is null)
        {
            Assert.That(wireLatestPayload, Is.Null, "wire stream must agree with snapshot absence");
        }
        else
        {
            Assert.That(wireLatestPayload, Is.EqualTo(snapshotHost.Payload.ToArray()), "wire stream must match final snapshot payload");
        }

        if (snapshotClient.State == WebSocketState.Open)
        {
            await snapshotClient.CloseAsync(WebSocketCloseStatus.NormalClosure, "done", cts.Token);
        }
        await liveClient.CloseAsync(WebSocketCloseStatus.NormalClosure, "done", cts.Token);
        cts.Cancel();
        await serverTask;
    }

    private sealed class StalledSendWebSocket : WebSocket
    {
        private readonly TaskCompletionSource _firstBroadcastSendEntered =
            new(TaskCreationOptions.RunContinuationsAsynchronously);
        private readonly TaskCompletionSource _abortTcs =
            new(TaskCreationOptions.RunContinuationsAsynchronously);
        private int _sendCount;
        private WebSocketState _state = WebSocketState.Open;

        public Task FirstBroadcastSendEntered => _firstBroadcastSendEntered.Task;
        public bool WasAborted { get; private set; }

        public override WebSocketCloseStatus? CloseStatus => null;
        public override string? CloseStatusDescription => null;
        public override WebSocketState State => _state;
        public override string? SubProtocol => null;

        public override void Abort()
        {
            WasAborted = true;
            _state = WebSocketState.Aborted;
            _abortTcs.TrySetResult();
        }

        public override Task CloseAsync(WebSocketCloseStatus closeStatus, string? statusDescription, CancellationToken cancellationToken)
        {
            _state = WebSocketState.Closed;
            _abortTcs.TrySetResult();
            return Task.CompletedTask;
        }

        public override Task CloseOutputAsync(WebSocketCloseStatus closeStatus, string? statusDescription, CancellationToken cancellationToken)
        {
            _state = WebSocketState.CloseSent;
            return Task.CompletedTask;
        }

        public override void Dispose() => Abort();

        public override async Task<WebSocketReceiveResult> ReceiveAsync(ArraySegment<byte> buffer, CancellationToken cancellationToken)
        {
            using var reg = cancellationToken.Register(() => _abortTcs.TrySetResult());
            await _abortTcs.Task.ConfigureAwait(false);
            throw new WebSocketException("aborted");
        }

        public override async Task SendAsync(ArraySegment<byte> buffer, WebSocketMessageType messageType, bool endOfMessage, CancellationToken cancellationToken)
        {
            // Let the 5 initial snapshot frames pass, then stall indefinitely on the first broadcast frame.
            var n = Interlocked.Increment(ref _sendCount);
            if (n <= 5)
            {
                return;
            }

            _firstBroadcastSendEntered.TrySetResult();
            using var reg = cancellationToken.Register(() => _abortTcs.TrySetResult());
            await _abortTcs.Task.ConfigureAwait(false);
            cancellationToken.ThrowIfCancellationRequested();
            throw new WebSocketException("aborted");
        }
    }

    [Test]
    public async Task ThingProviderStalledSessionDetachesOnQueueOverflowWithoutBlockingHealthySiblingOrCallerCancellation()
    {
        var hostRef = StateRef.Of<HostTelemetry>("ygg.hol", "host:main");
        var surface = Ui.Surface("ygg.hol", "card", 1, "HoL", ui => ui.Col(c => c.Text(hostRef.Bind(x => x.StatusLabel))));
        var provider = new ThingProvider("ygg.hol", "HoL")
            .AddSurface(surface)
            .RegisterStateSchema<HostTelemetry>();

        var foreignComp = Ui.Composition("other.pub", "badge", 1, Array.Empty<ParamDecl>(), ui => ui.Col(c => c.Text("x")));
        Assert.Throws<ArgumentException>(() => provider.AddComposition(foreignComp));

        var port = AllocateLoopbackPort();
        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(15));
        var serverTask = provider.ServeAsync($"http://127.0.0.1:{port}/ws/", cts.Token);

        using var healthyClient = new ClientWebSocket();
        await healthyClient.ConnectAsync(new Uri($"ws://127.0.0.1:{port}/ws/"), cts.Token);
        // manifest catalog + host catalog + surface contract + manifest state + mount surface = 5 initial frames
        for (var i = 0; i < 5; i++)
        {
            await ReceiveBinaryAsync(healthyClient, cts.Token);
        }

        using var stalledWs = new StalledSendWebSocket();
        var stalledServeTask = provider.ServeAsync(stalledWs, cts.Token);

        // Trigger the first broadcast so stalledWs blocks inside SendAsync (outside _broadcastLock!).
        Assert.That(
            await provider.EmitAsync(hostRef, new HostTelemetry { CpuPct = 1, StatusLabel = "stall-trigger" }, cts.Token),
            Is.True);
        await stalledWs.FirstBroadcastSendEntered.WaitAsync(cts.Token);
        var firstHealthy = (AdmitStateWsFrame)ThingWsFrame.Decode(await ReceiveBinaryAsync(healthyClient, cts.Token));
        Assert.That(firstHealthy.RecordKey, Is.EqualTo("host:main"));

        // Burst 260 updates (exceeds OutboundQueueCapacity = 256) in chunks of 64, draining healthyClient
        // between chunks so healthyClient's server queue stays <= 64 regardless of CPU/ThreadPool load,
        // while stalledWs remains blocked on frame 1 and overflows past 256.
        AdmitStateWsFrame? lastFrame = null;
        var sw = System.Diagnostics.Stopwatch.StartNew();
        for (var chunkStart = 2; chunkStart <= 261; chunkStart += 64)
        {
            var chunkEnd = Math.Min(261, chunkStart + 63);
            var chunkCount = chunkEnd - chunkStart + 1;
            for (var i = chunkStart; i <= chunkEnd; i++)
            {
                Assert.That(
                    await provider.EmitAsync(hostRef, new HostTelemetry { CpuPct = i, StatusLabel = $"tick-{i}" }, cts.Token),
                    Is.True);
            }

            for (var r = 0; r < chunkCount; r++)
            {
                lastFrame = (AdmitStateWsFrame)ThingWsFrame.Decode(await ReceiveBinaryAsync(healthyClient, cts.Token));
            }
        }
        sw.Stop();
        Assert.That(sw.ElapsedMilliseconds, Is.LessThan(2000), "EmitAsync must not head-of-line block on stalled session");

        await stalledServeTask;
        Assert.That(stalledWs.WasAborted, Is.True, "stalled full-queue session must be detached and aborted");

        var lastDecoded = (HostTelemetry)CultDocumentMessagePackSerialization.DeserializeUntyped(
            typeof(HostTelemetry), lastFrame!.Payload.ToArray(), CultDocumentRegistry.ForTypes(new[] { typeof(HostTelemetry) }));
        Assert.That(lastDecoded.StatusLabel, Is.EqualTo("tick-261"));

        // Cancelling an unrelated EmitAsync caller token must NOT abort healthyClient!
        using var cancelledCallerCts = new CancellationTokenSource();
        cancelledCallerCts.Cancel();
        Assert.ThrowsAsync<TaskCanceledException>(async () =>
            await provider.EmitAsync(hostRef, new HostTelemetry { CpuPct = 999, StatusLabel = "cancelled" }, cancelledCallerCts.Token));

        Assert.That(
            await provider.EmitAsync(hostRef, new HostTelemetry { CpuPct = 300, StatusLabel = "still-alive" }, cts.Token),
            Is.True);
        var aliveFrame = (AdmitStateWsFrame)ThingWsFrame.Decode(await ReceiveBinaryAsync(healthyClient, cts.Token));
        var aliveDecoded = (HostTelemetry)CultDocumentMessagePackSerialization.DeserializeUntyped(
            typeof(HostTelemetry), aliveFrame.Payload.ToArray(), CultDocumentRegistry.ForTypes(new[] { typeof(HostTelemetry) }));
        Assert.That(aliveDecoded.StatusLabel, Is.EqualTo("still-alive"));

        await healthyClient.CloseAsync(WebSocketCloseStatus.NormalClosure, "done", cts.Token);
        cts.Cancel();
        await serverTask;
    }

    private sealed class PolicyCloseTrackingWebSocket : WebSocket
    {
        private readonly Queue<byte[]> _inboundFrames = new();
        private readonly SemaphoreSlim _inboundSignal = new(0);
        private readonly TaskCompletionSource _sendGateEntered = new(TaskCreationOptions.RunContinuationsAsynchronously);
        private readonly TaskCompletionSource _sendGate = new(TaskCreationOptions.RunContinuationsAsynchronously);
        private readonly TaskCompletionSource _abortTcs = new(TaskCreationOptions.RunContinuationsAsynchronously);
        private readonly List<byte[]> _sentFrames = new();
        private readonly int _slowSendDelayMs;
        private readonly bool _throwOnCloseOutput;
        private readonly bool _stallOnCloseOutput;
        private int _sendCount;
        private WebSocketState _state = WebSocketState.Open;

        public PolicyCloseTrackingWebSocket(
            int slowSendDelayMs = 0,
            bool throwOnCloseOutput = false,
            bool stallOnCloseOutput = false)
        {
            _slowSendDelayMs = slowSendDelayMs;
            _throwOnCloseOutput = throwOnCloseOutput;
            _stallOnCloseOutput = stallOnCloseOutput;
        }

        public Task SendGateEntered => _sendGateEntered.Task;
        public WebSocketCloseStatus? ClosedStatus { get; private set; }
        public string? ClosedReason { get; private set; }
        public bool WasAborted { get; private set; }
        public IReadOnlyList<byte[]> SentFrames => _sentFrames;

        public override WebSocketCloseStatus? CloseStatus => ClosedStatus;
        public override string? CloseStatusDescription => ClosedReason;
        public override WebSocketState State => _state;
        public override string? SubProtocol => null;

        public void PushInbound(byte[] frame)
        {
            lock (_inboundFrames)
            {
                _inboundFrames.Enqueue(frame);
            }
            _inboundSignal.Release();
        }

        public void ReleaseSendGate() => _sendGate.TrySetResult();

        public override void Abort()
        {
            WasAborted = true;
            _state = WebSocketState.Aborted;
            _abortTcs.TrySetResult();
            _sendGate.TrySetResult();
        }

        public override Task CloseAsync(WebSocketCloseStatus closeStatus, string? statusDescription, CancellationToken cancellationToken)
        {
            ClosedStatus = closeStatus;
            ClosedReason = statusDescription;
            _state = WebSocketState.Closed;
            _abortTcs.TrySetResult();
            return Task.CompletedTask;
        }

        public override async Task CloseOutputAsync(WebSocketCloseStatus closeStatus, string? statusDescription, CancellationToken cancellationToken)
        {
            if (_throwOnCloseOutput)
            {
                throw new WebSocketException("simulated CloseOutputAsync failure");
            }

            if (_stallOnCloseOutput)
            {
                await Task.Delay(Timeout.Infinite, cancellationToken).ConfigureAwait(false);
            }

            ClosedStatus = closeStatus;
            ClosedReason = statusDescription;
            _state = WebSocketState.CloseSent;
        }

        public override void Dispose() => Abort();

        public override async Task<WebSocketReceiveResult> ReceiveAsync(ArraySegment<byte> buffer, CancellationToken cancellationToken)
        {
            using var reg = cancellationToken.Register(() => _abortTcs.TrySetResult());
            var waitInbound = _inboundSignal.WaitAsync(cancellationToken);
            var completed = await Task.WhenAny(waitInbound, _abortTcs.Task).ConfigureAwait(false);
            if (completed == _abortTcs.Task)
            {
                throw new WebSocketException("aborted");
            }

            byte[] next;
            lock (_inboundFrames)
            {
                next = _inboundFrames.Dequeue();
            }

            next.CopyTo(buffer.Array!, buffer.Offset);
            return new WebSocketReceiveResult(next.Length, WebSocketMessageType.Binary, true);
        }

        public override async Task SendAsync(ArraySegment<byte> buffer, WebSocketMessageType messageType, bool endOfMessage, CancellationToken cancellationToken)
        {
            // Let the 6 initial snapshot frames pass, then stall or delay on broadcast frames.
            var n = Interlocked.Increment(ref _sendCount);
            if (n > 6)
            {
                _sendGateEntered.TrySetResult();
                if (_slowSendDelayMs > 0)
                {
                    await Task.Delay(_slowSendDelayMs, cancellationToken).ConfigureAwait(false);
                }
                else
                {
                    await _sendGate.Task.ConfigureAwait(false);
                }
            }

            lock (_sentFrames)
            {
                _sentFrames.Add(buffer.AsSpan().ToArray());
            }
        }
    }

    [Test]
    public async Task ThingProviderWidgetModeOmitsMountSurfaceAndRejectsManifestStateAndIsolatesCommandReplies()
    {
        var hostRef = StateRef.Of<HostTelemetry>("ygg.h7a", "host:main");
        var blobRef = StateRef.Of<BigBlobTelemetry>("ygg.h7a", "blob:main", "ygg.h7a.blob.v1");
        var surface = Ui.Surface("ygg.h7a", "main", 1, "Main", ui =>
        {
            ui.Command("ping");
            ui.Col(c => c.Text(hostRef.Bind(x => x.StatusLabel)));
        });

        var cmdProcessed = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var provider = new ThingProvider("ygg.h7a", "H7a")
            .AddSurface(surface)
            .AddCard(surface, WidgetSpan.S1X1)
            .AddState(hostRef, new HostTelemetry { StatusLabel = "ready" })
            .OnCommand(inv =>
            {
                cmdProcessed.TrySetResult();
                return CommandResult.Completed(inv, 1, surface.Version, false, null);
            });

        // 1. WidgetManifest.SchemaName is rejected in RegisterStateSchema, AddState, EmitAsync, and RemoveStateAsync.
        Assert.Throws<ArgumentException>(() => provider.RegisterStateSchema<HostTelemetry>(WidgetManifest.SchemaName));
        var manifestStateRef = StateRef.Of<HostTelemetry>("ygg.h7a", "thing:widgets", WidgetManifest.SchemaName);
        Assert.Throws<ArgumentException>(() => provider.AddState(manifestStateRef, new HostTelemetry()));
        Assert.ThrowsAsync<ArgumentException>(async () =>
            await provider.EmitAsync(manifestStateRef, new HostTelemetry()));
        Assert.ThrowsAsync<ArgumentException>(async () =>
            await provider.RemoveStateAsync(WidgetManifest.SchemaName, "thing:widgets"));

        var port = AllocateLoopbackPort();
        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(15));
        var serverTask = provider.ServeAsync($"http://127.0.0.1:{port}/ws/", cts.Token);

        // 2. /ws?mode=widgets omits 0x05 MountSurface while /ws/ emits it.
        using var widClient = new ClientWebSocket();
        await widClient.ConnectAsync(new Uri($"ws://127.0.0.1:{port}/ws/?mode=widgets"), cts.Token);
        var widFrames = new List<ThingWsFrame>();
        for (var i = 0; i < 5; i++)
        {
            widFrames.Add(ThingWsFrame.Decode(await ReceiveBinaryAsync(widClient, cts.Token)));
        }
        Assert.That(widFrames.OfType<MountSurfaceWsFrame>().Any(), Is.False);
        Assert.That(widFrames.OfType<AdmitStateWsFrame>().Any(s => s.RecordKey == WidgetManifest.CanonicalRecordKey), Is.True);
        await widClient.CloseAsync(WebSocketCloseStatus.NormalClosure, "done", cts.Token);

        // 3. Command reply isolation + priority ahead of queued telemetry without tripping 256-frame overflow.
        using var replyWs = new PolicyCloseTrackingWebSocket();
        var replySessionTask = provider.ServeAsync(replyWs, cts.Token);
        // Trigger SendAsync #7 so SendLoopAsync stalls on _sendGate while ReceiveLoopAsync is live.
        Assert.That(
            await provider.EmitAsync(hostRef, new HostTelemetry { CpuPct = 1, StatusLabel = "stall" }, cts.Token),
            Is.True);
        await replyWs.SendGateEntered.WaitAsync(cts.Token);

        // Fill outbound queue with 255 telemetry frames (just under 256 cap).
        for (var i = 0; i < 255; i++)
        {
            Assert.That(
                await provider.EmitAsync(hostRef, new HostTelemetry { CpuPct = i + 2, StatusLabel = $"t-{i}" }, cts.Token),
                Is.True);
        }

        var invReg = CultDocumentRegistry.ForTypes(new[] { typeof(CommandInvocation), typeof(CommandResult) });
        var inv = new CommandInvocation(
            "inv-priority-1", surface.RecordKey, surface.Version, "ping",
            new RecordPayload(ThingKeys.EmptyPayloadSchema, new byte[] { 0x90 }),
            ImmutableArray<CapturedInput>.Empty, "c", "2026-12-31T19:30:00Z", null, "btn", ImmutableArray<string>.Empty);
        var wireInv = ThingWsFrame.Encode(new CommandInvocationWsFrame(
            "ygg.h7a",
            CultDocumentMessagePackSerialization.SerializeUntyped(inv, typeof(CommandInvocation), invReg)));
        replyWs.PushInbound(wireInv);
        await cmdProcessed.Task.WaitAsync(cts.Token);
        // Allow ReceiveLoopAsync to enqueue the reply before releasing the send gate.
        await Task.Delay(30, cts.Token);
        replyWs.ReleaseSendGate();
        await Task.Delay(150, cts.Token);

        Assert.That(replyWs.WasAborted, Is.False, "command reply must not trip 256-frame telemetry overflow");
        var decodedSent = replyWs.SentFrames.Select(ThingWsFrame.Decode).ToList();
        var replyIdx = decodedSent.FindIndex(f => f is AdmitContractWsFrame ac && ac.SchemaName == CommandResult.SchemaName);
        Assert.That(replyIdx, Is.EqualTo(262), "CommandResult reply must preserve strict FIFO causal order after the 255 earlier telemetry frames");

        // 4. Byte-bounded 16 MiB cap closes slow consumer with 1008 PolicyViolation ("Slow consumer") without Abort/RST.
        using var byteCapWs = new PolicyCloseTrackingWebSocket(slowSendDelayMs: 60);
        var byteCapTask = provider.ServeAsync(byteCapWs, cts.Token);
        // Trigger SendAsync #7 (60ms slow send) before bursting 20 MiB (> 16 MiB cap).
        Assert.That(
            await provider.EmitAsync(blobRef, new BigBlobTelemetry { Data = new byte[] { 1 } }, cts.Token),
            Is.True);
        await byteCapWs.SendGateEntered.WaitAsync(cts.Token);
        for (var i = 0; i < 4; i++)
        {
            var payload = new byte[5 * 1024 * 1024];
            payload[0] = (byte)(i + 2);
            await provider.EmitAsync(blobRef, new BigBlobTelemetry { Data = payload }, cts.Token);
        }
        await byteCapTask;
        Assert.That(byteCapWs.ClosedStatus, Is.EqualTo(WebSocketCloseStatus.PolicyViolation));
        Assert.That(byteCapWs.ClosedReason, Is.EqualTo("Slow consumer"));
        Assert.That(byteCapWs.WasAborted, Is.False, "clean CloseOutputAsync must NOT immediately Abort() with TCP RST");

        // 5. Live ClientWebSocket slow consumer receives 1008 PolicyViolation ("Slow consumer") over HttpListener.
        using var liveSlowClient = new ClientWebSocket();
        await liveSlowClient.ConnectAsync(new Uri($"ws://127.0.0.1:{port}/ws/"), cts.Token);
        for (var i = 0; i < 6; i++)
        {
            await ReceiveBinaryAsync(liveSlowClient, cts.Token);
        }
        for (var i = 0; i < 4; i++)
        {
            var payload = new byte[5 * 1024 * 1024];
            payload[0] = (byte)(i + 10);
            await provider.EmitAsync(blobRef, new BigBlobTelemetry { Data = payload }, cts.Token);
        }
        var slowCloseBuf = new byte[64 * 1024];
        WebSocketReceiveResult? slowCloseRes = null;
        for (var i = 0; i < 16; i++)
        {
            WebSocketReceiveResult res;
            do
            {
                res = await liveSlowClient.ReceiveAsync(new ArraySegment<byte>(slowCloseBuf), cts.Token);
            }
            while (!res.EndOfMessage && res.MessageType != WebSocketMessageType.Close);

            if (res.MessageType == WebSocketMessageType.Close)
            {
                slowCloseRes = res;
                break;
            }
        }
        Assert.That(slowCloseRes, Is.Not.Null);
        Assert.That(slowCloseRes!.CloseStatus, Is.EqualTo(WebSocketCloseStatus.PolicyViolation));
        Assert.That(slowCloseRes.CloseStatusDescription, Is.EqualTo("Slow consumer"));

        // 6. _replyQueue cap (MaxReplyQueueCapacity = 64) closes stalled session with 1008 PolicyViolation.
        using var replyCapWs = new PolicyCloseTrackingWebSocket(slowSendDelayMs: 60);
        var replyCapTask = provider.ServeAsync(replyCapWs, cts.Token);
        Assert.That(
            await provider.EmitAsync(hostRef, new HostTelemetry { CpuPct = 777, StatusLabel = "stall-reply" }, cts.Token),
            Is.True);
        await replyCapWs.SendGateEntered.WaitAsync(cts.Token);
        for (var i = 0; i < 65; i++)
        {
            replyCapWs.PushInbound(wireInv);
        }
        await replyCapTask;
        Assert.That(replyCapWs.ClosedStatus, Is.EqualTo(WebSocketCloseStatus.PolicyViolation));
        Assert.That(replyCapWs.ClosedReason, Is.EqualTo("Slow consumer"));
        Assert.That(replyCapWs.WasAborted, Is.False);

        replyWs.Abort();
        await replySessionTask;
        cts.Cancel();
        await serverTask;
    }

    [Test]
    public async Task ThingProviderSlowConsumerCloseOutputFailureOrTimeoutAbortsSessionCleanly()
    {
        var hostRef = StateRef.Of<HostTelemetry>("ygg.abort", "host:main");
        var blobRef = StateRef.Of<BigBlobTelemetry>("ygg.abort", "blob:main", "ygg.abort.blob.v1");
        var surface = Ui.Surface("ygg.abort", "main", 1, "Main", ui => ui.Col(c => c.Text(hostRef.Bind(x => x.StatusLabel))));
        var provider = new ThingProvider("ygg.abort", "Abort")
            .AddSurface(surface)
            .AddState(hostRef, new HostTelemetry { StatusLabel = "ready" });

        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(15));

        // 1. CloseOutputAsync throws WebSocketException during slow-consumer eviction -> must Abort() and exit.
        using var throwCloseWs = new PolicyCloseTrackingWebSocket(slowSendDelayMs: 60, throwOnCloseOutput: true);
        var throwTask = provider.ServeAsync(throwCloseWs, cts.Token);
        Assert.That(
            await provider.EmitAsync(blobRef, new BigBlobTelemetry { Data = new byte[] { 1 } }, cts.Token),
            Is.True);
        await throwCloseWs.SendGateEntered.WaitAsync(cts.Token);
        for (var i = 0; i < 4; i++)
        {
            var payload = new byte[5 * 1024 * 1024];
            payload[0] = (byte)(i + 2);
            await provider.EmitAsync(blobRef, new BigBlobTelemetry { Data = payload }, cts.Token);
        }
        await throwTask.WaitAsync(TimeSpan.FromSeconds(3), cts.Token);
        Assert.That(throwCloseWs.WasAborted, Is.True, "CloseOutputAsync exception must fall back to ws.Abort()");

        // 2. CloseOutputAsync stalls past SlowConsumerCloseTimeoutMs -> must time out, Abort(), and exit cleanly.
        using var stallCloseWs = new PolicyCloseTrackingWebSocket(slowSendDelayMs: 60, stallOnCloseOutput: true);
        var stallTask = provider.ServeAsync(stallCloseWs, cts.Token);
        Assert.That(
            await provider.EmitAsync(blobRef, new BigBlobTelemetry { Data = new byte[] { 99 } }, cts.Token),
            Is.True);
        await stallCloseWs.SendGateEntered.WaitAsync(cts.Token);
        for (var i = 0; i < 4; i++)
        {
            var payload = new byte[5 * 1024 * 1024];
            payload[0] = (byte)(i + 20);
            await provider.EmitAsync(blobRef, new BigBlobTelemetry { Data = payload }, cts.Token);
        }
        await stallTask.WaitAsync(TimeSpan.FromSeconds(3), cts.Token);
        Assert.That(stallCloseWs.WasAborted, Is.True, "stalled CloseOutputAsync timeout must fall back to ws.Abort()");
    }

    [Test]
    public async Task ThingProviderCausalOrderingEmitsAdmitStateBeforeCommandResult()
    {
        var hostRef = StateRef.Of<HostTelemetry>("ygg.causal", "host:main");
        var surface = Ui.Surface("ygg.causal", "main", 1, "Causal", ui =>
        {
            ui.Command("update");
            ui.Col(c => c.Text(hostRef.Bind(x => x.StatusLabel)));
        });

        ThingProvider? provider = null;
        provider = new ThingProvider("ygg.causal", "Causal")
            .AddSurface(surface)
            .AddState(hostRef, new HostTelemetry { CpuPct = 10, StatusLabel = "initial" })
            .OnCommand(async (inv, ct) =>
            {
                await provider!.EmitAsync(
                    hostRef,
                    new HostTelemetry { CpuPct = 95, StatusLabel = "committed" },
                    ct);
                return CommandResult.Completed(inv, 1, surface.Version, clearDrafts: true, effect: null);
            });

        var port = AllocateLoopbackPort();
        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(15));
        var serverTask = provider.ServeAsync($"http://127.0.0.1:{port}/ws/", cts.Token);

        using var client = new ClientWebSocket();
        await client.ConnectAsync(new Uri($"ws://127.0.0.1:{port}/ws/"), cts.Token);
        // Initial burst: 0x01 manifest catalog + 0x01 host catalog + 0x02 surface + 0x03 manifest + 0x03 host + 0x05 MountSurface = 6 frames
        for (var i = 0; i < 6; i++)
        {
            await ReceiveBinaryAsync(client, cts.Token);
        }

        var invReg = CultDocumentRegistry.ForTypes(new[] { typeof(CommandInvocation), typeof(CommandResult) });
        var inv = new CommandInvocation(
            "inv-causal-1", surface.RecordKey, surface.Version, "update",
            new RecordPayload(ThingKeys.EmptyPayloadSchema, new byte[] { 0x90 }),
            ImmutableArray<CapturedInput>.Empty, "c", "2026-12-31T19:30:00Z", null, "btn", ImmutableArray<string>.Empty);
        var wireInv = ThingWsFrame.Encode(new CommandInvocationWsFrame(
            "ygg.causal",
            CultDocumentMessagePackSerialization.SerializeUntyped(inv, typeof(CommandInvocation), invReg)));
        await client.SendAsync(new ArraySegment<byte>(wireInv), WebSocketMessageType.Binary, true, cts.Token);

        // 0x03 AdmitState emitted inside OnCommand MUST arrive BEFORE CommandResult (0x02 AdmitContract).
        var first = ThingWsFrame.Decode(await ReceiveBinaryAsync(client, cts.Token));
        Assert.That(first, Is.InstanceOf<AdmitStateWsFrame>(), "0x03 AdmitState must arrive before CommandResult");
        var stateFrame = (AdmitStateWsFrame)first;
        var decodedState = (HostTelemetry)CultDocumentMessagePackSerialization.DeserializeUntyped(
            typeof(HostTelemetry),
            stateFrame.Payload.ToArray(),
            CultDocumentRegistry.ForTypes(new[] { typeof(HostTelemetry) }));
        Assert.That(decodedState.StatusLabel, Is.EqualTo("committed"));

        var second = ThingWsFrame.Decode(await ReceiveBinaryAsync(client, cts.Token));
        Assert.That(second, Is.InstanceOf<AdmitContractWsFrame>());
        var replyFrame = (AdmitContractWsFrame)second;
        Assert.That(replyFrame.SchemaName, Is.EqualTo(CommandResult.SchemaName));

        await client.CloseAsync(WebSocketCloseStatus.NormalClosure, "done", cts.Token);
        cts.Cancel();
        await serverTask;
    }

    [Test]
    public void H8dRichTextSpansCrossLanguageParityAndRoundTrip()
    {
        var host = StateRef.Of<HostTelemetry>("ygg.dash", "host:main");
        var surface = Ui.Surface("ygg.dash", "h8d_parity", 1, "H8d Parity", ui =>
        {
            ui.Col(c =>
            {
                c.RichText(
                    new[]
                    {
                        TextSpan.Of("HP: ", styleToken: "body.muted", bold: false, italic: false, underline: false),
                        TextSpan.Of("100", color: new Rgba(255, 165, 0, 255), bold: true, underline: true),
                        TextSpan.Of(" / ", italic: true),
                        TextSpan.Bind(host.Bind(x => x.StatusLabel), styleToken: "body.accent", color: host.Bind(x => x.BarHex)),
                    },
                    wrap: true,
                    maxLines: 3,
                    ellipsis: true);
            });
        });

        var registry = CultDocumentRegistry.ForTypes(new[] { typeof(SurfaceDocument) });
        var bytes = surface.EncodePayload();
        var decoded = (SurfaceDocument)CultDocumentMessagePackSerialization.DeserializeUntyped(
            typeof(SurfaceDocument), bytes, registry);
        Assert.That(decoded, Is.EqualTo(surface.Document));

        var hex = Convert.ToHexString(bytes).ToLowerInvariant();
        const string expectedH8dParityHex =
            "98a87967672e64617368aa6838645f70617269747901aa483864205061726974799200989da26e30920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0dc001a92009092019092009092920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920390920390929203909203909292039092039092009094c0c0c0c0920090920490920090920090920190cb0000000000000000cb3ff00000000000009203909090920090920390920390010194c0c094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c09200909192019b9da26e31920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920091a0a4626f6479c303c29090c0c39496920091a448503a20aa626f64792e6d75746564c0c2c2c296920091a3313030c0920194ccffcca500ccffc3c0c396920091a3202f20c0c0c0c3c096920194920093a87967672e64617368ab7967672e686f73742e7631a9686f73743a6d61696e9191920091ab5374617475734c6162656cc0c0ab626f64792e616363656e74920294920093a87967672e64617368ab7967672e686f73742e7631a9686f73743a6d61696e9191920091a6426172486578c0c0c0c0c0c0c0c09090c0";
        Assert.That(hex, Is.EqualTo(expectedH8dParityHex));
    }

    [Test]
    public async Task ThingProviderUpdateSurfaceAndWidgetModeServeAsyncWorkAcrossLiveAndSubsequentClients()
    {
        var surfaceV1 = Ui.Surface("ygg.upd", "main", 1, "Surface V1", ui => ui.Col(c => c.Text("v1")));
        var surfaceV2 = Ui.Surface("ygg.upd", "main", 2, "Surface V2", ui => ui.Col(c => c.Text("v2")));
        var foreignSurface = Ui.Surface("other.provider", "main", 1, "Foreign", ui => ui.Col(c => c.Text("x")));

        var provider = new ThingProvider("ygg.upd", "Upd")
            .AddSurface(surfaceV1);

        Assert.ThrowsAsync<ArgumentException>(async () =>
            await provider.UpdateSurfaceAsync(foreignSurface.Document));

        // Direct ServeAsync(ws, widgetMode: true, ct) omits MountSurface.
        using var widWs = new PolicyCloseTrackingWebSocket();
        using var widCts = new CancellationTokenSource(TimeSpan.FromSeconds(5));
        var widTask = provider.ServeAsync(widWs, widgetMode: true, widCts.Token);
        await Task.Delay(50, widCts.Token);
        var widFrames = widWs.SentFrames.Select(ThingWsFrame.Decode).ToList();
        Assert.That(widFrames.OfType<MountSurfaceWsFrame>().Any(), Is.False);
        widWs.Abort();
        await widTask;

        var port = AllocateLoopbackPort();
        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(15));
        var serverTask = provider.ServeAsync($"http://127.0.0.1:{port}/ws/", cts.Token);

        using var liveClient = new ClientWebSocket();
        await liveClient.ConnectAsync(new Uri($"ws://127.0.0.1:{port}/ws/"), cts.Token);
        // 0x01 manifest catalog + 0x02 surfaceV1 + 0x03 manifest state + 0x05 MountSurface = 4 frames
        for (var i = 0; i < 4; i++)
        {
            await ReceiveBinaryAsync(liveClient, cts.Token);
        }

        var surfaceRegistry = CultDocumentRegistry.ForTypes(new[] { typeof(SurfaceDocument) });

        // UpdateSurfaceAsync broadcasts 0x02 AdmitContract to connected liveClient.
        await provider.UpdateSurfaceAsync(surfaceV2.Document, cts.Token);
        var liveUpdate = ThingWsFrame.Decode(await ReceiveBinaryAsync(liveClient, cts.Token));
        Assert.That(liveUpdate, Is.InstanceOf<AdmitContractWsFrame>());
        var admitUpdate = (AdmitContractWsFrame)liveUpdate;
        Assert.That(admitUpdate.SchemaName, Is.EqualTo(SurfaceDocument.SchemaName));
        Assert.That(admitUpdate.RecordKey, Is.EqualTo(surfaceV2.RecordKey));
        var decodedLive = (SurfaceDocument)CultDocumentMessagePackSerialization.DeserializeUntyped(
            typeof(SurfaceDocument), admitUpdate.Payload.ToArray(), surfaceRegistry);
        Assert.That(decodedLive, Is.EqualTo(surfaceV2.Document));

        // Subsequent client receives updated surfaceV2 in its initial snapshot!
        using var secondClient = new ClientWebSocket();
        await secondClient.ConnectAsync(new Uri($"ws://127.0.0.1:{port}/ws/"), cts.Token);
        var snapFrames = new List<ThingWsFrame>();
        for (var i = 0; i < 4; i++)
        {
            snapFrames.Add(ThingWsFrame.Decode(await ReceiveBinaryAsync(secondClient, cts.Token)));
        }
        var snapSurfaceFrame = snapFrames.OfType<AdmitContractWsFrame>()
            .Single(f => f.SchemaName == SurfaceDocument.SchemaName && f.RecordKey == surfaceV2.RecordKey);
        var decodedSnap = (SurfaceDocument)CultDocumentMessagePackSerialization.DeserializeUntyped(
            typeof(SurfaceDocument), snapSurfaceFrame.Payload.ToArray(), surfaceRegistry);
        Assert.That(decodedSnap, Is.EqualTo(surfaceV2.Document));

        await liveClient.CloseAsync(WebSocketCloseStatus.NormalClosure, "done", cts.Token);
        await secondClient.CloseAsync(WebSocketCloseStatus.NormalClosure, "done", cts.Token);
        cts.Cancel();
        await serverTask;
    }

    [Test]
    public async Task ThingProviderNonBlockingAcceptAndIdleTelemetryViewerSurviveKeepAlivePings()
    {
        var hostRef = StateRef.Of<HostTelemetry>("ygg.ka", "host:main");
        var surface = Ui.Surface("ygg.ka", "main", 1, "KA", ui => ui.Col(c => c.Text(hostRef.Bind(x => x.StatusLabel))));
        var provider = new ThingProvider("ygg.ka", "KA")
            .AddSurface(surface)
            .AddState(hostRef, new HostTelemetry { CpuPct = 10, StatusLabel = "init" });

        Assert.Throws<ArgumentOutOfRangeException>(() => provider.KeepAliveIntervalMs = 0);
        provider.KeepAliveIntervalMs = 50;
        provider.MaxClients = 2;

        var port = AllocateLoopbackPort();
        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(15));
        var serverTask = provider.ServeAsync($"http://127.0.0.1:{port}/ws/", cts.Token);

        // (a) Stalled raw TCP connection sending partial HTTP upgrade headers does NOT block
        //     healthy clients from upgrading immediately on separate slots.
        using var stalledTcp = new TcpClient(AddressFamily.InterNetwork);
        await stalledTcp.ConnectAsync(IPAddress.Loopback, port);
        var partialReq = System.Text.Encoding.ASCII.GetBytes("GET /ws/ HTTP/1.1\r\nHost: 127.0.0.1\r\n");
        await stalledTcp.GetStream().WriteAsync(partialReq, 0, partialReq.Length, cts.Token);

        using var idleViewer = new ClientWebSocket();
        await idleViewer.ConnectAsync(new Uri($"ws://127.0.0.1:{port}/ws/"), cts.Token);
        // 0x01 manifest catalog + 0x01 host catalog + 0x02 surface + 0x03 manifest + 0x03 host + 0x05 MountSurface = 6 frames
        for (var i = 0; i < 6; i++)
        {
            await ReceiveBinaryAsync(idleViewer, cts.Token);
        }

        // Second healthy client also connects immediately while stalledTcp holds partial headers open.
        using var secondClient = new ClientWebSocket();
        await secondClient.ConnectAsync(new Uri($"ws://127.0.0.1:{port}/ws/"), cts.Token);
        for (var i = 0; i < 6; i++)
        {
            await ReceiveBinaryAsync(secondClient, cts.Token);
        }

        // (b) Healthy idle viewer actively receiving 0x03 AdmitState telemetry (sending ZERO 0x10 commands)
        //     survives cleanly past 4 * KeepAliveIntervalMs (250ms > 4 * 50ms) without being aborted!
        for (var tick = 1; tick <= 3; tick++)
        {
            await Task.Delay(85, cts.Token);
            Assert.That(idleViewer.State, Is.EqualTo(WebSocketState.Open));
            Assert.That(
                await provider.EmitAsync(
                    hostRef,
                    new HostTelemetry { CpuPct = tick * 10, StatusLabel = $"tick-{tick}" },
                    cts.Token),
                Is.True);

            var frame1 = (AdmitStateWsFrame)ThingWsFrame.Decode(await ReceiveBinaryAsync(idleViewer, cts.Token));
            var frame2 = (AdmitStateWsFrame)ThingWsFrame.Decode(await ReceiveBinaryAsync(secondClient, cts.Token));
            Assert.That(frame1.RecordKey, Is.EqualTo("host:main"));
            Assert.That(frame2.RecordKey, Is.EqualTo("host:main"));
        }

        Assert.That(idleViewer.State, Is.EqualTo(WebSocketState.Open));
        await idleViewer.CloseAsync(WebSocketCloseStatus.NormalClosure, "done", cts.Token);
        await secondClient.CloseAsync(WebSocketCloseStatus.NormalClosure, "done", cts.Token);
        cts.Cancel();
        await serverTask;
    }

    [Test]
    public async Task ThingProviderH11aRemoveStateGuardsAndManifestStartupValidation()
    {
        var hostRef = StateRef.Of<HostTelemetry>("ygg.h11a", "host:main");
        var surfaceA = Ui.Surface("ygg.h11a", "carda", 1, "Card A", ui => ui.Col(c => c.Text(hostRef.Bind(x => x.StatusLabel))));
        var surfaceB = Ui.Surface("ygg.h11a", "cardb", 1, "Card B", ui => ui.Col(c => c.Text("B")));

        var provider = new ThingProvider("ygg.h11a", "H11a")
            .AddSurface(surfaceA)
            .AddCard(surfaceA, WidgetSpan.S1X1)
            .AddState(hostRef, new HostTelemetry { StatusLabel = "present" });

        // 1. RemoveStateAsync rejects ALL 5 Thing contract schemas in addition to WidgetManifest.
        foreach (var reserved in new[]
        {
            WidgetManifest.SchemaName,
            SurfaceDocument.SchemaName,
            CompositionDocument.SchemaName,
            AssetCatalog.SchemaName,
            CommandInvocation.SchemaName,
            CommandResult.SchemaName,
        })
        {
            Assert.ThrowsAsync<ArgumentException>(async () =>
                await provider.RemoveStateAsync(reserved, "any:key"));
        }

        // 2. RemoveStateAsync returns false without broadcasting 0x04 when absent, and true + broadcasts when present.
        using var ws = new PolicyCloseTrackingWebSocket(slowSendDelayMs: 1);
        using var wsCts = new CancellationTokenSource(TimeSpan.FromSeconds(5));
        var serveTask = provider.ServeAsync(ws, wsCts.Token);
        await Task.Delay(50, wsCts.Token);
        var beforeAbsent = ws.SentFrames.Count;

        Assert.That(await provider.RemoveStateAsync(hostRef.SchemaName, "host:missing", wsCts.Token), Is.False);
        await Task.Delay(30, wsCts.Token);
        Assert.That(ws.SentFrames.Count, Is.EqualTo(beforeAbsent), "absent RemoveStateAsync must not broadcast 0x04");

        Assert.That(await provider.RemoveStateAsync(hostRef.SchemaName, "host:main", wsCts.Token), Is.True);
        await Task.Delay(40, wsCts.Token);
        Assert.That(ws.SentFrames.Count, Is.EqualTo(beforeAbsent + 1));
        var removedFrame = ThingWsFrame.Decode(ws.SentFrames[beforeAbsent]);
        Assert.That(removedFrame, Is.InstanceOf<RemoveRecordWsFrame>());
        Assert.That(((RemoveRecordWsFrame)removedFrame).RecordKey, Is.EqualTo("host:main"));

        // Second removal of the same key returns false without broadcasting again.
        Assert.That(await provider.RemoveStateAsync(hostRef.SchemaName, "host:main", wsCts.Token), Is.False);
        await Task.Delay(30, wsCts.Token);
        Assert.That(ws.SentFrames.Count, Is.EqualTo(beforeAbsent + 1));

        ws.Abort();
        await serveTask;

        // 3. Startup manifest validation rejects duplicate widget IDs, duplicate surface keys,
        //    widget/modal surface-key overlap, and whitespace display names.
        var dupIdProvider = new ThingProvider("ygg.h11a", "DupId")
            .AddCard(surfaceA, WidgetSpan.S1X1, id: "same")
            .AddCard(surfaceB, WidgetSpan.S1X1, id: "same");
        Assert.ThrowsAsync<InvalidOperationException>(async () =>
            await dupIdProvider.ServeAsync("http://127.0.0.1:0/ws/"));
        using var dummyWs1 = new PolicyCloseTrackingWebSocket();
        Assert.Throws<InvalidOperationException>(() => dupIdProvider.ServeAsync(dummyWs1));

        var dupSurfaceProvider = new ThingProvider("ygg.h11a", "DupSurface")
            .AddCard(surfaceA, WidgetSpan.S1X1, id: "card-1")
            .AddCard(surfaceA, WidgetSpan.S1X1, id: "card-2");
        Assert.ThrowsAsync<InvalidOperationException>(async () =>
            await dupSurfaceProvider.ServeAsync("http://127.0.0.1:0/ws/"));

        var overlapProvider = new ThingProvider("ygg.h11a", "Overlap")
            .AddCard(surfaceA, WidgetSpan.S1X1)
            .AllowModal(surfaceA);
        Assert.ThrowsAsync<InvalidOperationException>(async () =>
            await overlapProvider.ServeAsync("http://127.0.0.1:0/ws/"));

        var emptyDisplayProvider = new ThingProvider("ygg.h11a", "   ")
            .AddSurface(surfaceA);
        Assert.ThrowsAsync<InvalidOperationException>(async () =>
            await emptyDisplayProvider.ServeAsync("http://127.0.0.1:0/ws/"));
    }

    private sealed class FragmentTimeoutWebSocket : WebSocket
    {
        private readonly Queue<(byte[] Bytes, bool EndOfMessage)> _inbound = new();
        private readonly SemaphoreSlim _signal = new(0);
        private WebSocketState _state = WebSocketState.Open;

        public WebSocketCloseStatus? ClosedStatus { get; private set; }
        public string? ClosedReason { get; private set; }

        public override WebSocketCloseStatus? CloseStatus => ClosedStatus;
        public override string? CloseStatusDescription => ClosedReason;
        public override WebSocketState State => _state;
        public override string? SubProtocol => null;

        public void PushInbound(byte[] bytes, bool endOfMessage)
        {
            lock (_inbound)
            {
                _inbound.Enqueue((bytes, endOfMessage));
            }
            _signal.Release();
        }

        public override void Abort() => _state = WebSocketState.Aborted;

        public override Task CloseAsync(WebSocketCloseStatus closeStatus, string? statusDescription, CancellationToken cancellationToken)
        {
            ClosedStatus = closeStatus;
            ClosedReason = statusDescription;
            _state = WebSocketState.Closed;
            return Task.CompletedTask;
        }

        public override Task CloseOutputAsync(WebSocketCloseStatus closeStatus, string? statusDescription, CancellationToken cancellationToken)
        {
            ClosedStatus = closeStatus;
            ClosedReason = statusDescription;
            _state = WebSocketState.CloseSent;
            return Task.CompletedTask;
        }

        public override void Dispose() => Abort();

        public override async Task<WebSocketReceiveResult> ReceiveAsync(ArraySegment<byte> buffer, CancellationToken cancellationToken)
        {
            await _signal.WaitAsync(cancellationToken).ConfigureAwait(false);
            (byte[] Bytes, bool EndOfMessage) next;
            lock (_inbound)
            {
                next = _inbound.Dequeue();
            }
            next.Bytes.CopyTo(buffer.Array!, buffer.Offset);
            return new WebSocketReceiveResult(next.Bytes.Length, WebSocketMessageType.Binary, next.EndOfMessage);
        }

        public override Task SendAsync(ArraySegment<byte> buffer, WebSocketMessageType messageType, bool endOfMessage, CancellationToken cancellationToken) =>
            Task.CompletedTask;
    }

    [Test]
    public async Task ThingProviderFragmentCapAndFrameAssemblyTimeoutEvictAndPreserveIdleViewers()
    {
        var hostRef = StateRef.Of<HostTelemetry>("ygg.h12a", "host:main");
        var surface = Ui.Surface("ygg.h12a", "main", 1, "H12a", ui =>
        {
            ui.Command("ping");
            ui.Col(c => c.Text(hostRef.Bind(x => x.StatusLabel)));
        });
        var provider = new ThingProvider("ygg.h12a", "H12a")
            .AddSurface(surface)
            .AddState(hostRef, new HostTelemetry { CpuPct = 10, StatusLabel = "init" })
            .OnCommand(inv => CommandResult.Completed(inv, 1, surface.Version, clearDrafts: false, effect: null));

        Assert.Throws<ArgumentOutOfRangeException>(() => provider.FrameAssemblyTimeoutMs = 0);
        Assert.Throws<ArgumentOutOfRangeException>(() => provider.FrameAssemblyTimeoutMs = -5);
        provider.FrameAssemblyTimeoutMs = 120;
        provider.MaxClients = 1;

        // 1a. Mock WebSocket verifies exact 1008 ("Frame timeout") status on mid-frame cancellation.
        using (var timeoutWs = new FragmentTimeoutWebSocket())
        {
            timeoutWs.PushInbound(new byte[] { 0x10 }, endOfMessage: false);
            using var mockCts = new CancellationTokenSource(TimeSpan.FromSeconds(5));
            await provider.ServeAsync(timeoutWs, mockCts.Token);
            Assert.That(timeoutWs.ClosedStatus, Is.EqualTo(WebSocketCloseStatus.PolicyViolation));
            Assert.That(timeoutWs.ClosedReason, Is.EqualTo("Frame timeout"));
        }

        var port = AllocateLoopbackPort();
        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(15));
        var serverTask = provider.ServeAsync($"http://127.0.0.1:{port}/ws/", cts.Token);

        // 1b. Healthy idle viewer between complete messages survives past 3 * FrameAssemblyTimeoutMs (390ms > 360ms).
        using var idleViewer = new ClientWebSocket();
        await idleViewer.ConnectAsync(new Uri($"ws://127.0.0.1:{port}/ws/"), cts.Token);
        for (var i = 0; i < 6; i++)
        {
            await ReceiveBinaryAsync(idleViewer, cts.Token);
        }

        for (var tick = 1; tick <= 3; tick++)
        {
            await Task.Delay(140, cts.Token);
            Assert.That(idleViewer.State, Is.EqualTo(WebSocketState.Open));
            Assert.That(
                await provider.EmitAsync(
                    hostRef,
                    new HostTelemetry { CpuPct = tick * 15, StatusLabel = $"tick-{tick}" },
                    cts.Token),
                Is.True);
            var update = (AdmitStateWsFrame)ThingWsFrame.Decode(await ReceiveBinaryAsync(idleViewer, cts.Token));
            Assert.That(update.RecordKey, Is.EqualTo("host:main"));
        }

        // Complete 1024-fragment message succeeds after idling past 3 * FrameAssemblyTimeoutMs.
        var validInv = new CommandInvocation(
            "inv-1024",
            surface.RecordKey,
            surface.Version,
            "ping",
            new RecordPayload(ThingKeys.EmptyPayloadSchema, new byte[] { 0x90 }),
            ImmutableArray<CapturedInput>.Empty,
            "test-client",
            "2027-01-01T00:00:00Z",
            null,
            "btn",
            ImmutableArray<string>.Empty,
            arg: new string('a', 1024));
        var validInvBytes = ThingWsFrame.Encode(new CommandInvocationWsFrame(
            provider.ProviderId,
            CultDocumentMessagePackSerialization.SerializeUntyped(
                validInv,
                typeof(CommandInvocation),
                CultDocumentRegistry.ForTypes(new[] { typeof(CommandInvocation) }))));
        Assert.That(validInvBytes.Length, Is.GreaterThanOrEqualTo(1024));
        for (var i = 0; i < 1023; i++)
        {
            await idleViewer.SendAsync(new ArraySegment<byte>(validInvBytes, i, 1), WebSocketMessageType.Binary, endOfMessage: false, cts.Token);
        }
        await idleViewer.SendAsync(
            new ArraySegment<byte>(validInvBytes, 1023, validInvBytes.Length - 1023),
            WebSocketMessageType.Binary,
            endOfMessage: true,
            cts.Token);
        var cmdReply = (AdmitContractWsFrame)ThingWsFrame.Decode(await ReceiveBinaryAsync(idleViewer, cts.Token));
        Assert.That(cmdReply.SchemaName, Is.EqualTo(CommandResult.SchemaName));

        // 2. >1024 fragments in one message closes with 1009 (MessageTooBig) and frees the MaxClients=1 slot.
        var oneByte = new ArraySegment<byte>(new byte[] { 0x10 });
        for (var i = 0; i < 1025; i++)
        {
            try
            {
                await idleViewer.SendAsync(oneByte, WebSocketMessageType.Binary, endOfMessage: i == 1024, cts.Token);
            }
            catch (WebSocketException)
            {
                break;
            }
        }

        var closeBuf = new byte[256];
        WebSocketReceiveResult? fragClose = null;
        while (idleViewer.State == WebSocketState.Open || idleViewer.State == WebSocketState.CloseSent)
        {
            var res = await idleViewer.ReceiveAsync(new ArraySegment<byte>(closeBuf), cts.Token);
            if (res.MessageType == WebSocketMessageType.Close)
            {
                fragClose = res;
                break;
            }
        }
        Assert.That(fragClose, Is.Not.Null);
        Assert.That(fragClose!.CloseStatus, Is.EqualTo(WebSocketCloseStatus.MessageTooBig));
        idleViewer.Dispose();

        // Slot must be freed so a new client connects immediately.
        using var partialStallClient = await ConnectWithSlotRetryAsync(new Uri($"ws://127.0.0.1:{port}/ws/"), cts.Token);
        for (var i = 0; i < 6; i++)
        {
            await ReceiveBinaryAsync(partialStallClient, cts.Token);
        }

        // 3. Sending 1 partial fragment (endOfMessage: false) and stalling past FrameAssemblyTimeoutMs (120ms)
        //    sends a real 1008 ("Frame timeout") Close frame over HttpListener and frees the MaxClients=1 slot.
        await partialStallClient.SendAsync(oneByte, WebSocketMessageType.Binary, endOfMessage: false, cts.Token);
        WebSocketReceiveResult? timeoutClose = null;
        while (partialStallClient.State == WebSocketState.Open || partialStallClient.State == WebSocketState.CloseSent)
        {
            var res = await partialStallClient.ReceiveAsync(new ArraySegment<byte>(closeBuf), cts.Token);
            if (res.MessageType == WebSocketMessageType.Close)
            {
                timeoutClose = res;
                break;
            }
        }
        Assert.That(timeoutClose, Is.Not.Null);
        Assert.That(timeoutClose!.CloseStatus, Is.EqualTo(WebSocketCloseStatus.PolicyViolation));
        Assert.That(timeoutClose.CloseStatusDescription, Is.EqualTo("Frame timeout"));
        partialStallClient.Dispose();

        using var recoveryClient = await ConnectWithSlotRetryAsync(new Uri($"ws://127.0.0.1:{port}/ws/"), cts.Token);
        for (var i = 0; i < 6; i++)
        {
            await ReceiveBinaryAsync(recoveryClient, cts.Token);
        }
        Assert.That(recoveryClient.State, Is.EqualTo(WebSocketState.Open));

        await recoveryClient.CloseAsync(WebSocketCloseStatus.NormalClosure, "done", cts.Token);
        cts.Cancel();
        await serverTask;
    }

    [Test]
    public void RepeatTemplateTooltipNodeSharesSurfaceAutoIdSequenceWithoutCollision()
    {
        var items = StateRef.Records<PlainTelemetry>("ygg.repeat", "item:", "ygg.item.v1");
        var surface = Ui.Surface("ygg.repeat", "card", 1, "Repeat Tooltip", ui =>
        {
            ui.Col(c =>
            {
                c.Text("sibling");
                c.Repeat(items, "ActiveWorkers", r =>
                {
                    r.Box(b => b.Text("row"))
                     .TooltipNode(tip => tip.Text("row tooltip"));
                });
            });
        });

        var ids = new List<string>();
        void CollectIds(Node node)
        {
            switch (node)
            {
                case BoxNode b:
                    ids.Add(b.Common.Id);
                    foreach (var child in b.Children) CollectIds(child);
                    if (b.TooltipNode is not null) CollectIds(b.TooltipNode);
                    break;
                case TextNode t:
                    ids.Add(t.Common.Id);
                    break;
                case RepeatNode rep:
                    ids.Add(rep.Common.Id);
                    CollectIds(rep.Template);
                    break;
            }
        }

        CollectIds(surface.Document.Root);
        Assert.That(ids, Has.Count.EqualTo(6));
        Assert.That(ids.Distinct(StringComparer.Ordinal).Count(), Is.EqualTo(ids.Count),
            $"Expected unique auto-IDs, got [{string.Join(", ", ids)}]");
    }

    [Test]
    public async Task ThingProviderRejectsManifestReferencingUnpublishedSurfaceKey()
    {
        var published = Ui.Surface("ygg.pub", "published", 1, "Published", ui => ui.Col(c => c.Text("ok")));
        var missing = Ui.Surface("ygg.pub", "missing", 1, "Missing", ui => ui.Col(c => c.Text("nope")));
        var manifest = WidgetManifest.Create("ygg.pub", "Unpublished Test")
            .AddCard(published, WidgetSpan.S1X1)
            .AddCard(missing, WidgetSpan.S1X1);

        var provider = new ThingProvider("ygg.pub", "Unpublished Test")
            .AddSurface(published)
            .SetManifest(manifest);

        using var dummyWs = new PolicyCloseTrackingWebSocket();
        var ex1 = Assert.Throws<InvalidOperationException>(() => provider.ServeAsync(dummyWs));
        Assert.That(ex1!.Message, Does.Contain(missing.RecordKey));

        var ex2 = Assert.ThrowsAsync<InvalidOperationException>(async () =>
            await provider.ServeAsync("http://127.0.0.1:0/ws/"));
        Assert.That(ex2!.Message, Does.Contain(missing.RecordKey));

        // Direct ThingProviderSession.ServeAsync must also enforce manifest validation.
        var directSession = new ThingProviderSession(provider);
        var ex3 = Assert.ThrowsAsync<InvalidOperationException>(async () =>
            await directSession.ServeAsync(dummyWs));
        Assert.That(ex3!.Message, Does.Contain(missing.RecordKey));

        // SetManifest rejects mismatched ProviderId immediately.
        var foreignSurface = Ui.Surface("other.provider", "card", 1, "Other", ui => ui.Col(c => c.Text("other")));
        var foreignManifest = WidgetManifest.Create("other.provider", "Other")
            .AddCard(foreignSurface, WidgetSpan.S1X1);
        Assert.Throws<InvalidOperationException>(() => provider.SetManifest(foreignManifest));

        // SetManifest rejects mutation while any session is active.
        var validManifest = WidgetManifest.Create("ygg.pub", "Valid")
            .AddCard(published, WidgetSpan.S1X1);
        var liveProvider = new ThingProvider("ygg.pub", "Valid")
            .AddSurface(published)
            .SetManifest(validManifest);
        using var liveWs = new PolicyCloseTrackingWebSocket(slowSendDelayMs: 1);
        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(5));
        var serveTask = liveProvider.ServeAsync(liveWs, cts.Token);
        await Task.Delay(50, cts.Token);
        Assert.Throws<InvalidOperationException>(() => liveProvider.SetManifest(validManifest));
        liveWs.Abort();
        await serveTask;
    }

    [CultDocument("ygg.h15a_form.v1", "ygg.h15a_form.v1")]
    [MessagePackObject]
    public sealed class H15aFormState
    {
        [Key(0)]
        public bool CanEdit { get; set; }

        [Key(1)]
        public double Volume { get; set; }

        [Key(2)]
        public string Choice { get; set; } = string.Empty;
    }

    [Test]
    public void H15aFormControlsAuthoringAndThreeLanguageParityMatchDeterministicBytes()
    {
        var form = StateRef.Of<H15aFormState>("ygg.dash", "form:main");
        var surface = Ui.Surface("ygg.dash", "h15a_parity", 1, "H15a Parity", ui =>
        {
            ui.Command("tog.change")
              .Command("sld.commit")
              .Command("pw.submit")
              .Command("sel.change");

            ui.Col(c =>
            {
                c.Toggle(false, "tog.change").Enabled(false);
                c.Slider(0.0, 100.0, 1.0, form.Bind(x => x.Volume), "sld.commit")
                 .Enabled(form.Bind(x => x.CanEdit));
                c.TextInput("pw.submit")
                 .Password()
                 .ReadOnly(true)
                 .MaxLength(32)
                 .Enabled(true);
                c.Select(
                    new[] { new SelectOption("a", "Alpha"), new SelectOption("b", "Beta") },
                    form.Bind(x => x.Choice),
                    "sel.change")
                 .Enabled(false);
            });
        });

        var bytes = surface.EncodePayload();
        var actualHex = Convert.ToHexString(bytes).ToLowerInvariant();
        const string expectedH15aParityHex =
            "98a87967672e64617368ab683135615f70617269747901ab48313561205061726974799200989da26e30920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0dc001a92009092019092009092920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920390920390929203909203909292039092039092009094c0c0c0c0920090920490920090920090920190cb0000000000000000cb3ff00000000000009203909090920090920390920390010194c0c094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c0920090949204949da26e31920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920091c2920091aa746f672e6368616e6765920091c29205989da26e32920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0cb0000000000000000cb4059000000000000cb3ff0000000000000920194920093a87967672e64617368b07967672e683135615f666f726d2e7631a9666f726d3a6d61696e9191920091a6566f6c756d65c0c0920091aa736c642e636f6d6d6974c0920194920093a87967672e64617368b07967672e683135615f666f726d2e7631a9666f726d3a6d61696e9191920091a743616e45646974c0c092069a9da26e33920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0c2920290920091a0920091a0920091a970772e7375626d6974c0920091c3c3209207959da26e34920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c09200919292a161a5416c70686192a162a44265746194920093a87967672e64617368b07967672e683135615f666f726d2e7631a9666f726d3a6d61696e9191920091a643686f696365c0c0920091aa73656c2e6368616e6765920091c2c0c0c09494aa746f672e6368616e6765b867616d6563756c742e7468696e67332e656d7074792e763190c094aa736c642e636f6d6d6974b867616d6563756c742e7468696e67332e656d7074792e763190c094a970772e7375626d6974b867616d6563756c742e7468696e67332e656d7074792e763190c094aa73656c2e6368616e6765b867616d6563756c742e7468696e67332e656d7074792e763190c090c0";
        Assert.That(actualHex, Is.EqualTo(expectedH15aParityHex));
        var registry = CultDocumentRegistry.ForTypes(new[] { typeof(SurfaceDocument) });
        var decoded = (SurfaceDocument)CultDocumentMessagePackSerialization.DeserializeUntyped(
            typeof(SurfaceDocument), bytes, registry);
        Assert.That(decoded, Is.EqualTo(surface.Document));

        var root = (BoxNode)decoded.Root;
        var tog = (ToggleNode)root.Children[0];
        Assert.That(tog.Enabled, Is.EqualTo(new ValBoolConst(false)));
        var sld = (SliderNode)root.Children[1];
        Assert.That(sld.Enabled, Is.InstanceOf<ValBoolBind>());
        var inp = (TextInputNode)root.Children[2];
        Assert.That(inp.InputKind, Is.EqualTo(InputKind.Password));
        Assert.That(inp.ReadOnly, Is.True);
        Assert.That(inp.MaxLength, Is.EqualTo(32));
        Assert.That(inp.Enabled, Is.EqualTo(new ValBoolConst(true)));
        var sel = (SelectNode)root.Children[3];
        Assert.That(sel.Enabled, Is.EqualTo(new ValBoolConst(false)));

        // Also verify Button.Enabled(...) fluent path, InputKind.Password explicit path, Toggle.Checked preservation,
        // MaxLength boundaries (0, int.MaxValue, -1), and wrong-NodeKind exceptions.
        var extra = Ui.Surface("ygg.dash", "h15a_btn", 1, "H15a Btn", ui =>
        {
            ui.Command("go");
            ui.Col(c =>
            {
                c.Button("Go", "go").Enabled(false);
                c.Toggle(true, "go").Enabled(false);
                c.TextInput("go").InputKind(InputKind.Password).MaxLength(0);
                c.TextInput("go").MaxLength(int.MaxValue);
            });
        });
        var extraRoot = (BoxNode)extra.Document.Root;
        Assert.That(((ButtonNode)extraRoot.Children[0]).Enabled, Is.EqualTo(new ValBoolConst(false)));
        var extraTog = (ToggleNode)extraRoot.Children[1];
        Assert.That(extraTog.Checked, Is.EqualTo(new ValBoolConst(true)));
        Assert.That(extraTog.Enabled, Is.EqualTo(new ValBoolConst(false)));
        var zeroMaxInp = (TextInputNode)extraRoot.Children[2];
        Assert.That(zeroMaxInp.InputKind, Is.EqualTo(InputKind.Password));
        Assert.That(zeroMaxInp.MaxLength, Is.EqualTo(0));
        Assert.That(((TextInputNode)extraRoot.Children[3]).MaxLength, Is.EqualTo(int.MaxValue));

        Assert.Throws<ThingDomainException>(() =>
            Ui.Surface("ygg.dash", "bad_ml1", 1, "Bad", ui => ui.Col(c => c.TextInput("go").MaxLength(-1))));
        Assert.Throws<ThingDomainException>(() =>
            Ui.Surface("ygg.dash", "bad_ml2", 1, "Bad", ui => ui.Col(c => c.TextInput("go", maxLength: -1))));

        Assert.Throws<InvalidOperationException>(() =>
            Ui.Surface("ygg.dash", "bad_k1", 1, "Bad", ui => ui.Col(c => c.Box().Password())));
        Assert.Throws<InvalidOperationException>(() =>
            Ui.Surface("ygg.dash", "bad_k2", 1, "Bad", ui => ui.Col(c => c.Box().ReadOnly())));
        Assert.Throws<InvalidOperationException>(() =>
            Ui.Surface("ygg.dash", "bad_k3", 1, "Bad", ui => ui.Col(c => c.Box().MaxLength(10))));
        Assert.Throws<InvalidOperationException>(() =>
            Ui.Surface("ygg.dash", "bad_k4", 1, "Bad", ui => ui.Col(c => c.Box().InputKind(InputKind.Password))));
        Assert.Throws<InvalidOperationException>(() =>
            Ui.Surface("ygg.dash", "bad_k5", 1, "Bad", ui => ui.Col(c => c.Box().Enabled(false))));
    }

    private static async Task<ClientWebSocket> ConnectWithSlotRetryAsync(Uri uri, CancellationToken ct)
    {
        for (var attempt = 0; attempt < 40; attempt++)
        {
            var attemptWs = new ClientWebSocket();
            try
            {
                await attemptWs.ConnectAsync(uri, ct);
                return attemptWs;
            }
            catch (WebSocketException) when (attempt < 39)
            {
                attemptWs.Dispose();
                await Task.Delay(30, ct);
            }
        }

        throw new InvalidOperationException("Failed to acquire freed WebSocket slot within retry budget.");
    }

    private static async Task<byte[]> ReceiveBinaryAsync(ClientWebSocket ws, CancellationToken ct)
    {
        var buffer = new byte[16 * 1024];
        using var ms = new MemoryStream();
        while (true)
        {
            var res = await ws.ReceiveAsync(new ArraySegment<byte>(buffer), ct);
            if (res.Count > 0) ms.Write(buffer, 0, res.Count);
            if (res.EndOfMessage) return ms.ToArray();
        }
    }
}
}
