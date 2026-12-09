using System;
using System.Collections.Generic;
using GameCult.Caching;

namespace GameCult.Thing.Contract.Authoring;

/// <summary>Represents a single member edit emitted by an <c>Inspect</c> live <c>onChange</c> handler.</summary>
public sealed class InspectChange
{
    internal InspectChange(MemberPath path, string memberName, Type valueType, InputValue rawValue, object? value)
    {
        Path = path;
        MemberName = memberName;
        ValueType = valueType;
        RawValue = rawValue;
        Value = value;
    }

    public MemberPath Path { get; }
    public string MemberName { get; }
    public Type ValueType { get; }
    public InputValue RawValue { get; }
    public object? Value { get; }

    public TVal Get<TVal>() => InputValueUnpacker.Unpack<TVal>(RawValue, MemberName);
}

internal static class InspectorBuilder
{
    internal static InspectorHandle InspectState<TContext, T>(
        UiBuilder<TContext> ui,
        SurfaceBuildContext context,
        int repeatDepth,
        List<NodeSpec> parentNodes,
        StateHandle<T> state,
        Func<TContext, CommandCall<TContext>, InspectChange, CommandReply>? onChange,
        bool includeGetOnlyEditable,
        string? id)
        where T : class
    {
        ui.Wire.Register<T>();
        var model = ui.Wire.CreateInspectorModel();
        return BuildInspector(
            context,
            repeatDepth,
            parentNodes,
            model,
            typeof(T),
            state.Source,
            topLevelUsesNames: true,
            onChange,
            includeGetOnlyEditable,
            id);
    }

    internal static InspectorHandle InspectItem<TContext, TItem>(
        UiBuilder<TContext> ui,
        SurfaceBuildContext context,
        int repeatDepth,
        List<NodeSpec> parentNodes,
        ItemStateHandle<TItem> item,
        Func<TContext, CommandCall<TContext>, InspectChange, CommandReply>? onChange,
        bool includeGetOnlyEditable,
        string? id)
    {
        if (item.IsRecordSource)
        {
            ui.Wire.Register(typeof(TItem));
        }

        var model = ui.Wire.CreateInspectorModel();
        return BuildInspector(
            context,
            repeatDepth,
            parentNodes,
            model,
            typeof(TItem),
            item.Source,
            topLevelUsesNames: item.IsRecordSource,
            onChange,
            includeGetOnlyEditable,
            id);
    }

    private static InspectorHandle BuildInspector<TContext>(
        SurfaceBuildContext context,
        int repeatDepth,
        List<NodeSpec> parentNodes,
        CultInspectorModel model,
        Type rootType,
        StateSource source,
        bool topLevelUsesNames,
        Func<TContext, CommandCall<TContext>, InspectChange, CommandReply>? onChange,
        bool includeGetOnlyEditable,
        string? id)
    {
        var children = new List<NodeSpec>();
        var memberHandles = new Dictionary<string, NodeHandle>(StringComparer.Ordinal);
        var visited = new HashSet<Type> { rootType };
        var rootShape = model.ShapeOf(rootType);

        if (rootShape.Kind == CultInspectorValueKind.Nested)
        {
            EmitMembers(
                context,
                repeatDepth,
                model,
                rootShape.Members,
                source,
                Array.Empty<MemberStep>(),
                topLevelUsesNames,
                depth: 0,
                onChange,
                includeGetOnlyEditable,
                visited,
                children,
                memberHandles);
        }
        else
        {
            var emptyPath = new MemberPath(Array.Empty<MemberStep>());
            var fallbackLabel = AuthoringLabels.SplitCamelCase(rootType.Name);
            EmitValue(
                context,
                repeatDepth,
                model,
                rootShape,
                fallbackLabel,
                rootType.Name,
                model.MetadataOf(null),
                isReadOnly: true,
                source,
                emptyPath,
                onChange,
                includeGetOnlyEditable,
                visited,
                children,
                memberHandles);
        }

        var containerStyle = new LayoutStyle { Direction = new DirectionColumn(), Gap = 8 };
        var containerSpec = new BoxSpec(containerStyle.ToBoxStyle(), containerStyle.ToPaint(), new RoleRegion(), children, id);
        parentNodes.Add(containerSpec);
        return new InspectorHandle(containerSpec, memberHandles);
    }

