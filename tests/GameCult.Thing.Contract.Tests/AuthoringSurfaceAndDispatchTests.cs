using System.Collections.Immutable;
using GameCult.Caching;
using MessagePack;
using GameCult.Thing.Contract.Authoring;

namespace GameCult.Thing.Contract.Tests;

public sealed class AuthoringSurfaceAndDispatchTests
{
    public enum RoleKind
    {
        Tank = 0,
        [CultInspectorLabel("Support Healer")]
        Healer = 1,
        ShadowScout = 2,
    }

    [MessagePackObject]
    public sealed class LineEntry
    {
        [Key(0)] public string LineId { get; }
        [Key(1)] public string Label { get; }

        public LineEntry(string lineId, string label)
        {
            LineId = lineId;
            Label = label;
        }
    }

    [CultDocument("game.test.order", "game.test.order.v1")]
    [MessagePackObject]
    public sealed class OrderDoc
    {
        [Key(0)] public string OrderId { get; }
        [Key(1)] public ImmutableArray<LineEntry> Lines { get; }

        public OrderDoc(string orderId, ImmutableArray<LineEntry> lines)
        {
            OrderId = orderId;
            Lines = lines;
        }
    }

    [CultDocument("game.test.form", "game.test.form.v1")]
    [MessagePackObject]
    public sealed class FormState
    {
        [Key(0)] public string Name { get; }
        [Key(1)] public bool Enabled { get; }
        [Key(2)] public int Age { get; }
        [Key(3)] public double Ratio { get; }
        [Key(4)] public RoleKind Role { get; }
        [Key(5)] public string Region { get; }
        [Key(6)] public double[] History { get; }

        public FormState(string name, bool enabled, int age, double ratio, RoleKind role, string region, double[] history)
        {
            Name = name;
            Enabled = enabled;
            Age = age;
            Ratio = ratio;
            Role = role;
            Region = region;
            History = history;
        }
    }

    private sealed class AppContext
    {
        public int Calls { get; set; }
        public string? LastSummary { get; set; }
    }

    private static CommandInvocation MakeInvocation(
        SurfaceDocument doc,
        string command,
        IReadOnlyList<CapturedInput>? captured = null,
        string? source = null,
        IReadOnlyList<string>? items = null,
        string? surfaceKey = null,
        long? surfaceVersion = null) =>
        new(
            "inv-1",
            surfaceKey ?? doc.RecordKey,
            surfaceVersion ?? doc.Version,
            command,
            new RecordPayload("", Array.Empty<byte>()),
            captured ?? Array.Empty<CapturedInput>(),
            "client-1",
            "2026-12-09T00:00:00Z",
            null,
            source ?? "root",
            items ?? Array.Empty<string>());

    [Test]
    public void ZeroContextAndContextSurfaces_BuildValidDocuments_AndRoundTripWire()
    {
        var surface = ProviderSurface.Define("game.ui", "home", 3, "Home", ui =>
        {
            var s = ui.State<FormState>("form");
            ui.Column(col =>
            {
                col.Text("Hello", TextToken.Title);
                col.Readout("Age", s.Bind(x => x.Age).Format(0));
                col.StdStat("Ratio", s.Bind(x => x.Ratio).Format(1, true));
                col.StdCard("Details", body => body.Text("Nested"));
                col.Plot(s.Bind(x => x.History));
                col.Image("icons", "sword", "Sword");
                col.Embed("preview", "slot-1", 320, 180);
                col.Spacer();
                col.Button("Ping", call => Reply.Pending($"ok:{call.Source}"));
            });
        });

        Assert.That(surface.Document.RecordKey, Is.EqualTo("thing:surface:game.ui.home"));
        Assert.That(surface.Document.Version, Is.EqualTo(3));

        var (key, payload) = surface.EncodeSurface();
        Assert.That(key, Is.EqualTo(surface.Document.RecordKey));
        var decoded = surface.Wire.DecodeSurface(payload);
        Assert.That(decoded.Title, Is.EqualTo("Home"));

        var pingCmd = surface.Document.Commands.Single(c => c.Id.EndsWith(".activate", StringComparison.Ordinal));
        var (resKey, resBytes) = surface.HandleInvocationWire(
            surface.Wire.EncodeInvocation(MakeInvocation(surface.Document, pingCmd.Id, source: "root/button.8")),
            seq: 2);
        Assert.That(resKey, Is.EqualTo("thing:result:inv-1.2"));
        var res = surface.Wire.DecodeResult(resBytes);
        Assert.That(res.Outcome, Is.TypeOf<PendingOutcome>());
        Assert.That(((PendingOutcome)res.Outcome).Message, Is.EqualTo("ok:root/button.8"));
    }

