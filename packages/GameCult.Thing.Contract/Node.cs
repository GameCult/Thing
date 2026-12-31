using System;
using System.Collections.Generic;
using System.Collections.Immutable;
using GameCult.Caching;
using MessagePack;

namespace GameCult.Thing.Contract;

[Union(0, typeof(BoxNode))]
[Union(1, typeof(TextNode))]
[Union(2, typeof(ImageNode))]
[Union(3, typeof(ButtonNode))]
[Union(4, typeof(ToggleNode))]
[Union(5, typeof(SliderNode))]
[Union(6, typeof(TextInputNode))]
[Union(7, typeof(SelectNode))]
[Union(8, typeof(RepeatNode))]
[Union(9, typeof(OverlayNode))]
[Union(10, typeof(PlotNode))]
[Union(11, typeof(EmbedNode))]
[Union(12, typeof(UseNode))]
[Union(13, typeof(SlotNode))]
[Union(14, typeof(PathNode))]
public abstract class Node
{
    internal Node() { }
}

[MessagePackObject]
public sealed class BoxNode : Node
{
    [Key(0)] public NodeCommon Common { get; }
    [Key(1)] public BoxStyle Style { get; }
    [Key(2)] public Paint Paint { get; }
    [Key(3)] public Role Role { get; }
    [Key(4)] public ImmutableArray<Node> Children { get; }
    [Key(5)] public CommandRef? OnPointer { get; }
    [Key(6)] public CommandRef? OnWheel { get; }

    public BoxNode(NodeCommon common, BoxStyle style, Paint paint, Role role, IReadOnlyList<Node> children, CommandRef? onPointer = null, CommandRef? onWheel = null)
    {
        Common = ThingDomain.Present(common, "Common");
        Style = ThingDomain.Present(style, "Style");
        Paint = ThingDomain.Present(paint, "Paint");
        Role = ThingDomain.Present(role, "Role");
        Children = ThingDomain.Items(children, "Children");
        OnPointer = onPointer;
        OnWheel = onWheel;
    }
}

[MessagePackObject]
public sealed class TextNode : Node
{
    [Key(0)] public NodeCommon Common { get; }
    [Key(1)] public TextSource Content { get; }
    [Key(2)] public string StyleToken { get; }
    [Key(3)] public bool Wrap { get; }
    [Key(4)] public int? MaxLines { get; }
    [Key(5)] public bool Selectable { get; }
    [Key(6)] public ImmutableArray<FontAxis> Axes { get; }
    [Key(7)] public ImmutableArray<FontFeature> Features { get; }
    [Key(8)] public int? Palette { get; }

    public TextNode(NodeCommon common, TextSource content, string styleToken, bool wrap, int? maxLines, bool selectable, IReadOnlyList<FontAxis> axes, IReadOnlyList<FontFeature> features, int? palette)
    {
        Common = ThingDomain.Present(common, "Common");
        Content = ThingDomain.Present(content, "Content");
        StyleToken = ThingDomain.Present(styleToken, "StyleToken");
        Wrap = wrap;
        MaxLines = ThingDomain.Count(maxLines);
        Selectable = selectable;
        Axes = ThingDomain.Items(axes, "Axes");
        Features = ThingDomain.Items(features, "Features");
        Palette = ThingDomain.Count(palette);
    }
}

[Union(0, typeof(PathMoveTo))]
[Union(1, typeof(PathLineTo))]
[Union(2, typeof(PathQuadTo))]
[Union(3, typeof(PathCubicTo))]
[Union(4, typeof(PathOpClose))]
[Union(5, typeof(PathLine))]
[Union(6, typeof(PathRect))]
[Union(7, typeof(PathCircle))]
[Union(8, typeof(PathRoundedRect))]
[Union(9, typeof(PathArc))]
public abstract class PathOp
{
    internal PathOp() { }
}

