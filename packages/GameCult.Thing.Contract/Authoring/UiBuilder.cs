using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Linq.Expressions;
using System.Reflection;
using System.Text;
using GameCult.Caching;

namespace GameCult.Thing.Contract.Authoring;

internal sealed class CommandSpec
{
    public CommandSpec(
        string? explicitId,
        string autoVerb,
        NodeSpec? ownerNode,
        string? confirm,
        IReadOnlyList<NodeSpec> captures,
        bool isDraft = false,
        int repeatDepth = 0,
        string payloadSchema = "")
    {
        ExplicitId = explicitId;
        AutoVerb = autoVerb;
        OwnerNode = ownerNode;
        Confirm = confirm;
        Captures = captures;
        IsDraft = isDraft;
        RepeatDepth = repeatDepth;
        PayloadSchema = payloadSchema;
    }

    public string? ExplicitId { get; }
    public string AutoVerb { get; }
    public NodeSpec? OwnerNode { get; set; }
    public string? Confirm { get; }
    public IReadOnlyList<NodeSpec> Captures { get; }
    public bool IsDraft { get; }
    public int RepeatDepth { get; }
    public string PayloadSchema { get; }
    public SurfaceBuildContext? OwnerContext { get; set; }
    public HashSet<int> AttachedRepeatDepths { get; } = new();
    public string? ResolvedId { get; set; }
    public Func<object?, CommandInvocation, int, CommandResult>? Handler { get; set; }
}

internal sealed class ShortcutSpec
{
    public ShortcutSpec(ShortcutKey key, KeyModifiers modifiers, CommandSpec command, bool allowRepeat)
    {
        Key = key;
        Modifiers = modifiers;
        Command = command;
        AllowRepeat = allowRepeat;
    }

    public ShortcutKey Key { get; }
    public KeyModifiers Modifiers { get; }
    public CommandSpec Command { get; }
    public bool AllowRepeat { get; }

    public ShortcutDecl BuildDecl() => new(Key, Modifiers, Command.ResolvedId!, AllowRepeat);
}

internal abstract class NodeSpec
{
    protected NodeSpec(string kindName, string? explicitId)
    {
        KindName = kindName;
        ExplicitId = explicitId is null ? null : ValidateExplicitId(explicitId);
    }

    public string KindName { get; }
    public string? ExplicitId { get; private set; }
    public BoolSource Visible { get; private set; } = new BoolLiteral(true);
    public TextSource? A11yLabel { get; private set; }
    public HitMode HitMode { get; private set; } = new HitModeAuto();
    public string? BindingKey { get; set; }
    public MemberPath? BindingPath { get; set; }
    public string? ExplicitRepeatKey { get; set; }
    public NodeSpec? VisibilityTarget { get; set; }
    public string? ResolvedId { get; set; }
    public bool IsBuilt { get; internal set; }

    public void SetExplicitId(string id)
    {
        if (IsBuilt) throw new InvalidOperationException("Cannot modify node ID after the surface has been built.");
        ExplicitId = ValidateExplicitId(id);
    }

    public void SetVisible(UiBool visible)
    {
        var target = VisibilityTarget ?? this;
        if (target.IsBuilt) throw new InvalidOperationException("Cannot modify visibility after the surface has been built.");
        target.Visible = visible.ToBoolSource();
    }

    public void SetA11y(UiText label)
    {
        if (IsBuilt) throw new InvalidOperationException("Cannot modify accessibility label after the surface has been built.");
        A11yLabel = label.ToTextSource();
    }

    public void SetHitMode(HitMode hitMode)
    {
        if (IsBuilt) throw new InvalidOperationException("Cannot modify hit mode after the surface has been built.");
        HitMode = ThingDomain.Present(hitMode, nameof(hitMode));
    }

    protected NodeCommon BuildCommon() => new(ResolvedId!, Visible, A11yLabel, HitMode);

    public virtual IEnumerable<NodeSpec> Children() => Array.Empty<NodeSpec>();
    public abstract Node BuildNode();

    private static string ValidateExplicitId(string id)
    {
        if (string.IsNullOrWhiteSpace(id))
        {
            throw new ArgumentException("Node ID must be non-empty.", nameof(id));
        }

        return id;
    }
}

internal sealed class BoxSpec : NodeSpec
{
    private readonly List<NodeSpec> _children;

    public BoxSpec(
        BoxStyle style,
        Paint paint,
        Role role,
        List<NodeSpec> children,
        string? explicitId,
        bool isRootContainer = false,
        CommandSpec? onPointer = null,
        CommandSpec? onWheel = null)
        : base("box", explicitId)
    {
        Style = style;
        Paint = paint;
        Role = role;
        _children = children;
        IsRootContainer = isRootContainer;
        OnPointerCommand = onPointer;
        OnWheelCommand = onWheel;
    }

    public BoxStyle Style { get; }
    public Paint Paint { get; }
    public Role Role { get; }
    public bool IsRootContainer { get; }
    public List<NodeSpec> ChildSpecs => _children;
    public CommandSpec? OnPointerCommand { get; }
    public CommandSpec? OnWheelCommand { get; }

    public override IEnumerable<NodeSpec> Children() => _children;

    public override Node BuildNode()
    {
        var built = new Node[_children.Count];
        for (var i = 0; i < _children.Count; i++)
        {
            built[i] = _children[i].BuildNode();
        }

        return new BoxNode(
            BuildCommon(),
            Style,
            Paint,
            Role,
            built,
            OnPointerCommand is null ? null : new CommandIdRef(OnPointerCommand.ResolvedId!),
            OnWheelCommand is null ? null : new CommandIdRef(OnWheelCommand.ResolvedId!));
    }
}

internal sealed class FieldRowSpec : NodeSpec
{
    public FieldRowSpec(BoxStyle style, Paint paint, Role role, TextSpec labelSpec, NodeSpec controlSpec, string? explicitRowId)
        : base("box", explicitRowId)
    {
        Style = style;
        Paint = paint;
        Role = role;
        LabelSpec = labelSpec;
        ControlSpec = controlSpec;
        controlSpec.VisibilityTarget = this;
    }

    public BoxStyle Style { get; }
    public Paint Paint { get; }
    public Role Role { get; }
    public TextSpec LabelSpec { get; }
    public NodeSpec ControlSpec { get; }

    public override IEnumerable<NodeSpec> Children()
    {
        yield return LabelSpec;
        yield return ControlSpec;
    }

    public override Node BuildNode() =>
        new BoxNode(BuildCommon(), Style, Paint, Role, new Node[] { LabelSpec.BuildNode(), ControlSpec.BuildNode() });
}

internal sealed class TextSpec : NodeSpec
{
    public TextSpec(
        TextSource content,
        string styleToken,
        bool wrap,
        int? maxLines,
        bool selectable,
        string? explicitId,
        IReadOnlyList<FontAxis>? axes = null,
        IReadOnlyList<FontFeature>? features = null,
        int? palette = null)
        : base("text", explicitId)
    {
        Content = content;
        StyleToken = styleToken;
        Wrap = wrap;
        MaxLines = maxLines;
        Selectable = selectable;
        Axes = axes ?? Array.Empty<FontAxis>();
        Features = features ?? Array.Empty<FontFeature>();
        Palette = palette;
    }

    public TextSource Content { get; }
    public string StyleToken { get; }
    public bool Wrap { get; }
    public int? MaxLines { get; }
    public bool Selectable { get; }
    public IReadOnlyList<FontAxis> Axes { get; }
    public IReadOnlyList<FontFeature> Features { get; }
    public int? Palette { get; }

    public override Node BuildNode() => new TextNode(BuildCommon(), Content, StyleToken, Wrap, MaxLines, Selectable, Axes, Features, Palette);
}

internal sealed class PathSpec : NodeSpec
{
    public PathSpec(
        double width,
        double height,
        IReadOnlyList<PathOp> ops,
        long? cacheKey,
        FillPaint? fill,
        StrokeStyle? stroke,
        DropShadow? shadow,
        string? explicitId,
        CommandSpec? onPointer = null,
        CommandSpec? onWheel = null)
        : base("path", explicitId)
    {
        Width = width;
        Height = height;
        Ops = ops;
        CacheKey = cacheKey;
        Fill = fill;
        Stroke = stroke;
        Shadow = shadow;
        OnPointerCommand = onPointer;
        OnWheelCommand = onWheel;
    }

    public double Width { get; }
    public double Height { get; }
    public IReadOnlyList<PathOp> Ops { get; }
    public long? CacheKey { get; }
    public FillPaint? Fill { get; }
    public StrokeStyle? Stroke { get; }
    public DropShadow? Shadow { get; }
    public CommandSpec? OnPointerCommand { get; }
    public CommandSpec? OnWheelCommand { get; }

    public override Node BuildNode() => new PathNode(
        BuildCommon(),
        Width,
        Height,
        Ops,
        CacheKey,
        Fill,
        Stroke,
        Shadow,
        OnPointerCommand is null ? null : new CommandIdRef(OnPointerCommand.ResolvedId!),
        OnWheelCommand is null ? null : new CommandIdRef(OnWheelCommand.ResolvedId!));
}

internal sealed class ImageSpec : NodeSpec
{
    public ImageSpec(string catalog, string asset, ImageFit fit, TextSource alt, string? explicitId)
        : base("image", explicitId)
    {
        Catalog = catalog;
        Asset = asset;
        Fit = fit;
        Alt = alt;
    }

    public string Catalog { get; }
    public string Asset { get; }
    public ImageFit Fit { get; }
    public TextSource Alt { get; }

    public override Node BuildNode() => new ImageNode(BuildCommon(), Catalog, Asset, Fit, Alt);
}

internal sealed class ButtonSpec : NodeSpec
{
    private readonly List<NodeSpec> _content;

    public ButtonSpec(List<NodeSpec> content, CommandSpec command, BoolSource enabled, BoolSource? active, string? explicitId)
        : base("button", explicitId)
    {
        _content = content;
        Command = command;
        Enabled = enabled;
        Active = active;
    }

    public CommandSpec Command { get; }
    public BoolSource Enabled { get; }
    public BoolSource? Active { get; }

    public override IEnumerable<NodeSpec> Children() => _content;

    public override Node BuildNode()
    {
        var built = new Node[_content.Count];
        for (var i = 0; i < _content.Count; i++)
        {
            built[i] = _content[i].BuildNode();
        }

        return new ButtonNode(BuildCommon(), built, new CommandIdRef(Command.ResolvedId!), Enabled, Active);
    }
}

internal sealed class ToggleSpec : NodeSpec
{
    public ToggleSpec(BoolSource isChecked, CommandSpec onChange, string? explicitId)
        : base("toggle", explicitId)
    {
        Checked = isChecked;
        OnChange = onChange;
    }

    public BoolSource Checked { get; }
    public CommandSpec OnChange { get; }

    public override Node BuildNode() => new ToggleNode(BuildCommon(), Checked, new CommandIdRef(OnChange.ResolvedId!));
}

internal sealed class SliderSpec : NodeSpec
{
    public SliderSpec(double min, double max, double step, NumberSource value, CommandSpec commit, string? explicitId)
        : base("slider", explicitId)
    {
        Min = min;
        Max = max;
        Step = step;
        Value = value;
        Commit = commit;
    }

    public double Min { get; }
    public double Max { get; }
    public double Step { get; }
    public NumberSource Value { get; }
    public CommandSpec Commit { get; }

    public override Node BuildNode() => new SliderNode(BuildCommon(), Min, Max, Step, Value, new CommandIdRef(Commit.ResolvedId!));
}

internal sealed class TextInputSpec : NodeSpec
{
    public TextInputSpec(bool multiline, InputKind inputKind, TextSource placeholder, TextSource initial, CommandSpec submit, string? explicitId)
        : base("input", explicitId)
    {
        Multiline = multiline;
        InputKind = inputKind;
        Placeholder = placeholder;
        Initial = initial;
        Submit = submit;
    }

    public bool Multiline { get; }
    public InputKind InputKind { get; }
    public TextSource Placeholder { get; }
    public TextSource Initial { get; }
    public CommandSpec Submit { get; }

    public override Node BuildNode() => new TextInputNode(BuildCommon(), Multiline, InputKind, Placeholder, Initial, new CommandIdRef(Submit.ResolvedId!));
}

internal sealed class SelectSpec : NodeSpec
{
    public SelectSpec(OptionList options, Bind value, CommandSpec onChange, string? explicitId)
        : base("select", explicitId)
    {
        Options = options;
        Value = value;
        OnChange = onChange;
    }

    public OptionList Options { get; }
    public Bind Value { get; }
    public CommandSpec OnChange { get; }

    public override Node BuildNode() => new SelectNode(BuildCommon(), Options, Value, new CommandIdRef(OnChange.ResolvedId!));
}

internal sealed class RepeatSpec : NodeSpec
{
    public RepeatSpec(CollectionSource collection, MemberPath keyMember, NodeSpec template, string? explicitId)
        : base("repeat", explicitId)
    {
        Collection = collection;
        KeyMember = keyMember;
        Template = template;
    }

    public CollectionSource Collection { get; }
    public MemberPath KeyMember { get; }
    public NodeSpec Template { get; }

    public override IEnumerable<NodeSpec> Children()
    {
        yield return Template;
    }

    public override Node BuildNode() => new RepeatNode(BuildCommon(), Collection, KeyMember, Template.BuildNode());
}

internal sealed class OverlaySpec : NodeSpec
{
    private readonly List<NodeSpec> _children;

    public OverlaySpec(Anchor anchor, NodeSpec? anchorNode, bool modal, CommandSpec dismiss, List<NodeSpec> children, string? explicitId)
        : base("overlay", explicitId)
    {
        Anchor = anchor;
        AnchorNode = anchorNode;
        Modal = modal;
        Dismiss = dismiss;
        _children = children;
    }

    public Anchor Anchor { get; }
    public NodeSpec? AnchorNode { get; }
    public bool Modal { get; }
    public CommandSpec Dismiss { get; }

    public override IEnumerable<NodeSpec> Children() => _children;

    public override Node BuildNode()
    {
        var built = new Node[_children.Count];
        for (var i = 0; i < _children.Count; i++)
        {
            built[i] = _children[i].BuildNode();
        }

        var resolvedAnchor = AnchorNode is not null ? new AnchorNode(AnchorNode.ResolvedId!) : Anchor;
        return new OverlayNode(BuildCommon(), resolvedAnchor, Modal, new CommandIdRef(Dismiss.ResolvedId!), built);
    }
}

internal sealed class PlotSpec : NodeSpec
{
    public PlotSpec(
        Bind series,
        PlotMark mark,
        double? xMin,
        double? xMax,
        double? yMin,
        double? yMax,
        Dimension? width,
        Dimension? height,
        string? explicitId,
        CommandSpec? onPointer = null,
        CommandSpec? onWheel = null)
        : base("plot", explicitId)
    {
        Series = series;
        Mark = mark;
        XMin = xMin;
        XMax = xMax;
        YMin = yMin;
        YMax = yMax;
        Width = width;
        Height = height;
        OnPointerCommand = onPointer;
        OnWheelCommand = onWheel;
    }

    public Bind Series { get; }
    public PlotMark Mark { get; }
    public double? XMin { get; }
    public double? XMax { get; }
    public double? YMin { get; }
    public double? YMax { get; }
    public Dimension? Width { get; }
    public Dimension? Height { get; }
    public CommandSpec? OnPointerCommand { get; }
    public CommandSpec? OnWheelCommand { get; }

    public override Node BuildNode() => new PlotNode(
        BuildCommon(),
        Series,
        Mark,
        XMin,
        XMax,
        YMin,
        YMax,
        Width,
        Height,
        OnPointerCommand is null ? null : new CommandIdRef(OnPointerCommand.ResolvedId!),
        OnWheelCommand is null ? null : new CommandIdRef(OnWheelCommand.ResolvedId!));
}

internal sealed class EmbedSpec : NodeSpec
{
    public EmbedSpec(string slotKind, string slotId, double width, double height, string? explicitId)
        : base("embed", explicitId)
    {
        SlotKind = slotKind;
        SlotId = slotId;
        Width = width;
        Height = height;
    }

    public string SlotKind { get; }
    public string SlotId { get; }
    public double Width { get; }
    public double Height { get; }

    public override Node BuildNode() => new EmbedNode(BuildCommon(), SlotKind, SlotId, Width, Height);
}

internal sealed class UseSpec : NodeSpec
{
    private readonly List<Arg> _args;
    private readonly List<(string ParamName, List<NodeSpec> Nodes)> _slotArgs;