    [Test]
    public void TypeDirectedFields_EmitExpectedWireNodes_AndSharedDraftCommand()
    {
        InputHandle<string>? nameHandle = null;
        InputHandle<bool>? enabledHandle = null;
        InputHandle<int>? ageHandle = null;
        InputHandle<double>? ratioHandle = null;
        InputHandle<RoleKind>? roleHandle = null;
        InputHandle<string>? regionHandle = null;

        var surface = ProviderSurface.Define("game.ui", "editor", 1, "Editor", ui =>
        {
            var s = ui.State<FormState>("f");
            ui.Column(col =>
            {
                col.Field(s.Bind(x => x.Name), out nameHandle);
                col.Field(s.Bind(x => x.Enabled), out enabledHandle);
                col.Field(s.Bind(x => x.Age), out ageHandle);
                col.Field(s.Bind(x => x.Ratio), 0.0, 1.0, out ratioHandle, step: 0.05);
                col.Field(s.Bind(x => x.Role), out roleHandle);
                col.Field(s.Bind(x => x.Region), new[] { "eu", "us" }, out regionHandle);
            });
        });

        var root = (BoxNode)surface.Document.Root;
        Assert.That(root.Children, Has.Length.EqualTo(6));

        var nameRow = (BoxNode)root.Children[0];
        var nameInput = (TextInputNode)nameRow.Children[1];
        Assert.That(nameRow.Common.Id, Is.EqualTo("f.Name.row"));
        Assert.That(nameRow.Children[0].Common.Id(), Is.EqualTo("f.Name.label"));
        Assert.That(nameInput.Common.Id, Is.EqualTo("f.Name"));
        Assert.That(nameInput.InputKind, Is.TypeOf<InputKindText>());
        Assert.That(((CommandIdRef)nameInput.Submit).Id, Is.EqualTo("_thing.draft"));

        var toggle = (ToggleNode)((BoxNode)root.Children[1]).Children[1];
        Assert.That(toggle.Common.Id, Is.EqualTo("f.Enabled"));
        Assert.That(((CommandIdRef)toggle.OnChange).Id, Is.EqualTo("_thing.draft"));

        var ageInput = (TextInputNode)((BoxNode)root.Children[2]).Children[1];
        Assert.That(ageInput.InputKind, Is.TypeOf<InputKindNumber>());
        var ageInitial = (TextSourceBound)ageInput.Initial;
        Assert.That(ageInitial.Format, Is.TypeOf<NumberFormat>());
        Assert.That(((NumberFormat)ageInitial.Format!).Percent, Is.False);
        Assert.That(((NumberFormat)ageInitial.Format!).Unit, Is.Null);

        var slider = (SliderNode)((BoxNode)root.Children[3]).Children[1];
        Assert.That(slider.Min, Is.EqualTo(0.0));
        Assert.That(slider.Max, Is.EqualTo(1.0));
        Assert.That(((CommandIdRef)slider.Commit).Id, Is.EqualTo("_thing.draft"));

        var enumSelect = (SelectNode)((BoxNode)root.Children[4]).Children[1];
        Assert.That(enumSelect.Value.Format, Is.TypeOf<NumberFormat>());
        Assert.That(((NumberFormat)enumSelect.Value.Format!).Precision, Is.EqualTo(0));
        var enumOptions = ((LiteralOptions)enumSelect.Options).Options;
        Assert.That(enumOptions.Select(o => (o.Value, o.Label)), Is.EqualTo(new[]
        {
            ("0", "Tank"),
            ("1", "Support Healer"),
            ("2", "Shadow Scout"),
        }));

        var regionSelect = (SelectNode)((BoxNode)root.Children[5]).Children[1];
        Assert.That(((LiteralOptions)regionSelect.Options).Options.Select(o => o.Value), Is.EqualTo(new[] { "eu", "us" }));

        var draftDecls = surface.Document.Commands.Where(c => c.Id == "_thing.draft").ToList();
        Assert.That(draftDecls, Has.Count.EqualTo(1));
        Assert.That(draftDecls[0].Captures, Is.Empty);

        var draftResult = surface.HandleInvocation(MakeInvocation(surface.Document, "_thing.draft"));
        var completed = (CompletedOutcome)draftResult.Outcome;
        Assert.That(completed.ClearDrafts, Is.False);

        Assert.That(nameHandle!.Id, Is.EqualTo("f.Name"));
        Assert.That(enabledHandle!.Id, Is.EqualTo("f.Enabled"));
        Assert.That(ageHandle!.Id, Is.EqualTo("f.Age"));
        Assert.That(ratioHandle!.Id, Is.EqualTo("f.Ratio"));
        Assert.That(roleHandle!.Id, Is.EqualTo("f.Role"));
        Assert.That(regionHandle!.Id, Is.EqualTo("f.Region"));
    }

