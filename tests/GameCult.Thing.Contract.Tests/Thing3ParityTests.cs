using System.Collections.Immutable;
using System.Reflection;
using GameCult.Caching;
using GameCult.Caching.MessagePack;
using MessagePack;

namespace GameCult.Thing.Contract.Tests;

public sealed class Thing3ParityTests
{
    private static string ParityPath(string file) => Path.Combine(AppContext.BaseDirectory, "parity", file);
    private static string VectorPath(string file) => Path.Combine(AppContext.BaseDirectory, "vectors", file);

    private static readonly Type[] AllDocumentTypes =
    {
        typeof(SurfaceDocument),
        typeof(CompositionDocument),
        typeof(CommandInvocation),
        typeof(CommandResult),
        typeof(AssetCatalog),
        typeof(WidgetManifest),
    };

    private static Bind SampleBind(string field) => new(
        new StateRef(null, "ygg.metrics.v1", "metrics:main"),
        new MemberPath(ImmutableArray.Create<MemberStep>(
            new MemberName(field),
            new MemberIndex(0))),
        new NumberFormat(2, false, "%"));

    private static DimensionVal DimPx(double v) =>
        new DimensionValPx(new ValFiniteF64Const(v));

    private static Size2 SizeAuto() => new(DimensionVal.Auto, DimensionVal.Auto);

    private static Edges EdgesZero() => new(DimPx(0.0), DimPx(0.0), DimPx(0.0), DimPx(0.0));

    private static NodeCommon CommonFull(string id, CursorIcon cursor, HitMode hitMode) => new(
        id,
        new ValBoolConst(true),
        new ValOpacityConst(0.95),
        new ValStringConst($"a11y:{id}"),
        new ValStringBind(
            new StateRef("ygg.dash", "ygg.metrics.v1", "metrics:main"),
            new MemberPath(ImmutableArray.Create<MemberStep>(new MemberName("summary"))),
            null),
        hitMode,
        cursor,
        new InteractionStyles(
            hover: new StyleOverride(
                background: new StaticSolidFill(new ColorRefRgba(30, 40, 60, 255)),
                border: new StaticBorder(new StaticSolidFill(new ColorRefToken("thing.accent")), 1.5),
                radii: new StaticCornerRadii(4.0, 4.0, 4.0, 4.0),
                shadow: new StaticDropShadow(0.0, 2.0, 8.0, new ColorRefRgba(0, 0, 0, 128)),
                opacity: 0.85,
                textColor: new ColorRefToken("thing.text.hover"),
                pathFill: new StaticSolidFill(new ColorRefRgba(255, 200, 80, 255)),
                pathStrokePaint: new StaticSolidFill(new ColorRefToken("thing.stroke.hover")),
                cursor: CursorIcon.Grabbing),
            active: new StyleOverride(opacity: 0.75, cursor: CursorIcon.Pointer),
            focus: new StyleOverride(textColor: new ColorRefRgba(240, 240, 255, 255)),
            disabled: new StyleOverride(opacity: 0.4, cursor: CursorIcon.NotAllowed),
            dragOver: new StyleOverride(
                background: new StaticGradient(
                    new LinearGradient(0.0, 0.0, 1.0, 1.0),
                    ImmutableArray.Create(
                        new StaticGradientStop(0.0, new ColorRefToken("thing.drag.0")),
                        new StaticGradientStop(1.0, new ColorRefToken("thing.drag.1")))),
                cursor: CursorIcon.Move)));

    private static NodeCommon CommonMin(string id) => new(
        id,
        new ValBoolConst(true),
        new ValOpacityConst(1.0),
        null,
        null,
        HitMode.Auto,
        CursorIcon.Default,
        null);

    private static BoxStyle BoxStyleDefault() => new(
        Display.Flex,
        Direction.Column,
        FlexWrap.NoWrap,
        new Size2(DimPx(8.0), DimPx(8.0)),
        EdgesZero(),
        EdgesZero(),
        SizeAuto(),
        SizeAuto(),
        SizeAuto(),
        Position.Relative,
        new InsetVal(
            top: new DimensionValPx(new ValFiniteF64Bind(
                SampleBind("y").Source,
                SampleBind("y").Member,
                SampleBind("y").Format)),
            right: null,
            bottom: null,
            left: new DimensionValPercent(new ValFiniteF64Const(-12.5))),
        Overflow.Clip,
        ItemAlign.Stretch,
        ItemAlign.Auto,
        ContentAlign.Start,
        ContentAlign.SpaceBetween,
        1.0,
        0.0,
        DimensionVal.Content,
        ImmutableArray.Create<DimensionVal>(new DimensionValFr(new ValFiniteF64Const(1.0))),
        ImmutableArray<DimensionVal>.Empty,
        GridAutoFlow.Row,
        DimensionVal.Auto,
        DimensionVal.Auto,
        1,
        1);

