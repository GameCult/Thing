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
        Assert.That(nameRow.Children[0].Id(), Is.EqualTo("f.Name.label"));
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
        Assert.That(root.Children[0].Id(), Is.EqualTo("custom-name.row"));
        Assert.That(((BoxNode)root.Children[0]).Children[0].Id(), Is.EqualTo("custom-name.label"));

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
        Assert.That(orderCol.Children[0].Id(), Is.EqualTo("game.test.order.v1.ord:.item.OrderId"));

        var innerRepeat = (RepeatNode)orderCol.Children[2];
        Assert.That(innerRepeat.Common.Id, Is.EqualTo("game.test.order.v1.ord:.item.Lines"));
        Assert.That(((MemberIndex)innerRepeat.KeyMember.Steps[0]).Index, Is.EqualTo(0));

        var innerRow = (BoxNode)innerRepeat.Template;
        Assert.That(innerRow.Children[0].Id(), Is.EqualTo("game.test.order.v1.ord:.item.Lines.item.1"));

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
        Assert.That(root.Children[0].Id(), Is.EqualTo("f.Name"));
        Assert.That(root.Children[1].Id(), Is.EqualTo("f.Name.2"));
        Assert.That(root.Children[2].Id(), Is.EqualTo("root/text.2"));
        Assert.That(root.Children[3].Id(), Is.EqualTo("root/text.3"));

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
                Background = new SolidFill(ColorToken.Surface),
                Border = new Border(new SolidFill(ColorToken.ControlBorder), 1.0),
                Radii = CornerRadii.Uniform(4.0),
            };
            ui.Column(col =>
            {
                col.Text("T", TextToken.Title);
                col.Text("B", TextToken.Body);
                col.Text("X", TextToken.Text);
                col.Text("P", TextToken.Placeholder);
                col.Text("U", TextToken.Custom("my.style"));
                col.Overlay(ov => ov.Text("M"), _ => Reply.Complete(), modal: true);
            }, style);
            _ = s;
        });

        var box = (BoxNode)surface.Document.Root;
        Assert.That(((ThemeToken)((SolidFill)box.Paint.Background!).Color).Name, Is.EqualTo("thing.surface"));
        Assert.That(((ThemeToken)((SolidFill)box.Paint.Border!.Fill).Color).Name, Is.EqualTo("thing.control.border"));
        Assert.That(box.Paint.Radii.Tl, Is.EqualTo(4.0));
        Assert.That(((TextNode)box.Children[0]).StyleToken, Is.EqualTo("title"));
        Assert.That(((TextNode)box.Children[1]).StyleToken, Is.EqualTo("body"));
        Assert.That(((TextNode)box.Children[2]).StyleToken, Is.EqualTo("thing.text"));
        Assert.That(((TextNode)box.Children[3]).StyleToken, Is.EqualTo("thing.text.placeholder"));
        Assert.That(((TextNode)box.Children[4]).StyleToken, Is.EqualTo("my.style"));
        Assert.That(((OverlayNode)box.Children[5]).Modal, Is.True);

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
            PathNode n => n.Common.Id,
            _ => throw new InvalidOperationException($"Node {node.GetType().Name} has no Common"),
        };
}

public sealed class AuthoringSurfaceCoverageTests
{
    [Test]
    public void TokensAndLayoutStyle_LowerAllFieldsAndValidation()
    {
        Assert.Throws<ArgumentException>(() => ColorToken.Custom(""));
        Assert.Throws<ArgumentException>(() => TextToken.Custom(""));
        Assert.That(TextToken.Title.ToString(), Is.EqualTo("title"));

        var padAll = Pad.All(6);
        Assert.That(((DimensionPx)padAll.Top).Value, Is.EqualTo(6));
        var padSym = Pad.Symmetric(4, 8);
        Assert.That(((DimensionPx)padSym.Left).Value, Is.EqualTo(4));
        Assert.That(((DimensionPx)padSym.Top).Value, Is.EqualTo(8));
        var padOnly = Pad.Only(top: Dim.Percent(10), right: Dim.Fr(1), bottom: Dim.Content, left: Dim.Auto);
        Assert.That(((DimensionPercent)padOnly.Top).Value, Is.EqualTo(10));
        Assert.That(((DimensionFr)padOnly.Right).Value, Is.EqualTo(1));
        Assert.That(padOnly.Bottom, Is.TypeOf<DimensionContent>());
        Assert.That(padOnly.Left, Is.TypeOf<DimensionAuto>());

        Assert.That(((ThemeToken)(ColorRef)ColorToken.ScrollbarThumb).Name, Is.EqualTo("thing.scrollbar.thumb"));
        Assert.That(((ThemeToken)(ColorRef)ColorToken.Caret).Name, Is.EqualTo("thing.caret"));
        Assert.That(((ThemeToken)(ColorRef)ColorToken.Composition).Name, Is.EqualTo("thing.composition"));

        var style = new LayoutStyle
        {
            Display = new DisplayGrid(),
            Direction = new DirectionRowReverse(),
            Wrap = new WrapWrap(),
            GapX = Dim.Px(3),
            GapY = Dim.Px(5),
            Padding = padAll,
            Margin = padSym,
            Inset = padOnly,
            Width = Dim.Percent(50),
            Height = Dim.Content,
            MinWidth = Dim.Px(10),
            MinHeight = Dim.Px(20),
            MaxWidth = Dim.Px(200),
            MaxHeight = Dim.Px(300),
            Position = new PositionAbsolute(),
            Overflow = new OverflowScroll(),
            AlignItems = new ItemAlignCenter(),
            AlignSelf = new ItemAlignEnd(),
            AlignContent = new ContentAlignSpaceBetween(),
            JustifyContent = new ContentAlignCenter(),
            Grow = 2,
            Shrink = 0,
            Basis = Dim.Px(40),
            GridColumns = new Dimension[] { Dim.Fr(1), Dim.Fr(2) },
            GridRows = new Dimension[] { Dim.Auto },
            GridAutoFlow = new GridAutoFlowColumnDense(),
            GridAutoRows = Dim.Px(120),
            GridAutoFillMin = Dim.Px(200),
            GridColumnSpan = 2,
            GridRowSpan = 3,
            Background = new SolidFill(ColorToken.ControlFill),
            Border = new Border(new SolidFill(ColorToken.Focus), 2),
            Radii = CornerRadii.Uniform(8),
            Role = new RoleToolbar(),
        };

        var surface = ProviderSurface.Define("game.tok", "box", 1, "Box", ui =>
        {
            ui.Box(b =>
            {
                b.Grid(new Dimension[] { Dim.Fr(1) }, g => g.Text("cell"), new Dimension[] { Dim.Auto });
                b.Card(c => c.Text("card"));
                b.Section("Section", s => s.Text("body"));
                b.Row(r => r.Text("row"));
            }, style);
        });

        var box = (BoxNode)surface.Document.Root;
        Assert.That(box.Style.Display, Is.TypeOf<DisplayGrid>());
        Assert.That(box.Style.Direction, Is.TypeOf<DirectionRowReverse>());
        Assert.That(box.Style.Wrap, Is.TypeOf<WrapWrap>());
        Assert.That(((DimensionPx)box.Style.Gap.Width).Value, Is.EqualTo(3));
        Assert.That(((DimensionPx)box.Style.Gap.Height).Value, Is.EqualTo(5));
        Assert.That(((DimensionPercent)box.Style.Size.Width).Value, Is.EqualTo(50));
        Assert.That(box.Style.Position, Is.TypeOf<PositionAbsolute>());
        Assert.That(box.Style.Overflow, Is.TypeOf<OverflowScroll>());
        Assert.That(box.Style.Grow, Is.EqualTo(2));
        Assert.That(box.Style.Shrink, Is.EqualTo(0));
        Assert.That(box.Paint.Radii.Tl, Is.EqualTo(8));
        Assert.That(box.Paint.Border!.Width, Is.EqualTo(2));
        Assert.That(box.Role, Is.TypeOf<RoleToolbar>());
        Assert.That(box.Style.GridAutoFlow, Is.TypeOf<GridAutoFlowColumnDense>());
        Assert.That(((DimensionPx)box.Style.GridAutoRows).Value, Is.EqualTo(120));
        Assert.That(((DimensionPx)box.Style.GridAutoFillMin).Value, Is.EqualTo(200));
        Assert.That(box.Style.GridColumnSpan, Is.EqualTo(2));
        Assert.That(box.Style.GridRowSpan, Is.EqualTo(3));

        var bentoSurface = ProviderSurface.Define("game.tok", "bento", 1, "Bento", ui =>
        {
            ui.Bento(220, 140, 8, grid =>
            {
                grid.Card(c => c.Text("1x1"));
                grid.Card(c => c.Text("2x1"), new LayoutStyle { GridColumnSpan = 2, GridRowSpan = 1 });
                grid.Card(c => c.Text("1x2"), new LayoutStyle { GridColumnSpan = 1, GridRowSpan = 2 });
                grid.Card(c => c.Text("2x2"), new LayoutStyle { GridColumnSpan = 2, GridRowSpan = 2 });
            }, new LayoutStyle { Grow = 1 });
        });
        var bento = (BoxNode)bentoSurface.Document.Root;
        Assert.That(bento.Style.Display, Is.TypeOf<DisplayGrid>());
        Assert.That(bento.Style.GridAutoFlow, Is.TypeOf<GridAutoFlowRowDense>());
        Assert.That(bento.Style.Grow, Is.EqualTo(1));
        Assert.That(((DimensionPx)bento.Style.GridAutoFillMin).Value, Is.EqualTo(220));
        Assert.That(((DimensionPx)bento.Style.GridAutoRows).Value, Is.EqualTo(140));
        Assert.That(((DimensionPx)bento.Style.Gap.Width).Value, Is.EqualTo(8));
        Assert.That(((BoxNode)bento.Children[0]).Style.GridColumnSpan, Is.EqualTo(0));
        Assert.That(((BoxNode)bento.Children[1]).Style.GridColumnSpan, Is.EqualTo(2));
        Assert.That(((BoxNode)bento.Children[2]).Style.GridRowSpan, Is.EqualTo(2));
        Assert.That(((BoxNode)bento.Children[3]).Style.GridColumnSpan, Is.EqualTo(2));
        Assert.That(((BoxNode)bento.Children[3]).Style.GridRowSpan, Is.EqualTo(2));

        // Bento enforces DisplayGrid and GridAutoFlowRowDense even if caller passes overrides.
        var enforcedBento = ProviderSurface.Define("game.tok", "bento-enforced", 1, "BentoEnforced", ui =>
        {
            ui.Bento(220, 140, 8, grid => grid.Card(c => c.Text("x")), new LayoutStyle
            {
                Display = new DisplayFlex(),
                GridAutoFlow = new GridAutoFlowColumnDense(),
                Grow = 1,
            });
        });
        var enforcedBox = (BoxNode)enforcedBento.Document.Root;
        Assert.That(enforcedBox.Style.Display, Is.TypeOf<DisplayGrid>());
        Assert.That(enforcedBox.Style.GridAutoFlow, Is.TypeOf<GridAutoFlowRowDense>());
        Assert.That(enforcedBox.Style.Grow, Is.EqualTo(1));
    }