    private static void EmitMembers<TContext>(
        SurfaceBuildContext context,
        int repeatDepth,
        CultInspectorModel model,
        IReadOnlyList<CultInspectorMember> members,
        StateSource source,
        MemberStep[] prefixSteps,
        bool topLevelUsesNames,
        int depth,
        Func<TContext, CommandCall<TContext>, InspectChange, CommandReply>? onChange,
        bool includeGetOnlyEditable,
        HashSet<Type> visited,
        List<NodeSpec> targetNodes,
        Dictionary<string, NodeHandle> memberHandles)
    {
        foreach (var member in members)
        {
            if (member.Metadata.Hidden)
            {
                continue;
            }

            MemberStep step = depth == 0 && topLevelUsesNames
                ? new MemberName(member.Name)
                : new MemberIndex(member.Slot);

            var nextSteps = new MemberStep[prefixSteps.Length + 1];
            Array.Copy(prefixSteps, nextSteps, prefixSteps.Length);
            nextSteps[prefixSteps.Length] = step;
            var path = new MemberPath(nextSteps);

            var label = member.Metadata.Label ?? AuthoringLabels.SplitCamelCase(member.Name);
            var isReadOnly = member.Metadata.ReadOnly || (!member.IsAssignable && !includeGetOnlyEditable);
            var shape = model.ShapeOf(member.ValueType);

            EmitValue(
                context,
                repeatDepth,
                model,
                shape,
                label,
                member.Name,
                member.Metadata,
                isReadOnly,
                source,
                path,
                onChange,
                includeGetOnlyEditable,
                visited,
                targetNodes,
                memberHandles);
        }
    }