    private static Paint PaintDefault() => new(
        new Gradient(
            new RadialGradient(0.5, 0.5, 1.0),
            ImmutableArray.Create(
                new GradientStop(0.0, new ColorValToken("thing.bg.0")),
                new GradientStop(1.0, new ColorValBind(
                    SampleBind("accent").Source,
                    SampleBind("accent").Member,
                    SampleBind("accent").Format)))),
        new Border(new SolidFill(new ColorValRgba(80, 90, 120, 255)), new ValFiniteF64Const(1.0)),
        new CornerRadii(
            new ValFiniteF64Const(8.0),
            new ValFiniteF64Const(8.0),
            new ValFiniteF64Const(8.0),
            new ValFiniteF64Const(8.0)),
        new DropShadow(
            new ValFiniteF64Const(0.0),
            new ValFiniteF64Const(4.0),
            new ValFiniteF64Const(12.0),
            new ColorValRgba(0, 0, 0, 100)));

    private static SurfaceDocument BuildCanonicalSurface()
    {
        var cmdId = new CommandIdRef("act");
        var pathNode = new PathNode(
            CommonFull("gauge", CursorIcon.Crosshair, HitMode.Ignore),
            120.0,
            120.0,
            ImmutableArray.Create<PathOp>(
                new PathMoveTo(0.0, 0.0),
                new PathLineTo(10.0, 10.0),
                new PathQuadTo(20.0, 0.0, 30.0, 10.0),
                new PathCubicTo(10.0, 20.0, 20.0, 20.0, 30.0, 30.0),
                PathOp.Close,
                new PathLine(0.0, 50.0, 2.0, 100.0, 50.0, 2.0, StrokeCap.Round),
                new PathRect(4.0, 4.0, 20.0, 10.0, 1.0),
                new PathCircle(60.0, 60.0, 24.0, null),
                new PathRoundedRect(
                    10.0,
                    10.0,
                    40.0,
                    20.0,
                    new CornerRadii(
                        new ValFiniteF64Const(4.0),
                        new ValFiniteF64Const(4.0),
                        new ValFiniteF64Const(4.0),
                        new ValFiniteF64Const(4.0)),
                    null),
                new PathArc(
                    60.0,
                    60.0,
                    42.0,
                    -1.5707963267948966,
                    new ValFiniteF64Bind(
                        SampleBind("arc_end").Source,
                        SampleBind("arc_end").Member,
                        SampleBind("arc_end").Format),
                    new ValFiniteF64Const(6.0))),
            null,
            new SolidFill(new ColorValRgba(16, 24, 48, 200)),
            new StrokeStyle(3.0, StrokeCap.Round, StrokeJoin.Miter, 4.0),
            new SolidFill(new ColorValToken("thing.gauge.stroke")),
            null,
            cmdId,
            null);

        var root = new BoxNode(
            CommonFull("root", CursorIcon.Grab, HitMode.DropTarget),
            BoxStyleDefault(),
            PaintDefault(),
            Role.Region,
            ImmutableArray.Create<Node>(
                new TextNode(
                    CommonMin("title"),
                    new ValStringBind(
                        SampleBind("title").Source,
                        SampleBind("title").Member,
                        SampleBind("title").Format),
                    "thing.heading",
                    true,
                    2,
                    false,
                    ImmutableArray.Create(new FontAxis("wght", 600.0)),
                    ImmutableArray.Create(new FontFeature("tnum", 1, 0, null)),
                    0),
                new ImageNode(
                    CommonMin("img"),
                    "icons",
                    "logo",
                    ImageFit.Contain,
                    new ValStringConst("Logo")),
                new ButtonNode(
                    CommonMin("btn"),
                    ImmutableArray.Create<Node>(new TextNode(
                        CommonMin("btn_lbl"),
                        new ValStringConst("Run"),
                        "thing.button",
                        false,
                        null,
                        false,
                        ImmutableArray<FontAxis>.Empty,
                        ImmutableArray<FontFeature>.Empty,
                        null)),
                    cmdId,
                    new ValBoolConst(true),
                    new ValBoolBind(
                        SampleBind("active").Source,
                        SampleBind("active").Member,
                        SampleBind("active").Format)),
                new ToggleNode(
                    CommonMin("tog"),
                    new ValBoolBind(
                        SampleBind("enabled").Source,
                        SampleBind("enabled").Member,
                        SampleBind("enabled").Format),
                    cmdId),
                new SliderNode(
                    CommonMin("sld"),
                    0.0,
                    100.0,
                    0.5,
                    new ValFiniteF64Bind(
                        SampleBind("slider").Source,
                        SampleBind("slider").Member,
                        SampleBind("slider").Format),
                    cmdId),
                new TextInputNode(
                    CommonMin("inp"),
                    false,
                    InputKind.Text,
                    new ValStringConst("Search"),
                    new ValStringConst(""),
                    cmdId),
                new SelectNode(
                    CommonMin("sel"),
                    new LiteralOptions(ImmutableArray.Create(new SelectOption("a", "Alpha"))),
                    SampleBind("choice"),
                    cmdId),
                new RepeatNode(
                    CommonMin("rep"),
                    new RecordsSource(null, "ygg.row.v1", "row:"),
                    new MemberPath(ImmutableArray.Create<MemberStep>(new MemberName("id"))),
                    new TextNode(
                        CommonMin("rep_item"),
                        new ValStringBind(
                            StateSource.Item,
                            new MemberPath(ImmutableArray.Create<MemberStep>(new MemberName("name"))),
                            Format.Duration),
                        "thing.body",
                        false,
                        null,
                        false,
                        ImmutableArray<FontAxis>.Empty,
                        ImmutableArray<FontFeature>.Empty,
                        null)),
                new OverlayNode(
                    CommonMin("ovl"),
                    new AnchorNode("btn"),
                    true,
                    cmdId,
                    ImmutableArray<Node>.Empty),
                new PlotNode(
                    CommonMin("plt"),
                    SampleBind("series"),
                    PlotMark.Area,
                    0.0,
                    60.0,
                    null,
                    null,
                    DimPx(200.0),
                    new DimensionValPercent(new ValFiniteF64Const(100.0)),
                    null,
                    cmdId),
                new EmbedNode(CommonMin("emb"), "viewport3d", "scene", 320.0, 240.0),
                new UseNode(
                    CommonMin("use_card"),
                    new CompositionRef("ygg.dash", "card", 1),
                    ImmutableArray.Create(
                        new Arg("t", new TextArg("hi")),
                        new Arg("n", new NumberArg(42.0)),
                        new Arg("b", new BoolArg(true)),
                        new Arg("d", new ArgValueBind(
                            SampleBind("bound").Source,
                            SampleBind("bound").Member,
                            SampleBind("bound").Format)),
                        new Arg("c", new CollectionArg(new CollectionSourceMember(
                            SampleBind("list").Source,
                            SampleBind("list").Member,
                            SampleBind("list").Format))),
                        new Arg("cmd", new CommandArg(cmdId)),
                        new Arg("slot", new SlotArg(ImmutableArray<Node>.Empty)),
                        new Arg("col", new ColorArg(new ColorRefToken("thing.accent"))),
                        new Arg("dim", new DimensionArg(DimPx(16.0))),
                        new Arg("op", new OpacityArg(0.75)))),
                pathNode),
            cmdId,
            null);

        return new SurfaceDocument(
            "ygg.dash",
            "main",
            3,
            "Thing 3 Parity Surface",
            root,
            ImmutableArray.Create(new CommandDecl(
                "act",
                ThingKeys.EmptyPayloadSchema,
                ImmutableArray.Create("inp"),
                "Proceed?")),
            ImmutableArray.Create(
                new ShortcutDecl(ShortcutKey.Space, KeyModifiers.None, "act", false),
                new ShortcutDecl(new FunctionKey(12), new KeyModifiers(true, true, false, false), "act", true),
                new ShortcutDecl(new ShortcutKeyChar("k"), KeyModifiers.None, "act", false)));
    }