    public UseSpec(CompositionRef composition, List<Arg> args, List<(string ParamName, List<NodeSpec> Nodes)> slotArgs, string? explicitId)
        : base("use", explicitId)
    {
        Composition = composition;
        _args = args;
        _slotArgs = slotArgs;
    }

    public CompositionRef Composition { get; }
    public List<(string ParamName, List<NodeSpec> Nodes)> SlotArgs => _slotArgs;

    public override IEnumerable<NodeSpec> Children()
    {
        foreach (var (_, nodes) in _slotArgs)
        {
            foreach (var node in nodes)
            {
                yield return node;
            }
        }
    }

    public override Node BuildNode()
    {
        var allArgs = new List<Arg>(_args);
        foreach (var (paramName, nodes) in _slotArgs)
        {
            var built = new Node[nodes.Count];
            for (var i = 0; i < nodes.Count; i++)
            {
                built[i] = nodes[i].BuildNode();
            }

            allArgs.Add(new Arg(paramName, new SlotArg(built)));
        }

        return new UseNode(BuildCommon(), Composition, allArgs);
    }
}

internal sealed class IdAllocator
{
    private readonly HashSet<string> _explicitNodeIds = new(StringComparer.Ordinal);
    private readonly HashSet<string> _usedNodeIds = new(StringComparer.Ordinal);
    private readonly HashSet<string> _explicitCommandIds = new(StringComparer.Ordinal);
    private readonly HashSet<string> _usedCommandIds = new(StringComparer.Ordinal);

    public void ReserveExplicitIds(NodeSpec root, IEnumerable<CommandSpec> commands)
    {
        ReserveNodeExplicit(root);
        foreach (var cmd in commands)
        {
            if (cmd.ExplicitId is not null)
            {
                if (!_explicitCommandIds.Add(cmd.ExplicitId))
                {
                    throw new InvalidOperationException($"Duplicate explicit command id '{cmd.ExplicitId}'.");
                }

                _usedCommandIds.Add(cmd.ExplicitId);
            }
        }
    }

    private void ReserveNodeExplicit(NodeSpec node)
    {
        if (node.ExplicitId is not null)
        {
            if (!_explicitNodeIds.Add(node.ExplicitId))
            {
                throw new InvalidOperationException($"Duplicate explicit node id '{node.ExplicitId}'.");
            }

            _usedNodeIds.Add(node.ExplicitId);
        }

        foreach (var child in node.Children())
        {
            ReserveNodeExplicit(child);
        }
    }

    public void AllocateNodeIds(NodeSpec node, string? parentPath, int siblingIndex, string? repeatPath, int repeatDepth = 0)
    {
        if (node is FieldRowSpec fieldRow)
        {
            AllocateNodeIds(fieldRow.ControlSpec, parentPath, siblingIndex, repeatPath, repeatDepth);
            var controlId = fieldRow.ControlSpec.ResolvedId!;

            fieldRow.ResolvedId = fieldRow.ExplicitId ?? ClaimUniqueNodeId(controlId + ".row");
            fieldRow.LabelSpec.ResolvedId = fieldRow.LabelSpec.ExplicitId ?? ClaimUniqueNodeId(controlId + ".label");
            fieldRow.IsBuilt = true;
            fieldRow.LabelSpec.IsBuilt = true;
            return;
        }

        switch (node)
        {
            case BoxSpec box:
                box.OnPointerCommand?.AttachedRepeatDepths.Add(repeatDepth);
                box.OnWheelCommand?.AttachedRepeatDepths.Add(repeatDepth);
                break;
            case PathSpec path:
                path.OnPointerCommand?.AttachedRepeatDepths.Add(repeatDepth);
                path.OnWheelCommand?.AttachedRepeatDepths.Add(repeatDepth);
                break;
            case PlotSpec plot:
                plot.OnPointerCommand?.AttachedRepeatDepths.Add(repeatDepth);
                plot.OnWheelCommand?.AttachedRepeatDepths.Add(repeatDepth);
                break;
            case ButtonSpec btn:
                btn.Command.AttachedRepeatDepths.Add(repeatDepth);
                break;
            case ToggleSpec tog:
                tog.OnChange.AttachedRepeatDepths.Add(repeatDepth);
                break;
            case SliderSpec sld:
                sld.Commit.AttachedRepeatDepths.Add(repeatDepth);
                break;
            case TextInputSpec txt:
                txt.Submit.AttachedRepeatDepths.Add(repeatDepth);
                break;
            case SelectSpec sel:
                sel.OnChange.AttachedRepeatDepths.Add(repeatDepth);
                break;
            case OverlaySpec ovl:
                ovl.Dismiss.AttachedRepeatDepths.Add(repeatDepth);
                break;
        }

        if (node.ExplicitId is not null)
        {
            node.ResolvedId = node.ExplicitId;
        }
        else if (TryBuildBoundBaseId(node, repeatPath, out var boundBase))
        {
            node.ResolvedId = ClaimUniqueNodeId(boundBase);
        }
        else if (node is RepeatSpec repeatNode)
        {
            var baseId = repeatNode.Collection switch
            {
                RecordsSource records => string.IsNullOrEmpty(records.KeyPrefix)
                    ? records.Schema
                    : $"{records.Schema}.{records.KeyPrefix}",
                CollectionSourceMember member => FormatMemberBaseId(member.Source, member.Member, repeatPath) ?? "repeat",
                _ => "repeat",
            };
            node.ResolvedId = ClaimUniqueNodeId(baseId);
        }
        else
        {
            var decorativeBase = parentPath is null
                ? (node is BoxSpec ? "root" : $"{node.KindName}.{siblingIndex}")
                : $"{parentPath}/{node.KindName}.{siblingIndex}";
            node.ResolvedId = ClaimUniqueNodeId(decorativeBase);
        }

        node.IsBuilt = true;

        if (node is RepeatSpec repeat)
        {
            var childRepeatPath = repeat.ResolvedId!;
            var templateParentPath = childRepeatPath + ".item";
            AllocateNodeIds(repeat.Template, templateParentPath, 0, childRepeatPath, repeatDepth + 1);
            return;
        }

        if (node is UseSpec useSpec)
        {
            var idx = 0;
            foreach (var (_, slotNodes) in useSpec.SlotArgs)
            {
                foreach (var child in slotNodes)
                {
                    AllocateNodeIds(child, parentPath ?? useSpec.ResolvedId, idx++, repeatPath, repeatDepth);
                }
            }

            return;
        }

        var childIndex = 0;
        foreach (var child in node.Children())
        {
            AllocateNodeIds(child, node.ResolvedId, childIndex++, repeatPath, repeatDepth);
        }
    }

    public void AllocateCommandIds(IEnumerable<CommandSpec> commands)
    {
        foreach (var cmd in commands)
        {
            if (cmd.ExplicitId is not null)
            {
                cmd.ResolvedId = cmd.ExplicitId;
                continue;
            }

            var ownerId = cmd.OwnerNode?.ResolvedId ?? "command";
            var baseId = $"{ownerId}.{cmd.AutoVerb}";
            cmd.ResolvedId = ClaimUniqueCommandId(baseId);
        }
    }

    private string ClaimUniqueNodeId(string baseId) => ClaimUniqueId(_usedNodeIds, baseId);
    private string ClaimUniqueCommandId(string baseId) => ClaimUniqueId(_usedCommandIds, baseId);

    private static string ClaimUniqueId(HashSet<string> used, string baseId)
    {
        if (used.Add(baseId))
        {
            return baseId;
        }

        var suffix = 2;
        while (true)
        {
            var candidate = $"{baseId}.{suffix.ToString(CultureInfo.InvariantCulture)}";
            if (used.Add(candidate))
            {
                return candidate;
            }

            suffix++;
        }
    }

    private static bool TryBuildBoundBaseId(NodeSpec node, string? repeatPath, out string baseId)
    {
        if (node.BindingKey is not null)
        {
            var suffix = node.BindingPath is { Steps.Length: > 0 }
                ? "." + FormatSteps(node.BindingPath)
                : string.Empty;
            baseId = node.BindingKey + suffix;
            return true;
        }

        if (node is TextSpec { Content: TextSourceBound textBound })
        {
            var derived = FormatMemberBaseId(textBound.Source, textBound.Member, repeatPath);
            if (derived is not null)
            {
                baseId = derived;
                return true;
            }
        }
        else if (node is ToggleSpec { Checked: BoolSourceBound boolBound })
        {
            var derived = FormatMemberBaseId(boolBound.Source, boolBound.Member, repeatPath);
            if (derived is not null)
            {
                baseId = derived;
                return true;
            }
        }
        else if (node is SliderSpec { Value: NumberSourceBound numBound })
        {
            var derived = FormatMemberBaseId(numBound.Source, numBound.Member, repeatPath);
            if (derived is not null)
            {
                baseId = derived;
                return true;
            }
        }
        else if (node is TextInputSpec { Initial: TextSourceBound inputBound })
        {
            var derived = FormatMemberBaseId(inputBound.Source, inputBound.Member, repeatPath);
            if (derived is not null)
            {
                baseId = derived;
                return true;
            }
        }
        else if (node is SelectSpec selectSpec)
        {
            var derived = FormatMemberBaseId(selectSpec.Value.Source, selectSpec.Value.Member, repeatPath);
            if (derived is not null)
            {
                baseId = derived;
                return true;
            }
        }
        else if (node is PlotSpec plotSpec)
        {
            var derived = FormatMemberBaseId(plotSpec.Series.Source, plotSpec.Series.Member, repeatPath);
            if (derived is not null)
            {
                baseId = derived;
                return true;
            }
        }

        baseId = string.Empty;
        return false;
    }

    private static string? FormatMemberBaseId(StateSource source, MemberPath path, string? repeatPath)
    {
        var steps = path.Steps.Length > 0 ? "." + FormatSteps(path) : string.Empty;
        return source switch
        {
            StateRef stateRef => stateRef.Key + steps,
            StateSourceItem when repeatPath is not null => repeatPath + ".item" + steps,
            StateSourceItem => "item" + steps,
            _ => null,
        };
    }

    internal static string FormatSteps(MemberPath path)
    {
        if (path.Steps.Length == 0) return string.Empty;

        var parts = new string[path.Steps.Length];
        for (var i = 0; i < path.Steps.Length; i++)
        {
            parts[i] = path.Steps[i] switch
            {
                MemberName name => name.Name,
                MemberIndex index => index.Index.ToString(CultureInfo.InvariantCulture),
                _ => "?",
            };
        }

        return string.Join(".", parts);
    }
}

internal static class AuthoringLabels
{
    internal static string SplitCamelCase(string name)
    {
        if (string.IsNullOrWhiteSpace(name)) return string.Empty;

        var sb = new StringBuilder(name.Length + 8);
        for (var i = 0; i < name.Length; i++)
        {
            var c = name[i];
            if (c == '_')
            {
                if (sb.Length > 0 && sb[sb.Length - 1] != ' ')
                {
                    sb.Append(' ');
                }

                continue;
            }

            if (sb.Length > 0 && sb[sb.Length - 1] != ' ')
            {
                var prev = name[i - 1];
                var nextIsLower = i + 1 < name.Length && char.IsLower(name[i + 1]);
                if (char.IsUpper(c) && (char.IsLower(prev) || char.IsDigit(prev) || (char.IsUpper(prev) && nextIsLower)))
                {
                    sb.Append(' ');
                }
                else if (char.IsDigit(c) && char.IsLetter(prev))
                {
                    sb.Append(' ');
                }
            }

            sb.Append(c);
        }

        return sb.ToString().Trim();
    }

    internal static string ForMember(MemberInfo? member, string fallback = "Value")
    {
        if (member is null) return fallback;
        var labelAttr = member.GetCustomAttribute<CultInspectorLabelAttribute>(inherit: true);
        if (labelAttr is not null && !string.IsNullOrWhiteSpace(labelAttr.Label))
        {
            return labelAttr.Label;
        }

        var split = SplitCamelCase(member.Name);
        return string.IsNullOrEmpty(split) ? fallback : split;
    }

    internal static IReadOnlyList<SelectOption> EnumOptions(Type enumType)
    {
        var underlying = Enum.GetUnderlyingType(enumType);
        var fields = enumType.GetFields(BindingFlags.Public | BindingFlags.Static);
        var options = new SelectOption[fields.Length];
        for (var i = 0; i < fields.Length; i++)
        {
            var field = fields[i];
            var rawVal = field.GetValue(null)!;
            var converted = Convert.ChangeType(rawVal, underlying, CultureInfo.InvariantCulture);
            var intString = Convert.ToString(converted, CultureInfo.InvariantCulture)!;
            var labelAttr = field.GetCustomAttribute<CultInspectorLabelAttribute>(inherit: false);
            var label = labelAttr is not null && !string.IsNullOrWhiteSpace(labelAttr.Label)
                ? labelAttr.Label
                : SplitCamelCase(field.Name);
            options[i] = new SelectOption(intString, label);
        }

        return options;
    }

    internal static bool IsIntegerType(Type type) =>
        type == typeof(byte) || type == typeof(sbyte)
        || type == typeof(short) || type == typeof(ushort)
        || type == typeof(int) || type == typeof(uint)
        || type == typeof(long) || type == typeof(ulong);
}

internal sealed class SurfaceBuildContext
{
    public const string DraftCommandId = "_thing.draft";

    private readonly HashSet<string> _seenShortcuts = new(StringComparer.Ordinal);
    private CommandSpec? _draftCommand;

    public SurfaceBuildContext(ThingWire wire)
    {
        Wire = wire ?? throw new ArgumentNullException(nameof(wire));
    }

    public ThingWire Wire { get; }
    public List<CommandSpec> Commands { get; } = new();
    public List<ShortcutSpec> Shortcuts { get; } = new();

    public CommandSpec GetOrCreateDraftCommand()
    {
        if (_draftCommand is not null)
        {
            return _draftCommand;
        }

        _draftCommand = new CommandSpec(DraftCommandId, "draft", null, null, Array.Empty<NodeSpec>(), isDraft: true, repeatDepth: 0)
        {
            OwnerContext = this,
            Handler = (_, _, _) => throw new InvalidOperationException("Draft command handler must be bound via surface build."),
        };
        _draftCommand.Handler = (_, invocation, seq) =>
            Reply.Complete(clearDrafts: false).ToResult(invocation, seq);
        Commands.Add(_draftCommand);
        return _draftCommand;
    }

    public CommandSpec AddCommand(
        string? explicitId,
        string autoVerb,
        NodeSpec? ownerNode,
        string? confirm,
        IReadOnlyList<NodeSpec> captures,
        int repeatDepth,
        Func<object?, CommandInvocation, int, CommandResult> handler,
        string payloadSchema = "")
    {
        if (string.Equals(explicitId, DraftCommandId, StringComparison.Ordinal))
        {
            throw new ArgumentException($"Command ID '{DraftCommandId}' is reserved for internal draft acknowledgements.", nameof(explicitId));
        }

        var spec = new CommandSpec(explicitId, autoVerb, ownerNode, confirm, captures, isDraft: false, repeatDepth: repeatDepth, payloadSchema: payloadSchema)
        {
            OwnerContext = this,
            Handler = handler,
        };
        Commands.Add(spec);
        return spec;
    }

    public void AddShortcut(ShortcutKey key, KeyModifiers modifiers, CommandSpec command, bool allowRepeat)
    {
        var canonical = CanonicalShortcutKey(key, modifiers);
        if (!_seenShortcuts.Add(canonical))
        {
            throw new InvalidOperationException($"Duplicate surface shortcut '{canonical}'.");
        }

        Shortcuts.Add(new ShortcutSpec(key, modifiers, command, allowRepeat));
    }

    private static string CanonicalShortcutKey(ShortcutKey key, KeyModifiers mods)
    {
        var keyPart = key switch
        {
            CharKey ch when ch.Ch.Length == 1 && ch.Ch[0] is >= 'A' and <= 'Z' => $"char:{(char)(ch.Ch[0] + 32)}",
            CharKey ch => $"char:{ch.Ch}",
            FunctionKey fn => $"f:{fn.Number.ToString(CultureInfo.InvariantCulture)}",
            _ => key.GetType().Name,
        };
        return $"{keyPart}|{(mods.Shift ? '1' : '0')}{(mods.Ctrl ? '1' : '0')}{(mods.Alt ? '1' : '0')}{(mods.Meta ? '1' : '0')}";
    }
}

/// <summary>Fluent typed UI builder for <see cref="ProviderSurface{TContext}"/>.</summary>
public sealed class UiBuilder<TContext>
{
    private readonly SurfaceBuildContext _context;
    private readonly List<NodeSpec> _nodes;
    private readonly int _repeatDepth;