    [Test]
    public void LiveOnChange_AutoCapturesSelf_AndDeliversTypedValue()
    {
        string? seenName = null;
        RoleKind? seenRole = null;

        var surface = ProviderSurface<AppContext>.Define("game.ui", "live", 1, "Live", ui =>
        {
            var s = ui.State<FormState>("f");
            ui.Column(col =>
            {
                col.Field(s.Bind(x => x.Name), (ctx, _, val) =>
                {
                    ctx.Calls++;
                    seenName = val;
                    return Reply.Complete(sourceVersion: 7, clearDrafts: false);
                });
                col.Field(s.Bind(x => x.Role), (ctx, _, role) =>
                {
                    ctx.Calls++;
                    seenRole = role;
                    return Reply.Complete();
                });
            });
        });

        var nameCmd = surface.Document.Commands.Single(c => c.Captures.Contains("f.Name"));
        Assert.That(nameCmd.Captures, Is.EqualTo(new[] { "f.Name" }));

        var ctx = new AppContext();
        var res1 = surface.HandleInvocation(ctx, MakeInvocation(
            surface.Document,
            nameCmd.Id,
            new[] { new CapturedInput("f.Name", new TextValue("Lyra")) }));
        Assert.That(res1.Outcome, Is.TypeOf<CompletedOutcome>());
        Assert.That(((CompletedOutcome)res1.Outcome).SourceVersion, Is.EqualTo(7));
        Assert.That(seenName, Is.EqualTo("Lyra"));

        var roleCmd = surface.Document.Commands.Single(c => c.Captures.Contains("f.Role"));
        var res2 = surface.HandleInvocation(ctx, MakeInvocation(
            surface.Document,
            roleCmd.Id,
            new[] { new CapturedInput("f.Role", new ChoiceValue("1")) }));
        Assert.That(res2.Outcome, Is.TypeOf<CompletedOutcome>());
        Assert.That(seenRole, Is.EqualTo(RoleKind.Healer));
        Assert.That(ctx.Calls, Is.EqualTo(2));
    }