    private static CompositionDocument BuildCanonicalComposition() => new(
        "ygg.dash",
        "card",
        1,
        ImmutableArray.Create(
            new ParamDecl("t", ParamKind.Text),
            new ParamDecl("n", ParamKind.Number),
            new ParamDecl("b", ParamKind.Bool),
            new ParamDecl("d", ParamKind.Bind),
            new ParamDecl("c", ParamKind.Collection),
            new ParamDecl("cmd", ParamKind.Command),
            new ParamDecl("slot", ParamKind.Slot),
            new ParamDecl("col", ParamKind.Color),
            new ParamDecl("dim", ParamKind.Dimension),
            new ParamDecl("op", ParamKind.Opacity)),
        new BoxNode(
            new NodeCommon(
                "comp_root",
                new ValBoolParam("b"),
                new ValOpacityParam("op"),
                null,
                new ValStringParam("t"),
                HitMode.Auto,
                CursorIcon.NeswResize,
                null),
            BoxStyleDefault(),
            new Paint(
                new SolidFill(new ColorValParam("col")),
                null,
                new CornerRadii(
                    new ValFiniteF64Param("n"),
                    new ValFiniteF64Const(0.0),
                    new ValFiniteF64Const(0.0),
                    new ValFiniteF64Const(0.0)),
                null),
            Role.Group,
            ImmutableArray.Create<Node>(new SlotNode(new ParamName("slot"))),
            new CommandRefParam("cmd"),
            null));