    internal UiBuilder(SurfaceBuildContext context, List<NodeSpec> nodes, int repeatDepth = 0)
    {
        _context = context ?? throw new ArgumentNullException(nameof(context));
        _nodes = nodes ?? throw new ArgumentNullException(nameof(nodes));
        _repeatDepth = repeatDepth;
    }

    internal ThingWire Wire => _context.Wire;

    private THandle Add<THandle>(NodeSpec spec, Func<NodeSpec, THandle> makeHandle) where THandle : NodeHandle
    {
        _nodes.Add(spec);
        return makeHandle(spec);
    }

    private NodeHandle AddNode(NodeSpec spec) => Add(spec, static s => new NodeHandle(s));

    private List<NodeSpec> BuildChildren(Action<UiBuilder<TContext>> build)
    {
        if (build is null) throw new ArgumentNullException(nameof(build));
        var children = new List<NodeSpec>();
        build(new UiBuilder<TContext>(_context, children, _repeatDepth));
        return children;
    }

    // ---- State & Collections ------------------------------------------------------------

    public StateHandle<T> State<T>(string key, string? providerId = null) where T : class
    {
        _context.Wire.Register<T>();
        return new StateHandle<T>(key, providerId, _context.Wire.SchemaMembers<T>());
    }

    public CollectionRef<TItem> Records<TItem>(string keyPrefix = "", string? providerId = null) where TItem : class
    {
        var schema = ThingWire.StateSchemaOf<TItem>();
        _context.Wire.Register<TItem>();
        if (keyPrefix is null) throw new ArgumentNullException(nameof(keyPrefix));
        return new CollectionRef<TItem>(
            new RecordsSource(providerId, schema, keyPrefix),
            isRecordSource: true,
            _context.Wire.SchemaMembers<TItem>());
    }

    // ---- Commands -----------------------------------------------------------------------

    public CommandHandle Command(
        string id,
        Func<TContext, CommandCall<TContext>, CommandReply> handler,
        string? confirm = null,
        params NodeHandle[] captures)
    {
        if (string.IsNullOrWhiteSpace(id)) throw new ArgumentException("Command ID must be non-empty.", nameof(id));
        if (handler is null) throw new ArgumentNullException(nameof(handler));
        var captureSpecs = ExtractCaptureSpecs(captures);
        var spec = _context.AddCommand(id, "command", null, confirm, captureSpecs, _repeatDepth, WrapHandler(handler));
        return new CommandHandle(spec);
    }

    public CommandHandle Command(
        Func<TContext, CommandCall<TContext>, CommandReply> handler,
        string? id = null,
        string? confirm = null,
        params NodeHandle[] captures)
    {
        if (handler is null) throw new ArgumentNullException(nameof(handler));
        var captureSpecs = ExtractCaptureSpecs(captures);
        var spec = _context.AddCommand(id, "command", null, confirm, captureSpecs, _repeatDepth, WrapHandler(handler));
        return new CommandHandle(spec);
    }

    public CommandHandle Shortcut(
        ShortcutKey key,
        Func<TContext, CommandCall<TContext>, CommandReply> handler,
        bool shift = false,
        bool ctrl = false,
        bool alt = false,
        bool meta = false,
        bool allowRepeat = false,
        string? confirm = null,
        string? commandId = null)
    {
        if (key is null) throw new ArgumentNullException(nameof(key));
        if (handler is null) throw new ArgumentNullException(nameof(handler));
        if (_repeatDepth > 0)
        {
            throw new InvalidOperationException("Surface shortcuts can only be declared at root scope (outside Repeat).");
        }

        if (key is ShortcutKeyTab && !ctrl && !alt && !meta)
        {
            throw new InvalidOperationException("Unmodified Tab and Shift+Tab are reserved for focus traversal.");
        }

        if (commandId is not null && string.IsNullOrWhiteSpace(commandId))
        {
            throw new ArgumentException("Command ID must be non-empty when specified.", nameof(commandId));
        }

        var modifiers = new KeyModifiers(shift, ctrl, alt, meta);
        var spec = _context.AddCommand(commandId, "shortcut", null, confirm, Array.Empty<NodeSpec>(), 0, WrapHandler(handler));
        _context.AddShortcut(key, modifiers, spec, allowRepeat);
        return new CommandHandle(spec);
    }

    public PointerCommandHandle OnPointer(
        Func<TContext, CommandCall<TContext>, PointerEventPayload, CommandReply> handler,
        string? commandId = null)
    {
        if (handler is null) throw new ArgumentNullException(nameof(handler));
        if (commandId is not null && string.IsNullOrWhiteSpace(commandId))
        {
            throw new ArgumentException("Command ID must be non-empty when specified.", nameof(commandId));
        }

        var spec = _context.AddCommand(
            commandId,
            "pointer",
            null,
            null,
            Array.Empty<NodeSpec>(),
            _repeatDepth,
            WrapPointerHandler(handler),
            PointerEventPayload.SchemaName);
        return new PointerCommandHandle(spec);
    }

    public WheelCommandHandle OnWheel(
        Func<TContext, CommandCall<TContext>, WheelEventPayload, CommandReply> handler,
        string? commandId = null)
    {
        if (handler is null) throw new ArgumentNullException(nameof(handler));
        if (commandId is not null && string.IsNullOrWhiteSpace(commandId))
        {
            throw new ArgumentException("Command ID must be non-empty when specified.", nameof(commandId));
        }

        var spec = _context.AddCommand(
            commandId,
            "wheel",
            null,
            null,
            Array.Empty<NodeSpec>(),
            _repeatDepth,
            WrapWheelHandler(handler),
            WheelEventPayload.SchemaName);
        return new WheelCommandHandle(spec);
    }

    // ---- Containers ---------------------------------------------------------------------

    public NodeHandle Column(
        Action<UiBuilder<TContext>> build,
        LayoutStyle? style = null,
        string? id = null,
        Func<TContext, CommandCall<TContext>, PointerEventPayload, CommandReply>? onPointer = null,
        Func<TContext, CommandCall<TContext>, WheelEventPayload, CommandReply>? onWheel = null)
    {
        var resolved = style ?? new LayoutStyle();
        return AddInteractiveBox(
            resolved.ToBoxStyle(defaultDirection: new DirectionColumn()),
            resolved.ToPaint(),
            resolved.ToRole(),
            BuildChildren(build),
            id,
            onPointer,
            onWheel);
    }

    public NodeHandle Column(
        Action<UiBuilder<TContext>> build,
        PointerCommandHandle onPointer,
        WheelCommandHandle? onWheel = null,
        LayoutStyle? style = null,
        string? id = null)
    {
        var resolved = style ?? new LayoutStyle();
        return AddNode(new BoxSpec(
            resolved.ToBoxStyle(defaultDirection: new DirectionColumn()),
            resolved.ToPaint(),
            resolved.ToRole(),
            BuildChildren(build),
            id,
            onPointer: ResolvePointerHandle(onPointer),
            onWheel: onWheel.HasValue ? ResolveWheelHandle(onWheel.Value) : null));
    }

    public NodeHandle Column(
        Action<UiBuilder<TContext>> build,
        WheelCommandHandle onWheel,
        LayoutStyle? style = null,
        string? id = null)
    {
        var resolved = style ?? new LayoutStyle();
        return AddNode(new BoxSpec(
            resolved.ToBoxStyle(defaultDirection: new DirectionColumn()),
            resolved.ToPaint(),
            resolved.ToRole(),
            BuildChildren(build),
            id,
            onWheel: ResolveWheelHandle(onWheel)));
    }

    public NodeHandle Row(
        Action<UiBuilder<TContext>> build,
        LayoutStyle? style = null,
        string? id = null,
        Func<TContext, CommandCall<TContext>, PointerEventPayload, CommandReply>? onPointer = null,
        Func<TContext, CommandCall<TContext>, WheelEventPayload, CommandReply>? onWheel = null)
    {
        var resolved = style ?? new LayoutStyle();
        return AddInteractiveBox(
            resolved.ToBoxStyle(defaultDirection: new DirectionRow()),
            resolved.ToPaint(),
            resolved.ToRole(),
            BuildChildren(build),
            id,
            onPointer,
            onWheel);
    }

    public NodeHandle Row(
        Action<UiBuilder<TContext>> build,
        PointerCommandHandle onPointer,
        WheelCommandHandle? onWheel = null,
        LayoutStyle? style = null,
        string? id = null)
    {
        var resolved = style ?? new LayoutStyle();
        return AddNode(new BoxSpec(
            resolved.ToBoxStyle(defaultDirection: new DirectionRow()),
            resolved.ToPaint(),
            resolved.ToRole(),
            BuildChildren(build),
            id,
            onPointer: ResolvePointerHandle(onPointer),
            onWheel: onWheel.HasValue ? ResolveWheelHandle(onWheel.Value) : null));
    }

    public NodeHandle Row(
        Action<UiBuilder<TContext>> build,
        WheelCommandHandle onWheel,
        LayoutStyle? style = null,
        string? id = null)
    {
        var resolved = style ?? new LayoutStyle();
        return AddNode(new BoxSpec(
            resolved.ToBoxStyle(defaultDirection: new DirectionRow()),
            resolved.ToPaint(),
            resolved.ToRole(),
            BuildChildren(build),
            id,
            onWheel: ResolveWheelHandle(onWheel)));
    }

    public NodeHandle Grid(
        IReadOnlyList<Dimension> columns,
        Action<UiBuilder<TContext>> build,
        IReadOnlyList<Dimension>? rows = null,
        LayoutStyle? style = null,
        string? id = null)
    {
        if (columns is null) throw new ArgumentNullException(nameof(columns));
        var resolved = style ?? new LayoutStyle();
        return AddNode(new BoxSpec(
            resolved.ToBoxStyle(defaultDisplay: new DisplayGrid(), defaultGridColumns: columns, defaultGridRows: rows),
            resolved.ToPaint(),
            resolved.ToRole(),
            BuildChildren(build),
            id));
    }

    public NodeHandle Bento(
        double minColPx,
        double rowHeightPx,
        double gapPx,
        Action<UiBuilder<TContext>> build,
        LayoutStyle? style = null,
        string? id = null)
    {
        var resolved = style ?? new LayoutStyle();
        var gap = Dim.Px(gapPx);
        return AddNode(new BoxSpec(
            resolved.ToBoxStyle(
                defaultGapX: gap,
                defaultGapY: gap,
                defaultGridAutoRows: Dim.Px(rowHeightPx),
                defaultGridAutoFillMin: Dim.Px(minColPx),
                forceDisplay: new DisplayGrid(),
                forceGridAutoFlow: new GridAutoFlowRowDense()),
            resolved.ToPaint(),
            resolved.ToRole(),
            BuildChildren(build),
            id));
    }

    public NodeHandle Box(
        Action<UiBuilder<TContext>> build,
        LayoutStyle? style = null,
        string? id = null,
        Func<TContext, CommandCall<TContext>, PointerEventPayload, CommandReply>? onPointer = null,
        Func<TContext, CommandCall<TContext>, WheelEventPayload, CommandReply>? onWheel = null)
    {
        var resolved = style ?? new LayoutStyle();
        return AddInteractiveBox(
            resolved.ToBoxStyle(),
            resolved.ToPaint(),
            resolved.ToRole(),
            BuildChildren(build),
            id,
            onPointer,
            onWheel);
    }

    public NodeHandle Box(
        Action<UiBuilder<TContext>> build,
        PointerCommandHandle onPointer,
        WheelCommandHandle? onWheel = null,
        LayoutStyle? style = null,
        string? id = null)
    {
        var resolved = style ?? new LayoutStyle();
        return AddNode(new BoxSpec(
            resolved.ToBoxStyle(),
            resolved.ToPaint(),
            resolved.ToRole(),
            BuildChildren(build),
            id,
            onPointer: ResolvePointerHandle(onPointer),
            onWheel: onWheel.HasValue ? ResolveWheelHandle(onWheel.Value) : null));
    }

    public NodeHandle Box(
        Action<UiBuilder<TContext>> build,
        WheelCommandHandle onWheel,
        LayoutStyle? style = null,
        string? id = null)
    {
        var resolved = style ?? new LayoutStyle();
        return AddNode(new BoxSpec(
            resolved.ToBoxStyle(),
            resolved.ToPaint(),
            resolved.ToRole(),
            BuildChildren(build),
            id,
            onWheel: ResolveWheelHandle(onWheel)));
    }

    public NodeHandle Card(Action<UiBuilder<TContext>> build, LayoutStyle? style = null, string? id = null)
    {
        var resolved = style ?? new LayoutStyle { Padding = Pad.All(12), Gap = 8 };
        return AddNode(new BoxSpec(
            resolved.ToBoxStyle(defaultGapX: Dim.Px(8), defaultGapY: Dim.Px(8)),
            resolved.ToPaint(
                defaultBackground: new SolidFill(ColorToken.Surface),
                defaultBorder: new Border(new SolidFill(ColorToken.ControlBorder), 1.0),
                defaultRadii: CornerRadii.Uniform(6.0)),
            resolved.ToRole(new RoleRegion()),
            BuildChildren(build),
            id));
    }

    public NodeHandle Section(UiText title, Action<UiBuilder<TContext>> build, LayoutStyle? style = null, string? id = null)
    {
        if (title is null) throw new ArgumentNullException(nameof(title));
        var children = new List<NodeSpec>
        {
            new TextSpec(title.ToTextSource(), TextToken.Title.Name, wrap: true, maxLines: null, selectable: false, explicitId: null),
        };
        children.AddRange(BuildChildren(build));
        var resolved = style ?? new LayoutStyle { Gap = 8 };
        return AddNode(new BoxSpec(
            resolved.ToBoxStyle(defaultDirection: new DirectionColumn(), defaultGapX: Dim.Px(8), defaultGapY: Dim.Px(8)),
            resolved.ToPaint(),
            resolved.ToRole(new RoleRegion()),
            children,
            id));
    }

    public NodeHandle Modal(
        Action<UiBuilder<TContext>> build,
        Func<TContext, CommandCall<TContext>, CommandReply> onDismiss,
        Anchor? anchor = null,
        string? id = null) =>
        Overlay(build, onDismiss, anchor, modal: true, id: id);

    public NodeHandle Overlay(
        Action<UiBuilder<TContext>> build,
        Func<TContext, CommandCall<TContext>, CommandReply> onDismiss,
        Anchor? anchor = null,
        bool modal = false,
        string? id = null)
    {
        if (onDismiss is null) throw new ArgumentNullException(nameof(onDismiss));
        var children = BuildChildren(build);
        var cmd = _context.AddCommand(null, "dismiss", null, null, Array.Empty<NodeSpec>(), _repeatDepth, WrapHandler(onDismiss));
        var spec = new OverlaySpec(anchor ?? new AnchorViewport(), null, modal, cmd, children, id);
        cmd.OwnerNode = spec;
        return AddNode(spec);
    }

    public NodeHandle Overlay(
        Action<UiBuilder<TContext>> build,
        NodeHandle anchorNode,
        Func<TContext, CommandCall<TContext>, CommandReply> onDismiss,
        bool modal = false,
        string? id = null)
    {
        if (anchorNode is null) throw new ArgumentNullException(nameof(anchorNode));
        if (onDismiss is null) throw new ArgumentNullException(nameof(onDismiss));
        var children = BuildChildren(build);
        var cmd = _context.AddCommand(null, "dismiss", null, null, Array.Empty<NodeSpec>(), _repeatDepth, WrapHandler(onDismiss));
        var spec = new OverlaySpec(new AnchorViewport(), anchorNode.Spec, modal, cmd, children, id);
        cmd.OwnerNode = spec;
        return AddNode(spec);
    }

    public NodeHandle Spacer(Dimension? size = null, double grow = 1.0, string? id = null)
    {
        var dim = size ?? Dim.Zero;
        var style = new LayoutStyle { Width = dim, Height = dim, Grow = grow, Shrink = 0.0 };
        return AddNode(new BoxSpec(style.ToBoxStyle(), style.ToPaint(), new RoleGroup(), new List<NodeSpec>(), id));
    }

    // ---- Leaves -------------------------------------------------------------------------

    public NodeHandle Text(UiText content, TextToken? style = null, bool wrap = true, int? maxLines = null, bool selectable = false, string? id = null)
    {
        if (content is null) throw new ArgumentNullException(nameof(content));
        return AddNode(new TextSpec(content.ToTextSource(), (style ?? TextToken.Body).Name, wrap, maxLines, selectable, id));
    }