    [Test]
    public void ZeroContextUiBuilder_CoversAllContainersLeavesControlsAndButtons()
    {
        InputHandle<string>? tiForm = null;
        InputHandle<bool>? tgForm = null;
        InputHandle<double>? slForm = null;
        InputHandle<string>? selForm = null;
        InputHandle<AuthoringBindingAndWireExtraTests.ByteEnum>? enumForm = null;
        InputHandle<long>? longForm = null;
        InputHandle<float>? floatForm = null;
        InputHandle<double>? doubleForm = null;
        InputHandle<short>? shortForm = null;
        InputHandle<byte>? byteForm = null;
        InputHandle<int>? intSlider = null;
        InputHandle<long>? longSlider = null;
        InputHandle<float>? floatSlider = null;
        InputHandle<short>? shortSlider = null;
        InputHandle<byte>? byteLive = null;

        var liveResults = new List<string>();
        NodeHandle? anchorTarget = null;

        var surface = ProviderSurface.Define("game.zero", "all", 1, "All Zero", ui =>
        {
            var s = ui.State<AuthoringBindingAndWireExtraTests.AllNumericDoc>("num");
            var cmd = ui.Command(call => Reply.Fail($"cmd:{call.Source}"), id: "explicit-cmd");
            anchorTarget = ui.Text("Anchor").Visible(true).A11y("Anchor Label");

            ui.Column(col =>
            {
                col.Use(new CompositionRef("pub", "comp", 1), new[] { new Arg("x", new TextArg("v")) });
                col.Modal(m => m.Text("modal"), _ => Reply.Complete());
                col.Overlay(o => o.Text("anchored"), anchorTarget, _ => Reply.Complete());

                col.TextInput("init", out tiForm, placeholder: "ph", multiline: true);
                col.TextInput("init", (_, val) => { liveResults.Add($"ti:{val}"); return Reply.Complete(); });
                col.Toggle(false, out tgForm);
                col.Toggle(true, (_, val) => { liveResults.Add($"tg:{val}"); return Reply.Complete(); });
                col.Slider(5, 0, 10, out slForm, step: 0.5);
                col.Slider(5, 0, 10, (_, val) => { liveResults.Add($"sl:{val}"); return Reply.Complete(); });
                col.Select(s.Bind(x => x.Text), new[] { new SelectOption("a", "A") }, out selForm);
                col.Select(s.Bind(x => x.Text), new[] { new SelectOption("a", "A") }, (_, val) => { liveResults.Add($"sel:{val}"); return Reply.Complete(); });
                col.Select(s.Bind(x => x.SmallEnum), out enumForm); // byte enum -> Wait: SmallEnum is ByteEnum, RoleKind tested below

                col.Field(s.Bind(x => x.Text), out _);
                col.Field(s.Bind(x => x.Text), (_, v) => { liveResults.Add($"fs:{v}"); return Reply.Complete(); });
                col.Field(s.Bind(x => x.Text), new[] { new SelectOption("x", "X") }, out _);
                col.Field(s.Bind(x => x.Text), new[] { new SelectOption("x", "X") }, (_, v) => { liveResults.Add($"fso:{v}"); return Reply.Complete(); });
                col.Field(s.Bind(x => x.Text), new[] { "p", "q" }, (_, v) => { liveResults.Add($"fs2:{v}"); return Reply.Complete(); });
                col.Field(s.Bind(x => x.Flag), (_, v) => { liveResults.Add($"fb:{v}"); return Reply.Complete(); });
                col.Field(s.Bind(x => x.SmallEnum), (_, v) => { liveResults.Add($"fe:{v}"); return Reply.Complete(); });

                col.Field(s.Bind(x => x.I), (_, v) => { liveResults.Add($"fi:{v}"); return Reply.Complete(); });
                col.Field(s.Bind(x => x.I), 0, 10, out intSlider);
                col.Field(s.Bind(x => x.I), 0, 10, (_, v) => { liveResults.Add($"fis:{v}"); return Reply.Complete(); });

                col.Field(s.Bind(x => x.L), out longForm);
                col.Field(s.Bind(x => x.L), (_, v) => { liveResults.Add($"fl:{v}"); return Reply.Complete(); });
                col.Field(s.Bind(x => x.L), 0, 10, out longSlider);
                col.Field(s.Bind(x => x.L), 0, 10, (_, v) => { liveResults.Add($"fls:{v}"); return Reply.Complete(); });

                col.Field(s.Bind(x => x.F), out floatForm);
                col.Field(s.Bind(x => x.F), (_, v) => { liveResults.Add($"ff:{v}"); return Reply.Complete(); });
                col.Field(s.Bind(x => x.F), 0, 1, out floatSlider);
                col.Field(s.Bind(x => x.F), 0, 1, (_, v) => { liveResults.Add($"ffs:{v}"); return Reply.Complete(); });

                col.Field(s.Bind(x => x.D), out doubleForm);
                col.Field(s.Bind(x => x.D), (_, v) => { liveResults.Add($"fd:{v}"); return Reply.Complete(); });
                col.Field(s.Bind(x => x.D), 0, 1, (_, v) => { liveResults.Add($"fds:{v}"); return Reply.Complete(); });

                col.Field(s.Bind(x => x.S), out shortForm);
                col.Field(s.Bind(x => x.S), (_, v) => { liveResults.Add($"fsh:{v}"); return Reply.Complete(); });
                col.Field(s.Bind(x => x.S), 0, 10, out shortSlider);
                col.Field(s.Bind(x => x.S), 0, 10, (_, v) => { liveResults.Add($"fshs:{v}"); return Reply.Complete(); });

                col.Field(s.Bind(x => x.B), out byteForm);
                byteLive = col.Field(s.Bind(x => x.B), (_, v) => { liveResults.Add($"fby:{v}"); return Reply.Complete(); });
                col.Field(s.Bind(x => x.B), 0, 10, out var byteSliderNode);
                _ = byteSliderNode;
                col.Field(s.Bind(x => x.B), 0, 10, (_, v) => { liveResults.Add($"fbys:{v}"); return Reply.Complete(); });

                col.Button("C0", _ => Reply.Complete());
                col.Button("C1", tiForm, (_, v1) => Reply.Pending(v1));
                col.Button("C2", tiForm, tgForm, (_, v1, v2) => Reply.Pending($"{v1}:{v2}"));
                col.Button("C3", tiForm, tgForm, slForm, (_, v1, v2, v3) => Reply.Pending($"{v1}:{v2}:{v3}"));
                col.Button("C4", tiForm, tgForm, slForm, selForm, (_, v1, v2, v3, v4) => Reply.Pending($"{v1}:{v2}:{v3}:{v4}"));
                col.Button(b => b.Text("CustomBtn"), call => Reply.Pending(call.TryGet(tiForm, out var x) ? x : "none"));
                col.Button("ByCmd", cmd);
            });
            _ = enumForm;
        });

        Assert.That(surface.Document.Commands.Any(c => c.Id == "explicit-cmd"), Is.True);
        Assert.That(longForm!.Id, Is.Not.Empty);
        Assert.That(floatForm!.Id, Is.Not.Empty);
        Assert.That(doubleForm!.Id, Is.Not.Empty);
        Assert.That(shortForm!.Id, Is.Not.Empty);
        Assert.That(byteForm!.Id, Is.Not.Empty);
        Assert.That(intSlider!.Id, Is.Not.Empty);
        Assert.That(longSlider!.Id, Is.Not.Empty);
        Assert.That(floatSlider!.Id, Is.Not.Empty);
        Assert.That(shortSlider!.Id, Is.Not.Empty);
        Assert.That(anchorTarget!.Id, Is.Not.Empty);

        // Post-build mutation of NodeHandle must fail
        Assert.Throws<InvalidOperationException>(() => tiForm!.WithId("late"));
        Assert.Throws<InvalidOperationException>(() => tiForm!.Visible(false));
        Assert.Throws<InvalidOperationException>(() => tiForm!.A11y("late"));

        // Verify Unit equality
        var u1 = Unit.Value;
        var u2 = new Unit();
        Assert.That(u1 == u2, Is.True);
        Assert.That(u1 != u2, Is.False);
        Assert.That(u1.Equals((object)u2), Is.True);
        Assert.That(u1.GetHashCode(), Is.EqualTo(0));
        Assert.That(u1.ToString(), Is.EqualTo("()"));

        // Exercise live dispatch across numeric & enum fields
        var byteCmd = surface.Document.Commands.First(c => c.Captures.Contains(byteLive!.Id));
        var inv = new CommandInvocation(
            "inv-z",
            surface.Document.RecordKey,
            surface.Document.Version,
            byteCmd.Id,
            new RecordPayload("", Array.Empty<byte>()),
            new[] { new CapturedInput(byteCmd.Captures[0], new NumberValue(7)) },
            "c",
            "t",
            null,
            "s",
            Array.Empty<string>());
        Assert.That(surface.HandleInvocation(inv).Outcome, Is.TypeOf<CompletedOutcome>());
        Assert.That(liveResults, Does.Contain("fby:7"));
    }

    [Test]
    public void InputUnpacker_SurfaceGuards_AndBuilderValidationEdgeCases()
    {
        // Unpack all CultInspectorModel numeric types + enums via Inspect live onChange + Button<T1>
        var inspectedValues = new Dictionary<string, object?>();
        InspectorHandle? insp = null;
        var inspSurface = ProviderSurface.Define("game.inspunpack", "iu", 1, "InspUnpack", ui =>
        {
            var s = ui.State<AuthoringBindingAndWireExtraTests.AllNumericDoc>("d");
            insp = ui.Inspect(s, (_, change) =>
            {
                inspectedValues[change.MemberName] = change.Value;
                return Reply.Pending(change.MemberName);
            });
        });

        foreach (var (propName, val) in new (string, InputValue)[]
        {
            ("B", new NumberValue(1)),
            ("Sb", new NumberValue(-2)),
            ("S", new NumberValue(-300)),
            ("Us", new NumberValue(400)),
            ("I", new NumberValue(500)),
            ("Ui", new NumberValue(600)),
            ("L", new NumberValue(700)),
            ("F", new NumberValue(1.5)),
            ("D", new NumberValue(2.5)),
            ("SmallEnum", new ChoiceValue("2")),
        })
        {
            var nodeId = insp!.Members[propName].Id;
            var cmdId = inspSurface.Document.Commands.First(c => c.Captures.Contains(nodeId)).Id;
            var r = inspSurface.HandleInvocation(new CommandInvocation(
                "i", inspSurface.Document.RecordKey, inspSurface.Document.Version,
                cmdId, new RecordPayload("", Array.Empty<byte>()), new[] { new CapturedInput(nodeId, val) },
                "c", "t", null, "s", Array.Empty<string>()));
            Assert.That(r.Outcome, Is.TypeOf<PendingOutcome>(), propName);
        }

        Assert.That(inspectedValues["B"], Is.EqualTo((byte)1));
        Assert.That(inspectedValues["Sb"], Is.EqualTo((sbyte)-2));
        Assert.That(inspectedValues["S"], Is.EqualTo((short)-300));
        Assert.That(inspectedValues["Us"], Is.EqualTo((ushort)400));
        Assert.That(inspectedValues["I"], Is.EqualTo(500));
        Assert.That(inspectedValues["Ui"], Is.EqualTo(600u));
        Assert.That(inspectedValues["L"], Is.EqualTo(700L));

        // Now test error unpacks via Button<T1> dispatch
        InputHandle<int>? intH = null;
        InputHandle<float>? floatH = null;
        InputHandle<AuthoringBindingAndWireExtraTests.ByteEnum>? enumH = null;
        InputHandle<string>? strH = null;
        InputHandle<bool>? boolH = null;

        var unpackSurface = ProviderSurface.Define("game.unpack", "u", 1, "Unpack", ui =>
        {
            var s = ui.State<AuthoringBindingAndWireExtraTests.AllNumericDoc>("d");
            ui.Column(c =>
            {
                c.Field(s.Bind(x => x.I), out intH);
                c.Field(s.Bind(x => x.F), out floatH);
                c.Field(s.Bind(x => x.SmallEnum), out enumH);
                c.Field(s.Bind(x => x.Text), out strH);
                c.Field(s.Bind(x => x.Flag), out boolH);

                c.Button("GoInt", intH, (_, v) => Reply.Pending(v.ToString()), id: "bi");
                c.Button("GoFloat", floatH, (_, v) => Reply.Pending(v.ToString()), id: "bf");
                c.Button("GoEnum", enumH, (_, v) => Reply.Pending(v.ToString()), id: "be");
                c.Button("GoStr", strH, (_, v) => Reply.Pending(v), id: "bs");
                c.Button("GoBool", boolH, (_, v) => Reply.Pending(v.ToString()), id: "bb");
            });
        });

        CommandResult Invoke(string cmd, CapturedInput[] caps) =>
            unpackSurface.HandleInvocation(new CommandInvocation(
                "i", unpackSurface.Document.RecordKey, unpackSurface.Document.Version,
                cmd, new RecordPayload("", Array.Empty<byte>()), caps, "c", "t", null, "s", Array.Empty<string>()));

        // Valid unpacks
        Assert.That(Invoke("be.activate", new[] { new CapturedInput(enumH!.Id, new ChoiceValue("2")) }).Outcome, Is.TypeOf<PendingOutcome>());
        Assert.That(Invoke("bf.activate", new[] { new CapturedInput(floatH!.Id, new NumberValue(1.5)) }).Outcome, Is.TypeOf<PendingOutcome>());
        Assert.That(Invoke("bs.activate", new[] { new CapturedInput(strH!.Id, new ChoiceValue("picked")) }).Outcome, Is.TypeOf<PendingOutcome>());

        // Error unpacks -> FailedOutcome without canary echo
        Assert.That(Invoke("bi.activate", Array.Empty<CapturedInput>()).Outcome, Is.TypeOf<FailedOutcome>()); // missing capture
        Assert.That(Invoke("bi.activate", new[] { new CapturedInput(intH!.Id, new TextValue("bad")) }).Outcome, Is.TypeOf<FailedOutcome>());
        Assert.That(Invoke("bi.activate", new[] { new CapturedInput(intH!.Id, new NumberValue(double.NaN)) }).Outcome, Is.TypeOf<FailedOutcome>());
        Assert.That(Invoke("bi.activate", new[] { new CapturedInput(intH!.Id, new NumberValue(1e20)) }).Outcome, Is.TypeOf<FailedOutcome>());
        Assert.That(Invoke("bf.activate", new[] { new CapturedInput(floatH!.Id, new NumberValue(1e40)) }).Outcome, Is.TypeOf<FailedOutcome>());
        Assert.That(Invoke("be.activate", new[] { new CapturedInput(enumH!.Id, new TextValue("1")) }).Outcome, Is.TypeOf<FailedOutcome>());
        Assert.That(Invoke("be.activate", new[] { new CapturedInput(enumH!.Id, new ChoiceValue("99")) }).Outcome, Is.TypeOf<FailedOutcome>());
        Assert.That(Invoke("be.activate", new[] { new CapturedInput(enumH!.Id, new ChoiceValue("999999")) }).Outcome, Is.TypeOf<FailedOutcome>());
        Assert.That(Invoke("bs.activate", new[] { new CapturedInput(strH!.Id, new NumberValue(1)) }).Outcome, Is.TypeOf<FailedOutcome>());
        Assert.That(Invoke("bb.activate", new[] { new CapturedInput(boolH!.Id, new TextValue("true")) }).Outcome, Is.TypeOf<FailedOutcome>());

        // Builder & surface validation errors
        Assert.Throws<InvalidOperationException>(() => ProviderSurface.Define("p", "empty", 1, "E", _ => { }));
        Assert.Throws<ThingDomainException>(() => ProviderSurface.Define("p", "bad.seg", 1, "E", ui => ui.Text("x")));
        Assert.Throws<ThingDomainException>(() => ProviderSurface.Define("p", "ok", -1, "E", ui => ui.Text("x")));
        Assert.Throws<ArgumentException>(() => ProviderSurface.Define("p", "ok", 1, "E", ui => ui.Command("_thing.draft", _ => Reply.Complete())));
        Assert.Throws<InvalidOperationException>(() => ProviderSurface.Define("p", "ok", 1, "E", ui =>
        {
            ui.Command("dup", _ => Reply.Complete());
            ui.Command("dup", _ => Reply.Complete());
            ui.Text("x");
        }));
        Assert.Throws<InvalidOperationException>(() => ProviderSurface.Define("p", "ok", 1, "E", ui =>
        {
            var col = ui.Records<AuthoringBindingAndWireTests.HeroProfile>();
            ui.Repeat(col, h => h.Name, (_, _) => { });
        }));
    }
}