    private static CommandInvocation BuildCanonicalInvocation() => new(
        "3f2b8c1e-5d44-4a6b-9a07-1c2d3e4f5a6b",
        "thing:surface:ygg.dash.main",
        3,
        "act",
        new RecordPayload(ThingKeys.EmptyPayloadSchema, new byte[] { 0x90 }),
        ImmutableArray.Create(
            new CapturedInput("t", new TextValue("hi")),
            new CapturedInput("n", new NumberValue(1.5)),
            new CapturedInput("b", new BoolValue(true)),
            new CapturedInput("c", new ChoiceValue("a"))),
        "native-host",
        "2026-12-31T17:00:00Z",
        "delegate.ops",
        "btn",
        ImmutableArray.Create("row-0", "row-1"));

    private static CommandResult BuildCanonicalResult() =>
        CommandResult.Completed(
            BuildCanonicalInvocation(),
            2,
            3,
            true,
            new OpenExternalEffect("https://eureka.gamecult.org/", new CommandIdRef("resumed")));

    private static AssetCatalog BuildCanonicalAssetCatalog() => new(
        "ygg.dash",
        "icons",
        1,
        ImmutableArray.Create(new AssetEntry("logo", "image/png", "https://assets.gamecult.org/logo.png", 64, 64)));

    private static WidgetManifest BuildCanonicalWidgetManifest() =>
        WidgetManifest.Create("ygg.dash", "Yggdrasil Dashboard")
            .AddWidget("traffic", "Website Traffic", "thing:surface:ygg.dash.traffic", WidgetSpan.S2X2, 0)
            .AddWidget("host", "Host & Services", "thing:surface:ygg.dash.host", WidgetSpan.S1X1, 1)
            .AllowModal("thing:surface:ygg.dash.inspector");

    [Test]
    public void AllSixThing3VectorsConstructFromScratchAndDecodeByteForByte()
    {
        var registry = CultDocumentRegistry.ForTypes(AllDocumentTypes);
        var cases = new (Type DocType, object Built, string File, string ExpectedKey)[]
        {
            (typeof(SurfaceDocument), BuildCanonicalSurface(), "surface.msgpack", "thing:surface:ygg.dash.main"),
            (typeof(CompositionDocument), BuildCanonicalComposition(), "composition.msgpack", "thing:composition:ygg.dash.card.v1"),
            (typeof(CommandInvocation), BuildCanonicalInvocation(), "invocation.msgpack", "thing:invocation:3f2b8c1e-5d44-4a6b-9a07-1c2d3e4f5a6b"),
            (typeof(CommandResult), BuildCanonicalResult(), "result.msgpack", "thing:result:3f2b8c1e-5d44-4a6b-9a07-1c2d3e4f5a6b.2"),
            (typeof(AssetCatalog), BuildCanonicalAssetCatalog(), "asset_catalog.msgpack", "thing:asset_catalog:ygg.dash.icons"),
            (typeof(WidgetManifest), BuildCanonicalWidgetManifest(), "widget_manifest.msgpack", "thing:widgets"),
        };

        foreach (var (docType, built, file, expectedKey) in cases)
        {
            var raw = File.ReadAllBytes(VectorPath(file));
            var fromScratchBytes = CultDocumentMessagePackSerialization.SerializeUntyped(built, docType, registry);
            Assert.That(fromScratchBytes, Is.EqualTo(raw), $"{file}: from-scratch C# encode must match Rust vector byte-for-byte");

            var decoded = CultDocumentMessagePackSerialization.DeserializeUntyped(docType, raw, registry);
            Assert.That(decoded, Is.EqualTo(built), $"{file}: decoded vector must equal from-scratch C# object");

            var reEncoded = CultDocumentMessagePackSerialization.SerializeUntyped(decoded, docType, registry);
            Assert.That(reEncoded, Is.EqualTo(raw), $"{file}: round-trip re-encode");

            var actualKey = (string)docType.GetProperty("RecordKey")!.GetValue(decoded)!;
            Assert.That(actualKey, Is.EqualTo(expectedKey), file);
        }

        // Also check WidgetManifest.DecodePayload / EncodePayload direct parity
        var wmBuilt = BuildCanonicalWidgetManifest();
        var wmBytes = File.ReadAllBytes(VectorPath("widget_manifest.msgpack"));
        Assert.That(wmBuilt.EncodePayload(), Is.EqualTo(wmBytes));
        var wmDecoded = WidgetManifest.FromStatePayload("ygg.dash", WidgetManifest.CanonicalRecordKey, wmBytes);
        Assert.That(wmDecoded, Is.EqualTo(wmBuilt));
        Assert.That(wmDecoded.EncodePayload(), Is.EqualTo(wmBytes));
    }