    private static void EmitValue<TContext>(
        SurfaceBuildContext context,
        int repeatDepth,
        CultInspectorModel model,
        CultInspectorShape shape,
        string label,
        string memberName,
        CultInspectorMetadata metadata,
        bool isReadOnly,
        StateSource source,
        MemberPath path,
        Func<TContext, CommandCall<TContext>, InspectChange, CommandReply>? onChange,
        bool includeGetOnlyEditable,
        HashSet<Type> visited,
        List<NodeSpec> targetNodes,
        Dictionary<string, NodeHandle> memberHandles)
    {
        var pathKey = IdAllocator.FormatSteps(path);
        if (string.IsNullOrEmpty(pathKey))
        {
            pathKey = memberName;
        }

        if (shape.Type == typeof(decimal))
        {
            // MessagePack-CSharp serializes System.Decimal as a string (StateValue::Text), so bind as
            // unformatted text (never SliderNode or NumberFormat, which thing-core rejects on Text).
            if (isReadOnly)
            {
                AddReadout(targetNodes, memberHandles, pathKey, label, new TextSourceBound(source, path, null));
            }
            else
            {
                AddEditableControl(
                    context,
                    repeatDepth,
                    targetNodes,
                    memberHandles,
                    pathKey,
                    label,
                    "change",
                    shape.Type,
                    memberName,
                    path,
                    onChange,
                    cmd => new TextInputSpec(false, new InputKindNumber(), new TextLiteral(string.Empty), new TextSourceBound(source, path, null), cmd, null));
            }

            return;
        }

        switch (shape.Kind)
        {
            case CultInspectorValueKind.String:
                if (isReadOnly)
                {
                    AddReadout(targetNodes, memberHandles, pathKey, label, new TextSourceBound(source, path, null));
                }
                else
                {
                    var multiline = metadata.TextArea is not null;
                    AddEditableControl(
                        context,
                        repeatDepth,
                        targetNodes,
                        memberHandles,
                        pathKey,
                        label,
                        "change",
                        shape.Type,
                        memberName,
                        path,
                        onChange,
                        cmd => new TextInputSpec(multiline, new InputKindText(), new TextLiteral(string.Empty), new TextSourceBound(source, path, null), cmd, null));
                }
                break;

            case CultInspectorValueKind.Integer:
            case CultInspectorValueKind.Float:
            {
                var isInt = shape.Kind == CultInspectorValueKind.Integer;
                var format = new NumberFormat(isInt ? 0 : 2, false, null);
                if (isReadOnly)
                {
                    AddReadout(targetNodes, memberHandles, pathKey, label, new TextSourceBound(source, path, format));
                }
                else if (metadata.Range is { } range)
                {
                    var step = isInt ? 1.0 : 0.01;
                    AddEditableControl(
                        context,
                        repeatDepth,
                        targetNodes,
                        memberHandles,
                        pathKey,
                        label,
                        "commit",
                        shape.Type,
                        memberName,
                        path,
                        onChange,
                        cmd => new SliderSpec(range.Min, range.Max, step, new NumberSourceBound(source, path, null), cmd, null));
                }
                else
                {
                    AddEditableControl(
                        context,
                        repeatDepth,
                        targetNodes,
                        memberHandles,
                        pathKey,
                        label,
                        "change",
                        shape.Type,
                        memberName,
                        path,
                        onChange,
                        cmd => new TextInputSpec(false, new InputKindNumber(), new TextLiteral(string.Empty), new TextSourceBound(source, path, format), cmd, null));
                }
                break;
            }

            case CultInspectorValueKind.Bool:
                if (isReadOnly)
                {
                    // Never bind a read-only bool to TextSourceBound (Want::Text rejects StateValue::Bool with BindTypeMismatch).
                    AddDescriptiveText(targetNodes, memberHandles, pathKey, $"{label}: [read-only bool]");
                }
                else
                {
                    AddEditableControl(
                        context,
                        repeatDepth,
                        targetNodes,
                        memberHandles,
                        pathKey,
                        label,
                        "change",
                        shape.Type,
                        memberName,
                        path,
                        onChange,
                        cmd => new ToggleSpec(new BoolSourceBound(source, path, null), cmd, null));
                }
                break;

            case CultInspectorValueKind.Enum:
                if (shape.Type.IsDefined(typeof(FlagsAttribute), false))
                {
                    AddDescriptiveText(targetNodes, memberHandles, pathKey, $"{label}: [flags enum: {shape.Type.Name}]");
                }
                else if (isReadOnly)
                {
                    AddReadout(targetNodes, memberHandles, pathKey, label, new TextSourceBound(source, path, new NumberFormat(0, false, null)));
                }
                else
                {
                    var options = AuthoringLabels.EnumOptions(shape.Type);
                    var bind = new Bind(source, path, new NumberFormat(0, false, null));
                    AddEditableControl(
                        context,
                        repeatDepth,
                        targetNodes,
                        memberHandles,
                        pathKey,
                        label,
                        "change",
                        shape.Type,
                        memberName,
                        path,
                        onChange,
                        cmd => new SelectSpec(new LiteralOptions(options), bind, cmd, null));
                }
                break;

            case CultInspectorValueKind.Nested:
                if (!visited.Add(shape.Type))
                {
                    AddDescriptiveText(targetNodes, memberHandles, pathKey, $"{label}: [recursive: {shape.Type.Name}]");
                    break;
                }

                try
                {
                    var sectionChildren = new List<NodeSpec>
                    {
                        new TextSpec(new TextLiteral(label), TextToken.Title.Name, wrap: true, maxLines: null, selectable: false, explicitId: null),
                    };
                    var prefixArray = new MemberStep[path.Steps.Length];
                    for (var i = 0; i < path.Steps.Length; i++)
                    {
                        prefixArray[i] = path.Steps[i];
                    }

                    EmitMembers(
                        context,
                        repeatDepth,
                        model,
                        shape.Members,
                        source,
                        prefixArray,
                        topLevelUsesNames: false,
                        depth: 1,
                        onChange,
                        includeGetOnlyEditable,
                        visited,
                        sectionChildren,
                        memberHandles);

                    var sectionStyle = new LayoutStyle { Direction = new DirectionColumn(), Gap = 6, Padding = Pad.Only(left: Dim.Px(12)) };
                    var sectionSpec = new BoxSpec(sectionStyle.ToBoxStyle(), sectionStyle.ToPaint(), new RoleRegion(), sectionChildren, null);
                    targetNodes.Add(sectionSpec);
                    memberHandles[pathKey] = new NodeHandle(sectionSpec);
                }
                finally
                {
                    visited.Remove(shape.Type);
                }
                break;

            case CultInspectorValueKind.List:
                AddDescriptiveText(targetNodes, memberHandles, pathKey, $"{label}: [List<{shape.ElementType?.Name ?? "object"}>]");
                break;

            case CultInspectorValueKind.Dictionary:
                AddDescriptiveText(targetNodes, memberHandles, pathKey, $"{label}: [Dictionary<{shape.KeyType?.Name ?? "K"}, {shape.ValueType?.Name ?? "V"}>]");
                break;

            case CultInspectorValueKind.RecordRef:
                AddDescriptiveText(targetNodes, memberHandles, pathKey, $"{label}: [RecordRef<{shape.RecordTarget?.Name ?? "T"}>]");
                break;

            case CultInspectorValueKind.Union:
                AddDescriptiveText(targetNodes, memberHandles, pathKey, $"{label}: [Union: {shape.Type.Name}]");
                break;

            default:
                AddDescriptiveText(targetNodes, memberHandles, pathKey, $"{label}: [Unsupported: {shape.Reason ?? shape.Type.Name}]");
                break;
        }
    }