public sealed class AuthoringSurfaceDeepAssertionTests
{
    public enum ULongEnum : ulong { One = 1, Big = 5000000000UL }
    public enum SignedEnum : sbyte { Neg = -1, Zero = 0, Pos = 1 }

    [CultDocument("game.test.enumkinds", "game.test.enumkinds.v1")]
    [MessagePackObject]
    public sealed class EnumKindsDoc
    {
        [Key(0)] public ULongEnum UEnum { get; set; }
        [Key(1)] public SignedEnum SEnum { get; set; }
        [Key(2)] public AuthoringBindingAndWireExtraTests.PermFlags Flags { get; set; }
        [Key(3)] [CultInspectorTextArea] public string Notes { get; set; } = "";
        [Key(4)] [CultInspectorRange(10, 50)] public int Meter { get; set; }
    }

    [Test]
    public void DetailedNodeFields_CommandCallProps_AndProviderSurfaceMultiAndLeafRoots()
    {
        // Single non-box root node
        var leafRoot = ProviderSurface.Define("p", "leaf", 0, "Leaf", ui => ui.Text("Only", TextToken.Text, wrap: false, maxLines: 2, selectable: true));
        var leafText = (TextNode)leafRoot.Document.Root;
        Assert.That(leafText.Common.Id, Is.EqualTo("text.0"));
        Assert.That(leafText.Wrap, Is.False);
        Assert.That(leafText.MaxLines, Is.EqualTo(2));
        Assert.That(leafText.Selectable, Is.True);
        Assert.That(leafRoot.Document.Version, Is.EqualTo(0));

        // Multi-root auto-wrapped in "root" BoxNode + null/bad guards
        var multiRoot = ProviderSurface.Define("p", "multi", 1, "Multi", ui =>
        {
            var s = ui.State<EnumKindsDoc>("ek");
            ui.Text("A");
            ui.Field(s.Bind(x => x.Notes), out var notesH);
            ui.Field(s.Bind(x => x.Meter), out var meterH);
            ui.Field(s.Bind(x => x.UEnum), out var uEnumH);
            ui.Field(s.Bind(x => x.SEnum), out var sEnumH);
            ui.Button("Confirm", uEnumH, (call, uVal) =>
            {
                Assert.That(call.Client, Is.EqualTo("c1"));
                Assert.That(call.IssuedAt, Is.EqualTo("t1"));
                Assert.That(call.Delegation, Is.EqualTo("del1"));
                Assert.That(call.ItemKey, Is.Null);
                return Reply.Pending($"{uVal}:{call.TryGet(sEnumH, out _)}");
            }, enabled: false, confirm: "Confirm?");
            _ = (notesH, meterH);
        });

        var multiBox = (BoxNode)multiRoot.Document.Root;
        Assert.That(multiBox.Common.Id, Is.EqualTo("root"));
        var notesInput = (TextInputNode)((BoxNode)multiBox.Children[1]).Children[1];
        Assert.That(notesInput.Multiline, Is.True);
        var meterSlider = (SliderNode)((BoxNode)multiBox.Children[2]).Children[1];
        Assert.That((meterSlider.Min, meterSlider.Max), Is.EqualTo((10.0, 50.0)));
        var confirmBtn = (ButtonNode)multiBox.Children[5];
        Assert.That(((BoolLiteral)confirmBtn.Enabled).Value, Is.False);
        var btnDecl = multiRoot.Document.Commands.Single(c => c.Confirm == "Confirm?");
        Assert.That(btnDecl.Confirm, Is.EqualTo("Confirm?"));

        var uInv = new CommandInvocation("i", multiRoot.Document.RecordKey, multiRoot.Document.Version, btnDecl.Id,
            new RecordPayload("", Array.Empty<byte>()),
            new[] { new CapturedInput("ek.UEnum", new ChoiceValue("5000000000")) },
            "c1", "t1", "del1", confirmBtn.Common.Id, Array.Empty<string>());
        var uRes = multiRoot.HandleInvocation(uInv, seq: 3);
        Assert.That(uRes.Seq, Is.EqualTo(3));
        Assert.That(((PendingOutcome)uRes.Outcome).Message, Is.EqualTo("Big:False"));

        // Reply.Deny without target + handler throwing ThingDomainException + null invocation checks
        var errSurface = ProviderSurface.Define("p", "err", 1, "Err", ui =>
        {
            ui.Column(c =>
            {
                c.Button("DenyNoTarget", _ => Reply.Deny("nope"), id: "d1");
                c.Button("ThrowDomain", _ => throw new ThingDomainException("Slot", "bound"), id: "d2");
            });
        });
        var denyRes = errSurface.HandleInvocation(new CommandInvocation("i", errSurface.Document.RecordKey, 1, "d1.activate",
            new RecordPayload("", Array.Empty<byte>()), Array.Empty<CapturedInput>(), "c", "t", null, "d1", Array.Empty<string>()));
        Assert.That(((DeniedOutcome)denyRes.Outcome).Node, Is.Null);
        var throwRes = errSurface.HandleInvocation(new CommandInvocation("i", errSurface.Document.RecordKey, 1, "d2.activate",
            new RecordPayload("", Array.Empty<byte>()), Array.Empty<CapturedInput>(), "c", "t", null, "d2", Array.Empty<string>()));
        Assert.That(throwRes.Outcome, Is.TypeOf<FailedOutcome>());

        Assert.Throws<ArgumentNullException>(() => errSurface.HandleInvocation(null!));
        Assert.Throws<ThingDomainException>(() => errSurface.HandleInvocation(denyRes.InvocationId == "i" ? new CommandInvocation("i", errSurface.Document.RecordKey, 1, "d1.activate", new RecordPayload("", Array.Empty<byte>()), Array.Empty<CapturedInput>(), "c", "t", null, "d1", Array.Empty<string>()) : null!, seq: 0));
        Assert.Throws<ArgumentNullException>(() => errSurface.HandleInvocationWire(null!));
    }

    [Test]
    public void DetailAssertions_OnCardsSectionsImagesPlotsEmbedsStdNodesAndHandles()
    {
        NodeHandle? handleBeforeBuild = null;
        CommandHandle? cmdBeforeBuild = null;

        var surface = ProviderSurface.Define("p", "details", 1, "Details", ui =>
        {
            var s = ui.State<AuthoringSurfaceAndDispatchTests.FormState>("f");
            cmdBeforeBuild = ui.Command("my-cmd", _ => Reply.Complete());
            Assert.That(cmdBeforeBuild.Id, Is.EqualTo("my-cmd"));

            ui.Column(col =>
            {
                handleBeforeBuild = col.Text("pre");
                Assert.Throws<InvalidOperationException>(() => _ = handleBeforeBuild.Id);

                col.Card(c => c.Text("inside"), id: "my-card");
                col.Section("My Sec", sec => sec.Text("body"), id: "my-sec");
                col.Image("cat", "logo", "Logo Alt", new ImageFitCover(), id: "my-img");
                col.Plot(s.Bind(x => x.History), new PlotMarkBar(), xMin: 0, xMax: 10, yMin: -1, yMax: 1, id: "my-plot");
                col.Embed("web", "frame-1", 640, 480, id: "my-embed");
                col.StdStat("Level", s.Bind(x => x.Age).Format(0), id: "my-stat");
                col.StdCard("Std Card", body => body.Text("slot-child"), id: "my-std-card");
                col.Spacer(Dim.Px(16), grow: 0.5, id: "my-spacer");
            });
        });

        var root = (BoxNode)surface.Document.Root;
        Assert.That(handleBeforeBuild!.Id, Is.EqualTo("root/text.0"));

        var card = (BoxNode)root.Children[1];
        Assert.That(((ThemeToken)((SolidFill)card.Paint.Background!).Color).Name, Is.EqualTo("thing.surface"));
        Assert.That(card.Paint.Radii.Tl, Is.EqualTo(6.0));
        Assert.That(card.Role, Is.TypeOf<RoleRegion>());

        var sec = (BoxNode)root.Children[2];
        Assert.That(((TextNode)sec.Children[0]).StyleToken, Is.EqualTo("title"));
        Assert.That(((TextLiteral)((TextNode)sec.Children[0]).Content).Value, Is.EqualTo("My Sec"));

        var img = (ImageNode)root.Children[3];
        Assert.That((img.Catalog, img.Asset), Is.EqualTo(("cat", "logo")));
        Assert.That(img.Fit, Is.TypeOf<ImageFitCover>());
        Assert.That(((TextLiteral)img.Alt).Value, Is.EqualTo("Logo Alt"));

        var plot = (PlotNode)root.Children[4];
        Assert.That(plot.Mark, Is.TypeOf<PlotMarkBar>());
        Assert.That((plot.XMin, plot.XMax, plot.YMin, plot.YMax), Is.EqualTo((0.0, 10.0, -1.0, 1.0)));

        var embed = (EmbedNode)root.Children[5];
        Assert.That((embed.SlotKind, embed.SlotId, embed.Width, embed.Height), Is.EqualTo(("web", "frame-1", 640.0, 480.0)));

        var stat = (UseNode)root.Children[6];
        Assert.That((stat.Composition.Publisher, stat.Composition.Name, stat.Composition.Version), Is.EqualTo(("thing.std", "stat", 1L)));
        Assert.That(stat.Args, Has.Length.EqualTo(2));

        var stdCard = (UseNode)root.Children[7];
        Assert.That((stdCard.Composition.Publisher, stdCard.Composition.Name, stdCard.Composition.Version), Is.EqualTo(("thing.std", "card", 1L)));
        Assert.That(((SlotArg)stdCard.Args[1].Value).Nodes[0].Id(), Is.Not.Empty);
        Assert.That(((TextLiteral)((TextNode)((SlotArg)stdCard.Args[1].Value).Nodes[0]).Content).Value, Is.EqualTo("slot-child"));

        var spacer = (BoxNode)root.Children[8];
        Assert.That(spacer.Style.Grow, Is.EqualTo(0.5));
        Assert.That(spacer.Style.Shrink, Is.EqualTo(0.0));
        Assert.That(((DimensionPx)spacer.Style.Size.Width).Value, Is.EqualTo(16.0));
    }

