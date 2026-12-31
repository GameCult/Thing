using GameCult.Thing.Contract;

namespace GameCult.Thing.Contract.Tests;

/// <summary>
/// The values the goldens and the other tests share, ported from crates/thing-contract/tests/common/mod.rs and
/// tests/goldens.rs. Every value is built through the package's public constructors; no bytes are spelled here.
/// </summary>
internal static class Builders
{
    // A Bind's slots, held until a union arm takes them: the arms carry the slots flat, so there is no shared Bind arm.
    internal sealed record BindParts(StateSource Source, MemberPath Member, Format? Format)
    {
        public Bind ToBind() => new(Source, Member, Format);
        public TextSource Text() => new TextSourceBound(Source, Member, Format);
        public NumberSource Number() => new NumberSourceBound(Source, Member, Format);
        public BoolSource Bool() => new BoolSourceBound(Source, Member, Format);
        public CollectionSource Collection() => new CollectionSourceMember(Source, Member, Format);
        public ArgValue Arg() => new ArgValueBind(Source, Member, Format);
    }

    public static TextSource LitText(string value) => new TextLiteral(value);
    public static BoolSource LitBool(bool value) => new BoolLiteral(value);
    public static NumberSource LitNumber(double value) => new NumberLiteral(value);

    public static MemberPath Names(params string[] names) =>
        new(names.Select(name => (MemberStep)new MemberName(name)).ToList());

    public static BindParts RecordBind(MemberPath member, Format? format) =>
        new(new StateRef("provider.a", "gamecult.thing.test.v1", "row-1"), member, format);

    public static BindParts ItemBind(MemberPath member) => new(new StateSourceItem(), member, null);

    public static CommandRef Command(string id) => new CommandIdRef(id);

    public static NodeCommon Common(string id) => new(id, LitBool(true), null);

    public static Dimension Px(double value) => new DimensionPx(value);

    public static Size2 Size(Dimension width, Dimension height) => new(width, height);

    public static Edges AllEdges(Dimension all) => new(all, all, all, all);

    public static BoxStyle Style(
        Display? display = null,
        Direction? direction = null,
        Wrap? wrap = null,
        Position? position = null,
        Overflow? overflow = null,
        ItemAlign? alignItems = null,
        ItemAlign? alignSelf = null,
        ContentAlign? alignContent = null,
        ContentAlign? justifyContent = null,
        Dimension? basis = null,
        List<Dimension>? gridColumns = null,
        List<Dimension>? gridRows = null,
        GridAutoFlow? gridAutoFlow = null,
        Dimension? gridAutoRows = null,
        Dimension? gridAutoFillMin = null,
        int gridColumnSpan = 0,
        int gridRowSpan = 0) =>
        new(
            display ?? new DisplayFlex(),
            direction ?? new DirectionColumn(),
            wrap ?? new WrapNoWrap(),
            Size(Px(4), Px(8)),
            AllEdges(Px(2)),
            AllEdges(new DimensionAuto()),
            Size(new DimensionPercent(100), new DimensionContent()),
            Size(Px(0), Px(0)),
            Size(new DimensionAuto(), new DimensionAuto()),
            position ?? new PositionRelative(),
            AllEdges(new DimensionAuto()),
            overflow ?? new OverflowVisible(),
            alignItems ?? new ItemAlignStretch(),
            alignSelf ?? new ItemAlignAuto(),
            alignContent ?? new ContentAlignStart(),
            justifyContent ?? new ContentAlignSpaceBetween(),
            1.0,
            0.0,
            basis ?? new DimensionAuto(),
            gridColumns ?? new List<Dimension>(),
            gridRows ?? new List<Dimension>(),
            gridAutoFlow ?? new GridAutoFlowRow(),
            gridAutoRows ?? new DimensionAuto(),
            gridAutoFillMin ?? new DimensionAuto(),
            gridColumnSpan,
            gridRowSpan);

    public static Paint PlainPaint() => new(null, null, CornerRadii.Zero, null);