[MessagePackObject]
public sealed class PathMoveTo : PathOp
{
    [Key(0)] public double X { get; }
    [Key(1)] public double Y { get; }

    public PathMoveTo(double x, double y)
    {
        X = x;
        Y = y;
    }
}

[MessagePackObject]
public sealed class PathLineTo : PathOp
{
    [Key(0)] public double X { get; }
    [Key(1)] public double Y { get; }

    public PathLineTo(double x, double y)
    {
        X = x;
        Y = y;
    }
}

[MessagePackObject]
public sealed class PathQuadTo : PathOp
{
    [Key(0)] public double Cx { get; }
    [Key(1)] public double Cy { get; }
    [Key(2)] public double X { get; }
    [Key(3)] public double Y { get; }

    public PathQuadTo(double cx, double cy, double x, double y)
    {
        Cx = cx;
        Cy = cy;
        X = x;
        Y = y;
    }
}

[MessagePackObject]
public sealed class PathCubicTo : PathOp
{
    [Key(0)] public double C1x { get; }
    [Key(1)] public double C1y { get; }
    [Key(2)] public double C2x { get; }
    [Key(3)] public double C2y { get; }
    [Key(4)] public double X { get; }
    [Key(5)] public double Y { get; }

    public PathCubicTo(double c1x, double c1y, double c2x, double c2y, double x, double y)
    {
        C1x = c1x;
        C1y = c1y;
        C2x = c2x;
        C2y = c2y;
        X = x;
        Y = y;
    }
}

[MessagePackObject]
public sealed class PathOpClose : PathOp
{
    public PathOpClose() { }
}

[MessagePackObject]
public sealed class PathLine : PathOp
{
    [Key(0)] public double X0 { get; }
    [Key(1)] public double Y0 { get; }
    [Key(2)] public double W0 { get; }
    [Key(3)] public double X1 { get; }
    [Key(4)] public double Y1 { get; }
    [Key(5)] public double W1 { get; }
    [Key(6)] public StrokeCap Cap { get; }

    public PathLine(double x0, double y0, double w0, double x1, double y1, double w1, StrokeCap cap)
    {
        X0 = x0;
        Y0 = y0;
        W0 = w0;
        X1 = x1;
        Y1 = y1;
        W1 = w1;
        Cap = ThingDomain.Present(cap, "Cap");
    }
}

[MessagePackObject]
public sealed class PathRect : PathOp
{
    [Key(0)] public double X { get; }
    [Key(1)] public double Y { get; }
    [Key(2)] public double W { get; }
    [Key(3)] public double H { get; }
    [Key(4)] public double? StrokeWidth { get; }

    public PathRect(double x, double y, double w, double h, double? strokeWidth)
    {
        X = x;
        Y = y;
        W = w;
        H = h;
        StrokeWidth = strokeWidth;
    }
}

[MessagePackObject]
public sealed class PathCircle : PathOp
{
    [Key(0)] public double Cx { get; }
    [Key(1)] public double Cy { get; }
    [Key(2)] public double R { get; }
    [Key(3)] public double? StrokeWidth { get; }

    public PathCircle(double cx, double cy, double r, double? strokeWidth)
    {
        Cx = cx;
        Cy = cy;
        R = r;
        StrokeWidth = strokeWidth;
    }
}

[MessagePackObject]
public sealed class PathRoundedRect : PathOp
{
    [Key(0)] public double X { get; }
    [Key(1)] public double Y { get; }
    [Key(2)] public double W { get; }
    [Key(3)] public double H { get; }
    [Key(4)] public CornerRadii Radii { get; }
    [Key(5)] public double? StrokeWidth { get; }

    public PathRoundedRect(double x, double y, double w, double h, CornerRadii radii, double? strokeWidth)
    {
        X = x;
        Y = y;
        W = w;
        H = h;
        Radii = ThingDomain.Present(radii, "Radii");
        StrokeWidth = strokeWidth;
    }
}