    [Test]
    public void CatalogMembersMatchGeneratedParityTsv()
    {
        var registry = CultDocumentRegistry.ForTypes(AllDocumentTypes);
        var actualRows = new List<string>
        {
            "type_id\tschema\tversion\tslot\tmember_name\ttype_name\tis_reference\tis_many\ttarget_schema_name\tis_name\tindex_alias",
        };

        foreach (var type in AllDocumentTypes.OrderBy(t => registry.GetRequired(t).ToCatalogEntry().SchemaName, StringComparer.Ordinal))
        {
            var entry = registry.GetRequired(type).ToCatalogEntry();
            var docTypeConst = (string)type.GetField("DocumentType")!.GetRawConstantValue()!;
            var schemaConst = (string)type.GetField("SchemaName")!.GetRawConstantValue()!;
            var versionConst = (string)type.GetField("SchemaVersion")!.GetRawConstantValue()!;
            Assert.That(entry.SchemaName, Is.EqualTo(docTypeConst), type.Name);
            Assert.That(entry.SchemaVersion, Is.EqualTo(versionConst), type.Name);

            foreach (var m in entry.Members)
            {
                actualRows.Add(
                    $"{docTypeConst}\t{schemaConst}\t{entry.SchemaVersion}\t{m.Slot}\t{m.MemberName}\t{m.TypeName}\t"
                    + $"{(m.IsReference ? "true" : "false")}\t{(m.IsMany ? "true" : "false")}\t{m.TargetSchemaName ?? ""}\t{(m.IsName ? "true" : "false")}\t{m.IndexAlias ?? ""}");
            }
        }

        var expectedRows = File.ReadAllLines(ParityPath("catalog-members.tsv")).Where(l => l.Length > 0).ToArray();
        Assert.That(actualRows.ToArray(), Is.EqualTo(expectedRows));
    }

    [Test]
    public void ExportedTypesMatchTypeNamesTxtAndExplicitHandWrittenSurface()
    {
        var generatedNames = File.ReadAllLines(ParityPath("type-names.txt"))
            .Where(l => l.Length > 0)
            .OrderBy(n => n, StringComparer.Ordinal)
            .ToArray();

        var assemblyTypes = typeof(CommandResult).Assembly.GetExportedTypes();
        var nsContract = assemblyTypes
            .Where(t => t.Namespace == "GameCult.Thing.Contract")
            .Select(t => t.Name)
            .OrderBy(n => n, StringComparer.Ordinal)
            .ToArray();

        var expectedContractNs = generatedNames.Append("ThingKeys").OrderBy(n => n, StringComparer.Ordinal).ToArray();
        Assert.That(nsContract, Is.EqualTo(expectedContractNs));

        var nsWire = assemblyTypes
            .Where(t => t.Namespace == "GameCult.Thing.Contract.Wire")
            .Select(t => t.Name)
            .OrderBy(n => n, StringComparer.Ordinal)
            .ToArray();
        var expectedWireNs = new[]
        {
            "AdmitContractWsFrame",
            "AdmitStateWsFrame",
            "CommandInvocationWsFrame",
            "MountSurfaceWsFrame",
            "RemoveRecordWsFrame",
            "SchemaCatalogWsFrame",
            "ThingWsFrame",
            "ThingWsFrameErrorKind",
            "ThingWsFrameException",
            "ThingWsSchemaMember",
        };
        Assert.That(nsWire, Is.EqualTo(expectedWireNs));

        var nsAuthoring = assemblyTypes
            .Where(t => t.Namespace == "GameCult.Thing.Contract.Authoring")
            .Select(t => t.Name)
            .OrderBy(n => n, StringComparer.Ordinal)
            .ToArray();
        var expectedAuthoringNs = new[]
        {
            "BindExtensions",
            "Bind`1",
            "DragSpec",
            "NodeBuilder",
            "PathBuilder",
            "ProviderSurface",
            "Rgba",
            "StateRef`1",
            "StyleClassBuilder",
            "StyleOverrideBuilder",
            "ThingProvider",
            "ThingProviderSession",
            "Ui",
            "UiScope",
            "Val",
        };
        Assert.That(nsAuthoring, Is.EqualTo(expectedAuthoringNs));
        Assert.That(
            assemblyTypes.Length,
            Is.EqualTo(expectedContractNs.Length + expectedWireNs.Length + expectedAuthoringNs.Length));
    }