    [Test]
    public void KillRemainingSurvivors_AcrossControlsTokensUiBuilderAndProviderSurface()
    {
        // 1. Custom ThingWire + ProviderSurface validation + auto-named CommandHandle + Context check
        var customWire = ThingWire.ForTypes();
        var handlerCalled = false;
        CommandHandle? autoCmd = null;
        NodeHandle? anchorNode = null;
        InputHandle<string>? stdCardInput = null;

        var surface = ProviderSurface<Dictionary<string, string>>.Define("p", "kill", 2, "Kill", ui =>
        {
            var s = ui.State<AuthoringSurfaceAndDispatchTests.FormState>("f");
            var orders = ui.Records<AuthoringSurfaceAndDispatchTests.OrderDoc>(); // empty keyPrefix
            autoCmd = ui.Command((ctx, call) =>
            {
                handlerCalled = true;
                return Reply.OpenSurface($"thing:surface:{call.Context["next"]}", sourceVersion: 9, clearDrafts: false);
            });

            ui.Column(col =>
            {
                anchorNode = col.Text("Anchor");
                col.Overlay(o => o.Text("Anchored"), anchorNode, (_, _) => Reply.Complete());
                col.Card(c => c.Text("DefaultCard"));
                col.Section("DefaultSec", sec => sec.Text("Body"));
                col.Grid(new Dimension[] { Dim.Fr(1) }, g => g.Text("G"), new Dimension[] { Dim.Px(24) });
                col.StdCard("MultiSlot", body =>
                {
                    body.Text("SlotA");
                    body.Field(s.Bind(x => x.Name), out stdCardInput);
                });
                col.Repeat(orders, o => o.OrderId, (rUi, item) =>
                {
                    rUi.Text(item.Bind(o => o.OrderId));
                    rUi.Text("SecondInRepeat");
                });
                col.Field(s.Bind(x => x.Age), 0, 5, out var ageRange);
                col.Button("GoAuto", autoCmd);
                col.Button("CapList", (_, call) => Reply.Pending(call.Get(stdCardInput!)), captures: new NodeHandle[] { stdCardInput! });
                _ = ageRange;
            }, new LayoutStyle { Gap = 12, Border = new Border(new SolidFill(ColorToken.Error), 0) });
        }, wire: customWire);

        Assert.That(surface.Wire, Is.SameAs(customWire));
        Assert.That(surface.Wire.Registry.AllDescriptors.Any(d => d.DocumentType == typeof(AuthoringSurfaceAndDispatchTests.FormState)), Is.True);
        Assert.That(surface.Wire.Registry.AllDescriptors.Any(d => d.DocumentType == typeof(AuthoringSurfaceAndDispatchTests.OrderDoc)), Is.True);
        Assert.That(autoCmd!.Id, Is.EqualTo("command.command"));

        var root = (BoxNode)surface.Document.Root;
        Assert.That(((DimensionPx)root.Style.Gap.Width).Value, Is.EqualTo(12));
        Assert.That(((DimensionPx)root.Style.Gap.Height).Value, Is.EqualTo(12));
        Assert.That(root.Paint.Border!.Width, Is.EqualTo(0));

        var anchoredOverlay = (OverlayNode)root.Children[1];
        Assert.That(anchoredOverlay.Anchor, Is.TypeOf<AnchorNode>());
        Assert.That(((AnchorNode)anchoredOverlay.Anchor).Node, Is.EqualTo(anchorNode!.Id));

        var defaultCard = (BoxNode)root.Children[2];
        Assert.That(((DimensionPx)defaultCard.Style.Padding.Top).Value, Is.EqualTo(12));
        Assert.That(defaultCard.Paint.Border!.Width, Is.EqualTo(1.0));

        var grid = (BoxNode)root.Children[4];
        Assert.That(grid.Style.GridColumns, Has.Length.EqualTo(1));
        Assert.That(grid.Style.GridRows, Has.Length.EqualTo(1));

        var stdCard = (UseNode)root.Children[5];
        Assert.That(((SlotArg)stdCard.Args[1].Value).Nodes, Has.Length.EqualTo(2));

        var multiRepeat = (RepeatNode)root.Children[6];
        Assert.That(multiRepeat.Common.Id, Is.EqualTo("game.test.order.v1"));
        Assert.That(multiRepeat.Template, Is.TypeOf<BoxNode>());

        var ageSlider = (SliderNode)((BoxNode)root.Children[7]).Children[1];
        Assert.That((ageSlider.Min, ageSlider.Max), Is.EqualTo((0.0, 5.0)));

        var capBtnDecl = surface.Document.Commands.Single(c => c.Captures.Contains(stdCardInput!.Id));
        Assert.That(capBtnDecl.Captures, Is.EqualTo(new[] { stdCardInput!.Id }));

        // Verify seq: 0 throws BEFORE handler runs
        Assert.Throws<ThingDomainException>(() => surface.HandleInvocation(
            new Dictionary<string, string>(),
            new CommandInvocation("i", surface.Document.RecordKey, 2, autoCmd.Id,
                new RecordPayload("", Array.Empty<byte>()), Array.Empty<CapturedInput>(), "c", "t", null, "s", Array.Empty<string>()),
            seq: 0));
        Assert.That(handlerCalled, Is.False);

        // Verify handler Context + OpenSurface(sourceVersion: 9, clearDrafts: false)
        var okRes = surface.HandleInvocation(
            new Dictionary<string, string> { ["next"] = "p.next" },
            new CommandInvocation("i", surface.Document.RecordKey, 2, autoCmd.Id,
                new RecordPayload("", Array.Empty<byte>()), Array.Empty<CapturedInput>(), "c", "t", null, "s", Array.Empty<string>()),
            seq: 1);
        Assert.That(handlerCalled, Is.True);
        var completed = (CompletedOutcome)okRes.Outcome;
        Assert.That((completed.SourceVersion, completed.ClearDrafts), Is.EqualTo(((long?)9, false)));

        // 2. Button 2/3/4 Captures check on SurfaceDocument.Commands
        InputHandle<string>? b1 = null;
        InputHandle<int>? b2 = null;
        InputHandle<bool>? b3 = null;
        InputHandle<AuthoringSurfaceAndDispatchTests.RoleKind>? b4 = null;
        var capSurface = ProviderSurface.Define("p", "caps", 1, "Caps", ui =>
        {
            var s = ui.State<AuthoringSurfaceAndDispatchTests.FormState>("f");
            ui.Column(c =>
            {
                c.Field(s.Bind(x => x.Name), out b1);
                c.Field(s.Bind(x => x.Age), out b2);
                c.Field(s.Bind(x => x.Enabled), out b3);
                c.Field(s.Bind(x => x.Role), out b4);
                c.Button("2", b1, b2, (_, _, _) => Reply.Complete(), id: "c2");
                c.Button("3", b1, b2, b3, (_, _, _, _) => Reply.Complete(), id: "c3");
                c.Button("4", b1, b2, b3, b4, (_, _, _, _, _) => Reply.Complete(), id: "c4");
            });
        });
        Assert.That(capSurface.Document.Commands.Single(c => c.Id == "c2.activate").Captures, Is.EqualTo(new[] { b1!.Id, b2!.Id }));
        Assert.That(capSurface.Document.Commands.Single(c => c.Id == "c3.activate").Captures, Is.EqualTo(new[] { b1!.Id, b2!.Id, b3!.Id }));
        Assert.That(capSurface.Document.Commands.Single(c => c.Id == "c4.activate").Captures, Is.EqualTo(new[] { b1!.Id, b2!.Id, b3!.Id, b4!.Id }));

        // 3. Duplicate explicit IDs inside Field, Repeat, and StdCard slot must fail loudly
        Assert.Throws<InvalidOperationException>(() => ProviderSurface.Define("p", "d1", 1, "D", ui =>
        {
            var s = ui.State<AuthoringSurfaceAndDispatchTests.FormState>("f");
            ui.Column(c => { c.Text("A", id: "dup"); c.Field(s.Bind(x => x.Name), out _).WithId("dup"); });
        }));
        Assert.Throws<InvalidOperationException>(() => ProviderSurface.Define("p", "d2", 1, "D", ui =>
        {
            var orders = ui.Records<AuthoringSurfaceAndDispatchTests.OrderDoc>();
            ui.Column(c => { c.Text("A", id: "dup"); c.Repeat(orders, o => o.OrderId, (r, i) => r.Text(i.Bind(x => x.OrderId), id: "dup")); });
        }));
        Assert.Throws<InvalidOperationException>(() => ProviderSurface.Define("p", "d3", 1, "D", ui =>
        {
            ui.Column(c => { c.Text("A", id: "dup"); c.StdCard("C", b => b.Text("B", id: "dup")); });
        }));

        // 4. Reply validation & InputValueUnpacker infinity/overflow/[Flags]
        Assert.Throws<ThingDomainException>(() => Reply.Deny(null!));
        Assert.Throws<ThingDomainException>(() => Reply.Fail(null!));
        Assert.Throws<ThingDomainException>(() => Reply.Pending(null!));
        Assert.Throws<ThingDomainException>(() => Reply.OpenSurface(null!));
        Assert.Throws<ThingDomainException>(() => Reply.OpenExternal(null!, autoCmd));
        Assert.Throws<ArgumentNullException>(() => Reply.OpenExternal("https://a.test", null!));
        Assert.Throws<ThingDomainException>(() => ProviderSurface.Define(null!, "ok", 1, "T", ui => ui.Text("x")));
        Assert.Throws<ThingDomainException>(() => ProviderSurface.Define("p", "ok", 1, null!, ui => ui.Text("x")));
        Assert.Throws<ArgumentNullException>(() => ProviderSurface.Define("p", "ok", 1, "T", null!));
        Assert.Throws<ArgumentNullException>(() => ProviderSurface<int>.Define("p", "ok", 1, "T", null!));

        // 5. Infinity + integer overflows via Inspect live onChange + [Flags] enum via Button
        InspectorHandle? insp = null;
        InputHandle<AuthoringBindingAndWireExtraTests.PermFlags>? flagsH = null;
        var overSurface = ProviderSurface.Define("p", "over", 1, "Over", ui =>
        {
            var s = ui.State<AuthoringBindingAndWireExtraTests.AllNumericDoc>("a");
            ui.Column(c =>
            {
                insp = c.Inspect(s, (_, _) => Reply.Complete());
                c.Select(s.Bind(x => x.Perms), out flagsH);
                c.Button("Flags", flagsH, (_, f) => Reply.Pending(((int)f).ToString()), id: "bf");
            });
        });

        Assert.That(overSurface.HandleInvocation(new CommandInvocation("i", overSurface.Document.RecordKey, 1, "bf.activate",
            new RecordPayload("", Array.Empty<byte>()), new[] { new CapturedInput(flagsH!.Id, new ChoiceValue("3")) },
            "c", "t", null, "bf", Array.Empty<string>())).Outcome, Is.TypeOf<PendingOutcome>());

        foreach (var (name, badNum) in new (string, double)[]
        {
            ("B", 300),
            ("Sb", 200),
            ("S", 40000),
            ("Us", 70000),
            ("Ui", -1),
            ("L", 1e20),
            ("D", double.PositiveInfinity),
        })
        {
            var nid = insp!.Members[name].Id;
            var cid = overSurface.Document.Commands.First(c => c.Captures.Contains(nid)).Id;
            var r = overSurface.HandleInvocation(new CommandInvocation("i", overSurface.Document.RecordKey, 1, cid,
                new RecordPayload("", Array.Empty<byte>()), new[] { new CapturedInput(nid, new NumberValue(badNum)) },
                "c", "t", null, nid, Array.Empty<string>()));
            Assert.That(r.Outcome, Is.TypeOf<FailedOutcome>(), name);
        }

        // 6. Camel-split labels via Select<TEnum>
        var camelSurface = ProviderSurface.Define("p", "camel", 1, "Camel", ui =>
        {
            var s = ui.State<CamelLabelDoc>("c");
            ui.Select(s.Bind(x => x.Kind), out _);
        });
        var camelOpts = ((LiteralOptions)((SelectNode)camelSurface.Document.Root).Options).Options;
        Assert.That(camelOpts.Select(o => o.Label), Is.EqualTo(new[] { "HTTP Server v 1", "foo bar" }));
    }

    [Test]
    public void KillFinalBatchSurvivors_IdsTokensLabelsAndPrecision()
    {
        // 1. 3-way collision (.2, .3) + explicit node/cmd ID collision with auto-ID
        var idSurface = ProviderSurface.Define("p", "idkill", 1, "IdKill", ui =>
        {
            var s = ui.State<AuthoringSurfaceAndDispatchTests.FormState>("f");
            ui.Command("btn.activate", _ => Reply.Complete());
            ui.Column(col =>
            {
                col.Text("Explicit", id: "f.Name");
                col.Text(s.Bind(x => x.Name)); // collides with explicit f.Name -> f.Name.2
                col.Text(s.Bind(x => x.Name)); // collides -> f.Name.3
                col.Button("B", _ => Reply.Complete(), id: "btn"); // auto cmd btn.activate collides with explicit -> btn.activate.2
            });
        });

        var idRoot = (BoxNode)idSurface.Document.Root;
        Assert.That(idRoot.Children[0].Id(), Is.EqualTo("f.Name"));
        Assert.That(idRoot.Children[1].Id(), Is.EqualTo("f.Name.2"));
        Assert.That(idRoot.Children[2].Id(), Is.EqualTo("f.Name.3"));
        Assert.That(idSurface.Document.Commands.Select(c => c.Id), Is.EquivalentTo(new[] { "btn.activate", "btn.activate.2" }));

        // 2. Root StdCard with 2 slot children + Card Paint overrides
        var rootCard = ProviderSurface.Define("p", "rcard", 1, "RCard", ui =>
        {
            ui.StdCard("RootCard", body =>
            {
                body.Text("First");
                body.Card(c => c.Text("Inner"), new LayoutStyle
                {
                    Background = new SolidFill(ColorToken.Error),
                    Border = new Border(new SolidFill(ColorToken.Focus), 3),
                });
            });
        });
        var useRoot = (UseNode)rootCard.Document.Root;
        var slotNodes = ((SlotArg)useRoot.Args[1].Value).Nodes;
        Assert.That(slotNodes[0].Id(), Is.EqualTo("use.0/text.0"));
        Assert.That(slotNodes[1].Id(), Is.EqualTo("use.0/box.1"));
        var innerCard = (BoxNode)slotNodes[1];
        Assert.That(((ThemeToken)((SolidFill)innerCard.Paint.Background!).Color).Name, Is.EqualTo("thing.error"));
        Assert.That(((ThemeToken)((SolidFill)innerCard.Paint.Border!.Fill).Color).Name, Is.EqualTo("thing.focus"));
        Assert.That(innerCard.Paint.Border!.Width, Is.EqualTo(3));

        // 3. Field custom labels, [CultInspectorLabel], multiline override, placeholder, int vs double NumberFormat precision
        var fieldSurface = ProviderSurface.Define("p", "fkill", 1, "FKill", ui =>
        {
            var s = ui.State<AuthoringSurfaceAndDispatchTests.FormState>("f");
            var ek = ui.State<EnumKindsDoc>("ek");
            ui.Column(col =>
            {
                col.Field(s.Bind(x => x.Name), out _, label: "Custom Name", placeholder: "Enter...");
                col.Field(ek.Bind(x => x.Notes), out _, multiline: false); // overrides [CultInspectorTextArea]
                col.Field(s.Bind(x => x.Region), new[] { "a" }, out _, label: "Custom Select");
                col.Field(s.Bind(x => x.Enabled), out _, label: "Custom Bool");
                col.Field(s.Bind(x => x.Role), out _, label: "Custom Enum"); // uses Healer [CultInspectorLabel]
                col.Field(s.Bind(x => x.Age), out _, label: "Custom Int");
                col.Field(s.Bind(x => x.Ratio), out _);
                col.Field(s.Bind(x => x.Age), 0, 10, out _); // explicit range on non-range int
                col.Field(s.Bind(x => x.Ratio), 0, 1, out _);
            });
        });

        var fRoot = (BoxNode)fieldSurface.Document.Root;
        Assert.That(((TextLiteral)((TextNode)((BoxNode)fRoot.Children[0]).Children[0]).Content).Value, Is.EqualTo("Custom Name"));
        var f0Input = (TextInputNode)((BoxNode)fRoot.Children[0]).Children[1];
        Assert.That(((TextLiteral)f0Input.Placeholder).Value, Is.EqualTo("Enter..."));
        Assert.That(((TextInputNode)((BoxNode)fRoot.Children[1]).Children[1]).Multiline, Is.False);
        Assert.That(((TextLiteral)((TextNode)((BoxNode)fRoot.Children[2]).Children[0]).Content).Value, Is.EqualTo("Custom Select"));
        Assert.That(((TextLiteral)((TextNode)((BoxNode)fRoot.Children[3]).Children[0]).Content).Value, Is.EqualTo("Custom Bool"));
        Assert.That(((TextLiteral)((TextNode)((BoxNode)fRoot.Children[4]).Children[0]).Content).Value, Is.EqualTo("Custom Enum"));
        Assert.That(((TextLiteral)((TextNode)((BoxNode)fRoot.Children[5]).Children[0]).Content).Value, Is.EqualTo("Custom Int"));
        var intFmt = (NumberFormat)((TextSourceBound)((TextInputNode)((BoxNode)fRoot.Children[5]).Children[1]).Initial).Format!;
        Assert.That(intFmt.Precision, Is.EqualTo(0));
        var dblFmt = (NumberFormat)((TextSourceBound)((TextInputNode)((BoxNode)fRoot.Children[6]).Children[1]).Initial).Format!;
        Assert.That(dblFmt.Precision, Is.EqualTo(2));

        // 4. Null checks on NodeHandleExtensions & CommandCall.Get/TryGet
        Assert.Throws<ArgumentNullException>(() => ((NodeHandle)null!).WithId("x"));
        Assert.Throws<ArgumentNullException>(() => ((NodeHandle)null!).Visible(true));
        Assert.Throws<ArgumentNullException>(() => ((NodeHandle)null!).A11y("x"));

        var callSurface = ProviderSurface.Define("p", "callnull", 1, "CallNull", ui =>
        {
            ui.Button("Check", call =>
            {
                Assert.Throws<ArgumentNullException>(() => call.Get<string>(null!));
                Assert.Throws<ArgumentNullException>(() => call.TryGet<string>(null!, out _));
                return Reply.Complete();
            }, id: "chk");
        });
        callSurface.HandleInvocation(new CommandInvocation("i", callSurface.Document.RecordKey, 1, "chk.activate",
            new RecordPayload("", Array.Empty<byte>()), Array.Empty<CapturedInput>(), "c", "t", null, "chk", Array.Empty<string>()));
    }