[MessagePackObject]
public sealed class PathArc : PathOp
{
    [Key(0)] public double Cx { get; }
    [Key(1)] public double Cy { get; }
    [Key(2)] public double Radius { get; }
    [Key(3)] public double StartRad { get; }
    [Key(4)] public double EndRad { get; }
    [Key(5)] public double StrokeWidth { get; }

    public PathArc(double cx, double cy, double radius, double startRad, double endRad, double strokeWidth)
    {
        Cx = cx;
        Cy = cy;
        Radius = radius;
        StartRad = startRad;
        EndRad = endRad;
        StrokeWidth = strokeWidth;
    }
}

[MessagePackObject]
public sealed class PathNode : Node
{
    [Key(0)] public NodeCommon Common { get; }
    [Key(1)] public double Width { get; }
    [Key(2)] public double Height { get; }
    [Key(3)] public ImmutableArray<PathOp> Ops { get; }
    [Key(4)] public long? CacheKey { get; }
    [Key(5)] public FillPaint? Fill { get; }
    [Key(6)] public StrokeStyle? Stroke { get; }
    [Key(7)] public DropShadow? Shadow { get; }
    [Key(8)] public CommandRef? OnPointer { get; }
    [Key(9)] public CommandRef? OnWheel { get; }

    public PathNode(NodeCommon common, double width, double height, IReadOnlyList<PathOp> ops, long? cacheKey, FillPaint? fill, StrokeStyle? stroke, DropShadow? shadow, CommandRef? onPointer = null, CommandRef? onWheel = null)
    {
        Common = ThingDomain.Present(common, "Common");
        Width = width;
        Height = height;
        Ops = ThingDomain.Items(ops, "Ops");
        CacheKey = cacheKey;
        Fill = fill;
        Stroke = stroke;
        Shadow = shadow;
        OnPointer = onPointer;
        OnWheel = onWheel;
    }
}

[MessagePackObject]
public sealed class ImageNode : Node
{
    [Key(0)] public NodeCommon Common { get; }
    [Key(1)] public string Catalog { get; }
    [Key(2)] public string Asset { get; }
    [Key(3)] public ImageFit Fit { get; }
    [Key(4)] public TextSource Alt { get; }

    public ImageNode(NodeCommon common, string catalog, string asset, ImageFit fit, TextSource alt)
    {
        Common = ThingDomain.Present(common, "Common");
        Catalog = ThingDomain.Present(catalog, "Catalog");
        Asset = ThingDomain.Present(asset, "Asset");
        Fit = ThingDomain.Present(fit, "Fit");
        Alt = ThingDomain.Present(alt, "Alt");
    }
}

[MessagePackObject]
public sealed class ButtonNode : Node
{
    [Key(0)] public NodeCommon Common { get; }
    [Key(1)] public ImmutableArray<Node> Content { get; }
    [Key(2)] public CommandRef OnActivate { get; }
    [Key(3)] public BoolSource Enabled { get; }
    [Key(4)] public BoolSource? Active { get; }

    public ButtonNode(NodeCommon common, IReadOnlyList<Node> content, CommandRef onActivate, BoolSource enabled, BoolSource? active = null)
    {
        Common = ThingDomain.Present(common, "Common");
        Content = ThingDomain.Items(content, "Content");
        OnActivate = ThingDomain.Present(onActivate, "OnActivate");
        Enabled = ThingDomain.Present(enabled, "Enabled");
        Active = active;
    }
}

[MessagePackObject]
public sealed class ToggleNode : Node
{
    [Key(0)] public NodeCommon Common { get; }
    [Key(1)] public BoolSource Checked { get; }
    [Key(2)] public CommandRef OnChange { get; }

    public ToggleNode(NodeCommon common, BoolSource @checked, CommandRef onChange)
    {
        Common = ThingDomain.Present(common, "Common");
        Checked = ThingDomain.Present(@checked, "Checked");
        OnChange = ThingDomain.Present(onChange, "OnChange");
    }
}