    [Test]
    public void UnitArmsAndValueEqualityBehaveCorrectly()
    {
        Assert.That(CursorIcon.Pointer == new CursorIconPointer(), Is.True);
        Assert.That(CursorIcon.Pointer.Equals(new CursorIconPointer()), Is.True);
        Assert.That(CursorIcon.Default == new CursorIconDefault(), Is.True);
        Assert.That(CursorIcon.NwseResize == new CursorIconNwseResize(), Is.True);
        Assert.That(CursorIcon.Pointer == CursorIcon.Grab, Is.False);
        Assert.That(HitMode.DropTarget == new HitModeDropTarget(), Is.True);

        var c1 = new ColorRefRgba(10, 20, 30, 255);
        var c2 = new ColorRefRgba(10, 20, 30, 255);
        Assert.That(c1, Is.EqualTo(c2));
        Assert.That(c1.GetHashCode(), Is.EqualTo(c2.GetHashCode()));
    }

    [Test]
    public void CommandResultEnforcesFactoryOnlyAndAllDomainsHold()
    {
        var pubCtors = typeof(CommandResult).GetConstructors(BindingFlags.Public | BindingFlags.Instance);
        var privCtors = typeof(CommandResult).GetConstructors(BindingFlags.NonPublic | BindingFlags.Instance);
        Assert.That(pubCtors, Is.Empty);
        Assert.That(privCtors, Has.Length.EqualTo(1));

        Assert.Throws<ThingDomainException>(() => CommandResult.Pending(null!, 1, "m"));
        Assert.Throws<ThingDomainException>(() => CommandResult.Completed(null!, 1, null, false, null));
        Assert.Throws<ThingDomainException>(() => CommandResult.Denied(null!, 1, "r", null));
        Assert.Throws<ThingDomainException>(() => CommandResult.Failed(null!, 1, "r"));

        var registry = CultDocumentRegistry.ForTypes(AllDocumentTypes);
        var inv = BuildCanonicalInvocation();

        Assert.Throws<ThingDomainException>(() => CommandResult.Failed(inv, 0, "r"));
        Assert.Throws<ThingDomainException>(() => CommandResult.Failed(inv, -1, "r"));

        var badResultBytes = MessagePackSerializer.Serialize(new object?[]
        {
            inv.InvocationId,
            0,
            new object?[] { 3, new object?[] { "reason" } },
        });
        var ex = Assert.Throws<MessagePackSerializationException>(() =>
            CultDocumentMessagePackSerialization.DeserializeUntyped(typeof(CommandResult), badResultBytes, registry));
        Assert.That(ex!.InnerException, Is.TypeOf<ThingDomainException>());

        // Domain refusals across Thing 3 domains including FunctionKeyNumber & CharKey
        Assert.Throws<ThingDomainException>(() => new FontAxis("bad", 400.0));
        Assert.Throws<ThingDomainException>(() => new FunctionKey(0));
        Assert.Throws<ThingDomainException>(() => new FunctionKey(25));
        Assert.DoesNotThrow(() => new FunctionKey(1));
        Assert.DoesNotThrow(() => new FunctionKey(24));

        Assert.Throws<ThingDomainException>(() => new ShortcutKeyChar(""));
        Assert.Throws<ThingDomainException>(() => new ShortcutKeyChar("ab"));
        foreach (var badChar in new[] { " ", "\0", "\n", "\r", "\t", "\x1b", "\x7f", "\u0085", "\uD800" })
        {
            Assert.Throws<ThingDomainException>(() => new ShortcutKeyChar(badChar));
        }
        Assert.DoesNotThrow(() => new ShortcutKeyChar("🎉"));

        Assert.Throws<ThingDomainException>(() => new ValOpacityConst(1.5));
        Assert.Throws<ThingDomainException>(() => new ValFiniteF64Const(double.NaN));
        Assert.Throws<ThingDomainException>(() => new StaticBorder(new StaticSolidFill(new ColorRefToken("a")), -1.0));
    }