    public static Node Boxed(string id, params Node[] children) =>
        new BoxNode(Common(id), Style(), PlainPaint(), new RoleGroup(), children.ToList());

    public static Node Text(string id, string content) =>
        new TextNode(Common(id), LitText(content), "body", true, null, false, Array.Empty<FontAxis>(), Array.Empty<FontFeature>(), null);

    public static CommandInvocation Invocation() => new(
        "3f2b8c1e-5d44-4a6b-9a07-1c2d3e4f5a6b",
        "thing:surface:provider.a.main",
        7,
        "go",
        new RecordPayload("gamecult.thing.test.go.v1", new byte[] { 0x91, 0x01, 0xff, 0x00 }),
        new List<CapturedInput>
        {
            new("name-input", new TextValue("Ada")),
            new("level", new NumberValue(0.75)),
            new("flag", new BoolValue(true)),
            new("pick", new ChoiceValue("a")),
        },
        "renderer.web",
        "2026-01-01T00:00:00Z",
        "delegate-1",
        "go-button",
        new List<string> { "outer", "inner" });

    public static CommandInvocation InvocationNamed(string id) => new(
        id, "thing:surface:provider.a.main", 7, "go",
        new RecordPayload("gamecult.thing.test.go.v1", new byte[] { 0x91, 0x01, 0xff, 0x00 }),
        new List<CapturedInput>(), "renderer.web", "2026-01-01T00:00:00Z", null, "go-button", new List<string>());

    public static List<BindParts> BindAllFormats()
    {
        var number = new NumberFormat(2, true, "ms");
        var affix = new AffixFormat("$", "/s");
        var indexed = new MemberPath(new List<MemberStep> { new MemberName("items"), new MemberIndex(3) });
        return new List<BindParts>
        {
            RecordBind(indexed, number),
            RecordBind(Names("elapsed"), new FormatDuration()),
            RecordBind(Names("at"), new FormatTimestamp()),
            RecordBind(Names("price"), affix),
            RecordBind(Names("plain"), null),
            ItemBind(Names("name")),
        };
    }