    public enum CamelTestEnum { HTTPServer_v1 = 0, _foo_bar_ = 1 }

    [CultDocument("game.test.camellabel", "game.test.camellabel.v1")]
    [MessagePackObject]
    public sealed class CamelLabelDoc
    {
        [Key(0)] public CamelTestEnum Kind { get; set; }
    }

    [Test]
    public void FieldVisible_AppliesToEnclosingRow_LeavingNoOrphanLabel()
    {
        InputHandle<string>? literalHidden = null;
        InputHandle<bool>? boundHidden = null;
        var surface = ProviderSurface.Define("p", "vis", 1, "Visibility", ui =>
        {
            var s = ui.State<AuthoringSurfaceAndDispatchTests.FormState>("f");
            ui.Column(col =>
            {
                literalHidden = col.Field(s.Bind(x => x.Name), out _).Visible(false);
                boundHidden = col.Field(s.Bind(x => x.Enabled), out _).Visible(s.Bind(x => x.Enabled));
                col.Readout("Label", "Value").Visible(false);
            });
        });

        var root = (BoxNode)surface.Document.Root;
        var row0 = (BoxNode)root.Children[0];
        Assert.That(row0.Common.Id, Is.EqualTo("f.Name.row"));
        Assert.That(row0.Common.Visible, Is.TypeOf<BoolLiteral>());
        Assert.That(((BoolLiteral)row0.Common.Visible).Value, Is.False);
        Assert.That(((BoolLiteral)((TextInputNode)row0.Children[1]).Common.Visible).Value, Is.True);

        var row1 = (BoxNode)root.Children[1];
        Assert.That(row1.Common.Id, Is.EqualTo("f.Enabled.row"));
        var boundVis = (BoolSourceBound)row1.Common.Visible;
        Assert.That(((MemberName)boundVis.Member.Steps[0]).Name, Is.EqualTo("Enabled"));

        var row2 = (BoxNode)root.Children[2];
        Assert.That(((BoolLiteral)row2.Common.Visible).Value, Is.False);

        Assert.Throws<InvalidOperationException>(() => literalHidden!.Visible(true));
        _ = boundHidden;
    }

    [Test]
    public void ReadoutDefaultsToThemeStdBody_AndOpenSurfaceEnforcesPrefix()
    {
        var surface = ProviderSurface.Define("p", "readout", 1, "Readout", ui =>
        {
            var s = ui.State<AuthoringSurfaceAndDispatchTests.FormState>("f");
            ui.Column(col =>
            {
                col.Readout("Name", s.Bind(x => x.Name));
                col.Button("Go", _ => Reply.OpenSurface("thing:surface:p.next"), id: "go");
            });
        });

        var root = (BoxNode)surface.Document.Root;
        var row = (BoxNode)root.Children[0];
        Assert.That(((TextNode)row.Children[0]).StyleToken, Is.EqualTo("body"));
        Assert.That(((TextNode)row.Children[1]).StyleToken, Is.EqualTo("body"));

        Assert.Throws<ThingDomainException>(() => Reply.OpenSurface(null!));
        Assert.Throws<ArgumentException>(() => Reply.OpenSurface(""));
        Assert.Throws<ArgumentException>(() => Reply.OpenSurface("   "));
        Assert.Throws<ArgumentException>(() => Reply.OpenSurface("bad-key-no-prefix"));
        Assert.Throws<ArgumentException>(() => Reply.OpenSurface("thing:surface:"));
        Assert.Throws<ArgumentException>(() => Reply.OpenSurface("thing:surface:   "));
        Assert.Throws<ArgumentException>(() => Reply.OpenSurface("THING:surface:x"));

        var inv = new CommandInvocation("i", surface.Document.RecordKey, 1, "go.activate",
            new RecordPayload("", Array.Empty<byte>()), Array.Empty<CapturedInput>(), "c", "t", null, "go", Array.Empty<string>());
        var res = surface.HandleInvocation(inv);
        Assert.That(((OpenSurfaceEffect)((CompletedOutcome)res.Outcome).Effect!).Key, Is.EqualTo("thing:surface:p.next"));
    }

    [Test]
    public void RepeatDispatch_RejectsMismatchedItemsDepthWithoutInvokingHandler()
    {
        var topRan = false;
        var oneDeepRan = false;
        var twoDeepRan = false;

        var surface = ProviderSurface.Define("p", "repdepth", 1, "RepeatDepth", ui =>
        {
            var orders = ui.Records<AuthoringSurfaceAndDispatchTests.OrderDoc>("ord:");
            var sharedRowCmd = ui.Command("shared-row", _ => Reply.Complete());
            ui.Column(col =>
            {
                col.Button("Top", _ =>
                {
                    topRan = true;
                    return Reply.Complete();
                }, id: "top");

                col.Repeat(orders, o => o.OrderId, (rowUi, order) =>
                {
                    rowUi.Column(rCol =>
                    {
                        rCol.Field(order.Bind(o => o.OrderId), out _);
                        rCol.Button("Shared", sharedRowCmd);
                        rCol.Button("Row", _ =>
                        {
                            oneDeepRan = true;
                            return Reply.Complete();
                        }, id: "rowbtn");
                        rCol.Repeat(order.Collection(o => o.Lines), l => l.LineId, (lineUi, _) =>
                        {
                            lineUi.Button("Line", _ =>
                            {
                                twoDeepRan = true;
                                return Reply.Complete();
                            }, id: "linebtn");
                        });
                    });
                });
            });
        });

        CommandInvocation MakeInv(string cmdId, params string[] items) =>
            new("i", surface.Document.RecordKey, 1, cmdId,
                new RecordPayload("", Array.Empty<byte>()), Array.Empty<CapturedInput>(), "c", "t", null, "src", items);

        // Top-level command rejects non-empty Items
        var topBad = surface.HandleInvocation(MakeInv("top.activate", "unexpected"));
        Assert.That(topRan, Is.False);
        Assert.That(topBad.Outcome, Is.TypeOf<FailedOutcome>());

        // Top-level declared CommandHandle attached inside 1-deep Repeat requires Items.Length == 1
        Assert.That(surface.HandleInvocation(MakeInv("shared-row")).Outcome, Is.TypeOf<FailedOutcome>());
        Assert.That(surface.HandleInvocation(MakeInv("shared-row", "ord-1")).Outcome, Is.TypeOf<CompletedOutcome>());

        // 1-deep Repeat command rejects empty Items and too-deep Items
        var oneEmpty = surface.HandleInvocation(MakeInv("rowbtn.activate"));
        var oneTooDeep = surface.HandleInvocation(MakeInv("rowbtn.activate", "ord-1", "extra"));
        Assert.That(oneDeepRan, Is.False);
        Assert.That(oneEmpty.Outcome, Is.TypeOf<FailedOutcome>());
        Assert.That(oneTooDeep.Outcome, Is.TypeOf<FailedOutcome>());

        var oneOk = surface.HandleInvocation(MakeInv("rowbtn.activate", "ord-1"));
        Assert.That(oneDeepRan, Is.True);
        Assert.That(oneOk.Outcome, Is.TypeOf<CompletedOutcome>());

        // 2-deep Repeat command rejects empty, 1-deep, and 3-deep Items
        var twoEmpty = surface.HandleInvocation(MakeInv("linebtn.activate"));
        var twoShallow = surface.HandleInvocation(MakeInv("linebtn.activate", "ord-1"));
        var twoDeep = surface.HandleInvocation(MakeInv("linebtn.activate", "ord-1", "line-1", "extra"));
        Assert.That(twoDeepRan, Is.False);
        Assert.That(twoEmpty.Outcome, Is.TypeOf<FailedOutcome>());
        Assert.That(twoShallow.Outcome, Is.TypeOf<FailedOutcome>());
        Assert.That(twoDeep.Outcome, Is.TypeOf<FailedOutcome>());

        var twoOk = surface.HandleInvocation(MakeInv("linebtn.activate", "ord-1", "line-1"));
        Assert.That(twoDeepRan, Is.True);
        Assert.That(twoOk.Outcome, Is.TypeOf<CompletedOutcome>());

        // Form-only _thing.draft attached inside 1-deep Repeat accepts Items.Length == 1 and rejects empty/2-deep
        var draftEmpty = surface.HandleInvocation(MakeInv("_thing.draft"));
        Assert.That(draftEmpty.Outcome, Is.TypeOf<FailedOutcome>());
        var draftOk = surface.HandleInvocation(MakeInv("_thing.draft", "ord-1"));
        Assert.That(draftOk.Outcome, Is.TypeOf<CompletedOutcome>());
    }

    [CultDocument("game.test.rangeddec", "game.test.rangeddec.v1")]
    [MessagePack.MessagePackObject]
    public sealed class RangedDecimalDoc
    {
        [MessagePack.Key(0)]
        [GameCult.Caching.CultInspectorRange(0, 100)]
        public decimal Price { get; set; }
    }