    [Test]
    public void ButtonZeroToFourCaptures_ReplyDenyTarget_AndOpenEffects()
    {
        InputHandle<string>? h1 = null;
        InputHandle<int>? h2 = null;
        InputHandle<bool>? h3 = null;
        InputHandle<RoleKind>? h4 = null;
        CommandHandle? resumeCmd = null;

        var surface = ProviderSurface<AppContext>.Define("game.ui", "buttons", 2, "Buttons", ui =>
        {
            var s = ui.State<FormState>("f");
            resumeCmd = ui.Command("resume-auth", (ctx, _) =>
            {
                ctx.Calls++;
                return Reply.Complete();
            });

            ui.Column(col =>
            {
                col.Field(s.Bind(x => x.Name), out h1).WithId("custom-name");
                col.Field(s.Bind(x => x.Age), out h2);
                col.Field(s.Bind(x => x.Enabled), out h3);
                col.Field(s.Bind(x => x.Role), out h4);

                col.Button("B0", (ctx, _) =>
                {
                    ctx.LastSummary = "b0";
                    return Reply.OpenSurface("thing:surface:game.ui.next");
                }, id: "btn0");

                col.Button("B1", h1, (ctx, _, name) =>
                {
                    if (string.IsNullOrWhiteSpace(name))
                    {
                        return Reply.Deny("Name required", target: h1);
                    }

                    ctx.LastSummary = $"b1:{name}";
                    return Reply.OpenExternal("https://example.org/auth", resumeCmd);
                }, id: "btn1");

                col.Button("B2", h1, h2, (ctx, _, name, age) =>
                {
                    ctx.LastSummary = $"b2:{name}:{age}";
                    return Reply.Complete();
                }, id: "btn2");

                col.Button("B3", h1, h2, h3, (ctx, _, name, age, flag) =>
                {
                    ctx.LastSummary = $"b3:{name}:{age}:{flag}";
                    return Reply.Complete();
                }, id: "btn3");

                col.Button("B4", h1, h2, h3, h4, (ctx, _, name, age, flag, role) =>
                {
                    ctx.LastSummary = $"b4:{name}:{age}:{flag}:{role}";
                    return Reply.Complete();
                }, id: "btn4");
            });
        });

        Assert.That(h1!.Id, Is.EqualTo("custom-name"));
        var root = (BoxNode)surface.Document.Root;
        Assert.That(root.Children[0].Common.Id(), Is.EqualTo("custom-name.row"));
        Assert.That(((BoxNode)root.Children[0]).Children[0].Common.Id(), Is.EqualTo("custom-name.label"));

        var ctx = new AppContext();

        var b0Cmd = surface.Document.Commands.Single(c => c.Id == "btn0.activate");
        var r0 = surface.HandleInvocation(ctx, MakeInvocation(surface.Document, b0Cmd.Id));
        Assert.That(((CompletedOutcome)r0.Outcome).Effect, Is.TypeOf<OpenSurfaceEffect>());
        Assert.That(ctx.LastSummary, Is.EqualTo("b0"));

        var b1Cmd = surface.Document.Commands.Single(c => c.Id == "btn1.activate");
        Assert.That(b1Cmd.Captures, Is.EqualTo(new[] { "custom-name" }));
        var denyRes = surface.HandleInvocation(ctx, MakeInvocation(
            surface.Document,
            b1Cmd.Id,
            new[] { new CapturedInput("custom-name", new TextValue("")) }));
        var denied = (DeniedOutcome)denyRes.Outcome;
        Assert.That(denied.Reason, Is.EqualTo("Name required"));
        Assert.That(denied.Node, Is.EqualTo("custom-name"));

        var extRes = surface.HandleInvocation(ctx, MakeInvocation(
            surface.Document,
            b1Cmd.Id,
            new[] { new CapturedInput("custom-name", new TextValue("Ada")) }));
        var ext = (OpenExternalEffect)((CompletedOutcome)extRes.Outcome).Effect!;
        Assert.That(ext.Url, Is.EqualTo("https://example.org/auth"));
        Assert.That(((CommandIdRef)ext.Resume).Id, Is.EqualTo("resume-auth"));

        var allCaptures = new[]
        {
            new CapturedInput("custom-name", new TextValue("Ada")),
            new CapturedInput("f.Age", new NumberValue(25)),
            new CapturedInput("f.Enabled", new BoolValue(true)),
            new CapturedInput("f.Role", new ChoiceValue("2")),
        };

        surface.HandleInvocation(ctx, MakeInvocation(surface.Document, "btn2.activate", allCaptures));
        Assert.That(ctx.LastSummary, Is.EqualTo("b2:Ada:25"));

        surface.HandleInvocation(ctx, MakeInvocation(surface.Document, "btn3.activate", allCaptures));
        Assert.That(ctx.LastSummary, Is.EqualTo("b3:Ada:25:True"));

        surface.HandleInvocation(ctx, MakeInvocation(surface.Document, "btn4.activate", allCaptures));
        Assert.That(ctx.LastSummary, Is.EqualTo("b4:Ada:25:True:ShadowScout"));
    }