    public NodeHandle TextRich(
        UiText content,
        TextToken? style = null,
        bool wrap = true,
        int? maxLines = null,
        bool selectable = false,
        IReadOnlyList<FontAxis>? axes = null,
        IReadOnlyList<FontFeature>? features = null,
        int? palette = null,
        string? id = null)
    {
        if (content is null) throw new ArgumentNullException(nameof(content));
        return AddNode(new TextSpec(content.ToTextSource(), (style ?? TextToken.Body).Name, wrap, maxLines, selectable, id, axes, features, palette));
    }

    public NodeHandle Path(
        double width,
        double height,
        IReadOnlyList<PathOp> ops,
        long? cacheKey = null,
        FillPaint? fill = null,
        StrokeStyle? stroke = null,
        DropShadow? shadow = null,
        string? id = null,
        Func<TContext, CommandCall<TContext>, PointerEventPayload, CommandReply>? onPointer = null,
        Func<TContext, CommandCall<TContext>, WheelEventPayload, CommandReply>? onWheel = null)
    {
        ThingDomain.Items(ops, nameof(ops));
        var ptrCmd = onPointer is null ? null : AddInlinePointerCommand(onPointer);
        var wheelCmd = onWheel is null ? null : AddInlineWheelCommand(onWheel);
        var spec = new PathSpec(width, height, ops, cacheKey, fill, stroke, shadow, id, ptrCmd, wheelCmd);
        if (ptrCmd is not null) ptrCmd.OwnerNode = spec;
        if (wheelCmd is not null) wheelCmd.OwnerNode = spec;
        return AddNode(spec);
    }

    public NodeHandle Path(
        double width,
        double height,
        IReadOnlyList<PathOp> ops,
        PointerCommandHandle onPointer,
        WheelCommandHandle? onWheel = null,
        long? cacheKey = null,
        FillPaint? fill = null,
        StrokeStyle? stroke = null,
        DropShadow? shadow = null,
        string? id = null)
    {
        ThingDomain.Items(ops, nameof(ops));
        return AddNode(new PathSpec(
            width,
            height,
            ops,
            cacheKey,
            fill,
            stroke,
            shadow,
            id,
            ResolvePointerHandle(onPointer),
            onWheel.HasValue ? ResolveWheelHandle(onWheel.Value) : null));
    }

    public NodeHandle Path(
        double width,
        double height,
        IReadOnlyList<PathOp> ops,
        WheelCommandHandle onWheel,
        long? cacheKey = null,
        FillPaint? fill = null,
        StrokeStyle? stroke = null,
        DropShadow? shadow = null,
        string? id = null)
    {
        ThingDomain.Items(ops, nameof(ops));
        return AddNode(new PathSpec(
            width,
            height,
            ops,
            cacheKey,
            fill,
            stroke,
            shadow,
            id,
            onWheel: ResolveWheelHandle(onWheel)));
    }

    public NodeHandle Readout(UiText label, UiText value, TextToken? labelStyle = null, TextToken? valueStyle = null, string? id = null)
    {
        if (label is null) throw new ArgumentNullException(nameof(label));
        if (value is null) throw new ArgumentNullException(nameof(value));

        var labelSpec = new TextSpec(label.ToTextSource(), (labelStyle ?? TextToken.Body).Name, wrap: false, maxLines: null, selectable: false, explicitId: null);
        var valueSpec = new TextSpec(value.ToTextSource(), (valueStyle ?? TextToken.Body).Name, wrap: true, maxLines: null, selectable: false, explicitId: id);
        var rowStyle = new LayoutStyle { Direction = new DirectionRow(), Gap = 8, AlignItems = new ItemAlignCenter() };
        return AddNode(new FieldRowSpec(rowStyle.ToBoxStyle(), rowStyle.ToPaint(), new RoleGroup(), labelSpec, valueSpec, explicitRowId: null));
    }

    public NodeHandle Image(string catalog, string asset, UiText? alt = null, ImageFit? fit = null, string? id = null)
    {
        ThingDomain.Present(catalog, nameof(catalog));
        ThingDomain.Present(asset, nameof(asset));
        return AddNode(new ImageSpec(catalog, asset, fit ?? new ImageFitContain(), (alt ?? (UiText)string.Empty).ToTextSource(), id));
    }

    public NodeHandle Plot(
        UiSeries series,
        PlotMark? mark = null,
        double? xMin = null,
        double? xMax = null,
        double? yMin = null,
        double? yMax = null,
        string? id = null,
        Dimension? width = null,
        Dimension? height = null,
        Func<TContext, CommandCall<TContext>, PointerEventPayload, CommandReply>? onPointer = null,
        Func<TContext, CommandCall<TContext>, WheelEventPayload, CommandReply>? onWheel = null)
    {
        if (series is null) throw new ArgumentNullException(nameof(series));
        var ptrCmd = onPointer is null ? null : AddInlinePointerCommand(onPointer);
        var wheelCmd = onWheel is null ? null : AddInlineWheelCommand(onWheel);
        var spec = new PlotSpec(series.ToBind(), mark ?? new PlotMarkLine(), xMin, xMax, yMin, yMax, width, height, id, ptrCmd, wheelCmd);
        if (ptrCmd is not null) ptrCmd.OwnerNode = spec;
        if (wheelCmd is not null) wheelCmd.OwnerNode = spec;
        return AddNode(spec);
    }

    public NodeHandle Plot(
        UiSeries series,
        PointerCommandHandle onPointer,
        WheelCommandHandle? onWheel = null,
        PlotMark? mark = null,
        double? xMin = null,
        double? xMax = null,
        double? yMin = null,
        double? yMax = null,
        string? id = null,
        Dimension? width = null,
        Dimension? height = null)
    {
        if (series is null) throw new ArgumentNullException(nameof(series));
        return AddNode(new PlotSpec(
            series.ToBind(),
            mark ?? new PlotMarkLine(),
            xMin,
            xMax,
            yMin,
            yMax,
            width,
            height,
            id,
            ResolvePointerHandle(onPointer),
            onWheel.HasValue ? ResolveWheelHandle(onWheel.Value) : null));
    }

    public NodeHandle Plot(
        UiSeries series,
        WheelCommandHandle onWheel,
        PlotMark? mark = null,
        double? xMin = null,
        double? xMax = null,
        double? yMin = null,
        double? yMax = null,
        string? id = null,
        Dimension? width = null,
        Dimension? height = null)
    {
        if (series is null) throw new ArgumentNullException(nameof(series));
        return AddNode(new PlotSpec(
            series.ToBind(),
            mark ?? new PlotMarkLine(),
            xMin,
            xMax,
            yMin,
            yMax,
            width,
            height,
            id,
            onWheel: ResolveWheelHandle(onWheel)));
    }

    public NodeHandle Embed(string slotKind, string slotId, double width, double height, string? id = null)
    {
        ThingDomain.Present(slotKind, nameof(slotKind));
        ThingDomain.Present(slotId, nameof(slotId));
        return AddNode(new EmbedSpec(slotKind, slotId, width, height, id));
    }

    public NodeHandle Use(CompositionRef composition, IReadOnlyList<Arg>? args = null, string? id = null)
    {
        if (composition is null) throw new ArgumentNullException(nameof(composition));
        return AddNode(new UseSpec(composition, args is null ? new List<Arg>() : new List<Arg>(args), new List<(string, List<NodeSpec>)>(), id));
    }

    public NodeHandle StdStat(UiText label, BoundValue<string> value, string? id = null)
    {
        if (value is null) throw new ArgumentNullException(nameof(value));
        return StdStatCore(label, value.ToBind(), id);
    }

    public NodeHandle StdStat(UiText label, FormattedValue value, string? id = null)
    {
        if (value is null) throw new ArgumentNullException(nameof(value));
        return StdStatCore(label, value.ToBind(), id);
    }

    private NodeHandle StdStatCore(UiText label, Bind valueBind, string? id)
    {
        if (label is null) throw new ArgumentNullException(nameof(label));
        var labelArg = TextSourceToArg(label.ToTextSource());
        var args = new List<Arg>
        {
            new("label", labelArg),
            new("value", new ArgValueBind(valueBind.Source, valueBind.Member, valueBind.Format)),
        };
        var spec = new UseSpec(new CompositionRef("thing.std", "stat", 1), args, new List<(string, List<NodeSpec>)>(), id);
        if (valueBind.Source is StateRef sr)
        {
            spec.BindingKey = sr.Key;
            spec.BindingPath = valueBind.Member;
        }

        return AddNode(spec);
    }

    public NodeHandle StdCard(UiText title, Action<UiBuilder<TContext>> body, string? id = null)
    {
        if (title is null) throw new ArgumentNullException(nameof(title));
        var bodyNodes = BuildChildren(body);
        var args = new List<Arg> { new("title", TextSourceToArg(title.ToTextSource())) };
        var slotArgs = new List<(string, List<NodeSpec>)> { ("body", bodyNodes) };
        return AddNode(new UseSpec(new CompositionRef("thing.std", "card", 1), args, slotArgs, id));
    }

    // ---- Buttons (0..4 captures + custom content + CommandHandle) ----------------------

    public NodeHandle Button(
        UiText label,
        Func<TContext, CommandCall<TContext>, CommandReply> onActivate,
        UiBool? enabled = null,
        string? confirm = null,
        string? id = null,
        IReadOnlyList<NodeHandle>? captures = null,
        UiBool? active = null)
    {
        if (onActivate is null) throw new ArgumentNullException(nameof(onActivate));
        return ButtonWithContent(TextContent(label), ExtractCaptureSpecs(captures), WrapHandler(onActivate), enabled, active, confirm, id);
    }

    public NodeHandle Button<T1>(
        UiText label,
        InputHandle<T1> capture1,
        Func<TContext, CommandCall<TContext>, T1, CommandReply> onActivate,
        UiBool? enabled = null,
        string? confirm = null,
        string? id = null,
        UiBool? active = null)
    {
        if (capture1 is null) throw new ArgumentNullException(nameof(capture1));
        if (onActivate is null) throw new ArgumentNullException(nameof(onActivate));
        return ButtonWithContent(
            TextContent(label),
            new NodeSpec[] { capture1.Spec },
            (ctx, inv, seq) =>
            {
                var call = new CommandCall<TContext>((TContext)ctx!, inv);
                return onActivate((TContext)ctx!, call, call.Get(capture1)).ToResult(inv, seq);
            },
            enabled,
            active,
            confirm,
            id);
    }

    public NodeHandle Button<T1, T2>(
        UiText label,
        InputHandle<T1> capture1,
        InputHandle<T2> capture2,
        Func<TContext, CommandCall<TContext>, T1, T2, CommandReply> onActivate,
        UiBool? enabled = null,
        string? confirm = null,
        string? id = null,
        UiBool? active = null)
    {
        if (capture1 is null) throw new ArgumentNullException(nameof(capture1));
        if (capture2 is null) throw new ArgumentNullException(nameof(capture2));
        if (onActivate is null) throw new ArgumentNullException(nameof(onActivate));
        return ButtonWithContent(
            TextContent(label),
            new NodeSpec[] { capture1.Spec, capture2.Spec },
            (ctx, inv, seq) =>
            {
                var call = new CommandCall<TContext>((TContext)ctx!, inv);
                return onActivate((TContext)ctx!, call, call.Get(capture1), call.Get(capture2)).ToResult(inv, seq);
            },
            enabled,
            active,
            confirm,
            id);
    }

    public NodeHandle Button<T1, T2, T3>(
        UiText label,
        InputHandle<T1> capture1,
        InputHandle<T2> capture2,
        InputHandle<T3> capture3,
        Func<TContext, CommandCall<TContext>, T1, T2, T3, CommandReply> onActivate,
        UiBool? enabled = null,
        string? confirm = null,
        string? id = null,
        UiBool? active = null)
    {
        if (capture1 is null) throw new ArgumentNullException(nameof(capture1));
        if (capture2 is null) throw new ArgumentNullException(nameof(capture2));
        if (capture3 is null) throw new ArgumentNullException(nameof(capture3));
        if (onActivate is null) throw new ArgumentNullException(nameof(onActivate));
        return ButtonWithContent(
            TextContent(label),
            new NodeSpec[] { capture1.Spec, capture2.Spec, capture3.Spec },
            (ctx, inv, seq) =>
            {
                var call = new CommandCall<TContext>((TContext)ctx!, inv);
                return onActivate((TContext)ctx!, call, call.Get(capture1), call.Get(capture2), call.Get(capture3)).ToResult(inv, seq);
            },
            enabled,
            active,
            confirm,
            id);
    }

    public NodeHandle Button<T1, T2, T3, T4>(
        UiText label,
        InputHandle<T1> capture1,
        InputHandle<T2> capture2,
        InputHandle<T3> capture3,
        InputHandle<T4> capture4,
        Func<TContext, CommandCall<TContext>, T1, T2, T3, T4, CommandReply> onActivate,
        UiBool? enabled = null,
        string? confirm = null,
        string? id = null,
        UiBool? active = null)
    {
        if (capture1 is null) throw new ArgumentNullException(nameof(capture1));
        if (capture2 is null) throw new ArgumentNullException(nameof(capture2));
        if (capture3 is null) throw new ArgumentNullException(nameof(capture3));
        if (capture4 is null) throw new ArgumentNullException(nameof(capture4));
        if (onActivate is null) throw new ArgumentNullException(nameof(onActivate));
        return ButtonWithContent(
            TextContent(label),
            new NodeSpec[] { capture1.Spec, capture2.Spec, capture3.Spec, capture4.Spec },
            (ctx, inv, seq) =>
            {
                var call = new CommandCall<TContext>((TContext)ctx!, inv);
                return onActivate((TContext)ctx!, call, call.Get(capture1), call.Get(capture2), call.Get(capture3), call.Get(capture4)).ToResult(inv, seq);
            },
            enabled,
            active,
            confirm,
            id);
    }

    public NodeHandle Button(
        Action<UiBuilder<TContext>> content,
        Func<TContext, CommandCall<TContext>, CommandReply> onActivate,
        UiBool? enabled = null,
        string? confirm = null,
        string? id = null,
        IReadOnlyList<NodeHandle>? captures = null,
        UiBool? active = null)
    {
        if (onActivate is null) throw new ArgumentNullException(nameof(onActivate));
        return ButtonWithContent(BuildChildren(content), ExtractCaptureSpecs(captures), WrapHandler(onActivate), enabled, active, confirm, id);
    }

    public NodeHandle Button(UiText label, CommandHandle command, UiBool? enabled = null, string? id = null, UiBool? active = null)
    {
        if (command is null) throw new ArgumentNullException(nameof(command));
        return AddNode(new ButtonSpec(TextContent(label), command.Spec, enabled?.ToBoolSource() ?? new BoolLiteral(true), active?.ToBoolSource(), id));
    }

    private NodeHandle ButtonWithContent(
        List<NodeSpec> content,
        IReadOnlyList<NodeSpec> captureSpecs,
        Func<object?, CommandInvocation, int, CommandResult> handler,
        UiBool? enabled,
        UiBool? active,
        string? confirm,
        string? id)
    {
        var enabledSource = enabled?.ToBoolSource() ?? new BoolLiteral(true);
        var activeSource = active?.ToBoolSource();
        var cmd = _context.AddCommand(null, "activate", null, confirm, captureSpecs, _repeatDepth, handler);
        var spec = new ButtonSpec(content, cmd, enabledSource, activeSource, id);
        cmd.OwnerNode = spec;
        return AddNode(spec);
    }

    // ---- Low-level Inputs (Form + Live) -------------------------------------------------

    public InputHandle<string> TextInput(
        UiText initial,
        out InputHandle<string> handle,
        UiText? placeholder = null,
        bool multiline = false,
        InputKind? inputKind = null,
        string? id = null)
    {
        handle = CreateTextInput<string>(initial, null, placeholder, multiline, inputKind, id);
        return handle;
    }

    public InputHandle<string> TextInput(
        UiText initial,
        Func<TContext, CommandCall<TContext>, string, CommandReply> onChange,
        UiText? placeholder = null,
        bool multiline = false,
        InputKind? inputKind = null,
        string? id = null)
    {
        if (onChange is null) throw new ArgumentNullException(nameof(onChange));
        return CreateTextInput(initial, onChange, placeholder, multiline, inputKind, id);
    }

    public InputHandle<bool> Toggle(UiBool isChecked, out InputHandle<bool> handle, string? id = null)
    {
        handle = CreateToggle(isChecked, null, id);
        return handle;
    }

    public InputHandle<bool> Toggle(
        UiBool isChecked,
        Func<TContext, CommandCall<TContext>, bool, CommandReply> onChange,
        string? id = null)
    {
        if (onChange is null) throw new ArgumentNullException(nameof(onChange));
        return CreateToggle(isChecked, onChange, id);
    }