[MessagePackObject]
public sealed class SliderNode : Node
{
    [Key(0)] public NodeCommon Common { get; }
    [Key(1)] public double Min { get; }
    [Key(2)] public double Max { get; }
    [Key(3)] public double Step { get; }
    [Key(4)] public NumberSource Value { get; }
    [Key(5)] public CommandRef Commit { get; }

    public SliderNode(NodeCommon common, double min, double max, double step, NumberSource value, CommandRef commit)
    {
        Common = ThingDomain.Present(common, "Common");
        Min = min;
        Max = max;
        Step = step;
        Value = ThingDomain.Present(value, "Value");
        Commit = ThingDomain.Present(commit, "Commit");
    }
}

[MessagePackObject]
public sealed class TextInputNode : Node
{
    [Key(0)] public NodeCommon Common { get; }
    [Key(1)] public bool Multiline { get; }
    [Key(2)] public InputKind InputKind { get; }
    [Key(3)] public TextSource Placeholder { get; }
    [Key(4)] public TextSource Initial { get; }
    [Key(5)] public CommandRef Submit { get; }

    public TextInputNode(NodeCommon common, bool multiline, InputKind inputKind, TextSource placeholder, TextSource initial, CommandRef submit)
    {
        Common = ThingDomain.Present(common, "Common");
        Multiline = multiline;
        InputKind = ThingDomain.Present(inputKind, "InputKind");
        Placeholder = ThingDomain.Present(placeholder, "Placeholder");
        Initial = ThingDomain.Present(initial, "Initial");
        Submit = ThingDomain.Present(submit, "Submit");
    }
}

[MessagePackObject]
public sealed class SelectNode : Node
{
    [Key(0)] public NodeCommon Common { get; }
    [Key(1)] public OptionList Options { get; }
    [Key(2)] public Bind Value { get; }
    [Key(3)] public CommandRef OnChange { get; }

    public SelectNode(NodeCommon common, OptionList options, Bind value, CommandRef onChange)
    {
        Common = ThingDomain.Present(common, "Common");
        Options = ThingDomain.Present(options, "Options");
        Value = ThingDomain.Present(value, "Value");
        OnChange = ThingDomain.Present(onChange, "OnChange");
    }
}

[MessagePackObject]
public sealed class RepeatNode : Node
{
    [Key(0)] public NodeCommon Common { get; }
    [Key(1)] public CollectionSource Collection { get; }
    [Key(2)] public MemberPath KeyMember { get; }
    [Key(3)] public Node Template { get; }

    public RepeatNode(NodeCommon common, CollectionSource collection, MemberPath keyMember, Node template)
    {
        Common = ThingDomain.Present(common, "Common");
        Collection = ThingDomain.Present(collection, "Collection");
        KeyMember = ThingDomain.Present(keyMember, "KeyMember");
        Template = ThingDomain.Present(template, "Template");
    }
}

[MessagePackObject]
public sealed class OverlayNode : Node
{
    [Key(0)] public NodeCommon Common { get; }
    [Key(1)] public Anchor Anchor { get; }
    [Key(2)] public bool Modal { get; }
    [Key(3)] public CommandRef Dismiss { get; }
    [Key(4)] public ImmutableArray<Node> Children { get; }

    public OverlayNode(NodeCommon common, Anchor anchor, bool modal, CommandRef dismiss, IReadOnlyList<Node> children)
    {
        Common = ThingDomain.Present(common, "Common");
        Anchor = ThingDomain.Present(anchor, "Anchor");
        Modal = modal;
        Dismiss = ThingDomain.Present(dismiss, "Dismiss");
        Children = ThingDomain.Items(children, "Children");
    }
}