    [Test]
    public void NumericFieldOverloads_CoverDecimalAndUnsignedTypes_InBothBuilders()
    {
        var captured = new List<string>();
        InputHandle<decimal>? decH = null;
        InputHandle<sbyte>? sbH = null;
        InputHandle<ushort>? usH = null;
        InputHandle<uint>? uiH = null;
        InputHandle<ulong>? ulH = null;
        InputHandle<sbyte>? sbRH = null;
        InputHandle<ushort>? usRH = null;
        InputHandle<uint>? uiRH = null;
        InputHandle<ulong>? ulRH = null;

        var surface = ProviderSurface<List<string>>.Define("p", "num11", 1, "Num11", ui =>
        {
            var s = ui.State<AuthoringBindingAndWireExtraTests.AllNumericDoc>("n");
            var rd = ui.State<RangedDecimalDoc>("rd");
            ui.Column(col =>
            {
                col.Field(s.Bind(x => x.Dec), out decH);
                col.Field(s.Bind(x => x.Dec), (ctx, _, v) => { ctx.Add($"dec={v}"); return Reply.Complete(); }, id: "decLive");

                col.Field(s.Bind(x => x.Sb), out sbH);
                col.Field(s.Bind(x => x.Sb), (ctx, _, v) => { ctx.Add($"sb={v}"); return Reply.Complete(); }, id: "sbLive");
                col.Field(s.Bind(x => x.Sb), -10, 10, out sbRH);
                col.Field(s.Bind(x => x.Sb), -10, 10, (ctx, _, v) => { ctx.Add($"sbr={v}"); return Reply.Complete(); });

                col.Field(s.Bind(x => x.Us), out usH);
                col.Field(s.Bind(x => x.Us), (ctx, _, v) => { ctx.Add($"us={v}"); return Reply.Complete(); }, id: "usLive");
                col.Field(s.Bind(x => x.Us), 0, 1000, out usRH);
                col.Field(s.Bind(x => x.Us), 0, 1000, (ctx, _, v) => { ctx.Add($"usr={v}"); return Reply.Complete(); });

                col.Field(s.Bind(x => x.Ui), out uiH);
                col.Field(s.Bind(x => x.Ui), (ctx, _, v) => { ctx.Add($"ui={v}"); return Reply.Complete(); }, id: "uiLive");
                col.Field(s.Bind(x => x.Ui), 0, 1000, out uiRH);
                col.Field(s.Bind(x => x.Ui), 0, 1000, (ctx, _, v) => { ctx.Add($"uir={v}"); return Reply.Complete(); });

                col.Field(s.Bind(x => x.Ul), out ulH);
                col.Field(s.Bind(x => x.Ul), (ctx, _, v) => { ctx.Add($"ul={v}"); return Reply.Complete(); }, id: "ulLive");
                col.Field(s.Bind(x => x.Ul), 0, 1000, out ulRH);
                col.Field(s.Bind(x => x.Ul), 0, 1000, (ctx, _, v) => { ctx.Add($"ulr={v}"); return Reply.Complete(); });

                col.Button("Submit", (ctx, call) =>
                {
                    ctx.Add($"btn={call.Get(decH!)}:{call.Get(sbH!)}:{call.Get(usH!)}:{call.Get(uiH!)}:{call.Get(ulH!)}");
                    return Reply.Complete();
                }, id: "sub", captures: new NodeHandle[] { decH!, sbH!, usH!, uiH!, ulH! });

                col.Readout("DecReadout", s.Bind(x => x.Dec), id: "decReadout");
                col.Text(s.Bind(x => x.Dec), id: "decText");
                col.Field(rd.Bind(x => x.Price), out _, id: "rangedDecInput");
            });
        });

        Assert.That(new[] { sbRH!.Id, usRH!.Id, uiRH!.Id, ulRH!.Id }, Has.All.Not.Null.And.Not.Empty);

        // Neither UiBuilder<TContext> nor UiBuilder may expose ranged-slider Field(BoundValue<decimal>, ...) overloads.
        Assert.That(
            typeof(UiBuilder<List<string>>).GetMethods(System.Reflection.BindingFlags.Public | System.Reflection.BindingFlags.Instance)
                .Where(m => m.Name == "Field"
                    && m.GetParameters().Length >= 3
                    && m.GetParameters()[0].ParameterType == typeof(BoundValue<decimal>)
                    && m.GetParameters()[1].ParameterType == typeof(double)),
            Is.Empty);
        Assert.That(
            typeof(UiBuilder).GetMethods(System.Reflection.BindingFlags.Public | System.Reflection.BindingFlags.Instance)
                .Where(m => m.Name == "Field"
                    && m.GetParameters().Length >= 3
                    && m.GetParameters()[0].ParameterType == typeof(BoundValue<decimal>)
                    && m.GetParameters()[1].ParameterType == typeof(double)),
            Is.Empty);

        var root = (BoxNode)surface.Document.Root;
        var decInput = (TextInputNode)((BoxNode)root.Children[0]).Children[1];
        Assert.That(decInput.InputKind, Is.TypeOf<InputKindNumber>());
        Assert.That(((TextSourceBound)decInput.Initial).Format, Is.Null);

        var decLiveInput = (TextInputNode)((BoxNode)root.Children[1]).Children[1];
        Assert.That(decLiveInput.InputKind, Is.TypeOf<InputKindNumber>());
        Assert.That(((TextSourceBound)decLiveInput.Initial).Format, Is.Null);

        var ulInput = (TextInputNode)((BoxNode)root.Children[14]).Children[1];
        Assert.That(((NumberFormat)((TextSourceBound)ulInput.Initial).Format!).Precision, Is.EqualTo(0));
        var ulSlider = (SliderNode)((BoxNode)root.Children[16]).Children[1];
        Assert.That(ulSlider.Step, Is.EqualTo(1.0));

        var decReadoutVal = (TextNode)((BoxNode)root.Children[19]).Children[1];
        Assert.That(((TextSourceBound)decReadoutVal.Content).Format, Is.Null);
        var decTextNode = (TextNode)root.Children[20];
        Assert.That(((TextSourceBound)decTextNode.Content).Format, Is.Null);
        var rangedDecInput = (TextInputNode)((BoxNode)root.Children[21]).Children[1];
        Assert.That(rangedDecInput.InputKind, Is.TypeOf<InputKindNumber>());
        Assert.That(((TextSourceBound)rangedDecInput.Initial).Format, Is.Null);

        var res = surface.HandleInvocation(captured, new CommandInvocation(
            "i",
            surface.Document.RecordKey,
            1,
            "sub.activate",
            new RecordPayload("", Array.Empty<byte>()),
            new[]
            {
                new CapturedInput(decH!.Id, new NumberValue(12.5)),
                new CapturedInput(sbH!.Id, new NumberValue(-42)),
                new CapturedInput(usH!.Id, new NumberValue(65000)),
                new CapturedInput(uiH!.Id, new NumberValue(4000000000)),
                new CapturedInput(ulH!.Id, new NumberValue(9000000000000)),
            },
            "c", "t", null, "sub", Array.Empty<string>()));
        Assert.That(res.Outcome, Is.TypeOf<CompletedOutcome>());
        Assert.That(captured, Is.EqualTo(new[] { "btn=12.5:-42:65000:4000000000:9000000000000" }));

        foreach (var (cid, nid, val) in new (string, string, double)[]
        {
            ("decLive.change", "decLive", 3.25),
            ("sbLive.change", "sbLive", -7),
            ("usLive.change", "usLive", 42),
            ("uiLive.change", "uiLive", 99),
            ("ulLive.change", "ulLive", 123),
        })
        {
            var rLive = surface.HandleInvocation(captured, new CommandInvocation(
                "i", surface.Document.RecordKey, 1, cid,
                new RecordPayload("", Array.Empty<byte>()), new[] { new CapturedInput(nid, new NumberValue(val)) },
                "c", "t", null, nid, Array.Empty<string>()));
            Assert.That(rLive.Outcome, Is.TypeOf<CompletedOutcome>(), cid);
        }

        // Zero-context UiBuilder overloads + decimal/ulong overflow checks
        InputHandle<sbyte>? zSbRH = null;
        InputHandle<ushort>? zUsRH = null;
        InputHandle<uint>? zUiRH = null;
        InputHandle<ulong>? zUlRH = null;
        var zeroSurface = ProviderSurface.Define("p", "znum11", 1, "ZNum11", ui =>
        {
            var s = ui.State<AuthoringBindingAndWireExtraTests.AllNumericDoc>("n");
            ui.Column(col =>
            {
                col.Field(s.Bind(x => x.Dec), out _, id: "zdec");
                col.Field(s.Bind(x => x.Dec), (_, v) => Reply.Pending(v.ToString(System.Globalization.CultureInfo.InvariantCulture)), id: "zdecLive");
                col.Readout("ZDec", s.Bind(x => x.Dec), id: "zdecReadout");
                col.Text(s.Bind(x => x.Dec), id: "zdecText");

                col.Field(s.Bind(x => x.Sb), out _);
                col.Field(s.Bind(x => x.Sb), (_, _) => Reply.Complete());
                col.Field(s.Bind(x => x.Sb), -5, 5, out zSbRH);
                col.Field(s.Bind(x => x.Sb), -5, 5, (_, _) => Reply.Complete());

                col.Field(s.Bind(x => x.Us), out _);
                col.Field(s.Bind(x => x.Us), (_, _) => Reply.Complete());
                col.Field(s.Bind(x => x.Us), 0, 5, out zUsRH);
                col.Field(s.Bind(x => x.Us), 0, 5, (_, _) => Reply.Complete());

                col.Field(s.Bind(x => x.Ui), out _);
                col.Field(s.Bind(x => x.Ui), (_, _) => Reply.Complete());
                col.Field(s.Bind(x => x.Ui), 0, 5, out zUiRH);
                col.Field(s.Bind(x => x.Ui), 0, 5, (_, _) => Reply.Complete());

                col.Field(s.Bind(x => x.Ul), out _);
                col.Field(s.Bind(x => x.Ul), (_, _) => Reply.Complete(), id: "zulLive");
                col.Field(s.Bind(x => x.Ul), 0, 5, out zUlRH);
                col.Field(s.Bind(x => x.Ul), 0, 5, (_, _) => Reply.Complete());
            });
        });

        Assert.That(new[] { zSbRH!.Id, zUsRH!.Id, zUiRH!.Id, zUlRH!.Id }, Has.All.Not.Null.And.Not.Empty);
        var zRoot = (BoxNode)zeroSurface.Document.Root;
        var zDecInput = (TextInputNode)((BoxNode)zRoot.Children[0]).Children[1];
        Assert.That(zDecInput.InputKind, Is.TypeOf<InputKindNumber>());
        Assert.That(((TextSourceBound)zDecInput.Initial).Format, Is.Null);
        var zDecLiveInput = (TextInputNode)((BoxNode)zRoot.Children[1]).Children[1];
        Assert.That(((TextSourceBound)zDecLiveInput.Initial).Format, Is.Null);
        Assert.That(((TextSourceBound)((TextNode)((BoxNode)zRoot.Children[2]).Children[1]).Content).Format, Is.Null);
        Assert.That(((TextSourceBound)((TextNode)zRoot.Children[3]).Content).Format, Is.Null);

        var decOverflow = zeroSurface.HandleInvocation(new CommandInvocation(
            "i", zeroSurface.Document.RecordKey, 1, "zdecLive.change",
            new RecordPayload("", Array.Empty<byte>()), new[] { new CapturedInput("zdecLive", new NumberValue(1e30)) },
            "c", "t", null, "zdecLive", Array.Empty<string>()));
        Assert.That(decOverflow.Outcome, Is.TypeOf<FailedOutcome>());

        var ulOverflow = zeroSurface.HandleInvocation(new CommandInvocation(
            "i", zeroSurface.Document.RecordKey, 1, "zulLive.change",
            new RecordPayload("", Array.Empty<byte>()), new[] { new CapturedInput("zulLive", new NumberValue(-1)) },
            "c", "t", null, "zulLive", Array.Empty<string>()));
        Assert.That(ulOverflow.Outcome, Is.TypeOf<FailedOutcome>());
    }

    [Test]
    public void PathNodeGradientPaintAndTextRichAuthoringRoundTripThroughThingWire()
    {
        var panelFill = new Gradient(
            new LinearGradient(0, 0, 120, 40),
            new[]
            {
                new GradientStop(0.0, ColorToken.Surface.ToColorRef()),
                new GradientStop(1.0, ColorToken.FromRgba(24, 38, 60, 255)),
            });
        var frameBorder = new Border(new SolidFill(ColorToken.ControlAccent), 1.5);
        var softShadow = new DropShadow(0, 4, 8, new Rgba(0, 0, 0, 96));

        var surface = ProviderSurface.Define("aetheria.hud", "gauge", 1, "Reactor", ui =>
        {
            ui.Card(card =>
            {
                card.Path(
                    width: 120,
                    height: 80,
                    ops: new PathOp[]
                    {
                        new PathRoundedRect(4, 4, 112, 72, CornerRadii.Uniform(8), strokeWidth: null),
                        new PathArc(60, 40, 28, -Math.PI / 2, Math.PI / 2, strokeWidth: 4.0),
                        new PathLine(60, 40, 3.0, 84, 24, 1.0, new StrokeCapButt()),
                    },
                    cacheKey: unchecked((long)0x1234_5678_9abc_def0UL),
                    fill: new SolidFill(ColorToken.ControlAccent),
                    stroke: new StrokeStyle(2.0, new StrokeCapRound(), new StrokeJoinMiter(), 4.0),
                    shadow: softShadow,
                    id: "gauge-path");

                card.TextRich(
                    "98.4%",
                    style: TextToken.Title,
                    wrap: false,
                    maxLines: 1,
                    selectable: false,
                    axes: new[] { new FontAxis("wght", 700.0), new FontAxis("wdth", 110.0) },
                    features: new[] { new FontFeature("tnum", 1, 0, null) },
                    palette: 0,
                    id: "gauge-text");
            }, new LayoutStyle
            {
                Padding = Pad.All(12),
                Background = panelFill,
                Border = frameBorder,
                Radii = new CornerRadii(8, 8, 2, 2),
                Shadow = softShadow,
            });
        });

        var bytes = surface.Wire.EncodeSurface(surface.Document);
        var roundTripped = surface.Wire.DecodeSurface(bytes);
        var rootBox = (BoxNode)roundTripped.Root;
        Assert.That(rootBox.Paint.Background, Is.TypeOf<Gradient>());
        Assert.That(rootBox.Paint.Radii.Tl, Is.EqualTo(8.0));
        Assert.That(rootBox.Paint.Radii.Br, Is.EqualTo(2.0));
        Assert.That(rootBox.Paint.Shadow!.BlurPx, Is.EqualTo(8.0));

        var path = (PathNode)rootBox.Children[0];
        Assert.That(path.Id(), Is.EqualTo("gauge-path"));
        Assert.That(path.CacheKey, Is.EqualTo(unchecked((long)0x1234_5678_9abc_def0UL)));
        Assert.That(path.Ops, Has.Length.EqualTo(3));

        var rich = (TextNode)rootBox.Children[1];
        Assert.That(rich.Id(), Is.EqualTo("gauge-text"));
        Assert.That(rich.Axes, Has.Length.EqualTo(2));
        Assert.That(rich.Axes[0].Tag, Is.EqualTo("wght"));
        Assert.That(rich.Features, Has.Length.EqualTo(1));
        Assert.That(rich.Features[0].Tag, Is.EqualTo("tnum"));
        Assert.That(rich.Palette, Is.EqualTo(0));
    }