    public InputHandle<double> Slider(
        UiNumber value,
        double min,
        double max,
        out InputHandle<double> handle,
        double step = 1.0,
        string? id = null)
    {
        handle = CreateSlider<double>(value, min, max, step, null, id);
        return handle;
    }

    public InputHandle<double> Slider(
        UiNumber value,
        double min,
        double max,
        Func<TContext, CommandCall<TContext>, double, CommandReply> onCommit,
        double step = 1.0,
        string? id = null)
    {
        if (onCommit is null) throw new ArgumentNullException(nameof(onCommit));
        return CreateSlider(value, min, max, step, onCommit, id);
    }

    public InputHandle<string> Select(
        BoundValue<string> value,
        IReadOnlyList<SelectOption> options,
        out InputHandle<string> handle,
        string? id = null)
    {
        handle = CreateSelect<string>(value.ToBind(), options, null, id);
        return handle;
    }

    public InputHandle<string> Select(
        BoundValue<string> value,
        IReadOnlyList<SelectOption> options,
        Func<TContext, CommandCall<TContext>, string, CommandReply> onChange,
        string? id = null)
    {
        if (onChange is null) throw new ArgumentNullException(nameof(onChange));
        return CreateSelect(value.ToBind(), options, onChange, id);
    }

    public InputHandle<TEnum> Select<TEnum>(BoundValue<TEnum> value, out InputHandle<TEnum> handle, string? id = null)
        where TEnum : struct, Enum
    {
        handle = CreateEnumSelect<TEnum>(value, null, id);
        return handle;
    }

    public InputHandle<TEnum> Select<TEnum>(
        BoundValue<TEnum> value,
        Func<TContext, CommandCall<TContext>, TEnum, CommandReply> onChange,
        string? id = null)
        where TEnum : struct, Enum
    {
        if (onChange is null) throw new ArgumentNullException(nameof(onChange));
        return CreateEnumSelect(value, onChange, id);
    }

    // ---- Type-Directed Field Overloads --------------------------------------------------

    public InputHandle<string> Field(
        BoundValue<string> bound,
        out InputHandle<string> handle,
        UiText? label = null,
        UiText? placeholder = null,
        bool? multiline = null,
        string? id = null)
    {
        handle = FieldStringCore(bound, null, label, placeholder, multiline, id);
        return handle;
    }

    public InputHandle<string> Field(
        BoundValue<string> bound,
        Func<TContext, CommandCall<TContext>, string, CommandReply> onChange,
        UiText? label = null,
        UiText? placeholder = null,
        bool? multiline = null,
        string? id = null)
    {
        if (onChange is null) throw new ArgumentNullException(nameof(onChange));
        return FieldStringCore(bound, onChange, label, placeholder, multiline, id);
    }

    public InputHandle<string> Field(
        BoundValue<string> bound,
        IReadOnlyList<SelectOption> options,
        out InputHandle<string> handle,
        UiText? label = null,
        string? id = null)
    {
        handle = FieldStringSelectCore(bound, options, null, label, id);
        return handle;
    }

    public InputHandle<string> Field(
        BoundValue<string> bound,
        IReadOnlyList<SelectOption> options,
        Func<TContext, CommandCall<TContext>, string, CommandReply> onChange,
        UiText? label = null,
        string? id = null)
    {
        if (onChange is null) throw new ArgumentNullException(nameof(onChange));
        return FieldStringSelectCore(bound, options, onChange, label, id);
    }

    public InputHandle<string> Field(
        BoundValue<string> bound,
        IEnumerable<string> options,
        out InputHandle<string> handle,
        UiText? label = null,
        string? id = null)
    {
        if (options is null) throw new ArgumentNullException(nameof(options));
        return Field(bound, options.Select(o => new SelectOption(o, o)).ToArray(), out handle, label, id);
    }

    public InputHandle<string> Field(
        BoundValue<string> bound,
        IEnumerable<string> options,
        Func<TContext, CommandCall<TContext>, string, CommandReply> onChange,
        UiText? label = null,
        string? id = null)
    {
        if (options is null) throw new ArgumentNullException(nameof(options));
        return Field(bound, options.Select(o => new SelectOption(o, o)).ToArray(), onChange, label, id);
    }

    public InputHandle<bool> Field(
        BoundValue<bool> bound,
        out InputHandle<bool> handle,
        UiText? label = null,
        string? id = null)
    {
        handle = FieldBoolCore(bound, null, label, id);
        return handle;
    }

    public InputHandle<bool> Field(
        BoundValue<bool> bound,
        Func<TContext, CommandCall<TContext>, bool, CommandReply> onChange,
        UiText? label = null,
        string? id = null)
    {
        if (onChange is null) throw new ArgumentNullException(nameof(onChange));
        return FieldBoolCore(bound, onChange, label, id);
    }

    public InputHandle<TEnum> Field<TEnum>(
        BoundValue<TEnum> bound,
        out InputHandle<TEnum> handle,
        UiText? label = null,
        string? id = null)
        where TEnum : struct, Enum
    {
        handle = FieldEnumCore(bound, null, label, id);
        return handle;
    }

    public InputHandle<TEnum> Field<TEnum>(
        BoundValue<TEnum> bound,
        Func<TContext, CommandCall<TContext>, TEnum, CommandReply> onChange,
        UiText? label = null,
        string? id = null)
        where TEnum : struct, Enum
    {
        if (onChange is null) throw new ArgumentNullException(nameof(onChange));
        return FieldEnumCore(bound, onChange, label, id);
    }

    // Numeric Field overloads (int, long, float, double, short, byte, sbyte, ushort, uint, ulong) + text-backed decimal Field overloads
    public InputHandle<int> Field(BoundValue<int> bound, out InputHandle<int> handle, UiText? label = null, string? id = null) { handle = FieldNumericCore(bound, null, null, null, 1.0, null, label, id); return handle; }
    public InputHandle<int> Field(BoundValue<int> bound, Func<TContext, CommandCall<TContext>, int, CommandReply> onChange, UiText? label = null, string? id = null) => FieldNumericCore(bound, null, null, null, 1.0, onChange ?? throw new ArgumentNullException(nameof(onChange)), label, id);
    public InputHandle<int> Field(BoundValue<int> bound, double min, double max, out InputHandle<int> handle, double step = 1.0, UiText? label = null, string? id = null) { handle = FieldNumericCore(bound, null, min, max, step, null, label, id); return handle; }
    public InputHandle<int> Field(BoundValue<int> bound, double min, double max, Func<TContext, CommandCall<TContext>, int, CommandReply> onChange, double step = 1.0, UiText? label = null, string? id = null) => FieldNumericCore(bound, null, min, max, step, onChange ?? throw new ArgumentNullException(nameof(onChange)), label, id);

    public InputHandle<long> Field(BoundValue<long> bound, out InputHandle<long> handle, UiText? label = null, string? id = null) { handle = FieldNumericCore(bound, null, null, null, 1.0, null, label, id); return handle; }
    public InputHandle<long> Field(BoundValue<long> bound, Func<TContext, CommandCall<TContext>, long, CommandReply> onChange, UiText? label = null, string? id = null) => FieldNumericCore(bound, null, null, null, 1.0, onChange ?? throw new ArgumentNullException(nameof(onChange)), label, id);
    public InputHandle<long> Field(BoundValue<long> bound, double min, double max, out InputHandle<long> handle, double step = 1.0, UiText? label = null, string? id = null) { handle = FieldNumericCore(bound, null, min, max, step, null, label, id); return handle; }
    public InputHandle<long> Field(BoundValue<long> bound, double min, double max, Func<TContext, CommandCall<TContext>, long, CommandReply> onChange, double step = 1.0, UiText? label = null, string? id = null) => FieldNumericCore(bound, null, min, max, step, onChange ?? throw new ArgumentNullException(nameof(onChange)), label, id);

    public InputHandle<float> Field(BoundValue<float> bound, out InputHandle<float> handle, UiText? label = null, string? id = null) { handle = FieldNumericCore(bound, null, null, null, 0.01, null, label, id); return handle; }
    public InputHandle<float> Field(BoundValue<float> bound, Func<TContext, CommandCall<TContext>, float, CommandReply> onChange, UiText? label = null, string? id = null) => FieldNumericCore(bound, null, null, null, 0.01, onChange ?? throw new ArgumentNullException(nameof(onChange)), label, id);
    public InputHandle<float> Field(BoundValue<float> bound, double min, double max, out InputHandle<float> handle, double step = 0.01, UiText? label = null, string? id = null) { handle = FieldNumericCore(bound, null, min, max, step, null, label, id); return handle; }
    public InputHandle<float> Field(BoundValue<float> bound, double min, double max, Func<TContext, CommandCall<TContext>, float, CommandReply> onChange, double step = 0.01, UiText? label = null, string? id = null) => FieldNumericCore(bound, null, min, max, step, onChange ?? throw new ArgumentNullException(nameof(onChange)), label, id);

    public InputHandle<double> Field(BoundValue<double> bound, out InputHandle<double> handle, UiText? label = null, string? id = null) { handle = FieldNumericCore(bound, null, null, null, 0.01, null, label, id); return handle; }
    public InputHandle<double> Field(BoundValue<double> bound, Func<TContext, CommandCall<TContext>, double, CommandReply> onChange, UiText? label = null, string? id = null) => FieldNumericCore(bound, null, null, null, 0.01, onChange ?? throw new ArgumentNullException(nameof(onChange)), label, id);
    public InputHandle<double> Field(BoundValue<double> bound, double min, double max, out InputHandle<double> handle, double step = 0.01, UiText? label = null, string? id = null) { handle = FieldNumericCore(bound, null, min, max, step, null, label, id); return handle; }
    public InputHandle<double> Field(BoundValue<double> bound, double min, double max, Func<TContext, CommandCall<TContext>, double, CommandReply> onChange, double step = 0.01, UiText? label = null, string? id = null) => FieldNumericCore(bound, null, min, max, step, onChange ?? throw new ArgumentNullException(nameof(onChange)), label, id);

    public InputHandle<decimal> Field(BoundValue<decimal> bound, out InputHandle<decimal> handle, UiText? label = null, string? id = null) { handle = FieldDecimalCore(bound, null, label, id); return handle; }
    public InputHandle<decimal> Field(BoundValue<decimal> bound, Func<TContext, CommandCall<TContext>, decimal, CommandReply> onChange, UiText? label = null, string? id = null) => FieldDecimalCore(bound, onChange ?? throw new ArgumentNullException(nameof(onChange)), label, id);

    public InputHandle<short> Field(BoundValue<short> bound, out InputHandle<short> handle, UiText? label = null, string? id = null) { handle = FieldNumericCore(bound, null, null, null, 1.0, null, label, id); return handle; }
    public InputHandle<short> Field(BoundValue<short> bound, Func<TContext, CommandCall<TContext>, short, CommandReply> onChange, UiText? label = null, string? id = null) => FieldNumericCore(bound, null, null, null, 1.0, onChange ?? throw new ArgumentNullException(nameof(onChange)), label, id);
    public InputHandle<short> Field(BoundValue<short> bound, double min, double max, out InputHandle<short> handle, double step = 1.0, UiText? label = null, string? id = null) { handle = FieldNumericCore(bound, null, min, max, step, null, label, id); return handle; }
    public InputHandle<short> Field(BoundValue<short> bound, double min, double max, Func<TContext, CommandCall<TContext>, short, CommandReply> onChange, double step = 1.0, UiText? label = null, string? id = null) => FieldNumericCore(bound, null, min, max, step, onChange ?? throw new ArgumentNullException(nameof(onChange)), label, id);

    public InputHandle<byte> Field(BoundValue<byte> bound, out InputHandle<byte> handle, UiText? label = null, string? id = null) { handle = FieldNumericCore(bound, null, null, null, 1.0, null, label, id); return handle; }
    public InputHandle<byte> Field(BoundValue<byte> bound, Func<TContext, CommandCall<TContext>, byte, CommandReply> onChange, UiText? label = null, string? id = null) => FieldNumericCore(bound, null, null, null, 1.0, onChange ?? throw new ArgumentNullException(nameof(onChange)), label, id);
    public InputHandle<byte> Field(BoundValue<byte> bound, double min, double max, out InputHandle<byte> handle, double step = 1.0, UiText? label = null, string? id = null) { handle = FieldNumericCore(bound, null, min, max, step, null, label, id); return handle; }
    public InputHandle<byte> Field(BoundValue<byte> bound, double min, double max, Func<TContext, CommandCall<TContext>, byte, CommandReply> onChange, double step = 1.0, UiText? label = null, string? id = null) => FieldNumericCore(bound, null, min, max, step, onChange ?? throw new ArgumentNullException(nameof(onChange)), label, id);

    public InputHandle<sbyte> Field(BoundValue<sbyte> bound, out InputHandle<sbyte> handle, UiText? label = null, string? id = null) { handle = FieldNumericCore(bound, null, null, null, 1.0, null, label, id); return handle; }
    public InputHandle<sbyte> Field(BoundValue<sbyte> bound, Func<TContext, CommandCall<TContext>, sbyte, CommandReply> onChange, UiText? label = null, string? id = null) => FieldNumericCore(bound, null, null, null, 1.0, onChange ?? throw new ArgumentNullException(nameof(onChange)), label, id);
    public InputHandle<sbyte> Field(BoundValue<sbyte> bound, double min, double max, out InputHandle<sbyte> handle, double step = 1.0, UiText? label = null, string? id = null) { handle = FieldNumericCore(bound, null, min, max, step, null, label, id); return handle; }
    public InputHandle<sbyte> Field(BoundValue<sbyte> bound, double min, double max, Func<TContext, CommandCall<TContext>, sbyte, CommandReply> onChange, double step = 1.0, UiText? label = null, string? id = null) => FieldNumericCore(bound, null, min, max, step, onChange ?? throw new ArgumentNullException(nameof(onChange)), label, id);

    public InputHandle<ushort> Field(BoundValue<ushort> bound, out InputHandle<ushort> handle, UiText? label = null, string? id = null) { handle = FieldNumericCore(bound, null, null, null, 1.0, null, label, id); return handle; }
    public InputHandle<ushort> Field(BoundValue<ushort> bound, Func<TContext, CommandCall<TContext>, ushort, CommandReply> onChange, UiText? label = null, string? id = null) => FieldNumericCore(bound, null, null, null, 1.0, onChange ?? throw new ArgumentNullException(nameof(onChange)), label, id);
    public InputHandle<ushort> Field(BoundValue<ushort> bound, double min, double max, out InputHandle<ushort> handle, double step = 1.0, UiText? label = null, string? id = null) { handle = FieldNumericCore(bound, null, min, max, step, null, label, id); return handle; }
    public InputHandle<ushort> Field(BoundValue<ushort> bound, double min, double max, Func<TContext, CommandCall<TContext>, ushort, CommandReply> onChange, double step = 1.0, UiText? label = null, string? id = null) => FieldNumericCore(bound, null, min, max, step, onChange ?? throw new ArgumentNullException(nameof(onChange)), label, id);

    public InputHandle<uint> Field(BoundValue<uint> bound, out InputHandle<uint> handle, UiText? label = null, string? id = null) { handle = FieldNumericCore(bound, null, null, null, 1.0, null, label, id); return handle; }
    public InputHandle<uint> Field(BoundValue<uint> bound, Func<TContext, CommandCall<TContext>, uint, CommandReply> onChange, UiText? label = null, string? id = null) => FieldNumericCore(bound, null, null, null, 1.0, onChange ?? throw new ArgumentNullException(nameof(onChange)), label, id);
    public InputHandle<uint> Field(BoundValue<uint> bound, double min, double max, out InputHandle<uint> handle, double step = 1.0, UiText? label = null, string? id = null) { handle = FieldNumericCore(bound, null, min, max, step, null, label, id); return handle; }
    public InputHandle<uint> Field(BoundValue<uint> bound, double min, double max, Func<TContext, CommandCall<TContext>, uint, CommandReply> onChange, double step = 1.0, UiText? label = null, string? id = null) => FieldNumericCore(bound, null, min, max, step, onChange ?? throw new ArgumentNullException(nameof(onChange)), label, id);