[MessagePackObject]
public sealed class PlotNode : Node
{
    [Key(0)] public NodeCommon Common { get; }
    [Key(1)] public Bind Series { get; }
    [Key(2)] public PlotMark Mark { get; }
    [Key(3)] public double? XMin { get; }
    [Key(4)] public double? XMax { get; }
    [Key(5)] public double? YMin { get; }
    [Key(6)] public double? YMax { get; }
    [Key(7)] public Dimension? Width { get; }
    [Key(8)] public Dimension? Height { get; }
    [Key(9)] public CommandRef? OnPointer { get; }
    [Key(10)] public CommandRef? OnWheel { get; }

    public PlotNode(NodeCommon common, Bind series, PlotMark mark, double? xMin, double? xMax, double? yMin, double? yMax, Dimension? width = null, Dimension? height = null, CommandRef? onPointer = null, CommandRef? onWheel = null)
    {
        Common = ThingDomain.Present(common, "Common");
        Series = ThingDomain.Present(series, "Series");
        Mark = ThingDomain.Present(mark, "Mark");
        XMin = xMin;
        XMax = xMax;
        YMin = yMin;
        YMax = yMax;
        Width = width;
        Height = height;
        OnPointer = onPointer;
        OnWheel = onWheel;
    }
}

[MessagePackObject]
public sealed class EmbedNode : Node
{
    [Key(0)] public NodeCommon Common { get; }
    [Key(1)] public string SlotKind { get; }
    [Key(2)] public string SlotId { get; }
    [Key(3)] public double Width { get; }
    [Key(4)] public double Height { get; }

    public EmbedNode(NodeCommon common, string slotKind, string slotId, double width, double height)
    {
        Common = ThingDomain.Present(common, "Common");
        SlotKind = ThingDomain.Present(slotKind, "SlotKind");
        SlotId = ThingDomain.Present(slotId, "SlotId");
        Width = width;
        Height = height;
    }
}

[MessagePackObject]
public sealed class UseNode : Node
{
    [Key(0)] public NodeCommon Common { get; }
    [Key(1)] public CompositionRef Composition { get; }
    [Key(2)] public ImmutableArray<Arg> Args { get; }

    public UseNode(NodeCommon common, CompositionRef composition, IReadOnlyList<Arg> args)
    {
        Common = ThingDomain.Present(common, "Common");
        Composition = ThingDomain.Present(composition, "Composition");
        Args = ThingDomain.Items(args, "Args");
    }
}

/// <summary>
/// Where a composition body places the nodes passed for its Slot parameter <c>Param</c>. Only a child
/// list of a composition body holds one, and resolve refuses it elsewhere. It carries no
/// <see cref="NodeCommon"/>: the argument's nodes, keeping their caller-scope ids, replace it.
/// </summary>
[MessagePackObject]
public sealed class SlotNode : Node
{
    [Key(0)] public ParamName Param { get; }

    public SlotNode(ParamName param)
    {
        Param = ThingDomain.Present(param, "Param");
    }
}

[Union(0, typeof(ImageFitContain))]
[Union(1, typeof(ImageFitCover))]
[Union(2, typeof(ImageFitFill))]
[Union(3, typeof(ImageFitUnscaled))]
public abstract class ImageFit
{
    internal ImageFit() { }
}

[MessagePackObject]
public sealed class ImageFitContain : ImageFit
{
    public ImageFitContain() { }
}

[MessagePackObject]
public sealed class ImageFitCover : ImageFit
{
    public ImageFitCover() { }
}

[MessagePackObject]
public sealed class ImageFitFill : ImageFit
{
    public ImageFitFill() { }
}

[MessagePackObject]
public sealed class ImageFitUnscaled : ImageFit
{
    public ImageFitUnscaled() { }
}

[Union(0, typeof(InputKindText))]
[Union(1, typeof(InputKindNumber))]
public abstract class InputKind
{
    internal InputKind() { }
}