    [Test]
    public void RepeatAndNestedRepeat_DeterministicIdsAndItemsDispatch()
    {
        string? singleItemKey = null;
        string[]? nestedItems = null;

        var surface = ProviderSurface.Define("game.shop", "orders", 1, "Orders", ui =>
        {
            var orders = ui.Records<OrderDoc>("ord:");
            ui.Repeat(orders, o => o.OrderId, (rowUi, order) =>
            {
                rowUi.Column(col =>
                {
                    col.Text(order.Bind(o => o.OrderId));
                    col.Button("InspectOrder", call =>
                    {
                        singleItemKey = call.ItemKey;
                        return Reply.Complete();
                    });
                    col.Repeat(order.Collection(o => o.Lines), l => l.LineId, (lineUi, line) =>
                    {
                        lineUi.Row(lineRow =>
                        {
                            lineRow.Text(line.Bind(l => l.Label));
                            lineRow.Button("RemoveLine", call =>
                            {
                                nestedItems = call.Items.ToArray();
                                return Reply.Complete();
                            });
                        });
                    });
                });
            });
        });

        var outerRepeat = (RepeatNode)surface.Document.Root;
        Assert.That(outerRepeat.Common.Id, Is.EqualTo("game.test.order.v1.ord:"));
        Assert.That(((MemberName)outerRepeat.KeyMember.Steps[0]).Name, Is.EqualTo("OrderId"));

        var orderCol = (BoxNode)outerRepeat.Template;
        Assert.That(orderCol.Children[0].Common.Id(), Is.EqualTo("game.test.order.v1.ord:.item.OrderId"));

        var innerRepeat = (RepeatNode)orderCol.Children[2];
        Assert.That(innerRepeat.Common.Id, Is.EqualTo("game.test.order.v1.ord:.item.Lines"));
        Assert.That(((MemberIndex)innerRepeat.KeyMember.Steps[0]).Index, Is.EqualTo(0));

        var innerRow = (BoxNode)innerRepeat.Template;
        Assert.That(innerRow.Children[0].Common.Id(), Is.EqualTo("game.test.order.v1.ord:.item.Lines.item.Label"));

        var inspectBtn = (ButtonNode)orderCol.Children[1];
        surface.HandleInvocation(MakeInvocation(
            surface.Document,
            ((CommandIdRef)inspectBtn.OnActivate).Id,
            source: inspectBtn.Common.Id,
            items: new[] { "order-9" }));
        Assert.That(singleItemKey, Is.EqualTo("order-9"));

        var removeBtn = (ButtonNode)innerRow.Children[1];
        surface.HandleInvocation(MakeInvocation(
            surface.Document,
            ((CommandIdRef)removeBtn.OnActivate).Id,
            source: removeBtn.Common.Id,
            items: new[] { "order-9", "line-2" }));
        Assert.That(nestedItems, Is.EqualTo(new[] { "order-9", "line-2" }));
    }