    public InputHandle<ulong> Field(BoundValue<ulong> bound, out InputHandle<ulong> handle, UiText? label = null, string? id = null) { handle = FieldNumericCore(bound, null, null, null, 1.0, null, label, id); return handle; }
    public InputHandle<ulong> Field(BoundValue<ulong> bound, Func<TContext, CommandCall<TContext>, ulong, CommandReply> onChange, UiText? label = null, string? id = null) => FieldNumericCore(bound, null, null, null, 1.0, onChange ?? throw new ArgumentNullException(nameof(onChange)), label, id);
    public InputHandle<ulong> Field(BoundValue<ulong> bound, double min, double max, out InputHandle<ulong> handle, double step = 1.0, UiText? label = null, string? id = null) { handle = FieldNumericCore(bound, null, min, max, step, null, label, id); return handle; }
    public InputHandle<ulong> Field(BoundValue<ulong> bound, double min, double max, Func<TContext, CommandCall<TContext>, ulong, CommandReply> onChange, double step = 1.0, UiText? label = null, string? id = null) => FieldNumericCore(bound, null, min, max, step, onChange ?? throw new ArgumentNullException(nameof(onChange)), label, id);

    // ---- Repeat & Inspect ---------------------------------------------------------------

    public NodeHandle Repeat<TItem>(
        CollectionRef<TItem> collection,
        Expression<Func<TItem, string>> itemKey,
        Action<UiBuilder<TContext>, ItemStateHandle<TItem>> template,
        string? id = null)
    {
        if (collection is null) throw new ArgumentNullException(nameof(collection));
        if (itemKey is null) throw new ArgumentNullException(nameof(itemKey));
        if (template is null) throw new ArgumentNullException(nameof(template));

        var (keyPath, _) = AstMemberBinder.ResolvePath(
            itemKey,
            typeof(TItem),
            topLevelDocumentMembers: collection.IsRecordSource,
            allowEmptyPath: true,
            collection.RecordMembers);

        var itemHandle = new ItemStateHandle<TItem>(collection.IsRecordSource, collection.RecordMembers);
        var templateNodes = new List<NodeSpec>();
        template(new UiBuilder<TContext>(_context, templateNodes, _repeatDepth + 1), itemHandle);

        if (templateNodes.Count == 0)
        {
            throw new InvalidOperationException("Repeat template must produce at least one node.");
        }

        NodeSpec templateRoot = templateNodes.Count == 1
            ? templateNodes[0]
            : new BoxSpec(new LayoutStyle { Direction = new DirectionColumn(), Gap = 4 }.ToBoxStyle(), new LayoutStyle().ToPaint(), new RoleGroup(), templateNodes, null);

        return AddNode(new RepeatSpec(collection.Source, keyPath, templateRoot, id));
    }

    public InspectorHandle Inspect<T>(
        StateHandle<T> state,
        Func<TContext, CommandCall<TContext>, InspectChange, CommandReply>? onChange = null,
        bool includeGetOnlyEditable = false,
        string? id = null) where T : class
    {
        if (state is null) throw new ArgumentNullException(nameof(state));
        return InspectorBuilder.InspectState(this, _context, _repeatDepth, _nodes, state, onChange, includeGetOnlyEditable, id);
    }

    public InspectorHandle Inspect<TItem>(
        ItemStateHandle<TItem> item,
        Func<TContext, CommandCall<TContext>, InspectChange, CommandReply>? onChange = null,
        bool includeGetOnlyEditable = false,
        string? id = null)
    {
        if (item is null) throw new ArgumentNullException(nameof(item));
        return InspectorBuilder.InspectItem(this, _context, _repeatDepth, _nodes, item, onChange, includeGetOnlyEditable, id);
    }

    // ---- Internal Shared Control Builders -----------------------------------------------

    internal InputHandle<T> CreateTextInput<T>(
        UiText initial,
        Func<TContext, CommandCall<TContext>, T, CommandReply>? onChange,
        UiText? placeholder,
        bool multiline,
        InputKind? inputKind,
        string? id)
    {
        if (initial is null) throw new ArgumentNullException(nameof(initial));
        var ph = (placeholder ?? (UiText)string.Empty).ToTextSource();
        var spec = MakeControlWithLiveCommand(
            "change",
            onChange,
            cmd => new TextInputSpec(multiline, inputKind ?? new InputKindText(), ph, initial.ToTextSource(), cmd, id),
            out InputHandle<T> handle);
        _nodes.Add(spec);
        return handle;
    }

    internal InputHandle<bool> CreateToggle(
        UiBool isChecked,
        Func<TContext, CommandCall<TContext>, bool, CommandReply>? onChange,
        string? id)
    {
        if (isChecked is null) throw new ArgumentNullException(nameof(isChecked));
        var spec = MakeControlWithLiveCommand(
            "change",
            onChange,
            cmd => new ToggleSpec(isChecked.ToBoolSource(), cmd, id),
            out InputHandle<bool> handle);
        _nodes.Add(spec);
        return handle;
    }

    internal InputHandle<T> CreateSlider<T>(
        UiNumber value,
        double min,
        double max,
        double step,
        Func<TContext, CommandCall<TContext>, T, CommandReply>? onCommit,
        string? id)
    {
        if (value is null) throw new ArgumentNullException(nameof(value));
        var spec = MakeControlWithLiveCommand(
            "commit",
            onCommit,
            cmd => new SliderSpec(min, max, step, value.ToNumberSource(), cmd, id),
            out InputHandle<T> handle);
        _nodes.Add(spec);
        return handle;
    }

    internal InputHandle<T> CreateSelect<T>(
        Bind value,
        IReadOnlyList<SelectOption> options,
        Func<TContext, CommandCall<TContext>, T, CommandReply>? onChange,
        string? id)
    {
        if (value is null) throw new ArgumentNullException(nameof(value));
        if (options is null) throw new ArgumentNullException(nameof(options));
        var spec = MakeControlWithLiveCommand(
            "change",
            onChange,
            cmd => new SelectSpec(new LiteralOptions(options), value, cmd, id),
            out InputHandle<T> handle);
        _nodes.Add(spec);
        return handle;
    }

    internal InputHandle<TEnum> CreateEnumSelect<TEnum>(
        BoundValue<TEnum> value,
        Func<TContext, CommandCall<TContext>, TEnum, CommandReply>? onChange,
        string? id)
        where TEnum : struct, Enum
    {
        if (value is null) throw new ArgumentNullException(nameof(value));
        var options = AuthoringLabels.EnumOptions(typeof(TEnum));
        var bind = value.ToBind(new NumberFormat(0, false, null));
        return CreateSelect(bind, options, onChange, id);
    }

    private InputHandle<string> FieldStringCore(
        BoundValue<string> bound,
        Func<TContext, CommandCall<TContext>, string, CommandReply>? onChange,
        UiText? label,
        UiText? placeholder,
        bool? multiline,
        string? id)
    {
        if (bound is null) throw new ArgumentNullException(nameof(bound));
        var isMultiline = multiline ?? bound.Member?.GetCustomAttribute<CultInspectorTextAreaAttribute>(inherit: true) is not null;
        var initial = new TextSourceBound(bound.Source, bound.Path, null);
        var ph = (placeholder ?? (UiText)string.Empty).ToTextSource();
        var controlSpec = MakeControlWithLiveCommand(
            "change",
            onChange,
            cmd => new TextInputSpec(isMultiline, new InputKindText(), ph, initial, cmd, id),
            out InputHandle<string> handle);
        AddFieldRow(label ?? AuthoringLabels.ForMember(bound.Member), controlSpec);
        return handle;
    }

    private InputHandle<string> FieldStringSelectCore(
        BoundValue<string> bound,
        IReadOnlyList<SelectOption> options,
        Func<TContext, CommandCall<TContext>, string, CommandReply>? onChange,
        UiText? label,
        string? id)
    {
        if (bound is null) throw new ArgumentNullException(nameof(bound));
        if (options is null) throw new ArgumentNullException(nameof(options));
        var controlSpec = MakeControlWithLiveCommand(
            "change",
            onChange,
            cmd => new SelectSpec(new LiteralOptions(options), bound.ToBind(), cmd, id),
            out InputHandle<string> handle);
        AddFieldRow(label ?? AuthoringLabels.ForMember(bound.Member), controlSpec);
        return handle;
    }

    private InputHandle<bool> FieldBoolCore(
        BoundValue<bool> bound,
        Func<TContext, CommandCall<TContext>, bool, CommandReply>? onChange,
        UiText? label,
        string? id)
    {
        if (bound is null) throw new ArgumentNullException(nameof(bound));
        var controlSpec = MakeControlWithLiveCommand(
            "change",
            onChange,
            cmd => new ToggleSpec(new BoolSourceBound(bound.Source, bound.Path, null), cmd, id),
            out InputHandle<bool> handle);
        AddFieldRow(label ?? AuthoringLabels.ForMember(bound.Member), controlSpec);
        return handle;
    }

    private InputHandle<TEnum> FieldEnumCore<TEnum>(
        BoundValue<TEnum> bound,
        Func<TContext, CommandCall<TContext>, TEnum, CommandReply>? onChange,
        UiText? label,
        string? id)
        where TEnum : struct, Enum
    {
        if (bound is null) throw new ArgumentNullException(nameof(bound));
        var options = AuthoringLabels.EnumOptions(typeof(TEnum));
        var bind = bound.ToBind(new NumberFormat(0, false, null));
        var controlSpec = MakeControlWithLiveCommand(
            "change",
            onChange,
            cmd => new SelectSpec(new LiteralOptions(options), bind, cmd, id),
            out InputHandle<TEnum> handle);
        AddFieldRow(label ?? AuthoringLabels.ForMember(bound.Member), controlSpec);
        return handle;
    }

    private InputHandle<TNum> FieldNumericCore<TNum>(
        BoundValue<TNum> bound,
        int? precisionOverride,
        double? min,
        double? max,
        double step,
        Func<TContext, CommandCall<TContext>, TNum, CommandReply>? onChange,
        UiText? label,
        string? id)
    {
        if (bound is null) throw new ArgumentNullException(nameof(bound));

        var rangeAttr = (!min.HasValue || !max.HasValue)
            ? bound.Member?.GetCustomAttribute<CultInspectorRangeAttribute>(inherit: true)
            : null;
        var resolvedMin = min ?? rangeAttr?.Min;
        var resolvedMax = max ?? rangeAttr?.Max;

        NodeSpec controlSpec;
        InputHandle<TNum> handle;
        if (resolvedMin.HasValue && resolvedMax.HasValue)
        {
            controlSpec = MakeControlWithLiveCommand(
                "commit",
                onChange,
                cmd => new SliderSpec(resolvedMin.Value, resolvedMax.Value, step, new NumberSourceBound(bound.Source, bound.Path, null), cmd, id),
                out handle);
        }
        else
        {
            var precision = precisionOverride ?? (AuthoringLabels.IsIntegerType(typeof(TNum)) ? 0 : 2);
            var format = new NumberFormat(precision, false, null);
            controlSpec = MakeControlWithLiveCommand(
                "change",
                onChange,
                cmd => new TextInputSpec(false, new InputKindNumber(), new TextLiteral(string.Empty), new TextSourceBound(bound.Source, bound.Path, format), cmd, id),
                out handle);
        }

        AddFieldRow(label ?? AuthoringLabels.ForMember(bound.Member), controlSpec);
        return handle;
    }

    private InputHandle<decimal> FieldDecimalCore(
        BoundValue<decimal> bound,
        Func<TContext, CommandCall<TContext>, decimal, CommandReply>? onChange,
        UiText? label,
        string? id)
    {
        if (bound is null) throw new ArgumentNullException(nameof(bound));

        // MessagePack-CSharp serializes System.Decimal as a string (StateValue::Text), so bind Initial
        // with format: null and never emit SliderNode or NumberFormat on decimal bindings.
        var controlSpec = MakeControlWithLiveCommand(
            "change",
            onChange,
            cmd => new TextInputSpec(false, new InputKindNumber(), new TextLiteral(string.Empty), new TextSourceBound(bound.Source, bound.Path, null), cmd, id),
            out InputHandle<decimal> handle);

        AddFieldRow(label ?? AuthoringLabels.ForMember(bound.Member), controlSpec);
        return handle;
    }

    internal NodeSpec MakeControlWithLiveCommand<TVal>(
        string verb,
        Func<TContext, CommandCall<TContext>, TVal, CommandReply>? onChange,
        Func<CommandSpec, NodeSpec> buildSpec,
        out InputHandle<TVal> handle)
    {
        if (onChange is null)
        {
            var draft = _context.GetOrCreateDraftCommand();
            var spec = buildSpec(draft);
            handle = new InputHandle<TVal>(spec);
            return spec;
        }

        var captures = new List<NodeSpec>(1);
        InputHandle<TVal>? capturedHandle = null;
        var liveCmd = _context.AddCommand(
            null,
            verb,
            null,
            null,
            captures,
            _repeatDepth,
            (ctx, inv, seq) =>
            {
                var call = new CommandCall<TContext>((TContext)ctx!, inv);
                return onChange((TContext)ctx!, call, call.Get(capturedHandle!)).ToResult(inv, seq);
            });

        var finalSpec = buildSpec(liveCmd);
        liveCmd.OwnerNode = finalSpec;
        captures.Add(finalSpec);
        capturedHandle = new InputHandle<TVal>(finalSpec);
        handle = capturedHandle;
        return finalSpec;
    }

    internal void AddFieldRow(UiText label, NodeSpec controlSpec)
    {
        var labelSpec = new TextSpec(label.ToTextSource(), TextToken.Body.Name, wrap: false, maxLines: null, selectable: false, explicitId: null);
        var rowStyle = new LayoutStyle { Direction = new DirectionRow(), Gap = 8, AlignItems = new ItemAlignCenter() };
        _nodes.Add(new FieldRowSpec(rowStyle.ToBoxStyle(), rowStyle.ToPaint(), new RoleGroup(), labelSpec, controlSpec, explicitRowId: null));
    }

    private NodeHandle AddInteractiveBox(
        BoxStyle style,
        Paint paint,
        Role role,
        List<NodeSpec> children,
        string? id,
        Func<TContext, CommandCall<TContext>, PointerEventPayload, CommandReply>? onPointer,
        Func<TContext, CommandCall<TContext>, WheelEventPayload, CommandReply>? onWheel)
    {
        var ptrCmd = onPointer is null ? null : AddInlinePointerCommand(onPointer);
        var wheelCmd = onWheel is null ? null : AddInlineWheelCommand(onWheel);
        var spec = new BoxSpec(style, paint, role, children, id, onPointer: ptrCmd, onWheel: wheelCmd);
        if (ptrCmd is not null) ptrCmd.OwnerNode = spec;
        if (wheelCmd is not null) wheelCmd.OwnerNode = spec;
        return AddNode(spec);
    }

    private CommandSpec AddInlinePointerCommand(Func<TContext, CommandCall<TContext>, PointerEventPayload, CommandReply> handler) =>
        _context.AddCommand(
            null,
            "pointer",
            null,
            null,
            Array.Empty<NodeSpec>(),
            _repeatDepth,
            WrapPointerHandler(handler),
            PointerEventPayload.SchemaName);

    private CommandSpec AddInlineWheelCommand(Func<TContext, CommandCall<TContext>, WheelEventPayload, CommandReply> handler) =>
        _context.AddCommand(
            null,
            "wheel",
            null,
            null,
            Array.Empty<NodeSpec>(),
            _repeatDepth,
            WrapWheelHandler(handler),
            WheelEventPayload.SchemaName);

    private CommandSpec ResolvePointerHandle(PointerCommandHandle handle)
    {
        var spec = handle.Spec ?? throw new ArgumentException("Uninitialized PointerCommandHandle.", nameof(handle));
        if (!ReferenceEquals(spec.OwnerContext, _context))
        {
            throw new InvalidOperationException("PointerCommandHandle belongs to a different ProviderSurface.");
        }

        return spec;
    }

    private CommandSpec ResolveWheelHandle(WheelCommandHandle handle)
    {
        var spec = handle.Spec ?? throw new ArgumentException("Uninitialized WheelCommandHandle.", nameof(handle));
        if (!ReferenceEquals(spec.OwnerContext, _context))
        {
            throw new InvalidOperationException("WheelCommandHandle belongs to a different ProviderSurface.");
        }

        return spec;
    }

    private Func<object?, CommandInvocation, int, CommandResult> WrapHandler(Func<TContext, CommandCall<TContext>, CommandReply> handler) =>
        (ctx, inv, seq) =>
        {
            var typedCtx = (TContext)ctx!;
            var call = new CommandCall<TContext>(typedCtx, inv);
            return handler(typedCtx, call).ToResult(inv, seq);
        };

    private Func<object?, CommandInvocation, int, CommandResult> WrapPointerHandler(
        Func<TContext, CommandCall<TContext>, PointerEventPayload, CommandReply> handler)
    {
        var wire = _context.Wire;
        return (ctx, inv, seq) =>
        {
            var payload = wire.DecodePointerEvent(inv.Payload);
            var typedCtx = (TContext)ctx!;
            var call = new CommandCall<TContext>(typedCtx, inv);
            return handler(typedCtx, call, payload).ToResult(inv, seq);
        };
    }