[MessagePackObject]
public sealed class InputKindText : InputKind
{
    public InputKindText() { }
}

[MessagePackObject]
public sealed class InputKindNumber : InputKind
{
    public InputKindNumber() { }
}

[Union(0, typeof(LiteralOptions))]
[Union(1, typeof(BoundOptions))]
public abstract class OptionList
{
    internal OptionList() { }
}

[MessagePackObject]
public sealed class LiteralOptions : OptionList
{
    [Key(0)] public ImmutableArray<SelectOption> Options { get; }

    public LiteralOptions(IReadOnlyList<SelectOption> options)
    {
        Options = ThingDomain.Items(options, "Options");
    }
}

[MessagePackObject]
public sealed class BoundOptions : OptionList
{
    [Key(0)] public CollectionSource Collection { get; }
    [Key(1)] public MemberPath ValueMember { get; }
    [Key(2)] public MemberPath LabelMember { get; }

    public BoundOptions(CollectionSource collection, MemberPath valueMember, MemberPath labelMember)
    {
        Collection = ThingDomain.Present(collection, "Collection");
        ValueMember = ThingDomain.Present(valueMember, "ValueMember");
        LabelMember = ThingDomain.Present(labelMember, "LabelMember");
    }
}

[Union(0, typeof(AnchorViewport))]
[Union(1, typeof(AnchorNode))]
public abstract class Anchor
{
    internal Anchor() { }
}

[MessagePackObject]
public sealed class AnchorViewport : Anchor
{
    public AnchorViewport() { }
}

[MessagePackObject]
public sealed class AnchorNode : Anchor
{
    [Key(0)] public string Node { get; }

    public AnchorNode(string node)
    {
        Node = ThingDomain.Present(node, "Node");
    }
}

[Union(0, typeof(PlotMarkLine))]
[Union(1, typeof(PlotMarkBar))]
[Union(2, typeof(PlotMarkArea))]
public abstract class PlotMark
{
    internal PlotMark() { }
}

[MessagePackObject]
public sealed class PlotMarkLine : PlotMark
{
    public PlotMarkLine() { }
}

[MessagePackObject]
public sealed class PlotMarkBar : PlotMark
{
    public PlotMarkBar() { }
}

[MessagePackObject]
public sealed class PlotMarkArea : PlotMark
{
    public PlotMarkArea() { }
}

[Union(0, typeof(TextArg))]
[Union(1, typeof(NumberArg))]
[Union(2, typeof(BoolArg))]
[Union(3, typeof(ArgValueBind))]
[Union(4, typeof(CollectionArg))]
[Union(5, typeof(CommandArg))]
[Union(6, typeof(SlotArg))]
public abstract class ArgValue
{
    internal ArgValue() { }
}

[MessagePackObject]
public sealed class TextArg : ArgValue
{
    [Key(0)] public string Value { get; }

    public TextArg(string value)
    {
        Value = ThingDomain.Present(value, "Value");
    }
}

[MessagePackObject]
public sealed class NumberArg : ArgValue
{
    [Key(0)] public double Value { get; }

    public NumberArg(double value)
    {
        Value = value;
    }
}

[MessagePackObject]
public sealed class BoolArg : ArgValue
{
    [Key(0)] public bool Value { get; }

    public BoolArg(bool value)
    {
        Value = value;
    }
}

[MessagePackObject]
public sealed class ArgValueBind : ArgValue
{
    [Key(0)] public StateSource Source { get; }
    [Key(1)] public MemberPath Member { get; }
    [Key(2)] public Format? Format { get; }

    public ArgValueBind(StateSource source, MemberPath member, Format? format)
    {
        Source = ThingDomain.Present(source, "Source");
        Member = ThingDomain.Present(member, "Member");
        Format = format;
    }
}

[MessagePackObject]
public sealed class CollectionArg : ArgValue
{
    [Key(0)] public CollectionSource Source { get; }