    private static void AddReadout(
        List<NodeSpec> targetNodes,
        Dictionary<string, NodeHandle> memberHandles,
        string pathKey,
        string label,
        TextSource boundValue)
    {
        var labelSpec = new TextSpec(new TextLiteral(label), TextToken.Body.Name, wrap: false, maxLines: null, selectable: false, explicitId: null);
        var valueSpec = new TextSpec(boundValue, TextToken.Body.Name, wrap: true, maxLines: null, selectable: false, explicitId: null);
        var rowStyle = new LayoutStyle { Direction = new DirectionRow(), Gap = 8, AlignItems = new ItemAlignCenter() };
        targetNodes.Add(new FieldRowSpec(rowStyle.ToBoxStyle(), rowStyle.ToPaint(), new RoleGroup(), labelSpec, valueSpec, explicitRowId: null));
        memberHandles[pathKey] = new NodeHandle(valueSpec);
    }

    private static void AddDescriptiveText(
        List<NodeSpec> targetNodes,
        Dictionary<string, NodeHandle> memberHandles,
        string pathKey,
        string text)
    {
        var spec = new TextSpec(new TextLiteral(text), TextToken.Placeholder.Name, wrap: true, maxLines: null, selectable: false, explicitId: null);
        targetNodes.Add(spec);
        memberHandles[pathKey] = new NodeHandle(spec);
    }

    private static void AddEditableControl<TContext>(
        SurfaceBuildContext context,
        int repeatDepth,
        List<NodeSpec> targetNodes,
        Dictionary<string, NodeHandle> memberHandles,
        string pathKey,
        string label,
        string verb,
        Type valueType,
        string memberName,
        MemberPath path,
        Func<TContext, CommandCall<TContext>, InspectChange, CommandReply>? onChange,
        Func<CommandSpec, NodeSpec> buildControl)
    {
        NodeSpec controlSpec;
        if (onChange is null)
        {
            controlSpec = buildControl(context.GetOrCreateDraftCommand());
        }
        else
        {
            var captures = new List<NodeSpec>(1);
            NodeSpec? finalControl = null;
            var liveCmd = context.AddCommand(
                null,
                verb,
                null,
                null,
                captures,
                repeatDepth,
                (ctx, inv, seq) =>
                {
                    var nodeId = finalControl!.ResolvedId!;
                    var raw = FindCapturedInput(inv, nodeId);
                    var unpacked = InputValueUnpacker.UnpackObject(valueType, raw, nodeId);
                    var typedCtx = (TContext)ctx!;
                    var call = new CommandCall<TContext>(typedCtx, inv);
                    var change = new InspectChange(path, memberName, valueType, raw, unpacked);
                    return onChange(typedCtx, call, change).ToResult(inv, seq);
                });
            finalControl = buildControl(liveCmd);
            liveCmd.OwnerNode = finalControl;
            captures.Add(finalControl);
            controlSpec = finalControl;
        }

        var labelSpec = new TextSpec(new TextLiteral(label), TextToken.Body.Name, wrap: false, maxLines: null, selectable: false, explicitId: null);
        var rowStyle = new LayoutStyle { Direction = new DirectionRow(), Gap = 8, AlignItems = new ItemAlignCenter() };
        targetNodes.Add(new FieldRowSpec(rowStyle.ToBoxStyle(), rowStyle.ToPaint(), new RoleGroup(), labelSpec, controlSpec, explicitRowId: null));
        memberHandles[pathKey] = new NodeHandle(controlSpec);
    }

    private static InputValue FindCapturedInput(CommandInvocation invocation, string nodeId)
    {
        foreach (var captured in invocation.Captured)
        {
            if (string.Equals(captured.Node, nodeId, StringComparison.Ordinal))
            {
                return captured.Value;
            }
        }

        throw new InvalidOperationException($"Captured input '{nodeId}' was not present on invocation.");
    }
}