    public static SurfaceDocument FullSurface()
    {
        var binds = BindAllFormats();
        var boundText = binds[3].Text();
        var boundBool = binds[4].Bool();
        var boundNumber = binds[0].Number();

        var painted = new BoxNode(
            new NodeCommon("painted", new BoolSourceParam("show"), new TextSourceParam("label"), new HitModeDropTarget()),
            Style(
                display: new DisplayGrid(),
                direction: new DirectionRowReverse(),
                wrap: new WrapWrapReverse(),
                position: new PositionAbsolute(),
                overflow: new OverflowScroll(),
                alignItems: new ItemAlignBaseline(),
                alignSelf: new ItemAlignCenter(),
                alignContent: new ContentAlignSpaceAround(),
                justifyContent: new ContentAlignSpaceEvenly(),
                gridColumns: new List<Dimension> { new DimensionFr(1), Px(120) },
                gridRows: new List<Dimension> { new DimensionContent() },
                gridAutoFlow: new GridAutoFlowRowDense(),
                gridAutoRows: Px(140),
                gridAutoFillMin: Px(220),
                gridColumnSpan: 2,
                gridRowSpan: 3),
            new Paint(
                new Gradient(
                    new LinearGradient(0.0, 0.0, 160.0, 80.0),
                    new List<GradientStop>
                    {
                        new(0.0, new ThemeToken("surface.raised")),
                        new(1.0, new Rgba(10, 20, 30, 255)),
                    }),
                new Border(new SolidFill(new Rgba(1, 2, 3, 255)), 1.5),
                new CornerRadii(4.0, 6.0, 8.0, 2.0),
                new DropShadow(0.0, 4.0, 8.0, new Rgba(0, 0, 0, 128))),
            new RoleRegion(),
            new List<Node> { Text("deep-text", "deep") },
            Command("go"),
            Command("close"));

        var repeat = new RepeatNode(
            Common("rows"),
            new RecordsSource(null, "gamecult.thing.test.v1", "row-"),
            Names("id"),
            new TextNode(Common("row-name"), ItemBind(Names("name")).Text(), "body", false, 2, true, Array.Empty<FontAxis>(), Array.Empty<FontFeature>(), null));

        var leaves = new List<Node>
        {
            new TextNode(
                Common("t-bound"),
                boundText,
                "label",
                true,
                null,
                false,
                new List<FontAxis> { new("wght", 700.0), new("slnt", -8.0) },
                new List<FontFeature> { new("liga", 1, 0, null), new("kern", 1, 0, 4) },
                0),
            new PathNode(
                Common("path-bezier"),
                48.0,
                48.0,
                new List<PathOp>
                {
                    new PathMoveTo(2.0, 20.0),
                    new PathLineTo(12.0, 4.0),
                    new PathQuadTo(18.0, 2.0, 22.0, 20.0),
                    new PathCubicTo(24.0, 26.0, 8.0, 28.0, 2.0, 20.0),
                    new PathOpClose(),
                },
                unchecked((long)0x1234_5678_9abc_def0UL),
                new Gradient(
                    new RadialGradient(24.0, 24.0, 20.0),
                    new List<GradientStop>
                    {
                        new(0.0, new Rgba(255, 255, 255, 255)),
                        new(1.0, new ThemeToken("thing.control.accent")),
                    }),
                new StrokeStyle(2.0, new StrokeCapRound(), new StrokeJoinBevel(), 4.0),
                new DropShadow(1.0, 2.0, 3.0, new Rgba(0, 0, 0, 96)),
                Command("go"),
                new CommandRefParam("wheel")),
            new PathNode(
                Common("path-expanded"),
                64.0,
                64.0,
                new List<PathOp>
                {
                    new PathLine(2.0, 2.0, 2.0, 30.0, 2.0, 4.0, new StrokeCapSquare()),
                    new PathRect(4.0, 8.0, 12.0, 10.0, 1.5),
                    new PathCircle(40.0, 16.0, 6.0, null),
                    new PathRoundedRect(4.0, 24.0, 20.0, 12.0, new CornerRadii(2.0, 3.0, 4.0, 1.0), 1.0),
                    new PathArc(44.0, 44.0, 12.0, -Math.PI / 2.0, Math.PI / 2.0, 3.0),
                },
                null,
                new SolidFill(new Rgba(40, 120, 200, 255)),
                null,
                null),
            new ImageNode(Common("img"), "icons", "gear", new ImageFitCover(), LitText("a gear")),
            new ButtonNode(Common("go"), new List<Node> { Text("go-label", "Go") }, Command("go"), boundBool, new BoolSourceParam("active")),
            new ToggleNode(Common("flag"), boundBool, new CommandRefParam("toggle")),
            new SliderNode(Common("level"), 0.0, 1.0, 0.25, boundNumber, Command("set-level")),
            new TextInputNode(Common("name-input"), true, new InputKindNumber(), LitText("name"), new TextSourceParam("initial"), Command("rename")),
            new TextInputNode(Common("title-input"), false, new InputKindText(), LitText("title"), new TextSourceParam("initial"), Command("retitle")),
            new SelectNode(
                Common("pick"),
                new LiteralOptions(new List<SelectOption> { new("a", "Alpha") }),
                binds[4].ToBind(),
                Command("pick")),
            new SelectNode(
                Common("pick-bound"),
                new BoundOptions(binds[0].Collection(), Names("id"), Names("name")),
                binds[5].ToBind(),
                Command("pick")),
            repeat,
            new OverlayNode(Common("menu"), new AnchorNode("go"), false, Command("close"), new List<Node> { Text("menu-item", "one") }),
            new OverlayNode(Common("dialog"), new AnchorViewport(), true, Command("close"), new List<Node>()),
            new PlotNode(Common("trend"), binds[1].ToBind(), new PlotMarkArea(), 0.0, null, null, 100.0, new DimensionPercent(100.0), Px(120.0), Command("go"), Command("close")),
            new EmbedNode(Common("viewport"), "world.scene", "main", 640.0, 480.0),
            new UseNode(
                Common("kv"),
                new CompositionRef("thing.std", "key-value", 1),
                new List<Arg> { new("key", new TextArg("k")) }),
        };

        var deep = Boxed("d4", painted);
        foreach (var id in new[] { "d3", "d2", "d1" }) deep = Boxed(id, deep);
        var children = new List<Node> { deep };
        children.AddRange(leaves);
        children.Add(new PlotNode(Common("trend-line"), binds[2].ToBind(), new PlotMarkLine(), null, null, null, null));
        children.Add(new PlotNode(Common("trend-bar"), binds[2].ToBind(), new PlotMarkBar(), null, null, null, null));
        var fits = new ImageFit[] { new ImageFitContain(), new ImageFitFill(), new ImageFitUnscaled() };
        for (var index = 0; index < fits.Length; index++)
            children.Add(new ImageNode(Common($"img-fit-{index}"), "icons", "gear", fits[index], LitText("")));
        var roles = new Role[] { new RoleList(), new RoleListItem(), new RoleHeading(), new RoleDialog(), new RoleToolbar() };
        for (var index = 0; index < roles.Length; index++)
        {
            var roleStyle = index == 0
                ? Style(direction: new DirectionRow(), alignContent: new ContentAlignAuto(), justifyContent: new ContentAlignStretch(), gridAutoFlow: new GridAutoFlowColumn())
                : index == 1
                    ? Style(gridAutoFlow: new GridAutoFlowColumnDense())
                    : Style();
            children.Add(new BoxNode(Common($"role-{index}"), roleStyle, PlainPaint(), roles[index], new List<Node>()));
        }

        children.Add(new BoxNode(
            Common("block"),
            Style(
                display: new DisplayBlock(),
                direction: new DirectionColumnReverse(),
                wrap: new WrapWrap(),
                overflow: new OverflowClip(),
                alignContent: new ContentAlignCenter(),
                justifyContent: new ContentAlignEnd(),
                alignItems: new ItemAlignEnd(),
                alignSelf: new ItemAlignStart(),
                basis: new DimensionContent()),
            PlainPaint(),
            new RoleGroup(),
            new List<Node>()));
        children.Add(new TextNode(Common("t-param"), new TextSourceParam("title"), "title", true, null, false, Array.Empty<FontAxis>(), Array.Empty<FontFeature>(), null));
        children.Add(new ToggleNode(new NodeCommon("literal-number", new BoolSourceParam("v"), null, new HitModeIgnore()), LitBool(false), Command("toggle")));
        children.Add(new SliderNode(Common("slider-literal"), -1.0, 1.0, 0.5, LitNumber(0.5), Command("set-level")));
        children.Add(new SliderNode(Common("slider-param"), 0.0, 10.0, 1.0, new NumberSourceParam("n"), Command("set-level")));
        children.Add(new RepeatNode(Common("rows-param"), new CollectionSourceParam("rows"), Names("id"), Text("row-param", "r")));

        return new SurfaceDocument(
            "provider.a",
            "main",
            7,
            "All arms",
            Boxed("root", children.ToArray()),
            new List<CommandDecl>
            {
                new("go", "gamecult.thing.test.go.v1", new List<string> { "name-input", "level" }, "Go now?"),
                new("close", "gamecult.thing.test.close.v1", new List<string>(), null),
            },
            new List<ShortcutDecl>
            {
                new(new ShortcutKeySpace(), KeyModifiers.None, "go", false),
                new(new ShortcutKeyEnter(), new KeyModifiers(true, false, false, false), "go", false),
                new(new ShortcutKeyEscape(), KeyModifiers.None, "close", false),
                new(new ShortcutKeyLeft(), new KeyModifiers(false, true, false, false), "go", true),
                new(new ShortcutKeyRight(), new KeyModifiers(false, false, true, false), "go", true),
                new(new ShortcutKeyUp(), new KeyModifiers(false, false, false, true), "go", true),
                new(new ShortcutKeyDown(), KeyModifiers.None, "go", true),
                new(new ShortcutKeyHome(), KeyModifiers.None, "go", false),
                new(new ShortcutKeyEnd(), KeyModifiers.None, "go", false),
                new(new ShortcutKeyPageUp(), KeyModifiers.None, "go", true),
                new(new ShortcutKeyPageDown(), KeyModifiers.None, "go", true),
                new(new ShortcutKeyBackspace(), KeyModifiers.None, "close", false),
                new(new ShortcutKeyDelete(), KeyModifiers.None, "close", false),
                new(new ShortcutKeyInsert(), KeyModifiers.None, "go", false),
                new(new ShortcutKeyTab(), new KeyModifiers(true, false, false, false), "go", false),
                new(new FunctionKey(12), new KeyModifiers(true, true, false, false), "go", false),
                new(new CharKey("k"), new KeyModifiers(false, true, true, true), "close", false),
            });
    }