    private Func<object?, CommandInvocation, int, CommandResult> WrapWheelHandler(
        Func<TContext, CommandCall<TContext>, WheelEventPayload, CommandReply> handler)
    {
        var wire = _context.Wire;
        return (ctx, inv, seq) =>
        {
            var payload = wire.DecodeWheelEvent(inv.Payload);
            var typedCtx = (TContext)ctx!;
            var call = new CommandCall<TContext>(typedCtx, inv);
            return handler(typedCtx, call, payload).ToResult(inv, seq);
        };
    }

    private static List<NodeSpec> TextContent(UiText label)
    {
        if (label is null) throw new ArgumentNullException(nameof(label));
        return new List<NodeSpec>
        {
            new TextSpec(label.ToTextSource(), TextToken.Text.Name, wrap: false, maxLines: null, selectable: false, explicitId: null),
        };
    }

    private static IReadOnlyList<NodeSpec> ExtractCaptureSpecs(IReadOnlyList<NodeHandle>? captures)
    {
        if (captures is null || captures.Count == 0) return Array.Empty<NodeSpec>();
        var list = new NodeSpec[captures.Count];
        for (var i = 0; i < captures.Count; i++)
        {
            list[i] = (captures[i] ?? throw new ArgumentException("Captures cannot contain null handles.", nameof(captures))).Spec;
        }

        return list;
    }

    private static ArgValue TextSourceToArg(TextSource source) =>
        source switch
        {
            TextLiteral lit => new TextArg(lit.Value),
            TextSourceBound bound => new ArgValueBind(bound.Source, bound.Member, bound.Format),
            _ => throw new InvalidOperationException("Unsupported TextSource for composition argument."),
        };
}


/// <summary>Zero-context UI builder delegating directly to <see cref="UiBuilder{Unit}"/>.</summary>
public sealed class UiBuilder
{
    private readonly UiBuilder<Unit> _inner;

    internal UiBuilder(UiBuilder<Unit> inner)
    {
        _inner = inner ?? throw new ArgumentNullException(nameof(inner));
    }

    public StateHandle<T> State<T>(string key, string? providerId = null) where T : class => _inner.State<T>(key, providerId);
    public CollectionRef<TItem> Records<TItem>(string keyPrefix = "", string? providerId = null) where TItem : class => _inner.Records<TItem>(keyPrefix, providerId);

    public CommandHandle Command(string id, Func<CommandCall, CommandReply> handler, string? confirm = null, params NodeHandle[] captures)
    {
        if (handler is null) throw new ArgumentNullException(nameof(handler));
        return _inner.Command(id, (_, call) => handler(call), confirm, captures);
    }

    public CommandHandle Command(Func<CommandCall, CommandReply> handler, string? id = null, string? confirm = null, params NodeHandle[] captures)
    {
        if (handler is null) throw new ArgumentNullException(nameof(handler));
        return _inner.Command((_, call) => handler(call), id, confirm, captures);
    }

    public CommandHandle Shortcut(
        ShortcutKey key,
        Func<CommandCall, CommandReply> handler,
        bool shift = false,
        bool ctrl = false,
        bool alt = false,
        bool meta = false,
        bool allowRepeat = false,
        string? confirm = null,
        string? commandId = null)
    {
        if (handler is null) throw new ArgumentNullException(nameof(handler));
        return _inner.Shortcut(key, (_, call) => handler(call), shift, ctrl, alt, meta, allowRepeat, confirm, commandId);
    }

    public PointerCommandHandle OnPointer(Func<CommandCall, PointerEventPayload, CommandReply> handler, string? commandId = null)
    {
        if (handler is null) throw new ArgumentNullException(nameof(handler));
        return _inner.OnPointer((_, call, ev) => handler(call, ev), commandId);
    }

    public WheelCommandHandle OnWheel(Func<CommandCall, WheelEventPayload, CommandReply> handler, string? commandId = null)
    {
        if (handler is null) throw new ArgumentNullException(nameof(handler));
        return _inner.OnWheel((_, call, ev) => handler(call, ev), commandId);
    }

    public NodeHandle Column(
        Action<UiBuilder> build,
        LayoutStyle? style = null,
        string? id = null,
        Func<CommandCall, PointerEventPayload, CommandReply>? onPointer = null,
        Func<CommandCall, WheelEventPayload, CommandReply>? onWheel = null) =>
        _inner.Column(Wrap(build), style, id, WrapPointer(onPointer), WrapWheel(onWheel));

    public NodeHandle Column(Action<UiBuilder> build, PointerCommandHandle onPointer, WheelCommandHandle? onWheel = null, LayoutStyle? style = null, string? id = null) =>
        _inner.Column(Wrap(build), onPointer, onWheel, style, id);

    public NodeHandle Column(Action<UiBuilder> build, WheelCommandHandle onWheel, LayoutStyle? style = null, string? id = null) =>
        _inner.Column(Wrap(build), onWheel, style, id);

    public NodeHandle Row(
        Action<UiBuilder> build,
        LayoutStyle? style = null,
        string? id = null,
        Func<CommandCall, PointerEventPayload, CommandReply>? onPointer = null,
        Func<CommandCall, WheelEventPayload, CommandReply>? onWheel = null) =>
        _inner.Row(Wrap(build), style, id, WrapPointer(onPointer), WrapWheel(onWheel));

    public NodeHandle Row(Action<UiBuilder> build, PointerCommandHandle onPointer, WheelCommandHandle? onWheel = null, LayoutStyle? style = null, string? id = null) =>
        _inner.Row(Wrap(build), onPointer, onWheel, style, id);

    public NodeHandle Row(Action<UiBuilder> build, WheelCommandHandle onWheel, LayoutStyle? style = null, string? id = null) =>
        _inner.Row(Wrap(build), onWheel, style, id);

    public NodeHandle Grid(IReadOnlyList<Dimension> columns, Action<UiBuilder> build, IReadOnlyList<Dimension>? rows = null, LayoutStyle? style = null, string? id = null) =>
        _inner.Grid(columns, Wrap(build), rows, style, id);

    public NodeHandle Bento(double minColPx, double rowHeightPx, double gapPx, Action<UiBuilder> build, LayoutStyle? style = null, string? id = null) =>
        _inner.Bento(minColPx, rowHeightPx, gapPx, Wrap(build), style, id);

    public NodeHandle Box(
        Action<UiBuilder> build,
        LayoutStyle? style = null,
        string? id = null,
        Func<CommandCall, PointerEventPayload, CommandReply>? onPointer = null,
        Func<CommandCall, WheelEventPayload, CommandReply>? onWheel = null) =>
        _inner.Box(Wrap(build), style, id, WrapPointer(onPointer), WrapWheel(onWheel));

    public NodeHandle Box(Action<UiBuilder> build, PointerCommandHandle onPointer, WheelCommandHandle? onWheel = null, LayoutStyle? style = null, string? id = null) =>
        _inner.Box(Wrap(build), onPointer, onWheel, style, id);

    public NodeHandle Box(Action<UiBuilder> build, WheelCommandHandle onWheel, LayoutStyle? style = null, string? id = null) =>
        _inner.Box(Wrap(build), onWheel, style, id);

    public NodeHandle Card(Action<UiBuilder> build, LayoutStyle? style = null, string? id = null) =>
        _inner.Card(Wrap(build), style, id);

    public NodeHandle Section(UiText title, Action<UiBuilder> build, LayoutStyle? style = null, string? id = null) =>
        _inner.Section(title, Wrap(build), style, id);

    public NodeHandle Modal(Action<UiBuilder> build, Func<CommandCall, CommandReply> onDismiss, Anchor? anchor = null, string? id = null)
    {
        if (onDismiss is null) throw new ArgumentNullException(nameof(onDismiss));
        return _inner.Modal(Wrap(build), (_, call) => onDismiss(call), anchor, id);
    }

    public NodeHandle Overlay(Action<UiBuilder> build, Func<CommandCall, CommandReply> onDismiss, Anchor? anchor = null, bool modal = false, string? id = null)
    {
        if (onDismiss is null) throw new ArgumentNullException(nameof(onDismiss));
        return _inner.Overlay(Wrap(build), (_, call) => onDismiss(call), anchor, modal, id);
    }

    public NodeHandle Overlay(Action<UiBuilder> build, NodeHandle anchorNode, Func<CommandCall, CommandReply> onDismiss, bool modal = false, string? id = null)
    {
        if (onDismiss is null) throw new ArgumentNullException(nameof(onDismiss));
        return _inner.Overlay(Wrap(build), anchorNode, (_, call) => onDismiss(call), modal, id);
    }

    public NodeHandle Spacer(Dimension? size = null, double grow = 1.0, string? id = null) =>
        _inner.Spacer(size, grow, id);

    public NodeHandle Text(UiText content, TextToken? style = null, bool wrap = true, int? maxLines = null, bool selectable = false, string? id = null) =>
        _inner.Text(content, style, wrap, maxLines, selectable, id);

    public NodeHandle TextRich(
        UiText content,
        TextToken? style = null,
        bool wrap = true,
        int? maxLines = null,
        bool selectable = false,
        IReadOnlyList<FontAxis>? axes = null,
        IReadOnlyList<FontFeature>? features = null,
        int? palette = null,
        string? id = null) =>
        _inner.TextRich(content, style, wrap, maxLines, selectable, axes, features, palette, id);

    public NodeHandle Path(
        double width,
        double height,
        IReadOnlyList<PathOp> ops,
        long? cacheKey = null,
        FillPaint? fill = null,
        StrokeStyle? stroke = null,
        DropShadow? shadow = null,
        string? id = null,
        Func<CommandCall, PointerEventPayload, CommandReply>? onPointer = null,
        Func<CommandCall, WheelEventPayload, CommandReply>? onWheel = null) =>
        _inner.Path(width, height, ops, cacheKey, fill, stroke, shadow, id, WrapPointer(onPointer), WrapWheel(onWheel));

    public NodeHandle Path(
        double width,
        double height,
        IReadOnlyList<PathOp> ops,
        PointerCommandHandle onPointer,
        WheelCommandHandle? onWheel = null,
        long? cacheKey = null,
        FillPaint? fill = null,
        StrokeStyle? stroke = null,
        DropShadow? shadow = null,
        string? id = null) =>
        _inner.Path(width, height, ops, onPointer, onWheel, cacheKey, fill, stroke, shadow, id);

    public NodeHandle Path(
        double width,
        double height,
        IReadOnlyList<PathOp> ops,
        WheelCommandHandle onWheel,
        long? cacheKey = null,
        FillPaint? fill = null,
        StrokeStyle? stroke = null,
        DropShadow? shadow = null,
        string? id = null) =>
        _inner.Path(width, height, ops, onWheel, cacheKey, fill, stroke, shadow, id);

    public NodeHandle Readout(UiText label, UiText value, TextToken? labelStyle = null, TextToken? valueStyle = null, string? id = null) =>
        _inner.Readout(label, value, labelStyle, valueStyle, id);

    public NodeHandle Image(string catalog, string asset, UiText? alt = null, ImageFit? fit = null, string? id = null) =>
        _inner.Image(catalog, asset, alt, fit, id);

    public NodeHandle Plot(
        UiSeries series,
        PlotMark? mark = null,
        double? xMin = null,
        double? xMax = null,
        double? yMin = null,
        double? yMax = null,
        string? id = null,
        Dimension? width = null,
        Dimension? height = null,
        Func<CommandCall, PointerEventPayload, CommandReply>? onPointer = null,
        Func<CommandCall, WheelEventPayload, CommandReply>? onWheel = null) =>
        _inner.Plot(series, mark, xMin, xMax, yMin, yMax, id, width, height, WrapPointer(onPointer), WrapWheel(onWheel));

    public NodeHandle Plot(
        UiSeries series,
        PointerCommandHandle onPointer,
        WheelCommandHandle? onWheel = null,
        PlotMark? mark = null,
        double? xMin = null,
        double? xMax = null,
        double? yMin = null,
        double? yMax = null,
        string? id = null,
        Dimension? width = null,
        Dimension? height = null) =>
        _inner.Plot(series, onPointer, onWheel, mark, xMin, xMax, yMin, yMax, id, width, height);

    public NodeHandle Plot(
        UiSeries series,
        WheelCommandHandle onWheel,
        PlotMark? mark = null,
        double? xMin = null,
        double? xMax = null,
        double? yMin = null,
        double? yMax = null,
        string? id = null,
        Dimension? width = null,
        Dimension? height = null) =>
        _inner.Plot(series, onWheel, mark, xMin, xMax, yMin, yMax, id, width, height);

    public NodeHandle Embed(string slotKind, string slotId, double width, double height, string? id = null) =>
        _inner.Embed(slotKind, slotId, width, height, id);

    public NodeHandle Use(CompositionRef composition, IReadOnlyList<Arg>? args = null, string? id = null) =>
        _inner.Use(composition, args, id);

    public NodeHandle StdStat(UiText label, BoundValue<string> value, string? id = null) =>
        _inner.StdStat(label, value, id);

    public NodeHandle StdStat(UiText label, FormattedValue value, string? id = null) =>
        _inner.StdStat(label, value, id);

    public NodeHandle StdCard(UiText title, Action<UiBuilder> body, string? id = null) =>
        _inner.StdCard(title, Wrap(body), id);

    public NodeHandle Button(UiText label, Func<CommandCall, CommandReply> onActivate, UiBool? enabled = null, string? confirm = null, string? id = null, IReadOnlyList<NodeHandle>? captures = null, UiBool? active = null)
    {
        if (onActivate is null) throw new ArgumentNullException(nameof(onActivate));
        return _inner.Button(label, (_, call) => onActivate(call), enabled, confirm, id, captures, active);
    }

    public NodeHandle Button<T1>(UiText label, InputHandle<T1> capture1, Func<CommandCall, T1, CommandReply> onActivate, UiBool? enabled = null, string? confirm = null, string? id = null, UiBool? active = null)
    {
        if (onActivate is null) throw new ArgumentNullException(nameof(onActivate));
        return _inner.Button(label, capture1, (_, call, v1) => onActivate(call, v1), enabled, confirm, id, active);
    }

    public NodeHandle Button<T1, T2>(UiText label, InputHandle<T1> capture1, InputHandle<T2> capture2, Func<CommandCall, T1, T2, CommandReply> onActivate, UiBool? enabled = null, string? confirm = null, string? id = null, UiBool? active = null)
    {
        if (onActivate is null) throw new ArgumentNullException(nameof(onActivate));
        return _inner.Button(label, capture1, capture2, (_, call, v1, v2) => onActivate(call, v1, v2), enabled, confirm, id, active);
    }

    public NodeHandle Button<T1, T2, T3>(UiText label, InputHandle<T1> capture1, InputHandle<T2> capture2, InputHandle<T3> capture3, Func<CommandCall, T1, T2, T3, CommandReply> onActivate, UiBool? enabled = null, string? confirm = null, string? id = null, UiBool? active = null)
    {
        if (onActivate is null) throw new ArgumentNullException(nameof(onActivate));
        return _inner.Button(label, capture1, capture2, capture3, (_, call, v1, v2, v3) => onActivate(call, v1, v2, v3), enabled, confirm, id, active);
    }

    public NodeHandle Button<T1, T2, T3, T4>(UiText label, InputHandle<T1> capture1, InputHandle<T2> capture2, InputHandle<T3> capture3, InputHandle<T4> capture4, Func<CommandCall, T1, T2, T3, T4, CommandReply> onActivate, UiBool? enabled = null, string? confirm = null, string? id = null, UiBool? active = null)
    {
        if (onActivate is null) throw new ArgumentNullException(nameof(onActivate));
        return _inner.Button(label, capture1, capture2, capture3, capture4, (_, call, v1, v2, v3, v4) => onActivate(call, v1, v2, v3, v4), enabled, confirm, id, active);
    }

    public NodeHandle Button(Action<UiBuilder> content, Func<CommandCall, CommandReply> onActivate, UiBool? enabled = null, string? confirm = null, string? id = null, IReadOnlyList<NodeHandle>? captures = null, UiBool? active = null)
    {
        if (onActivate is null) throw new ArgumentNullException(nameof(onActivate));
        return _inner.Button(Wrap(content), (_, call) => onActivate(call), enabled, confirm, id, captures, active);
    }

    public NodeHandle Button(UiText label, CommandHandle command, UiBool? enabled = null, string? id = null, UiBool? active = null) =>
        _inner.Button(label, command, enabled, id, active);

    public InputHandle<string> TextInput(UiText initial, out InputHandle<string> handle, UiText? placeholder = null, bool multiline = false, InputKind? inputKind = null, string? id = null) =>
        _inner.TextInput(initial, out handle, placeholder, multiline, inputKind, id);