    public CollectionArg(CollectionSource source)
    {
        Source = ThingDomain.Present(source, "Source");
    }
}

[MessagePackObject]
public sealed class CommandArg : ArgValue
{
    [Key(0)] public CommandRef Command { get; }

    public CommandArg(CommandRef command)
    {
        Command = ThingDomain.Present(command, "Command");
    }
}

[MessagePackObject]
public sealed class SlotArg : ArgValue
{
    [Key(0)] public ImmutableArray<Node> Nodes { get; }

    public SlotArg(IReadOnlyList<Node> nodes)
    {
        Nodes = ThingDomain.Items(nodes, "Nodes");
    }
}

[Union(0, typeof(ParamKindText))]
[Union(1, typeof(ParamKindNumber))]
[Union(2, typeof(ParamKindBool))]
[Union(3, typeof(ParamKindBind))]
[Union(4, typeof(ParamKindCollection))]
[Union(5, typeof(ParamKindCommand))]
[Union(6, typeof(ParamKindSlot))]
public abstract class ParamKind
{
    internal ParamKind() { }
}

[MessagePackObject]
public sealed class ParamKindText : ParamKind
{
    public ParamKindText() { }
}

[MessagePackObject]
public sealed class ParamKindNumber : ParamKind
{
    public ParamKindNumber() { }
}

[MessagePackObject]
public sealed class ParamKindBool : ParamKind
{
    public ParamKindBool() { }
}

[MessagePackObject]
public sealed class ParamKindBind : ParamKind
{
    public ParamKindBind() { }
}

[MessagePackObject]
public sealed class ParamKindCollection : ParamKind
{
    public ParamKindCollection() { }
}

[MessagePackObject]
public sealed class ParamKindCommand : ParamKind
{
    public ParamKindCommand() { }
}

[MessagePackObject]
public sealed class ParamKindSlot : ParamKind
{
    public ParamKindSlot() { }
}

[MessagePackObject]
public sealed class NodeCommon
{
    [Key(0)] public string Id { get; }
    [Key(1)] public BoolSource Visible { get; }
    [Key(2)] public TextSource? A11yLabel { get; }
    [Key(3)] public HitMode HitMode { get; }

    public NodeCommon(string id, BoolSource visible, TextSource? a11yLabel)
        : this(id, visible, a11yLabel, new HitModeAuto())
    {
    }

    [SerializationConstructor]
    public NodeCommon(string id, BoolSource visible, TextSource? a11yLabel, HitMode hitMode)
    {
        Id = ThingDomain.Present(id, "Id");
        Visible = ThingDomain.Present(visible, "Visible");
        A11yLabel = a11yLabel;
        HitMode = ThingDomain.Present(hitMode, "HitMode");
    }
}

[MessagePackObject]
public sealed class SelectOption
{
    [Key(0)] public string Value { get; }
    [Key(1)] public string Label { get; }

    public SelectOption(string value, string label)
    {
        Value = ThingDomain.Present(value, "Value");
        Label = ThingDomain.Present(label, "Label");
    }
}

[MessagePackObject]
public sealed class CompositionRef
{
    [Key(0)] public string Publisher { get; }
    [Key(1)] public string Name { get; }
    [Key(2)] public long Version { get; }

    public CompositionRef(string publisher, string name, long version)
    {
        Publisher = ThingDomain.Present(publisher, "Publisher");
        Name = ThingDomain.Segment(name);
        Version = ThingDomain.Version(version);
    }
}

[MessagePackObject]
public sealed class Arg
{
    [Key(0)] public string Name { get; }
    [Key(1)] public ArgValue Value { get; }

    public Arg(string name, ArgValue value)
    {
        Name = ThingDomain.Present(name, "Name");
        Value = ThingDomain.Present(value, "Value");
    }
}

[MessagePackObject]
public sealed class ParamDecl
{
    [Key(0)] public string Name { get; }
    [Key(1)] public ParamKind Kind { get; }