    public static CompositionDocument FullComposition()
    {
        var args = new List<Arg>
        {
            new("text", new TextArg("t")),
            new("number", new NumberArg(2.5)),
            new("bool", new BoolArg(true)),
            new("bind", RecordBind(Names("x"), null).Arg()),
            new("collection", new CollectionArg(new CollectionSourceParam("rows"))),
            new("command", new CommandArg(Command("go"))),
            new("slot", new SlotArg(new List<Node> { Text("slot-text", "inside"), Boxed("slot-box") })),
        };
        var innerUse = new UseNode(Common("inner"), new CompositionRef("thing.std", "card", 2), args);
        return new CompositionDocument(
            "provider.a",
            "panel",
            3,
            new List<ParamDecl>
            {
                new("title", new ParamKindText()),
                new("count", new ParamKindNumber()),
                new("on", new ParamKindBool()),
                new("source", new ParamKindBind()),
                new("rows", new ParamKindCollection()),
                new("act", new ParamKindCommand()),
                new("body", new ParamKindSlot()),
            },
            Boxed("panel-root", Text("panel-title", "t"), innerUse, new SlotNode(new ParamName("body"))));
    }

    public static List<(string Name, CommandResult Result)> Results(CommandInvocation invocation) => new()
    {
        ("result-pending", CommandResult.Pending(invocation, 1, "working")),
        ("result-completed", CommandResult.Completed(invocation, 2, 8, true, null)),
        ("result-completed-open-surface", CommandResult.Completed(invocation, 3, null, false, new OpenSurfaceEffect("thing:surface:provider.a.next"))),
        ("result-completed-open-external", CommandResult.Completed(invocation, 4, 9, true, new OpenExternalEffect("https://example.test/auth", Command("resume")))),
        ("result-denied", CommandResult.Denied(invocation, 5, "not yours", "go")),
        ("result-denied-no-node", CommandResult.Denied(invocation, 6, "not allowed", null)),
        ("result-failed", CommandResult.Failed(invocation, 7, "broke")),
    };

    public static AssetCatalog FullAssetCatalog() => new(
        "provider.a",
        "icons",
        2,
        new List<AssetEntry>
        {
            new("gear", "image/png", "assets/gear.png", 32, 32),
            new("bolt", "image/svg+xml", "assets/bolt.svg", 0, 0),
        });

    public static SurfaceDocument SurfaceOf(string provider, string label) =>
        new(provider, label, 1, "", Boxed("r"), new List<CommandDecl>());

    public static CompositionDocument CompositionOf(string publisher, string name, long version) =>
        new(publisher, name, version, new List<ParamDecl>(), Boxed("r"));

    public static AssetCatalog CatalogOf(string provider, string id) => new(provider, id, 1, new List<AssetEntry>());
}