    public InputHandle<string> TextInput(UiText initial, Func<CommandCall, string, CommandReply> onChange, UiText? placeholder = null, bool multiline = false, InputKind? inputKind = null, string? id = null)
    {
        if (onChange is null) throw new ArgumentNullException(nameof(onChange));
        return _inner.TextInput(initial, (_, call, v) => onChange(call, v), placeholder, multiline, inputKind, id);
    }

    public InputHandle<bool> Toggle(UiBool isChecked, out InputHandle<bool> handle, string? id = null) =>
        _inner.Toggle(isChecked, out handle, id);

    public InputHandle<bool> Toggle(UiBool isChecked, Func<CommandCall, bool, CommandReply> onChange, string? id = null)
    {
        if (onChange is null) throw new ArgumentNullException(nameof(onChange));
        return _inner.Toggle(isChecked, (_, call, v) => onChange(call, v), id);
    }

    public InputHandle<double> Slider(UiNumber value, double min, double max, out InputHandle<double> handle, double step = 1.0, string? id = null) =>
        _inner.Slider(value, min, max, out handle, step, id);

    public InputHandle<double> Slider(UiNumber value, double min, double max, Func<CommandCall, double, CommandReply> onCommit, double step = 1.0, string? id = null)
    {
        if (onCommit is null) throw new ArgumentNullException(nameof(onCommit));
        return _inner.Slider(value, min, max, (_, call, v) => onCommit(call, v), step, id);
    }

    public InputHandle<string> Select(BoundValue<string> value, IReadOnlyList<SelectOption> options, out InputHandle<string> handle, string? id = null) =>
        _inner.Select(value, options, out handle, id);

    public InputHandle<string> Select(BoundValue<string> value, IReadOnlyList<SelectOption> options, Func<CommandCall, string, CommandReply> onChange, string? id = null)
    {
        if (onChange is null) throw new ArgumentNullException(nameof(onChange));
        return _inner.Select(value, options, (_, call, v) => onChange(call, v), id);
    }

    public InputHandle<TEnum> Select<TEnum>(BoundValue<TEnum> value, out InputHandle<TEnum> handle, string? id = null) where TEnum : struct, Enum =>
        _inner.Select(value, out handle, id);

    public InputHandle<TEnum> Select<TEnum>(BoundValue<TEnum> value, Func<CommandCall, TEnum, CommandReply> onChange, string? id = null) where TEnum : struct, Enum
    {
        if (onChange is null) throw new ArgumentNullException(nameof(onChange));
        return _inner.Select(value, (_, call, v) => onChange(call, v), id);
    }

    public InputHandle<string> Field(BoundValue<string> bound, out InputHandle<string> handle, UiText? label = null, UiText? placeholder = null, bool? multiline = null, string? id = null) =>
        _inner.Field(bound, out handle, label, placeholder, multiline, id);

    public InputHandle<string> Field(BoundValue<string> bound, Func<CommandCall, string, CommandReply> onChange, UiText? label = null, UiText? placeholder = null, bool? multiline = null, string? id = null) =>
        _inner.Field(bound, (_, call, v) => onChange(call, v), label, placeholder, multiline, id);

    public InputHandle<string> Field(BoundValue<string> bound, IReadOnlyList<SelectOption> options, out InputHandle<string> handle, UiText? label = null, string? id = null) =>
        _inner.Field(bound, options, out handle, label, id);

    public InputHandle<string> Field(BoundValue<string> bound, IReadOnlyList<SelectOption> options, Func<CommandCall, string, CommandReply> onChange, UiText? label = null, string? id = null) =>
        _inner.Field(bound, options, (_, call, v) => onChange(call, v), label, id);

    public InputHandle<string> Field(BoundValue<string> bound, IEnumerable<string> options, out InputHandle<string> handle, UiText? label = null, string? id = null) =>
        _inner.Field(bound, options, out handle, label, id);

    public InputHandle<string> Field(BoundValue<string> bound, IEnumerable<string> options, Func<CommandCall, string, CommandReply> onChange, UiText? label = null, string? id = null) =>
        _inner.Field(bound, options, (_, call, v) => onChange(call, v), label, id);

    public InputHandle<bool> Field(BoundValue<bool> bound, out InputHandle<bool> handle, UiText? label = null, string? id = null) =>
        _inner.Field(bound, out handle, label, id);

    public InputHandle<bool> Field(BoundValue<bool> bound, Func<CommandCall, bool, CommandReply> onChange, UiText? label = null, string? id = null) =>
        _inner.Field(bound, (_, call, v) => onChange(call, v), label, id);

    public InputHandle<TEnum> Field<TEnum>(BoundValue<TEnum> bound, out InputHandle<TEnum> handle, UiText? label = null, string? id = null) where TEnum : struct, Enum =>
        _inner.Field(bound, out handle, label, id);

    public InputHandle<TEnum> Field<TEnum>(BoundValue<TEnum> bound, Func<CommandCall, TEnum, CommandReply> onChange, UiText? label = null, string? id = null) where TEnum : struct, Enum =>
        _inner.Field(bound, (_, call, v) => onChange(call, v), label, id);

    public InputHandle<int> Field(BoundValue<int> bound, out InputHandle<int> handle, UiText? label = null, string? id = null) => _inner.Field(bound, out handle, label, id);
    public InputHandle<int> Field(BoundValue<int> bound, Func<CommandCall, int, CommandReply> onChange, UiText? label = null, string? id = null) => _inner.Field(bound, (_, call, v) => onChange(call, v), label, id);
    public InputHandle<int> Field(BoundValue<int> bound, double min, double max, out InputHandle<int> handle, double step = 1.0, UiText? label = null, string? id = null) => _inner.Field(bound, min, max, out handle, step, label, id);
    public InputHandle<int> Field(BoundValue<int> bound, double min, double max, Func<CommandCall, int, CommandReply> onChange, double step = 1.0, UiText? label = null, string? id = null) => _inner.Field(bound, min, max, (_, call, v) => onChange(call, v), step, label, id);

    public InputHandle<long> Field(BoundValue<long> bound, out InputHandle<long> handle, UiText? label = null, string? id = null) => _inner.Field(bound, out handle, label, id);
    public InputHandle<long> Field(BoundValue<long> bound, Func<CommandCall, long, CommandReply> onChange, UiText? label = null, string? id = null) => _inner.Field(bound, (_, call, v) => onChange(call, v), label, id);
    public InputHandle<long> Field(BoundValue<long> bound, double min, double max, out InputHandle<long> handle, double step = 1.0, UiText? label = null, string? id = null) => _inner.Field(bound, min, max, out handle, step, label, id);
    public InputHandle<long> Field(BoundValue<long> bound, double min, double max, Func<CommandCall, long, CommandReply> onChange, double step = 1.0, UiText? label = null, string? id = null) => _inner.Field(bound, min, max, (_, call, v) => onChange(call, v), step, label, id);

    public InputHandle<float> Field(BoundValue<float> bound, out InputHandle<float> handle, UiText? label = null, string? id = null) => _inner.Field(bound, out handle, label, id);
    public InputHandle<float> Field(BoundValue<float> bound, Func<CommandCall, float, CommandReply> onChange, UiText? label = null, string? id = null) => _inner.Field(bound, (_, call, v) => onChange(call, v), label, id);
    public InputHandle<float> Field(BoundValue<float> bound, double min, double max, out InputHandle<float> handle, double step = 0.01, UiText? label = null, string? id = null) => _inner.Field(bound, min, max, out handle, step, label, id);
    public InputHandle<float> Field(BoundValue<float> bound, double min, double max, Func<CommandCall, float, CommandReply> onChange, double step = 0.01, UiText? label = null, string? id = null) => _inner.Field(bound, min, max, (_, call, v) => onChange(call, v), step, label, id);

    public InputHandle<double> Field(BoundValue<double> bound, out InputHandle<double> handle, UiText? label = null, string? id = null) => _inner.Field(bound, out handle, label, id);
    public InputHandle<double> Field(BoundValue<double> bound, Func<CommandCall, double, CommandReply> onChange, UiText? label = null, string? id = null) => _inner.Field(bound, (_, call, v) => onChange(call, v), label, id);
    public InputHandle<double> Field(BoundValue<double> bound, double min, double max, out InputHandle<double> handle, double step = 0.01, UiText? label = null, string? id = null) => _inner.Field(bound, min, max, out handle, step, label, id);
    public InputHandle<double> Field(BoundValue<double> bound, double min, double max, Func<CommandCall, double, CommandReply> onChange, double step = 0.01, UiText? label = null, string? id = null) => _inner.Field(bound, min, max, (_, call, v) => onChange(call, v), step, label, id);

    public InputHandle<short> Field(BoundValue<short> bound, out InputHandle<short> handle, UiText? label = null, string? id = null) => _inner.Field(bound, out handle, label, id);
    public InputHandle<short> Field(BoundValue<short> bound, Func<CommandCall, short, CommandReply> onChange, UiText? label = null, string? id = null) => _inner.Field(bound, (_, call, v) => onChange(call, v), label, id);
    public InputHandle<short> Field(BoundValue<short> bound, double min, double max, out InputHandle<short> handle, double step = 1.0, UiText? label = null, string? id = null) => _inner.Field(bound, min, max, out handle, step, label, id);
    public InputHandle<short> Field(BoundValue<short> bound, double min, double max, Func<CommandCall, short, CommandReply> onChange, double step = 1.0, UiText? label = null, string? id = null) => _inner.Field(bound, min, max, (_, call, v) => onChange(call, v), step, label, id);

    public InputHandle<byte> Field(BoundValue<byte> bound, out InputHandle<byte> handle, UiText? label = null, string? id = null) => _inner.Field(bound, out handle, label, id);
    public InputHandle<byte> Field(BoundValue<byte> bound, Func<CommandCall, byte, CommandReply> onChange, UiText? label = null, string? id = null) => _inner.Field(bound, (_, call, v) => onChange(call, v), label, id);
    public InputHandle<byte> Field(BoundValue<byte> bound, double min, double max, out InputHandle<byte> handle, double step = 1.0, UiText? label = null, string? id = null) => _inner.Field(bound, min, max, out handle, step, label, id);
    public InputHandle<byte> Field(BoundValue<byte> bound, double min, double max, Func<CommandCall, byte, CommandReply> onChange, double step = 1.0, UiText? label = null, string? id = null) => _inner.Field(bound, min, max, (_, call, v) => onChange(call, v), step, label, id);

    public InputHandle<decimal> Field(BoundValue<decimal> bound, out InputHandle<decimal> handle, UiText? label = null, string? id = null) => _inner.Field(bound, out handle, label, id);
    public InputHandle<decimal> Field(BoundValue<decimal> bound, Func<CommandCall, decimal, CommandReply> onChange, UiText? label = null, string? id = null)
    {
        if (onChange is null) throw new ArgumentNullException(nameof(onChange));
        return _inner.Field(bound, (_, call, v) => onChange(call, v), label, id);
    }

    public InputHandle<sbyte> Field(BoundValue<sbyte> bound, out InputHandle<sbyte> handle, UiText? label = null, string? id = null) => _inner.Field(bound, out handle, label, id);
    public InputHandle<sbyte> Field(BoundValue<sbyte> bound, Func<CommandCall, sbyte, CommandReply> onChange, UiText? label = null, string? id = null) => _inner.Field(bound, (_, call, v) => onChange(call, v), label, id);
    public InputHandle<sbyte> Field(BoundValue<sbyte> bound, double min, double max, out InputHandle<sbyte> handle, double step = 1.0, UiText? label = null, string? id = null) => _inner.Field(bound, min, max, out handle, step, label, id);
    public InputHandle<sbyte> Field(BoundValue<sbyte> bound, double min, double max, Func<CommandCall, sbyte, CommandReply> onChange, double step = 1.0, UiText? label = null, string? id = null) => _inner.Field(bound, min, max, (_, call, v) => onChange(call, v), step, label, id);

    public InputHandle<ushort> Field(BoundValue<ushort> bound, out InputHandle<ushort> handle, UiText? label = null, string? id = null) => _inner.Field(bound, out handle, label, id);
    public InputHandle<ushort> Field(BoundValue<ushort> bound, Func<CommandCall, ushort, CommandReply> onChange, UiText? label = null, string? id = null) => _inner.Field(bound, (_, call, v) => onChange(call, v), label, id);
    public InputHandle<ushort> Field(BoundValue<ushort> bound, double min, double max, out InputHandle<ushort> handle, double step = 1.0, UiText? label = null, string? id = null) => _inner.Field(bound, min, max, out handle, step, label, id);
    public InputHandle<ushort> Field(BoundValue<ushort> bound, double min, double max, Func<CommandCall, ushort, CommandReply> onChange, double step = 1.0, UiText? label = null, string? id = null) => _inner.Field(bound, min, max, (_, call, v) => onChange(call, v), step, label, id);

    public InputHandle<uint> Field(BoundValue<uint> bound, out InputHandle<uint> handle, UiText? label = null, string? id = null) => _inner.Field(bound, out handle, label, id);
    public InputHandle<uint> Field(BoundValue<uint> bound, Func<CommandCall, uint, CommandReply> onChange, UiText? label = null, string? id = null) => _inner.Field(bound, (_, call, v) => onChange(call, v), label, id);
    public InputHandle<uint> Field(BoundValue<uint> bound, double min, double max, out InputHandle<uint> handle, double step = 1.0, UiText? label = null, string? id = null) => _inner.Field(bound, min, max, out handle, step, label, id);
    public InputHandle<uint> Field(BoundValue<uint> bound, double min, double max, Func<CommandCall, uint, CommandReply> onChange, double step = 1.0, UiText? label = null, string? id = null) => _inner.Field(bound, min, max, (_, call, v) => onChange(call, v), step, label, id);

    public InputHandle<ulong> Field(BoundValue<ulong> bound, out InputHandle<ulong> handle, UiText? label = null, string? id = null) => _inner.Field(bound, out handle, label, id);
    public InputHandle<ulong> Field(BoundValue<ulong> bound, Func<CommandCall, ulong, CommandReply> onChange, UiText? label = null, string? id = null) => _inner.Field(bound, (_, call, v) => onChange(call, v), label, id);
    public InputHandle<ulong> Field(BoundValue<ulong> bound, double min, double max, out InputHandle<ulong> handle, double step = 1.0, UiText? label = null, string? id = null) => _inner.Field(bound, min, max, out handle, step, label, id);
    public InputHandle<ulong> Field(BoundValue<ulong> bound, double min, double max, Func<CommandCall, ulong, CommandReply> onChange, double step = 1.0, UiText? label = null, string? id = null) => _inner.Field(bound, min, max, (_, call, v) => onChange(call, v), step, label, id);

    public NodeHandle Repeat<TItem>(
        CollectionRef<TItem> collection,
        Expression<Func<TItem, string>> itemKey,
        Action<UiBuilder, ItemStateHandle<TItem>> template,
        string? id = null)
    {
        if (template is null) throw new ArgumentNullException(nameof(template));
        return _inner.Repeat(collection, itemKey, (inner, item) => template(new UiBuilder(inner), item), id);
    }

    public InspectorHandle Inspect<T>(
        StateHandle<T> state,
        Func<CommandCall, InspectChange, CommandReply>? onChange = null,
        bool includeGetOnlyEditable = false,
        string? id = null) where T : class =>
        _inner.Inspect(state, onChange is null ? null : (_, call, change) => onChange(call, change), includeGetOnlyEditable, id);

    public InspectorHandle Inspect<TItem>(
        ItemStateHandle<TItem> item,
        Func<CommandCall, InspectChange, CommandReply>? onChange = null,
        bool includeGetOnlyEditable = false,
        string? id = null) =>
        _inner.Inspect(item, onChange is null ? null : (_, call, change) => onChange(call, change), includeGetOnlyEditable, id);

    private static Action<UiBuilder<Unit>> Wrap(Action<UiBuilder> build)
    {
        if (build is null) throw new ArgumentNullException(nameof(build));
        return inner => build(new UiBuilder(inner));
    }

    private static Func<Unit, CommandCall<Unit>, PointerEventPayload, CommandReply>? WrapPointer(
        Func<CommandCall, PointerEventPayload, CommandReply>? handler) =>
        handler is null ? null : (_, call, ev) => handler(call, ev);

    private static Func<Unit, CommandCall<Unit>, WheelEventPayload, CommandReply>? WrapWheel(
        Func<CommandCall, WheelEventPayload, CommandReply>? handler) =>
        handler is null ? null : (_, call, ev) => handler(call, ev);
}