    [Test]
    public void DispatchGuards_RejectKeyAndVersionMismatchBeforeHandlerRuns_AndNeverEchoCanary()
    {
        var handlerInvoked = false;
        var surface = ProviderSurface.Define("game.ui", "guard", 5, "Guard", ui =>
        {
            var s = ui.State<FormState>("f");
            ui.Column(col =>
            {
                col.Field(s.Bind(x => x.Age), (_, _) => Reply.Complete());
                col.Field(s.Bind(x => x.Role), out var roleHandle);
                col.Button("Go", roleHandle, (_, _) =>
                {
                    handlerInvoked = true;
                    return Reply.Complete();
                }, id: "go");
            });
        });

        var wrongVersion = MakeInvocation(surface.Document, "go.activate", surfaceVersion: 4);
        var vRes = surface.HandleInvocation(wrongVersion);
        Assert.That(handlerInvoked, Is.False);
        Assert.That(vRes.Outcome, Is.TypeOf<FailedOutcome>());
        Assert.That(((FailedOutcome)vRes.Outcome).Reason, Does.Contain("surface_version"));

        var wrongKey = MakeInvocation(surface.Document, "go.activate", surfaceKey: "thing:surface:other.guard");
        var kRes = surface.Wire.DecodeResult(surface.HandleInvocationWire(surface.Wire.EncodeInvocation(wrongKey)).Payload);
        Assert.That(handlerInvoked, Is.False);
        Assert.That(kRes.Outcome, Is.TypeOf<FailedOutcome>());
        Assert.That(((FailedOutcome)kRes.Outcome).Reason, Does.Contain("surface_key"));

        // Canary injection across unknown command and invalid enum ChoiceValue
        var unknownWithCanary = MakeInvocation(surface.Document, Wire.Canary);
        var uRes = surface.HandleInvocation(unknownWithCanary);
        Assert.That(((FailedOutcome)uRes.Outcome).Reason, Does.Not.Contain(Wire.Canary));

        var badChoiceWithCanary = MakeInvocation(
            surface.Document,
            "go.activate",
            new[] { new CapturedInput("f.Role", new ChoiceValue(Wire.Canary)) });
        var cRes = surface.HandleInvocation(badChoiceWithCanary);
        Assert.That(handlerInvoked, Is.False);
        Assert.That(cRes.Outcome, Is.TypeOf<FailedOutcome>());
        Assert.That(((FailedOutcome)cRes.Outcome).Reason, Does.Not.Contain(Wire.Canary));
    }

    [Test]
    public void DeterministicIds_CollideWithSuffixDotTwo_AndRejectDuplicateExplicitIds()
    {
        var surface = ProviderSurface.Define("game.ui", "ids", 1, "IDs", ui =>
        {
            var s = ui.State<FormState>("f");
            ui.Column(col =>
            {
                col.Text(s.Bind(x => x.Name));
                col.Text(s.Bind(x => x.Name));
                col.Text("A");
                col.Text("B");
            });
        });

        var root = (BoxNode)surface.Document.Root;
        Assert.That(root.Common.Id, Is.EqualTo("root"));
        Assert.That(root.Children[0].Common.Id(), Is.EqualTo("f.Name"));
        Assert.That(root.Children[1].Common.Id(), Is.EqualTo("f.Name.2"));
        Assert.That(root.Children[2].Common.Id(), Is.EqualTo("root/text.2"));
        Assert.That(root.Children[3].Common.Id(), Is.EqualTo("root/text.3"));

        Assert.Throws<InvalidOperationException>(() =>
            ProviderSurface.Define("game.ui", "dup", 1, "Dup", ui =>
            {
                ui.Column(col =>
                {
                    col.Text("One", id: "same-id");
                    col.Text("Two", id: "same-id");
                });
            }));
    }