    [Test]
    public void PreH15SurfaceDecodesCleanlyWithDefaultedOptionalSlots()
    {
        const string preH15SurfaceHex = "98a87967672e64617368a46d61696e03b65468696e6720332050617269747920537572666163659200989da4726f6f74920091c3920091cb3fee666666666666920091a9613131793a726f6f74920194920093a87967672e64617368ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a773756d6d617279c0c092029092059097999200919201941e283cccff92920091920091ac7468696e672e616363656e74cb3ff800000000000094cb4010000000000000cb4010000000000000cb4010000000000000cb401000000000000094cb0000000000000000cb4000000000000000cb4020000000000000920194000000cc80cb3feb333333333333920091b07468696e672e746578742e686f766572920091920194ccffccc850ccff920091920091b27468696e672e7374726f6b652e686f76657292069099c0c0c0c0cb3fe8000000000000c0c0c092019099c0c0c0c0c0920194ccf0ccf0ccffccffc0c0c099c0c0c0c0cb3fd999999999999ac0c0c092089099920192920095cb0000000000000000cb0000000000000000cb3ff0000000000000cb3ff0000000000000c09292cb0000000000000000920091ac7468696e672e647261672e3092cb3ff0000000000000920091ac7468696e672e647261672e31c0c0c0c0c0c0c0920790c0c0c0c0c0c0c0dc001a92009092019092009092920091920091cb4020000000000000920091920091cb402000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920390920390929203909203909292039092039092009094920091920194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a1799201910092009302c2a125c0c0c0920191920091cbc029000000000000920190920490920090920190920590cb3ff0000000000000cb000000000000000092049091920291920091cb3ff000000000000090920090920390920390010194920192920194cb3fe0000000000000cb3fe0000000000000cb3ff0000000000000c09292cb0000000000000000920091aa7468696e672e62672e3092cb3ff0000000000000920294920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a6616363656e749201910092009302c2a125c092920091920194505a78ccff920091cb3ff000000000000094920091cb4020000000000000920091cb4020000000000000920091cb4020000000000000920091cb402000000000000094920091cb0000000000000000920091cb4010000000000000920091cb4028000000000000920194000000649201909d92019b9da57469746c65920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a57469746c659201910092009302c2a125c0ad7468696e672e68656164696e67c302c29192a477676874cb4082c000000000009194a4746e756d0100c000c0c09202969da3696d67920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0a569636f6e73a46c6f676f920090920091a44c6f676fc09203979da362746e920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c09192019b9da762746e5f6c626c920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920091a352756eac7468696e672e627574746f6ec2c0c29090c0c0c0920091a3616374920091c3920194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a66163746976659201910092009302c2a125c0c0c09204939da3746f67920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a7656e61626c65649201910092009302c2a125c0920091a36163749205979da3736c64920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0cb0000000000000000cb4059000000000000cb3fe0000000000000920194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a6736c696465729201910092009302c2a125c0920091a3616374c09206979da3696e70920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0c2920090920091a6536561726368920091a0920091a3616374c09207949da373656c920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c09200919192a161a5416c70686194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a663686f6963659201910092009302c2a125c0920091a36163749208949da3726570920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920093c0aa7967672e726f772e7631a4726f773a9191920091a2696492019b9da87265705f6974656d920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c09201949201909191920091a46e616d65920190c0aa7468696e672e626f6479c2c0c29090c0c0c09209959da36f766c920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920191a362746ec3920091a361637490920adc00129da3706c74920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c094920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a67365726965739201910092009302c2a125c0920290cb0000000000000000cb404e000000000000c0c0920091920091cb4069000000000000920191920091cb4059000000000000c0920091a3616374c0c0c0c0c0c0c0920b959da3656d62920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0aa76696577706f72743364a57363656e65cb4074000000000000cb406e000000000000920c939da87573655f63617264920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c093a87967672e64617368a463617264019a92a174920091a2686992a16e920191cb404500000000000092a162920291c392a164920394920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a5626f756e649201910092009302c2a125c092a163920491920194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a46c6973749201910092009302c2a125c092a3636d64920591920091a361637492a4736c6f749206919092a3636f6c920791920091ac7468696e672e616363656e7492a364696d920891920091920091cb403000000000000092a26f70920991cb3fe8000000000000920e9c9da56761756765920091c3920091cb3fee666666666666920091aa613131793a6761756765920194920093a87967672e64617368ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a773756d6d617279c0c092019092099097999200919201941e283cccff92920091920091ac7468696e672e616363656e74cb3ff800000000000094cb4010000000000000cb4010000000000000cb4010000000000000cb401000000000000094cb0000000000000000cb4000000000000000cb4020000000000000920194000000cc80cb3feb333333333333920091b07468696e672e746578742e686f766572920091920194ccffccc850ccff920091920091b27468696e672e7374726f6b652e686f76657292069099c0c0c0c0cb3fe8000000000000c0c0c092019099c0c0c0c0c0920194ccf0ccf0ccffccffc0c0c099c0c0c0c0cb3fd999999999999ac0c0c092089099920192920095cb0000000000000000cb0000000000000000cb3ff0000000000000cb3ff0000000000000c09292cb0000000000000000920091ac7468696e672e647261672e3092cb3ff0000000000000920091ac7468696e672e647261672e31c0c0c0c0c0c0c0920790c0c0c0c0c0c0c0cb405e000000000000cb405e0000000000009a920092cb0000000000000000cb0000000000000000920192cb4024000000000000cb4024000000000000920294cb4034000000000000cb0000000000000000cb403e000000000000cb4024000000000000920396cb4024000000000000cb4034000000000000cb4034000000000000cb4034000000000000cb403e000000000000cb403e000000000000920490920597cb0000000000000000cb4049000000000000cb4000000000000000cb4059000000000000cb4049000000000000cb4000000000000000920290920695cb4010000000000000cb4010000000000000cb4034000000000000cb4024000000000000cb3ff0000000000000920794cb404e000000000000cb404e000000000000cb4038000000000000c0920896cb4024000000000000cb4024000000000000cb4044000000000000cb403400000000000094920091cb4010000000000000920091cb4010000000000000920091cb4010000000000000920091cb4010000000000000c0920996cb404e000000000000cb404e000000000000cb4045000000000000cbbff921fb54442d18920194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a76172635f656e649201910092009302c2a125c0920091cb4018000000000000c0920091920194101830ccc894cb4008000000000000920290920090cb4010000000000000920091920091b27468696e672e67617567652e7374726f6b65c0920091a3616374c0c0920091a3616374c0c09194a3616374b867616d6563756c742e7468696e67332e656d7074792e763191a3696e70a850726f636565643f939492009094c2c2c2c2a3616374c294920f910c94c3c3c2c2a3616374c394921091a16b94c2c2c2c2a3616374c2c0";
        var registry = CultDocumentRegistry.ForTypes(AllDocumentTypes);
        var raw = Convert.FromHexString(preH15SurfaceHex);
        var decoded = (SurfaceDocument)CultDocumentMessagePackSerialization.DeserializeUntyped(typeof(SurfaceDocument), raw, registry);
        Assert.That(decoded, Is.EqualTo(BuildCanonicalSurface()));

        var root = (BoxNode)decoded.Root;
        var tog = (ToggleNode)root.Children[3];
        Assert.That(tog.Enabled, Is.Null);
        var sld = (SliderNode)root.Children[4];
        Assert.That(sld.Enabled, Is.Null);
        var inp = (TextInputNode)root.Children[5];
        Assert.That(inp.Enabled, Is.Null);
        Assert.That(inp.ReadOnly, Is.Null);
        Assert.That(inp.MaxLength, Is.Null);
        var sel = (SelectNode)root.Children[6];
        Assert.That(sel.Enabled, Is.Null);
    }