    public ParamDecl(string name, ParamKind kind)
    {
        Name = ThingDomain.Present(name, "Name");
        Kind = ThingDomain.Present(kind, "Kind");
    }
}

[CultDocument(DocumentType, SchemaVersion)]
[MessagePackObject]
public sealed class SurfaceDocument
{
    public const string DocumentType = "gamecult.thing.surface";
    /// <summary>Wire schema ID for <c>AdmitContractWsFrame</c> / <c>RemoveRecordWsFrame</c> (matching Rust <c>SurfaceDocument::SCHEMA_NAME</c> and <c>thing-state::RecordStore</c>).</summary>
    public const string SchemaName = "gamecult.thing.surface";
    /// <summary>CultCache <c>[CultDocument].SchemaVersion</c> (matching Rust <c>version = "gamecult.thing.surface.v3"</c>).</summary>
    public const string SchemaVersion = "gamecult.thing.surface.v3";

    [Key(0)] public string ProviderId { get; }
    [Key(1)] public string Label { get; }
    [Key(2)] public long Version { get; }
    [Key(3)] public string Title { get; }
    [Key(4)] public Node Root { get; }
    [Key(5)] public ImmutableArray<CommandDecl> Commands { get; }
    [Key(6)] public ImmutableArray<ShortcutDecl> Shortcuts { get; }

    public SurfaceDocument(string providerId, string label, long version, string title, Node root, IReadOnlyList<CommandDecl> commands)
        : this(providerId, label, version, title, root, commands, Array.Empty<ShortcutDecl>())
    {
    }

    [SerializationConstructor]
    public SurfaceDocument(string providerId, string label, long version, string title, Node root, IReadOnlyList<CommandDecl> commands, IReadOnlyList<ShortcutDecl> shortcuts)
    {
        ProviderId = ThingDomain.Present(providerId, "ProviderId");
        Label = ThingDomain.Segment(label);
        Version = ThingDomain.Version(version);
        Title = ThingDomain.Present(title, "Title");
        Root = ThingDomain.Present(root, "Root");
        Commands = ThingDomain.Items(commands, "Commands");
        Shortcuts = ThingDomain.Items(shortcuts, "Shortcuts");
    }

    [IgnoreMember] public string RecordKey => ThingKeys.SurfaceKey(ProviderId, Label);
}

[CultDocument(DocumentType, SchemaVersion)]
[MessagePackObject]
public sealed class CompositionDocument
{
    public const string DocumentType = "gamecult.thing.composition";
    /// <summary>Wire schema ID for <c>AdmitContractWsFrame</c> / <c>RemoveRecordWsFrame</c> (matching Rust <c>CompositionDocument::SCHEMA_NAME</c> and <c>thing-state::RecordStore</c>).</summary>
    public const string SchemaName = "gamecult.thing.composition";
    /// <summary>CultCache <c>[CultDocument].SchemaVersion</c> (matching Rust <c>version = "gamecult.thing.composition.v3"</c>).</summary>
    public const string SchemaVersion = "gamecult.thing.composition.v3";

    [Key(0)] public string Publisher { get; }
    [Key(1)] public string Name { get; }
    [Key(2)] public long Version { get; }
    [Key(3)] public ImmutableArray<ParamDecl> Params { get; }
    [Key(4)] public Node Body { get; }

    public CompositionDocument(string publisher, string name, long version, IReadOnlyList<ParamDecl> @params, Node body)
    {
        Publisher = ThingDomain.Present(publisher, "Publisher");
        Name = ThingDomain.Segment(name);
        Version = ThingDomain.Version(version);
        Params = ThingDomain.Items(@params, "Params");
        Body = ThingDomain.Present(body, "Body");
    }

    [IgnoreMember] public string RecordKey => ThingKeys.CompositionKey(Publisher, Name, Version);
}