    [Test]
    public void ColorAndTextTokens_EmitExactThemeStdNames()
    {
        var surface = ProviderSurface.Define("game.ui", "tokens", 1, "Tokens", ui =>
        {
            var s = ui.State<FormState>("f");
            var style = new LayoutStyle
            {
                Background = ColorToken.Surface,
                BorderColor = ColorToken.ControlBorder,
                BorderWidth = 1.0,
                Radius = 4.0,
            };
            ui.Column(col =>
            {
                col.Text("T", TextToken.Title);
                col.Text("B", TextToken.Body);
                col.Text("X", TextToken.Text);
                col.Text("P", TextToken.Placeholder);
                col.Text("C", TextToken.Caption);
                col.Text("U", TextToken.Custom("my.style"));
                col.Overlay(ov => ov.Text("M"), (_, _) => Reply.Complete(), modal: true);
            }, style);
            _ = s;
        });

        var box = (BoxNode)surface.Document.Root;
        Assert.That(((ThemeToken)box.Paint.Background!).Name, Is.EqualTo("thing.surface"));
        Assert.That(((ThemeToken)box.Paint.Border!.Color).Name, Is.EqualTo("thing.control.border"));
        Assert.That(((TextNode)box.Children[0]).StyleToken, Is.EqualTo("title"));
        Assert.That(((TextNode)box.Children[1]).StyleToken, Is.EqualTo("body"));
        Assert.That(((TextNode)box.Children[2]).StyleToken, Is.EqualTo("thing.text"));
        Assert.That(((TextNode)box.Children[3]).StyleToken, Is.EqualTo("thing.text.placeholder"));
        Assert.That(((TextNode)box.Children[4]).StyleToken, Is.EqualTo("caption"));
        Assert.That(((TextNode)box.Children[5]).StyleToken, Is.EqualTo("my.style"));
        Assert.That(((OverlayNode)box.Children[6]).Modal, Is.True);

        Assert.That(((ThemeToken)(ColorRef)ColorToken.ControlText).Name, Is.EqualTo("thing.control.text"));
        Assert.That(((ThemeToken)(ColorRef)ColorToken.ControlFill).Name, Is.EqualTo("thing.control.fill"));
        Assert.That(((ThemeToken)(ColorRef)ColorToken.ControlDisabled).Name, Is.EqualTo("thing.control.disabled"));
        Assert.That(((ThemeToken)(ColorRef)ColorToken.ControlAccent).Name, Is.EqualTo("thing.control.accent"));
        Assert.That(((ThemeToken)(ColorRef)ColorToken.Error).Name, Is.EqualTo("thing.error"));
        Assert.That(((ThemeToken)(ColorRef)ColorToken.Placeholder).Name, Is.EqualTo("thing.placeholder"));
        Assert.That(((ThemeToken)(ColorRef)ColorToken.Scrim).Name, Is.EqualTo("thing.scrim"));
        Assert.That(((ThemeToken)(ColorRef)ColorToken.Focus).Name, Is.EqualTo("thing.focus"));
        Assert.That(((ThemeToken)(ColorRef)ColorToken.Selection).Name, Is.EqualTo("thing.selection"));
        Assert.That(((ThemeToken)(ColorRef)ColorToken.PlotMark).Name, Is.EqualTo("thing.plot.mark"));
        var rgba = (Rgba)(ColorRef)ColorToken.FromRgba(10, 20, 30, 40);
        Assert.That((rgba.R, rgba.G, rgba.B, rgba.A), Is.EqualTo(((byte)10, (byte)20, (byte)30, (byte)40)));
    }
}

internal static class TestNodeCommonExt
{
    public static string Id(this Node node) =>
        node switch
        {
            BoxNode n => n.Common.Id,
            TextNode n => n.Common.Id,
            ImageNode n => n.Common.Id,
            ButtonNode n => n.Common.Id,
            ToggleNode n => n.Common.Id,
            SliderNode n => n.Common.Id,
            TextInputNode n => n.Common.Id,
            SelectNode n => n.Common.Id,
            RepeatNode n => n.Common.Id,
            OverlayNode n => n.Common.Id,
            PlotNode n => n.Common.Id,
            EmbedNode n => n.Common.Id,
            UseNode n => n.Common.Id,
            _ => throw new InvalidOperationException($"Node {node.GetType().Name} has no Common"),
        };
}