    [Test]
    public void PlotDimensions_And_ButtonActive_AuthoringOnBothBuilders()
    {
        var typedSurface = ProviderSurface<Dictionary<string, string>>.Define("game.ui", "plot-btn", 1, "PlotBtn", ui =>
        {
            var s = ui.State<AuthoringSurfaceAndDispatchTests.FormState>("form");
            ui.Column(col =>
            {
                col.Plot(s.Bind(x => x.History), new PlotMarkArea(), width: Dim.Percent(100), height: Dim.Px(120), id: "p-typed");
                col.Button("Toggle", (_, _) => Reply.Complete(), active: s.Bind(x => x.Enabled), id: "b-typed");
            });
        });

        var rootTyped = (BoxNode)typedSurface.Document.Root;
        var pTyped = (PlotNode)rootTyped.Children[0];
        Assert.That(((DimensionPercent)pTyped.Width!).Value, Is.EqualTo(100.0));
        Assert.That(((DimensionPx)pTyped.Height!).Value, Is.EqualTo(120.0));
        var bTyped = (ButtonNode)rootTyped.Children[1];
        Assert.That(bTyped.Active, Is.TypeOf<BoolSourceBound>());

        var zeroSurface = ProviderSurface.Define("game.ui", "plot-btn-zero", 1, "PlotBtnZero", ui =>
        {
            var s = ui.State<AuthoringSurfaceAndDispatchTests.FormState>("form");
            ui.Column(col =>
            {
                col.Plot(s.Bind(x => x.History), width: Dim.Px(640), id: "p-zero");
                col.Button("ActiveLit", _ => Reply.Complete(), active: true, id: "b-zero");
            });
        });

        var rootZero = (BoxNode)zeroSurface.Document.Root;
        var pZero = (PlotNode)rootZero.Children[0];
        Assert.That(((DimensionPx)pZero.Width!).Value, Is.EqualTo(640.0));
        Assert.That(pZero.Height, Is.Null);
        var bZero = (ButtonNode)rootZero.Children[1];
        Assert.That(((BoolLiteral)bZero.Active!).Value, Is.True);
    }
}

public sealed class AuthoringInteractiveTests
{
    private sealed class TimelineContext
    {
        public List<string> Events { get; } = new();
    }

    private static CommandReply OnTimelinePointer(TimelineContext ctx, CommandCall<TimelineContext> call, PointerEventPayload ev)
    {
        ctx.Events.Add($"ptr:{call.Source}:{call.ItemKey ?? "-"}:{ev.Phase.GetType().Name}:{ev.LocalX},{ev.LocalY}");
        return Reply.Complete();
    }

    private static CommandReply OnTimelineWheel(TimelineContext ctx, CommandCall<TimelineContext> call, WheelEventPayload ev)
    {
        ctx.Events.Add($"whl:{call.Source}:{call.ItemKey ?? "-"}:{ev.DeltaX},{ev.DeltaY}");
        return Reply.Complete();
    }

    private static CommandInvocation MakeInteractiveInvocation(
        SurfaceDocument doc,
        string command,
        RecordPayload payload,
        string source = "root",
        IReadOnlyList<string>? items = null) =>
        new(
            "inv-int-1",
            doc.RecordKey,
            doc.Version,
            command,
            payload,
            Array.Empty<CapturedInput>(),
            "client-1",
            "2026-12-31T00:00:00Z",
            null,
            source,
            items ?? Array.Empty<string>());

    [Test]
    public void ShortcutKeys_BuildsAllArmsAndValidatesDomain()
    {
        Assert.That(ShortcutKeys.Space, Is.TypeOf<ShortcutKeySpace>());
        Assert.That(ShortcutKeys.Enter, Is.TypeOf<ShortcutKeyEnter>());
        Assert.That(ShortcutKeys.Escape, Is.TypeOf<ShortcutKeyEscape>());
        Assert.That(ShortcutKeys.Left, Is.TypeOf<ShortcutKeyLeft>());
        Assert.That(ShortcutKeys.Right, Is.TypeOf<ShortcutKeyRight>());
        Assert.That(ShortcutKeys.Up, Is.TypeOf<ShortcutKeyUp>());
        Assert.That(ShortcutKeys.Down, Is.TypeOf<ShortcutKeyDown>());
        Assert.That(ShortcutKeys.Home, Is.TypeOf<ShortcutKeyHome>());
        Assert.That(ShortcutKeys.End, Is.TypeOf<ShortcutKeyEnd>());
        Assert.That(ShortcutKeys.PageUp, Is.TypeOf<ShortcutKeyPageUp>());
        Assert.That(ShortcutKeys.PageDown, Is.TypeOf<ShortcutKeyPageDown>());
        Assert.That(ShortcutKeys.Backspace, Is.TypeOf<ShortcutKeyBackspace>());
        Assert.That(ShortcutKeys.Delete, Is.TypeOf<ShortcutKeyDelete>());
        Assert.That(ShortcutKeys.Insert, Is.TypeOf<ShortcutKeyInsert>());
        Assert.That(ShortcutKeys.Tab, Is.TypeOf<ShortcutKeyTab>());

        var chStr = (CharKey)ShortcutKeys.Char("z");
        Assert.That(chStr.Ch, Is.EqualTo("z"));
        var chChar = (CharKey)ShortcutKeys.Char('Z');
        Assert.That(chChar.Ch, Is.EqualTo("Z"));
        var fn = (FunctionKey)ShortcutKeys.F(5);
        Assert.That(fn.Number, Is.EqualTo(5));

        Assert.Throws<ThingDomainException>(() => ShortcutKeys.Char(" "));
        Assert.Throws<ThingDomainException>(() => ShortcutKeys.Char(""));
        Assert.Throws<ThingDomainException>(() => ShortcutKeys.F(0));
        Assert.Throws<ThingDomainException>(() => ShortcutKeys.F(25));
    }

    [Test]
    public void Shortcuts_RootOnlyEnforced_DispatchedAtDepthZero_AndGuardsReservedOrDuplicate()
    {
        var surface = ProviderSurface<TimelineContext>.Define("game.daw", "shortcuts", 1, "Shortcuts", ui =>
        {
            ui.Shortcut(ShortcutKeys.Space, (ctx, _) => { ctx.Events.Add("play"); return Reply.Complete(); }, commandId: "transport.play");
            ui.Shortcut(ShortcutKeys.Left, (ctx, _) => { ctx.Events.Add("nudge"); return Reply.Complete(); }, allowRepeat: true);
            ui.Shortcut(ShortcutKeys.Char("z"), (ctx, _) => { ctx.Events.Add("undo"); return Reply.Complete(); }, ctrl: true, confirm: "Undo last edit?");
            ui.Shortcut(ShortcutKeys.F(5), (ctx, _) => { ctx.Events.Add("render"); return Reply.Complete(); }, shift: true);
            ui.Shortcut(ShortcutKeys.Tab, (ctx, _) => { ctx.Events.Add("next-tab"); return Reply.Complete(); }, ctrl: true);
            ui.Text("Timeline");
        });

        Assert.That(surface.Document.Shortcuts, Has.Length.EqualTo(5));
        Assert.That(surface.Document.Shortcuts[0].Key, Is.TypeOf<ShortcutKeySpace>());
        Assert.That(surface.Document.Shortcuts[0].Command, Is.EqualTo("transport.play"));
        Assert.That(surface.Document.Shortcuts[0].AllowRepeat, Is.False);
        Assert.That(surface.Document.Shortcuts[1].Key, Is.TypeOf<ShortcutKeyLeft>());
        Assert.That(surface.Document.Shortcuts[1].AllowRepeat, Is.True);
        Assert.That(((CharKey)surface.Document.Shortcuts[2].Key).Ch, Is.EqualTo("z"));
        Assert.That(surface.Document.Shortcuts[2].Modifiers.Ctrl, Is.True);
        Assert.That(((FunctionKey)surface.Document.Shortcuts[3].Key).Number, Is.EqualTo(5));
        Assert.That(surface.Document.Shortcuts[3].Modifiers.Shift, Is.True);
        Assert.That(surface.Document.Shortcuts[4].Key, Is.TypeOf<ShortcutKeyTab>());
        Assert.That(surface.Document.Shortcuts[4].Modifiers.Ctrl, Is.True);

        var undoDecl = surface.Document.Commands.Single(c => c.Id == surface.Document.Shortcuts[2].Command);
        Assert.That(undoDecl.PayloadSchema, Is.EqualTo(string.Empty));
        Assert.That(undoDecl.Confirm, Is.EqualTo("Undo last edit?"));

        var ctx = new TimelineContext();
        var emptyPayload = new RecordPayload("", Array.Empty<byte>());
        var okRes = surface.HandleInvocation(ctx, MakeInteractiveInvocation(surface.Document, "transport.play", emptyPayload));
        Assert.That(okRes.Outcome, Is.TypeOf<CompletedOutcome>());
        Assert.That(ctx.Events, Is.EqualTo(new[] { "play" }));

        var badDepthRes = surface.HandleInvocation(ctx, MakeInteractiveInvocation(surface.Document, "transport.play", emptyPayload, items: new[] { "track-1" }));
        Assert.That(badDepthRes.Outcome, Is.TypeOf<FailedOutcome>());
        Assert.That(((FailedOutcome)badDepthRes.Outcome).Reason, Does.Contain("repeat items depth"));

        // Shortcut inside Repeat throws InvalidOperationException
        Assert.Throws<InvalidOperationException>(() =>
            ProviderSurface.Define("game.daw", "bad-repeat", 1, "BadRepeat", ui =>
            {
                var orders = ui.Records<AuthoringSurfaceAndDispatchTests.OrderDoc>("ord:");
                ui.Repeat(orders, o => o.OrderId, (row, _) =>
                {
                    row.Shortcut(ShortcutKeys.Space, _ => Reply.Complete());
                    row.Text("Row");
                });
            }));

        // Unmodified Tab and Shift+Tab throw InvalidOperationException
        Assert.Throws<InvalidOperationException>(() =>
            ProviderSurface.Define("game.daw", "bad-tab", 1, "BadTab", ui =>
            {
                ui.Shortcut(ShortcutKeys.Tab, _ => Reply.Complete());
                ui.Text("Body");
            }));
        Assert.Throws<InvalidOperationException>(() =>
            ProviderSurface.Define("game.daw", "bad-shift-tab", 1, "BadShiftTab", ui =>
            {
                ui.Shortcut(ShortcutKeys.Tab, _ => Reply.Complete(), shift: true);
                ui.Text("Body");
            }));

        // Duplicate canonical (ASCII case-insensitive) shortcut throws InvalidOperationException
        Assert.Throws<InvalidOperationException>(() =>
            ProviderSurface.Define("game.daw", "dup-shortcut", 1, "DupShortcut", ui =>
            {
                ui.Shortcut(ShortcutKeys.Char("z"), _ => Reply.Complete(), ctrl: true);
                ui.Shortcut(ShortcutKeys.Char('Z'), _ => Reply.Complete(), ctrl: true);
                ui.Text("Body");
            }));
    }