    [Test]
    public void H15aWireDecodeRejectsNegativeMaxLengthAndUnknownInputKind()
    {
        var registry = CultDocumentRegistry.ForTypes(AllDocumentTypes);
        var validSurface = Authoring.Ui.Surface("p", "s", 1, "t", ui =>
        {
            ui.TextInput("go").Password().MaxLength(32);
        });
        var validBytes = validSurface.EncodePayload();

        // Find unique InputKind.Password [0x92, 0x02, 0x90] and replace arm key 2 -> 3
        var ikMatches = new List<int>();
        for (var i = 0; i <= validBytes.Length - 3; i++)
        {
            if (validBytes[i] == 0x92 && validBytes[i + 1] == 0x02 && validBytes[i + 2] == 0x90)
            {
                ikMatches.Add(i);
            }
        }
        Assert.That(ikMatches, Has.Count.EqualTo(1));
        var badInputKind = (byte[])validBytes.Clone();
        badInputKind[ikMatches[0] + 1] = 0x03;
        Assert.Throws<MessagePackSerializationException>(() =>
            CultDocumentMessagePackSerialization.DeserializeUntyped(typeof(SurfaceDocument), badInputKind, registry));

        // Tail of SurfaceDocument with single-child Col->TextInput(MaxLength=32): [..., 0x20, 0x90, 0x90, 0xc0]
        Assert.That(validBytes[^4..], Is.EqualTo(new byte[] { 0x20, 0x90, 0x90, 0xc0 }));
        var badMaxLen = (byte[])validBytes.Clone();
        badMaxLen[^4] = 0xff; // -1 fixint
        var ex = Assert.Throws<MessagePackSerializationException>(() =>
            CultDocumentMessagePackSerialization.DeserializeUntyped(typeof(SurfaceDocument), badMaxLen, registry));
        Assert.That(ex!.InnerException, Is.TypeOf<ThingDomainException>());
    }
}