    [Test]
    public void PointerAndWheel_InlineAndSharedHandles_WorkAcrossNodesAndRepeats_WithZeroAmbiguity()
    {
        PointerCommandHandle sharedPtr = default;
        WheelCommandHandle sharedWheel = default;

        var surface = ProviderSurface<TimelineContext>.Define("game.daw", "timeline", 2, "Timeline", ui =>
        {
            var form = ui.State<AuthoringSurfaceAndDispatchTests.FormState>("form");
            var orders = ui.Records<AuthoringSurfaceAndDispatchTests.OrderDoc>("ord:");
            var style = new LayoutStyle { Padding = Pad.All(4) };
            var ops = new PathOp[] { new PathMoveTo(0, 0), new PathLineTo(100, 20) };

            sharedPtr = ui.OnPointer((ctx, call, ev) =>
            {
                ctx.Events.Add($"shared-ptr:{call.ItemKey ?? "root"}:{ev.X},{ev.Y}");
                return Reply.Complete();
            }, commandId: "lane.pointer");

            sharedWheel = ui.OnWheel((ctx, call, ev) =>
            {
                ctx.Events.Add($"shared-whl:{call.ItemKey ?? "root"}:{ev.DeltaY}");
                return Reply.Complete();
            }, commandId: "lane.wheel");

            ui.Column(col =>
            {
                // Verify existing null-argument calls compile with zero overload ambiguity
                col.Box(b => b.Text("plain-null"), null, "plain-box");
                col.Plot(form.Bind(x => x.History), null);
                col.Path(40, 20, ops, null);

                // Inline method-group callbacks on Box, Row, Column, Path, Plot
                col.Box(well => well.Text("well"), style, onPointer: OnTimelinePointer, onWheel: OnTimelineWheel, id: "timeline-well");
                col.Row(r => r.Text("row"), style, onPointer: OnTimelinePointer, onWheel: OnTimelineWheel, id: "timeline-row");
                col.Column(c => c.Text("col"), style, onPointer: OnTimelinePointer, onWheel: OnTimelineWheel, id: "timeline-col");
                col.Path(200, 40, ops, onPointer: OnTimelinePointer, onWheel: OnTimelineWheel, id: "timeline-path");
                col.Plot(form.Bind(x => x.History), onPointer: OnTimelinePointer, onWheel: OnTimelineWheel, id: "timeline-plot");

                // Shared handles on root Plot & Path (pointer+wheel and wheel-only overloads)
                col.Path(120, 30, ops, sharedPtr, sharedWheel, id: "shared-path");
                col.Plot(form.Bind(x => x.History), sharedWheel, id: "wheel-only-plot");

                // Shared handles attached inside Repeat (depth 1) + inline handler inside Repeat
                col.Repeat(orders, o => o.OrderId, (lane, order) =>
                {
                    lane.Box(well => well.Text(order.Bind(o => o.OrderId)), sharedPtr, sharedWheel, style, id: "track-lane");
                    lane.Row(r => r.Text("inline-lane"), style, onPointer: OnTimelinePointer, id: "inline-track-row");
                });
            });
        });

        Assert.That(sharedPtr.Id, Is.EqualTo("lane.pointer"));
        Assert.That(sharedWheel.Id, Is.EqualTo("lane.wheel"));

        // Shared handles produce ONE CommandDecl each with exact interaction PayloadSchema
        var sharedPtrDecl = surface.Document.Commands.Single(c => c.Id == "lane.pointer");
        Assert.That(sharedPtrDecl.PayloadSchema, Is.EqualTo(PointerEventPayload.SchemaName));
        Assert.That(sharedPtrDecl.Confirm, Is.Null);
        Assert.That(sharedPtrDecl.Captures, Is.Empty);

        var sharedWheelDecl = surface.Document.Commands.Single(c => c.Id == "lane.wheel");
        Assert.That(sharedWheelDecl.PayloadSchema, Is.EqualTo(WheelEventPayload.SchemaName));
        Assert.That(sharedWheelDecl.Confirm, Is.Null);
        Assert.That(sharedWheelDecl.Captures, Is.Empty);

        var wellPtrDecl = surface.Document.Commands.Single(c => c.Id == "timeline-well.pointer");
        Assert.That(wellPtrDecl.PayloadSchema, Is.EqualTo(PointerEventPayload.SchemaName));
        var wellWheelDecl = surface.Document.Commands.Single(c => c.Id == "timeline-well.wheel");
        Assert.That(wellWheelDecl.PayloadSchema, Is.EqualTo(WheelEventPayload.SchemaName));

        var ctx = new TimelineContext();
        var ptrPayload = surface.Wire.EncodePointerEvent(new PointerEventPayload(
            new PointerPhaseDown(), new PointerButtonPrimary(), 100, 50, 25, 10, 400, 80, KeyModifiers.None, 100, 50, true, null));
        var whlPayload = surface.Wire.EncodeWheelEvent(new WheelEventPayload(
            100, 50, 25, 10, 400, 80, 0, -3.5, new WheelUnitLines(), KeyModifiers.None));

        // Dispatch inline root Box pointer + wheel
        Assert.That(surface.HandleInvocation(ctx, MakeInteractiveInvocation(surface.Document, "timeline-well.pointer", ptrPayload, "timeline-well")).Outcome, Is.TypeOf<CompletedOutcome>());
        Assert.That(surface.HandleInvocation(ctx, MakeInteractiveInvocation(surface.Document, "timeline-well.wheel", whlPayload, "timeline-well")).Outcome, Is.TypeOf<CompletedOutcome>());

        // Dispatch shared handle at BOTH depth 0 (shared-path) and depth 1 (track-lane inside Repeat)!
        Assert.That(surface.HandleInvocation(ctx, MakeInteractiveInvocation(surface.Document, "lane.pointer", ptrPayload, "shared-path")).Outcome, Is.TypeOf<CompletedOutcome>());
        Assert.That(surface.HandleInvocation(ctx, MakeInteractiveInvocation(surface.Document, "lane.pointer", ptrPayload, "track-lane", new[] { "track-7" })).Outcome, Is.TypeOf<CompletedOutcome>());
        Assert.That(surface.HandleInvocation(ctx, MakeInteractiveInvocation(surface.Document, "lane.wheel", whlPayload, "track-lane", new[] { "track-7" })).Outcome, Is.TypeOf<CompletedOutcome>());
        Assert.That(surface.HandleInvocation(ctx, MakeInteractiveInvocation(surface.Document, "inline-track-row.pointer", ptrPayload, "inline-track-row", new[] { "track-7" })).Outcome, Is.TypeOf<CompletedOutcome>());

        Assert.That(ctx.Events, Is.EqualTo(new[]
        {
            "ptr:timeline-well:-:PointerPhaseDown:25,10",
            "whl:timeline-well:-:0,-3.5",
            "shared-ptr:root:100,50",
            "shared-ptr:track-7:100,50",
            "shared-whl:track-7:-3.5",
            "ptr:inline-track-row:track-7:PointerPhaseDown:25,10",
        }));

        // Cross-surface handle and uninitialized handle throw
        Assert.Throws<ArgumentException>(() =>
            ProviderSurface.Define("game.daw", "default-handle", 1, "DefaultHandle", ui =>
            {
                ui.Box(b => b.Text("x"), default(PointerCommandHandle));
            }));
        Assert.Throws<InvalidOperationException>(() =>
            ProviderSurface.Define("game.daw", "cross-surface", 1, "CrossSurface", ui =>
            {
                ui.Box(b => b.Text("x"), sharedPtr);
            }));
    }

    [Test]
    public void PointerAndWheel_DecodeFailures_FailClosedWithCommandResultFailed()
    {
        var handlerCalled = false;
        var surface = ProviderSurface.Define("game.daw", "decode-fail", 1, "DecodeFail", ui =>
        {
            ui.Box(
                b => b.Text("well"),
                id: "well",
                onPointer: (_, _) => { handlerCalled = true; return Reply.Complete(); },
                onWheel: (_, _) => { handlerCalled = true; return Reply.Complete(); });
        });

        // 1. Schema mismatch (wheel payload sent to pointer command)
        var wheelPayload = surface.Wire.EncodeWheelEvent(new WheelEventPayload(
            0, 0, 0, 0, 10, 10, 0, 1, new WheelUnitUnits(), KeyModifiers.None));
        var schemaErr = surface.HandleInvocation(MakeInteractiveInvocation(surface.Document, "well.pointer", wheelPayload, "well"));
        Assert.That(schemaErr.Outcome, Is.TypeOf<FailedOutcome>());
        Assert.That(((FailedOutcome)schemaErr.Outcome).Reason, Does.Contain("schema mismatch"));

        // 2. Empty bytes
        var emptyErr = surface.HandleInvocation(MakeInteractiveInvocation(
            surface.Document, "well.pointer", new RecordPayload(PointerEventPayload.SchemaName, Array.Empty<byte>()), "well"));
        Assert.That(emptyErr.Outcome, Is.TypeOf<FailedOutcome>());

        // 3. Malformed / truncated MessagePack bytes
        var malformedErr = surface.HandleInvocation(MakeInteractiveInvocation(
            surface.Document, "well.wheel", new RecordPayload(WheelEventPayload.SchemaName, new byte[] { 0x9a, 0x01 }), "well"));
        Assert.That(malformedErr.Outcome, Is.TypeOf<FailedOutcome>());

        // 4. Non-finite float (NaN) in wire bytes
        var validPtr = surface.Wire.EncodePointerEvent(new PointerEventPayload(
            new PointerPhaseMove(), new PointerButtonPrimary(), 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, KeyModifiers.None, 1.0, 2.0, true, null));
        var nanBytes = validPtr.Bytes.ToArray();
        // Replace the IEEE-754 double 1.0 (0xcb 3f f0 00 00 00 00 00 00) with NaN (0xcb 7f f8 00 00 00 00 00 00)
        var oneTag = new byte[] { 0xcb, 0x3f, 0xf0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00 };
        var idx = -1;
        for (var i = 0; i <= nanBytes.Length - oneTag.Length; i++)
        {
            if (nanBytes.AsSpan(i, oneTag.Length).SequenceEqual(oneTag)) { idx = i; break; }
        }
        Assert.That(idx, Is.GreaterThanOrEqualTo(0));
        nanBytes[idx + 1] = 0x7f;
        nanBytes[idx + 2] = 0xf8;
        var nanErr = surface.HandleInvocation(MakeInteractiveInvocation(
            surface.Document, "well.pointer", new RecordPayload(PointerEventPayload.SchemaName, nanBytes), "well"));
        Assert.That(nanErr.Outcome, Is.TypeOf<FailedOutcome>());

        // 5. Trailing bytes
        var trailing = validPtr.Bytes.ToArray().Concat(new byte[] { 0x00 }).ToArray();
        var trailingErr = surface.HandleInvocation(MakeInteractiveInvocation(
            surface.Document, "well.pointer", new RecordPayload(PointerEventPayload.SchemaName, trailing), "well"));
        Assert.That(trailingErr.Outcome, Is.TypeOf<FailedOutcome>());

        Assert.That(handlerCalled, Is.False);
    }

    [Test]
    public void NonGenericUiBuilder_ParityAndEndToEndResolveValidationRules()
    {
        var log = new List<string>();
        var surface = ProviderSurface.Define("game.daw", "zero-interactive", 1, "ZeroInteractive", ui =>
        {
            var form = ui.State<AuthoringSurfaceAndDispatchTests.FormState>("form");
            var ops = new PathOp[] { new PathRect(0, 0, 100, 40, null) };
            var ptr = ui.OnPointer((call, ev) => { log.Add($"p:{call.Source}:{ev.LocalX}"); return Reply.Complete(); }, "zero.ptr");
            var whl = ui.OnWheel((call, ev) => { log.Add($"w:{call.Source}:{ev.DeltaY}"); return Reply.Complete(); }, "zero.whl");

            ui.Shortcut(ShortcutKeys.Space, _ => { log.Add("space"); return Reply.Complete(); }, commandId: "zero.space");
            ui.Column(col =>
            {
                col.Box(b => b.Text("b"), ptr, whl, id: "b1");
                col.Row(r => r.Text("r"), onPointer: (c, e) => { log.Add($"row:{e.X}"); return Reply.Complete(); }, id: "r1");
                col.Column(c => c.Text("c"), whl, id: "c1");
                col.Path(100, 40, ops, ptr, id: "p1");
                col.Plot(form.Bind(x => x.History), onWheel: (c, e) => { log.Add($"plot:{e.DeltaY}"); return Reply.Complete(); }, id: "pl1");
                col.Button("Ok", _ => Reply.Complete(), id: "ok");
            });
        });

        var (_, bytes) = surface.EncodeSurface();
        var doc = surface.Wire.DecodeSurface(bytes);

        // End-to-end verification matching thing-core resolve::validate rules
        var decls = doc.Commands.ToDictionary(c => c.Id, StringComparer.Ordinal);
        var seenIds = new HashSet<string>(StringComparer.Ordinal);

        void Walk(Node node)
        {
            Assert.That(seenIds.Add(node.Id()), Is.True, $"duplicate node id {node.Id()}");
            CommandRef? onPtr = node switch { BoxNode b => b.OnPointer, PathNode p => p.OnPointer, PlotNode pl => pl.OnPointer, _ => null };
            CommandRef? onWhl = node switch { BoxNode b => b.OnWheel, PathNode p => p.OnWheel, PlotNode pl => pl.OnWheel, _ => null };

            if (onPtr is CommandIdRef ptrRef)
            {
                Assert.That(decls.TryGetValue(ptrRef.Id, out var decl), Is.True);
                Assert.That(decl!.PayloadSchema, Is.EqualTo(PointerEventPayload.SchemaName));
                Assert.That(decl.Confirm, Is.Null);
            }
            if (onWhl is CommandIdRef whlRef)
            {
                Assert.That(decls.TryGetValue(whlRef.Id, out var decl), Is.True);
                Assert.That(decl!.PayloadSchema, Is.EqualTo(WheelEventPayload.SchemaName));
                Assert.That(decl.Confirm, Is.Null);
            }
            if (node is ButtonNode btn && btn.OnActivate is CommandIdRef btnRef)
            {
                var decl = decls[btnRef.Id];
                Assert.That(decl.PayloadSchema, Is.Not.EqualTo(PointerEventPayload.SchemaName).And.Not.EqualTo(WheelEventPayload.SchemaName));
            }
            if (node is BoxNode box) foreach (var child in box.Children) Walk(child);
            if (node is ButtonNode button) foreach (var child in button.Content) Walk(child);
        }

        Walk(doc.Root);
        Assert.That(doc.Shortcuts, Has.Length.EqualTo(1));
        Assert.That(decls.ContainsKey(doc.Shortcuts[0].Command), Is.True);
        Assert.That(decls[doc.Shortcuts[0].Command].PayloadSchema, Is.EqualTo(string.Empty));

        // Dispatch via wire on zero-context surface
        var ptrBytes = surface.Wire.EncodeInvocation(MakeInteractiveInvocation(
            doc, "zero.ptr",
            surface.Wire.EncodePointerEvent(new PointerEventPayload(new PointerPhaseUp(), new PointerButtonPrimary(), 1, 2, 7, 8, 100, 40, KeyModifiers.None, 1, 2, true, null)),
            "b1"));
        var (_, resBytes) = surface.HandleInvocationWire(ptrBytes);
        Assert.That(surface.Wire.DecodeResult(resBytes).Outcome, Is.TypeOf<CompletedOutcome>());
        Assert.That(log, Is.EqualTo(new[] { "p:b1:7" }));
    }

    [Test]
    public void NodeHandleHitModeExtensionSetsAutoIgnoreAndDropTarget()
    {
        var surface = ProviderSurface.Define("game.daw", "hit-modes", 1, "HitModes", ui =>
        {
            ui.Column(col =>
            {
                col.Text("auto", id: "auto");
                col.Text("ghost", id: "ghost").HitMode(HitModes.Ignore);
                col.Box(b => b.Text("drop-inner"), id: "drop").HitMode(HitModes.DropTarget);
            }, id: "root-col");
        });

        var root = (BoxNode)surface.Document.Root;
        Assert.That(root.Common.HitMode, Is.TypeOf<HitModeAuto>());
        Assert.That(((TextNode)root.Children[0]).Common.HitMode, Is.TypeOf<HitModeAuto>());
        Assert.That(((TextNode)root.Children[1]).Common.HitMode, Is.TypeOf<HitModeIgnore>());
        Assert.That(((BoxNode)root.Children[2]).Common.HitMode, Is.TypeOf<HitModeDropTarget>());
    }
}
