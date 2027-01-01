using System;
using System.Collections.Generic;
using System.Collections.Immutable;
using System.Linq.Expressions;
using GameCult.Caching;
using GameCult.Caching.MessagePack;

namespace GameCult.Thing.Contract.Authoring
{
    /// <summary>Authored Thing 3 surface document with canonical key and wire-encoding helpers.</summary>
    public sealed class ProviderSurface
    {
        public ProviderSurface(SurfaceDocument document)
        {
            Document = document ?? throw new ArgumentNullException(nameof(document));
        }

        public SurfaceDocument Document { get; }
        public string ProviderId => Document.ProviderId;
        public string Label => Document.Label;
        public long Version => Document.Version;
        public string Title => Document.Title;
        public string RecordKey => Document.RecordKey;

        public byte[] EncodePayload() =>
            CultDocumentMessagePackSerialization.SerializeUntyped(Document, typeof(SurfaceDocument), Ui.ContractRegistry);

        public static implicit operator SurfaceDocument(ProviderSurface surface) =>
            surface is null ? throw new ArgumentNullException(nameof(surface)) : surface.Document;
    }

    /// <summary>Static entrypoints for Thing 3 slim authoring.</summary>
    public static class Ui
    {
        internal static readonly CultDocumentRegistry ContractRegistry = CultDocumentRegistry.ForTypes(new[]
        {
            typeof(SurfaceDocument),
            typeof(CompositionDocument),
            typeof(CommandInvocation),
            typeof(CommandResult),
            typeof(AssetCatalog),
            typeof(WidgetManifest),
        });

        public static ProviderSurface Surface(
            string providerId,
            string label,
            long version,
            string title,
            Action<UiScope> build)
        {
            if (build is null) throw new ArgumentNullException(nameof(build));
            var ctx = new AuthoringContext();
            var scope = new UiScope(ctx);
            build(scope);
            if (scope.Children.Count != 1)
            {
                throw new InvalidOperationException(
                    $"Ui.Surface must author exactly one root node (found {scope.Children.Count}).");
            }

            var doc = new SurfaceDocument(
                providerId,
                label,
                version,
                title,
                scope.Children[0].Build(),
                ctx.Commands.ToImmutableArray(),
                ctx.Shortcuts.ToImmutableArray(),
                ctx.Styles.Count > 0 ? ctx.Styles.ToImmutableArray() : null);
            return new ProviderSurface(doc);
        }

        public static CompositionDocument Composition(
            string publisher,
            string name,
            long version,
            IEnumerable<ParamDecl> @params,
            Action<UiScope> build)
        {
            if (@params is null) throw new ArgumentNullException(nameof(@params));
            if (build is null) throw new ArgumentNullException(nameof(build));
            var ctx = new AuthoringContext();
            var scope = new UiScope(ctx);
            build(scope);
            if (ctx.Commands.Count > 0 || ctx.Shortcuts.Count > 0 || ctx.Styles.Count > 0)
            {
                throw new InvalidOperationException("Compositions never own commands, shortcuts, or style classes.");
            }
            if (scope.Children.Count != 1)
            {
                throw new InvalidOperationException(
                    $"Ui.Composition must author exactly one body node (found {scope.Children.Count}).");
            }

            return new CompositionDocument(
                publisher,
                name,
                version,
                @params.ToImmutableArray(),
                scope.Children[0].Build());
        }

        public static ParamDecl Param(string name, ParamKind kind) => new(name, kind);

        public static CommandDecl Command(
            string id,
            string? payloadSchema = null,
            IEnumerable<string>? captures = null,
            string? confirm = null) =>
            new(
                id,
                payloadSchema ?? ThingKeys.EmptyPayloadSchema,
                captures is null ? ImmutableArray<string>.Empty : captures.ToImmutableArray(),
                confirm);

        public static ShortcutDecl Shortcut(
            ShortcutKey key,
            string command,
            KeyModifiers? modifiers = null,
            bool allowRepeat = false) =>
            new(key, modifiers ?? KeyModifiers.None, command, allowRepeat);

        public static KeyModifiers Modifiers(bool shift = false, bool ctrl = false, bool alt = false, bool meta = false) =>
            new(shift, ctrl, alt, meta);

        public static GradientStop Stop(double offset, ColorVal color) => new(offset, color);
        public static StaticGradientStop StaticStop(double offset, ColorRef color) => new(offset, color);

        public static FillPaint Linear(double startX, double startY, double endX, double endY, params GradientStop[] stops) =>
            new Gradient(new LinearGradient(startX, startY, endX, endY), stops.ToImmutableArray());

        public static FillPaint Linear(double startX, double startY, double endX, double endY, GradientUnits? units, params GradientStop[] stops) =>
            new Gradient(new LinearGradient(startX, startY, endX, endY, units), stops.ToImmutableArray());

        public static FillPaint LinearUserSpace(double startX, double startY, double endX, double endY, params GradientStop[] stops) =>
            new Gradient(new LinearGradient(startX, startY, endX, endY, GradientUnits.UserSpace), stops.ToImmutableArray());

        public static FillPaint Radial(double cx, double cy, double radius, params GradientStop[] stops) =>
            new Gradient(new RadialGradient(cx, cy, radius), stops.ToImmutableArray());

        public static FillPaint Radial(double cx, double cy, double radius, GradientUnits? units, params GradientStop[] stops) =>
            new Gradient(new RadialGradient(cx, cy, radius, units), stops.ToImmutableArray());

        public static FillPaint RadialUserSpace(double cx, double cy, double radius, params GradientStop[] stops) =>
            new Gradient(new RadialGradient(cx, cy, radius, GradientUnits.UserSpace), stops.ToImmutableArray());

        public static PlotSeries PlotSeries(
            Bind series,
            PlotMark? mark = null,
            FillPaint? strokePaint = null,
            FillPaint? fillPaint = null,
            ValFiniteF64? strokeWidth = null) =>
            new(series ?? throw new ArgumentNullException(nameof(series)), mark ?? PlotMark.Line, strokePaint, fillPaint, strokeWidth);

        public static DragConfig Drag(
            ValString payload,
            CommandRef onDrop,
            bool hideOffSurface = false,
            double thresholdPx = 4.0,
            double? ghostOpacity = null,
            CommandRef? onDragStart = null,
            CommandRef? onCancel = null) =>
            new(
                payload ?? throw new ArgumentNullException(nameof(payload)),
                hideOffSurface,
                thresholdPx,
                onDrop ?? throw new ArgumentNullException(nameof(onDrop)),
                ghostOpacity,
                onDragStart,
                onCancel);
    }

    /// <summary>Ergonomic specification for client-owned 0ms pointer drag sources (<see cref="DragConfig"/>).</summary>
    public sealed class DragSpec
    {
        public DragSpec(
            ValString payload,
            CommandRef onDrop,
            bool hideOffSurface = false,
            double thresholdPx = 4.0,
            double? ghostOpacity = null,
            CommandRef? onDragStart = null,
            CommandRef? onCancel = null)
        {
            Config = Ui.Drag(payload, onDrop, hideOffSurface, thresholdPx, ghostOpacity, onDragStart, onCancel);
        }

        internal DragConfig Config { get; }

        public DragConfig ToDragConfig() => Config;

        public static implicit operator DragConfig(DragSpec spec) =>
            spec is null ? throw new ArgumentNullException(nameof(spec)) : spec.Config;
    }

    internal sealed class AuthoringContext
    {
        private int _nextId;
        public List<CommandDecl> Commands { get; } = new();
        public List<ShortcutDecl> Shortcuts { get; } = new();
        public List<StyleClass> Styles { get; } = new();
        public string ResolveId(string? explicitId) => explicitId ?? $"n{_nextId++}";
    }

    internal interface INodeBuilder
    {
        Node Build();
    }

    /// <summary>Scoped tree builder for Thing 3 containers, leaves, commands, and shortcuts.</summary>
    public sealed class UiScope
    {
        private readonly AuthoringContext _ctx;
        internal List<INodeBuilder> Children { get; } = new();

        internal UiScope(AuthoringContext ctx)
        {
            _ctx = ctx;
        }

        public UiScope Command(
            string id,
            string? payloadSchema = null,
            IEnumerable<string>? captures = null,
            string? confirm = null)
        {
            _ctx.Commands.Add(Ui.Command(id, payloadSchema, captures, confirm));
            return this;
        }

        public UiScope Shortcut(
            ShortcutKey key,
            string command,
            KeyModifiers? modifiers = null,
            bool allowRepeat = false)
        {
            _ctx.Shortcuts.Add(Ui.Shortcut(key, command, modifiers, allowRepeat));
            return this;
        }

        public UiScope Shortcut(
            string ch,
            string command,
            KeyModifiers? modifiers = null,
            bool allowRepeat = false) =>
            Shortcut(new ShortcutKeyChar(ch), command, modifiers, allowRepeat);

        public UiScope StyleClass(string name, Action<StyleClassBuilder> configure)
        {
            if (string.IsNullOrEmpty(name)) throw new ArgumentException("StyleClass name cannot be null or empty.", nameof(name));
            if (configure is null) throw new ArgumentNullException(nameof(configure));
            var builder = new StyleClassBuilder(name);
            configure(builder);
            _ctx.Styles.Add(builder.Build());
            return this;
        }

        public NodeBuilder Col(Action<UiScope>? children = null, string? id = null) =>
            AddContainer(Display.Flex, Direction.Column, children, id);

        public NodeBuilder Row(Action<UiScope>? children = null, string? id = null) =>
            AddContainer(Display.Flex, Direction.Row, children, id);

        public NodeBuilder Grid(Action<UiScope>? children = null, string? id = null) =>
            AddContainer(Display.Grid, Direction.Row, children, id);

        public NodeBuilder Box(Action<UiScope>? children = null, string? id = null) =>
            AddContainer(Display.Flex, Direction.Column, children, id);

        public NodeBuilder Text(
            ValString content,
            string styleToken = "body",
            bool wrap = true,
            int? maxLines = null,
            bool selectable = false,
            string? id = null,
            bool? ellipsis = null)
        {
            var builder = new NodeBuilder(_ctx.ResolveId(id), NodeKind.Text, _ctx)
            {
                TextContent = content ?? throw new ArgumentNullException(nameof(content)),
                TextStyleToken = styleToken,
                TextWrap = wrap,
                TextMaxLines = maxLines,
                TextSelectable = selectable,
                TextEllipsis = ellipsis,
            };
            Children.Add(builder);
            return builder;
        }

        public NodeBuilder RichText(
            IEnumerable<TextSpan> spans,
            string styleToken = "body",
            bool wrap = true,
            int? maxLines = null,
            bool selectable = false,
            string? id = null,
            bool? ellipsis = null)
        {
            if (spans is null) throw new ArgumentNullException(nameof(spans));
            var builder = new NodeBuilder(_ctx.ResolveId(id), NodeKind.Text, _ctx)
            {
                TextContent = "",
                TextStyleToken = styleToken,
                TextWrap = wrap,
                TextMaxLines = maxLines,
                TextSelectable = selectable,
                TextEllipsis = ellipsis,
                TextSpans = spans.ToImmutableArray(),
            };
            Children.Add(builder);
            return builder;
        }

        public NodeBuilder Button(
            ValString label,
            CommandRef onActivate,
            ValBool? enabled = null,
            ValBool? active = null,
            string styleToken = "body",
            string? id = null) =>
            Button(b => b.Text(label, styleToken), onActivate, enabled, active, id);

        public NodeBuilder Button(
            Action<UiScope> content,
            CommandRef onActivate,
            ValBool? enabled = null,
            ValBool? active = null,
            string? id = null)
        {
            if (content is null) throw new ArgumentNullException(nameof(content));
            var resolvedId = _ctx.ResolveId(id);
            var childScope = new UiScope(_ctx);
            content(childScope);
            var builder = new NodeBuilder(resolvedId, NodeKind.Button, _ctx)
            {
                ChildBuilders = childScope.Children,
                CommandPrimary = onActivate ?? throw new ArgumentNullException(nameof(onActivate)),
                BoolPrimary = enabled ?? true,
                BoolSecondary = active,
            };
            Children.Add(builder);
            return builder;
        }

        public NodeBuilder Toggle(ValBool @checked, CommandRef onChange, string? id = null, ValBool? enabled = null)
        {
            var builder = new NodeBuilder(_ctx.ResolveId(id), NodeKind.Toggle, _ctx)
            {
                BoolPrimary = @checked ?? throw new ArgumentNullException(nameof(@checked)),
                CommandPrimary = onChange ?? throw new ArgumentNullException(nameof(onChange)),
                EnabledVal = enabled,
            };
            Children.Add(builder);
            return builder;
        }

        public NodeBuilder Slider(
            double min,
            double max,
            double step,
            ValFiniteF64 value,
            CommandRef commit,
            string? id = null,
            ValBool? enabled = null)
        {
            var builder = new NodeBuilder(_ctx.ResolveId(id), NodeKind.Slider, _ctx)
            {
                NumMin = min,
                NumMax = max,
                NumStep = step,
                ScalarVal = value ?? throw new ArgumentNullException(nameof(value)),
                CommandPrimary = commit ?? throw new ArgumentNullException(nameof(commit)),
                EnabledVal = enabled,
            };
            Children.Add(builder);
            return builder;
        }

        public NodeBuilder TextInput(
            CommandRef submit,
            ValString? placeholder = null,
            ValString? initial = null,
            bool multiline = false,
            InputKind? inputKind = null,
            string? id = null,
            ValBool? enabled = null,
            bool? readOnly = null,
            uint? maxLength = null)
        {
            if (maxLength > int.MaxValue)
            {
                throw new ArgumentOutOfRangeException(nameof(maxLength), maxLength, "MaxLength must fit in a signed 32-bit Count.");
            }
            var builder = new NodeBuilder(_ctx.ResolveId(id), NodeKind.TextInput, _ctx)
            {
                CommandPrimary = submit ?? throw new ArgumentNullException(nameof(submit)),
                TextContent = placeholder ?? "",
                TextSecondary = initial ?? "",
                IsMultiline = multiline,
                InputKindVal = inputKind ?? InputKind.Text,
                EnabledVal = enabled,
                ReadOnlyVal = readOnly,
                MaxLengthVal = maxLength is { } ml ? (int)ml : null,
            };
            Children.Add(builder);
            return builder;
        }

        public NodeBuilder TextInput(
            Bind<string> initial,
            CommandRef submit,
            ValString? placeholder = null,
            bool multiline = false,
            InputKind? inputKind = null,
            string? id = null,
            ValBool? enabled = null,
            bool? readOnly = null,
            uint? maxLength = null) =>
            TextInput(
                submit,
                placeholder,
                (ValString)initial,
                multiline,
                inputKind,
                id,
                enabled,
                readOnly,
                maxLength);

        public NodeBuilder Select(OptionList options, Bind value, CommandRef onChange, string? id = null, ValBool? enabled = null)
        {
            var builder = new NodeBuilder(_ctx.ResolveId(id), NodeKind.Select, _ctx)
            {
                Options = options ?? throw new ArgumentNullException(nameof(options)),
                BindVal = value ?? throw new ArgumentNullException(nameof(value)),
                CommandPrimary = onChange ?? throw new ArgumentNullException(nameof(onChange)),
                EnabledVal = enabled,
            };
            Children.Add(builder);
            return builder;
        }

        public NodeBuilder Select(
            IEnumerable<SelectOption> options,
            Bind value,
            CommandRef onChange,
            string? id = null,
            ValBool? enabled = null) =>
            Select(new LiteralOptions((options ?? throw new ArgumentNullException(nameof(options))).ToImmutableArray()), value, onChange, id, enabled);

        public NodeBuilder Image(
            string catalog,
            string asset,
            ValString alt,
            ImageFit? fit = null,
            string? id = null)
        {
            var builder = new NodeBuilder(_ctx.ResolveId(id), NodeKind.Image, _ctx)
            {
                TextStyleToken = catalog ?? throw new ArgumentNullException(nameof(catalog)),
                TextSecondaryStr = asset ?? throw new ArgumentNullException(nameof(asset)),
                TextContent = alt ?? throw new ArgumentNullException(nameof(alt)),
                ImageFitVal = fit ?? ImageFit.Contain,
            };
            Children.Add(builder);
            return builder;
        }

        public NodeBuilder Repeat(
            CollectionSource collection,
            MemberPath keyMember,
            Action<UiScope> template,
            string? id = null)
        {
            if (template is null) throw new ArgumentNullException(nameof(template));
            var resolvedId = _ctx.ResolveId(id);
            var tmplScope = new UiScope(_ctx);
            template(tmplScope);
            if (tmplScope.Children.Count != 1)
            {
                throw new InvalidOperationException(
                    $"Repeat template must author exactly one node (found {tmplScope.Children.Count}).");
            }

            var builder = new NodeBuilder(resolvedId, NodeKind.Repeat, _ctx)
            {
                Collection = collection ?? throw new ArgumentNullException(nameof(collection)),
                KeyMember = keyMember ?? throw new ArgumentNullException(nameof(keyMember)),
                ChildBuilders = tmplScope.Children,
            };
            Children.Add(builder);
            return builder;
        }

        public NodeBuilder Repeat(
            CollectionSource collection,
            string keyMemberName,
            Action<UiScope> template,
            string? id = null) =>
            Repeat(
                collection,
                new MemberPath(ImmutableArray.Create<MemberStep>(new MemberName(keyMemberName))),
                template,
                id);

        public NodeBuilder Repeat<TItem, TKey>(
            CollectionSource collection,
            Expression<Func<TItem, TKey>> keySelector,
            Action<UiScope> template,
            string? id = null) =>
            Repeat(collection, StateRef<TItem>.ResolveMemberPath(keySelector), template, id);

        public NodeBuilder Overlay(
            Anchor anchor,
            CommandRef dismiss,
            Action<UiScope> children,
            bool modal = true,
            string? id = null)
        {
            if (children is null) throw new ArgumentNullException(nameof(children));
            var resolvedId = _ctx.ResolveId(id);
            var childScope = new UiScope(_ctx);
            children(childScope);
            var builder = new NodeBuilder(resolvedId, NodeKind.Overlay, _ctx)
            {
                AnchorVal = anchor ?? throw new ArgumentNullException(nameof(anchor)),
                CommandPrimary = dismiss ?? throw new ArgumentNullException(nameof(dismiss)),
                ModalVal = modal,
                ChildBuilders = childScope.Children,
            };
            Children.Add(builder);
            return builder;
        }

        public NodeBuilder Plot(
            Bind series,
            PlotMark? mark = null,
            double? xMin = null,
            double? xMax = null,
            double? yMin = null,
            double? yMax = null,
            DimensionVal? width = null,
            DimensionVal? height = null,
            string? id = null)
        {
            var builder = new NodeBuilder(_ctx.ResolveId(id), NodeKind.Plot, _ctx)
            {
                BindVal = series ?? throw new ArgumentNullException(nameof(series)),
                PlotMarkVal = mark ?? PlotMark.Line,
                OptXMin = xMin,
                OptXMax = xMax,
                OptYMin = yMin,
                OptYMax = yMax,
                DimWidth = width,
                DimHeight = height,
            };
            Children.Add(builder);
            return builder;
        }

        public PathBuilder Path(double width, double height, Action<PathBuilder>? build = null, string? id = null)
        {
            var builder = new PathBuilder(_ctx, _ctx.ResolveId(id), width, height);
            build?.Invoke(builder);
            Children.Add(builder);
            return builder;
        }

        public NodeBuilder Embed(string slotKind, string slotId, double width, double height, string? id = null)
        {
            var builder = new NodeBuilder(_ctx.ResolveId(id), NodeKind.Embed, _ctx)
            {
                TextStyleToken = slotKind ?? throw new ArgumentNullException(nameof(slotKind)),
                TextSecondaryStr = slotId ?? throw new ArgumentNullException(nameof(slotId)),
                NumMin = width,
                NumMax = height,
            };
            Children.Add(builder);
            return builder;
        }

        public NodeBuilder Use(CompositionRef composition, IEnumerable<Arg>? args = null, string? id = null)
        {
            var builder = new NodeBuilder(_ctx.ResolveId(id), NodeKind.Use, _ctx)
            {
                Composition = composition ?? throw new ArgumentNullException(nameof(composition)),
                Args = args is null ? ImmutableArray<Arg>.Empty : args.ToImmutableArray(),
            };
            Children.Add(builder);
            return builder;
        }

        public NodeBuilder Slot(ParamName param)
        {
            var builder = new NodeBuilder(param?.Name ?? throw new ArgumentNullException(nameof(param)), NodeKind.Slot, _ctx)
            {
                SlotParam = param,
            };
            Children.Add(builder);
            return builder;
        }

        public NodeBuilder Slot(string paramName) => Slot(new ParamName(paramName));

        private NodeBuilder AddContainer(Display display, Direction direction, Action<UiScope>? children, string? id)
        {
            var resolvedId = _ctx.ResolveId(id);
            var childScope = new UiScope(_ctx);
            children?.Invoke(childScope);
            var builder = new NodeBuilder(resolvedId, NodeKind.Box, _ctx)
            {
                BoxDisplay = display,
                BoxDirection = direction,
                ChildBuilders = childScope.Children,
            };
            Children.Add(builder);
            return builder;
        }
    }

    internal enum NodeKind
    {
        Box, Text, Image, Button, Toggle, Slider, TextInput, Select, Repeat, Overlay, Plot, Embed, Use, Slot, Path
    }

    /// <summary>Fluent builder for Thing 3 node layout, paint, reactive slots, and 0ms interaction states.</summary>
    public class NodeBuilder : INodeBuilder
    {
        private readonly AuthoringContext? _ctx;
        private string _id;
        private readonly NodeKind Kind;
        private Node? _tooltipNode;
        private INodeBuilder? _tooltipBuilder;

        private ValBool _visible = true;
        private ValOpacity _opacity = 1.0;
        private ValString? _a11yLabel;
        private ValString? _tooltip;
        private HitMode _hitMode = GameCult.Thing.Contract.HitMode.Auto;
        private CursorIcon _cursor = GameCult.Thing.Contract.CursorIcon.Default;
        private StyleOverride? _hover;
        private StyleOverride? _active;
        private StyleOverride? _focus;
        private StyleOverride? _disabled;
        private StyleOverride? _dragOver;
        private StyleOverride? _dragging;
        private StyleOverride? _selectedStyle;
        private TranslateVal? _translate;
        private ValFiniteF64? _zOrder;
        private DragConfig? _drag;
        private ValBool? _selected;
        private string? _styleClass;

        // Box style
        internal Display BoxDisplay = Display.Flex;
        internal Direction BoxDirection = Direction.Column;
        private FlexWrap _wrap = FlexWrap.NoWrap;
        private Size2 _gap = new(0.0, 0.0);
        private Edges _padding = new(0.0, 0.0, 0.0, 0.0);
        private Edges _margin = new(0.0, 0.0, 0.0, 0.0);
        private Size2 _size = new(DimensionVal.Auto, DimensionVal.Auto);
        private Size2 _minSize = new(DimensionVal.Auto, DimensionVal.Auto);
        private Size2 _maxSize = new(DimensionVal.Auto, DimensionVal.Auto);
        private Position _position = GameCult.Thing.Contract.Position.Relative;
        private InsetVal _inset = new();
        private Overflow _overflow = GameCult.Thing.Contract.Overflow.Visible;
        private ItemAlign _alignItems = ItemAlign.Stretch;
        private ItemAlign _alignSelf = ItemAlign.Auto;
        private ContentAlign _alignContent = ContentAlign.Auto;
        private ContentAlign _justifyContent = ContentAlign.Start;
        private double _grow;
        private double _shrink = 1.0;
        private DimensionVal _basis = DimensionVal.Auto;
        private ImmutableArray<DimensionVal> _gridColumns = ImmutableArray<DimensionVal>.Empty;
        private ImmutableArray<DimensionVal> _gridRows = ImmutableArray<DimensionVal>.Empty;
        private GridAutoFlow _gridAutoFlow = GameCult.Thing.Contract.GridAutoFlow.Row;
        private DimensionVal _gridAutoRows = DimensionVal.Auto;
        private DimensionVal _gridAutoFillMin = DimensionVal.Auto;
        private int _gridColSpan = 1;
        private int _gridRowSpan = 1;
        private Role _role = GameCult.Thing.Contract.Role.Group;

        // Paint
        private FillPaint? _bg;
        private Border? _border;
        private CornerRadii _radii = new(0.0, 0.0, 0.0, 0.0);
        internal DropShadow? ShadowVal;
        internal CommandRef? PointerCmd;
        internal CommandRef? WheelCmd;

        // Node-specific payloads
        internal List<INodeBuilder> ChildBuilders = new();
        internal ValString TextContent = "";
        internal ValString TextSecondary = "";
        internal string TextStyleToken = "body";
        internal string TextSecondaryStr = "";
        internal bool TextWrap;
        internal int? TextMaxLines;
        internal bool TextSelectable;
        internal bool? TextEllipsis;
        internal ImmutableArray<TextSpan>? TextSpans;
        internal int? TextPalette;
        internal ImmutableArray<FontAxis> TextAxes = ImmutableArray<FontAxis>.Empty;
        internal ImmutableArray<FontFeature> TextFeatures = ImmutableArray<FontFeature>.Empty;
        internal ValBool BoolPrimary = true;
        internal ValBool? BoolSecondary;
        internal ValBool? EnabledVal;
        internal bool? ReadOnlyVal;
        internal int? MaxLengthVal;
        internal ValString? ButtonArg;
        internal CommandRef? CommandPrimary;
        internal CommandRef? CommandSecondary;
        internal double NumMin;
        internal double NumMax;
        internal double NumStep;
        internal ValFiniteF64 ScalarVal = 0.0;
        internal bool IsMultiline;
        internal GameCult.Thing.Contract.InputKind InputKindVal = GameCult.Thing.Contract.InputKind.Text;
        internal OptionList? Options;
        internal Bind? BindVal;
        internal ImageFit ImageFitVal = ImageFit.Contain;
        internal CollectionSource? Collection;
        internal MemberPath? KeyMember;
        internal Anchor? AnchorVal;
        internal bool ModalVal = true;
        internal PlotMark PlotMarkVal = PlotMark.Line;
        internal double? OptXMin;
        internal double? OptXMax;
        internal double? OptYMin;
        internal double? OptYMax;
        internal DimensionVal? DimWidth;
        internal DimensionVal? DimHeight;
        internal FillPaint? PlotStrokePaint;
        internal FillPaint? PlotFillPaint;
        internal ValFiniteF64? PlotStrokeWidth;
        internal DropShadow? PlotGlow;
        internal ColorVal? PlotGuideColor;
        internal bool? PlotPeakMarker;
        internal List<PlotSeries>? PlotExtraSeries;
        internal CompositionRef? Composition;
        internal ImmutableArray<Arg> Args = ImmutableArray<Arg>.Empty;
        internal ParamName? SlotParam;

        internal NodeBuilder(string id, NodeKind kind, AuthoringContext? ctx = null)
        {
            _ctx = ctx;
            _id = id;
            Kind = kind;
        }

        public NodeBuilder Id(string id) { _id = id ?? throw new ArgumentNullException(nameof(id)); return this; }
        public NodeBuilder Visible(ValBool visible) { _visible = visible ?? throw new ArgumentNullException(nameof(visible)); return this; }
        public NodeBuilder Opacity(ValOpacity opacity) { _opacity = opacity ?? throw new ArgumentNullException(nameof(opacity)); return this; }
        public NodeBuilder A11yLabel(ValString label) { _a11yLabel = label ?? throw new ArgumentNullException(nameof(label)); return this; }
        public NodeBuilder Tooltip(ValString tooltip) { _tooltip = tooltip ?? throw new ArgumentNullException(nameof(tooltip)); return this; }

        public NodeBuilder TooltipNode(Node node)
        {
            if (Kind is not (NodeKind.Box or NodeKind.Image or NodeKind.Button or NodeKind.Path))
            {
                throw new InvalidOperationException(
                    $"TooltipNode is only supported on Box, Image, Button, or Path nodes (found {Kind}).");
            }
            _tooltipNode = node ?? throw new ArgumentNullException(nameof(node));
            _tooltipBuilder = null;
            return this;
        }

        public NodeBuilder TooltipNode(Action<UiScope> build)
        {
            if (Kind is not (NodeKind.Box or NodeKind.Image or NodeKind.Button or NodeKind.Path))
            {
                throw new InvalidOperationException(
                    $"TooltipNode is only supported on Box, Image, Button, or Path nodes (found {Kind}).");
            }
            if (build is null) throw new ArgumentNullException(nameof(build));
            var tipScope = new UiScope(_ctx ?? new AuthoringContext());
            build(tipScope);
            if (tipScope.Children.Count != 1)
            {
                throw new InvalidOperationException(
                    $"TooltipNode must author exactly one root node (found {tipScope.Children.Count}).");
            }
            _tooltipBuilder = tipScope.Children[0];
            _tooltipNode = null;
            return this;
        }
        public NodeBuilder HitMode(HitMode hitMode) { _hitMode = hitMode ?? throw new ArgumentNullException(nameof(hitMode)); return this; }
        public NodeBuilder Cursor(CursorIcon cursor) { _cursor = cursor ?? throw new ArgumentNullException(nameof(cursor)); return this; }

        public NodeBuilder Width(DimensionVal width)
        {
            var w = width ?? throw new ArgumentNullException(nameof(width));
            if (Kind == NodeKind.Plot) { DimWidth = w; return this; }
            _size = new Size2(w, _size.Height);
            return this;
        }

        public NodeBuilder Height(DimensionVal height)
        {
            var h = height ?? throw new ArgumentNullException(nameof(height));
            if (Kind == NodeKind.Plot) { DimHeight = h; return this; }
            _size = new Size2(_size.Width, h);
            return this;
        }

        public NodeBuilder Size(DimensionVal width, DimensionVal height) => Width(width).Height(height);
        public NodeBuilder MinSize(DimensionVal width, DimensionVal height) { _minSize = new Size2(width, height); return this; }
        public NodeBuilder MaxSize(DimensionVal width, DimensionVal height) { _maxSize = new Size2(width, height); return this; }

        public NodeBuilder Inset(
            DimensionVal? top = null,
            DimensionVal? right = null,
            DimensionVal? bottom = null,
            DimensionVal? left = null)
        {
            _inset = new InsetVal(top, right, bottom, left);
            return this;
        }

        public NodeBuilder Gap(DimensionVal all) { _gap = new Size2(all, all); return this; }
        public NodeBuilder Gap(DimensionVal width, DimensionVal height) { _gap = new Size2(width, height); return this; }
        public NodeBuilder Padding(DimensionVal all) { _padding = new Edges(all, all, all, all); return this; }
        public NodeBuilder Padding(DimensionVal vertical, DimensionVal horizontal) { _padding = new Edges(vertical, horizontal, vertical, horizontal); return this; }
        public NodeBuilder Padding(DimensionVal top, DimensionVal right, DimensionVal bottom, DimensionVal left) { _padding = new Edges(top, right, bottom, left); return this; }
        public NodeBuilder Margin(DimensionVal all) { _margin = new Edges(all, all, all, all); return this; }
        public NodeBuilder Margin(DimensionVal vertical, DimensionVal horizontal) { _margin = new Edges(vertical, horizontal, vertical, horizontal); return this; }
        public NodeBuilder Margin(DimensionVal top, DimensionVal right, DimensionVal bottom, DimensionVal left) { _margin = new Edges(top, right, bottom, left); return this; }

        public NodeBuilder Position(Position position) { _position = position ?? throw new ArgumentNullException(nameof(position)); return this; }
        public NodeBuilder Wrap(FlexWrap wrap) { _wrap = wrap ?? throw new ArgumentNullException(nameof(wrap)); return this; }
        public NodeBuilder Overflow(Overflow overflow) { _overflow = overflow ?? throw new ArgumentNullException(nameof(overflow)); return this; }
        public NodeBuilder AlignItems(ItemAlign align) { _alignItems = align ?? throw new ArgumentNullException(nameof(align)); return this; }
        public NodeBuilder AlignSelf(ItemAlign align) { _alignSelf = align ?? throw new ArgumentNullException(nameof(align)); return this; }
        public NodeBuilder AlignContent(ContentAlign align) { _alignContent = align ?? throw new ArgumentNullException(nameof(align)); return this; }
        public NodeBuilder JustifyContent(ContentAlign justify) { _justifyContent = justify ?? throw new ArgumentNullException(nameof(justify)); return this; }
        public NodeBuilder Grow(double grow) { _grow = grow; return this; }
        public NodeBuilder Shrink(double shrink) { _shrink = shrink; return this; }
        public NodeBuilder Basis(DimensionVal basis) { _basis = basis ?? throw new ArgumentNullException(nameof(basis)); return this; }
        public NodeBuilder GridColumns(params DimensionVal[] columns) { _gridColumns = columns.ToImmutableArray(); return this; }
        public NodeBuilder GridRows(params DimensionVal[] rows) { _gridRows = rows.ToImmutableArray(); return this; }
        public NodeBuilder GridAutoFlow(GridAutoFlow flow) { _gridAutoFlow = flow ?? throw new ArgumentNullException(nameof(flow)); return this; }
        public NodeBuilder GridAutoRows(DimensionVal size) { _gridAutoRows = size ?? throw new ArgumentNullException(nameof(size)); return this; }
        public NodeBuilder GridAutoFillMin(DimensionVal min) { _gridAutoFillMin = min ?? throw new ArgumentNullException(nameof(min)); return this; }
        public NodeBuilder GridSpan(int cols = 1, int rows = 1) { _gridColSpan = cols; _gridRowSpan = rows; return this; }
        public NodeBuilder Role(Role role) { _role = role ?? throw new ArgumentNullException(nameof(role)); return this; }

        public NodeBuilder Bg(FillPaint fill) { _bg = fill ?? throw new ArgumentNullException(nameof(fill)); return this; }
        public NodeBuilder Border(ValFiniteF64 width, FillPaint fill) { _border = new Border(fill ?? throw new ArgumentNullException(nameof(fill)), width ?? throw new ArgumentNullException(nameof(width))); return this; }
        public NodeBuilder Radius(ValFiniteF64 all) { _radii = new CornerRadii(all, all, all, all); return this; }
        public NodeBuilder Radius(ValFiniteF64 tl, ValFiniteF64 tr, ValFiniteF64 br, ValFiniteF64 bl) { _radii = new CornerRadii(tl, tr, br, bl); return this; }
        public NodeBuilder Shadow(ValFiniteF64 offsetX, ValFiniteF64 offsetY, ValFiniteF64 blurPx, ColorVal color) { ShadowVal = new DropShadow(offsetX, offsetY, blurPx, color); return this; }
        public NodeBuilder Shadow(DropShadow shadow) { ShadowVal = shadow ?? throw new ArgumentNullException(nameof(shadow)); return this; }

        public NodeBuilder OnPointer(CommandRef command) { PointerCmd = command ?? throw new ArgumentNullException(nameof(command)); return this; }
        public NodeBuilder OnWheel(CommandRef command) { WheelCmd = command ?? throw new ArgumentNullException(nameof(command)); return this; }
        public NodeBuilder Placeholder(ValString placeholder) { TextContent = placeholder ?? throw new ArgumentNullException(nameof(placeholder)); return this; }
        public NodeBuilder Initial(ValString initial) { TextSecondary = initial ?? throw new ArgumentNullException(nameof(initial)); return this; }
        public NodeBuilder Multiline(bool multiline = true) { IsMultiline = multiline; return this; }
        public NodeBuilder InputKind(GameCult.Thing.Contract.InputKind kind) { InputKindVal = kind ?? throw new ArgumentNullException(nameof(kind)); return this; }
        public NodeBuilder Password()
        {
            if (Kind != NodeKind.TextInput)
            {
                throw new InvalidOperationException($"Password is only supported on TextInput nodes (found {Kind}).");
            }
            InputKindVal = GameCult.Thing.Contract.InputKind.Password;
            return this;
        }
        public NodeBuilder Enabled(ValBool enabled)
        {
            var val = enabled ?? throw new ArgumentNullException(nameof(enabled));
            if (Kind == NodeKind.Button)
            {
                BoolPrimary = val;
                return this;
            }
            if (Kind is NodeKind.Toggle or NodeKind.Slider or NodeKind.TextInput or NodeKind.Select)
            {
                EnabledVal = val;
                return this;
            }
            throw new InvalidOperationException($"Enabled is only supported on Button, Toggle, Slider, TextInput, or Select nodes (found {Kind}).");
        }
        public NodeBuilder ReadOnly(bool readOnly = true)
        {
            if (Kind != NodeKind.TextInput)
            {
                throw new InvalidOperationException($"ReadOnly is only supported on TextInput nodes (found {Kind}).");
            }
            ReadOnlyVal = readOnly;
            return this;
        }
        public NodeBuilder MaxLength(uint maxLength)
        {
            if (Kind != NodeKind.TextInput)
            {
                throw new InvalidOperationException($"MaxLength is only supported on TextInput nodes (found {Kind}).");
            }
            if (maxLength > int.MaxValue)
            {
                throw new ArgumentOutOfRangeException(nameof(maxLength), maxLength, "MaxLength must fit in a signed 32-bit Count.");
            }
            MaxLengthVal = (int)maxLength;
            return this;
        }

        public NodeBuilder OnChange(CommandRef command)
        {
            var cmd = command ?? throw new ArgumentNullException(nameof(command));
            if (Kind == NodeKind.TextInput)
            {
                CommandSecondary = cmd;
                return this;
            }
            if (Kind is NodeKind.Toggle or NodeKind.Select)
            {
                CommandPrimary = cmd;
                return this;
            }
            throw new InvalidOperationException($"OnChange is only supported on TextInput, Toggle, or Select nodes (found {Kind}).");
        }

        public NodeBuilder OnScrub(CommandRef command)
        {
            var cmd = command ?? throw new ArgumentNullException(nameof(command));
            if (Kind != NodeKind.Slider)
            {
                throw new InvalidOperationException($"OnScrub is only supported on Slider nodes (found {Kind}).");
            }
            CommandSecondary = cmd;
            return this;
        }

        public NodeBuilder MaxLines(int? maxLines) { TextMaxLines = maxLines; return this; }
        public NodeBuilder Selectable(bool selectable = true) { TextSelectable = selectable; return this; }
        public NodeBuilder Ellipsis(bool ellipsis = true)
        {
            if (Kind != NodeKind.Text) throw new InvalidOperationException($"Ellipsis is only supported on Text nodes (found {Kind}).");
            TextEllipsis = ellipsis;
            return this;
        }
        public NodeBuilder Spans(IEnumerable<TextSpan> spans)
        {
            if (Kind != NodeKind.Text) throw new InvalidOperationException($"Spans is only supported on Text nodes (found {Kind}).");
            if (spans is null) throw new ArgumentNullException(nameof(spans));
            TextSpans = spans.ToImmutableArray();
            return this;
        }
        public NodeBuilder Spans(params TextSpan[] spans) => Spans((IEnumerable<TextSpan>)spans);
        public NodeBuilder WrapText(bool wrap = true) { TextWrap = wrap; return this; }
        public NodeBuilder Palette(int? palette) { TextPalette = palette; return this; }
        public NodeBuilder Axes(params FontAxis[] axes) { TextAxes = axes.ToImmutableArray(); return this; }
        public NodeBuilder Features(params FontFeature[] features) { TextFeatures = features.ToImmutableArray(); return this; }

        public NodeBuilder Hover(Action<StyleOverrideBuilder> configure) { _hover = BuildOverride(configure); return this; }
        public NodeBuilder Active(Action<StyleOverrideBuilder> configure) { _active = BuildOverride(configure); return this; }
        public NodeBuilder Focus(Action<StyleOverrideBuilder> configure) { _focus = BuildOverride(configure); return this; }
        public NodeBuilder Disabled(Action<StyleOverrideBuilder> configure) { _disabled = BuildOverride(configure); return this; }
        public NodeBuilder DragOver(Action<StyleOverrideBuilder> configure) { _dragOver = BuildOverride(configure); return this; }
        public NodeBuilder Dragging(Action<StyleOverrideBuilder> configure) { _dragging = BuildOverride(configure); return this; }
        public NodeBuilder SelectedStyle(Action<StyleOverrideBuilder> configure) { _selectedStyle = BuildOverride(configure); return this; }
        public NodeBuilder Translate(ValFiniteF64 x, ValFiniteF64 y)
        {
            _translate = new TranslateVal(
                x ?? throw new ArgumentNullException(nameof(x)),
                y ?? throw new ArgumentNullException(nameof(y)));
            return this;
        }
        public NodeBuilder ZOrder(ValFiniteF64 zOrder) { _zOrder = zOrder ?? throw new ArgumentNullException(nameof(zOrder)); return this; }
        public NodeBuilder Selected(ValBool selected) { _selected = selected ?? throw new ArgumentNullException(nameof(selected)); return this; }
        public NodeBuilder Arg(ValString arg)
        {
            if (Kind != NodeKind.Button) throw new InvalidOperationException($"Arg is only supported on Button nodes (found {Kind}).");
            ButtonArg = arg ?? throw new ArgumentNullException(nameof(arg));
            return this;
        }
        public NodeBuilder StyleClass(string styleClass) { _styleClass = styleClass ?? throw new ArgumentNullException(nameof(styleClass)); return this; }
        public NodeBuilder Drag(DragConfig drag) { _drag = drag ?? throw new ArgumentNullException(nameof(drag)); return this; }
        public NodeBuilder Drag(
            ValString payload,
            CommandRef onDrop,
            bool hideOffSurface = false,
            double thresholdPx = 4.0,
            double? ghostOpacity = null,
            CommandRef? onDragStart = null,
            CommandRef? onCancel = null)
        {
            _drag = Ui.Drag(payload, onDrop, hideOffSurface, thresholdPx, ghostOpacity, onDragStart, onCancel);
            return this;
        }

        public NodeBuilder StrokePaint(FillPaint paint)
        {
            if (Kind != NodeKind.Plot) throw new InvalidOperationException($"StrokePaint is only supported on Plot nodes (found {Kind}).");
            PlotStrokePaint = paint ?? throw new ArgumentNullException(nameof(paint));
            return this;
        }

        public NodeBuilder FillPaint(FillPaint paint)
        {
            if (Kind != NodeKind.Plot) throw new InvalidOperationException($"FillPaint is only supported on Plot nodes (found {Kind}).");
            PlotFillPaint = paint ?? throw new ArgumentNullException(nameof(paint));
            return this;
        }

        public NodeBuilder StrokeWidth(ValFiniteF64 width)
        {
            if (Kind != NodeKind.Plot) throw new InvalidOperationException($"StrokeWidth is only supported on Plot nodes (found {Kind}).");
            PlotStrokeWidth = width ?? throw new ArgumentNullException(nameof(width));
            return this;
        }

        public NodeBuilder Glow(ValFiniteF64 offsetX, ValFiniteF64 offsetY, ValFiniteF64 blurPx, ColorVal color) =>
            Glow(new DropShadow(offsetX, offsetY, blurPx, color));

        public NodeBuilder Glow(DropShadow glow)
        {
            if (Kind != NodeKind.Plot) throw new InvalidOperationException($"Glow is only supported on Plot nodes (found {Kind}).");
            PlotGlow = glow ?? throw new ArgumentNullException(nameof(glow));
            return this;
        }

        public NodeBuilder Guides(ColorVal color)
        {
            if (Kind != NodeKind.Plot) throw new InvalidOperationException($"Guides is only supported on Plot nodes (found {Kind}).");
            PlotGuideColor = color ?? throw new ArgumentNullException(nameof(color));
            return this;
        }

        public NodeBuilder GuideColor(ColorVal color) => Guides(color);

        public NodeBuilder PeakMarker(bool enabled = true)
        {
            if (Kind != NodeKind.Plot) throw new InvalidOperationException($"PeakMarker is only supported on Plot nodes (found {Kind}).");
            PlotPeakMarker = enabled;
            return this;
        }

        public NodeBuilder ExtraSeries(params PlotSeries[] series)
        {
            if (Kind != NodeKind.Plot) throw new InvalidOperationException($"ExtraSeries is only supported on Plot nodes (found {Kind}).");
            PlotExtraSeries ??= new List<PlotSeries>();
            foreach (var s in series)
            {
                PlotExtraSeries.Add(s ?? throw new ArgumentNullException(nameof(series)));
            }
            return this;
        }

        private static StyleOverride BuildOverride(Action<StyleOverrideBuilder> configure)
        {
            if (configure is null) throw new ArgumentNullException(nameof(configure));
            var b = new StyleOverrideBuilder();
            configure(b);
            return b.Build();
        }

        internal NodeCommon BuildCommon()
        {
            InteractionStyles? states = _hover is null && _active is null && _focus is null && _disabled is null && _dragOver is null && _dragging is null && _selectedStyle is null
                ? null
                : new InteractionStyles(_hover, _active, _focus, _disabled, _dragOver, _dragging, _selectedStyle);
            return new NodeCommon(_id, _visible, _opacity, _a11yLabel, _tooltip, _hitMode, _cursor, states, _translate, _zOrder, _drag, _selected, _styleClass);
        }

        Node INodeBuilder.Build() => Build();

        internal Node? BuildTooltipNode() => _tooltipNode ?? _tooltipBuilder?.Build();

        internal virtual Node Build()
        {
            var common = BuildCommon();
            var children = ChildBuilders.Count == 0
                ? ImmutableArray<Node>.Empty
                : BuildChildren();
            var tooltipNode = BuildTooltipNode();

            return Kind switch
            {
                NodeKind.Box => new BoxNode(
                    common,
                    new BoxStyle(
                        BoxDisplay, BoxDirection, _wrap, _gap, _padding, _margin,
                        _size, _minSize, _maxSize, _position, _inset, _overflow,
                        _alignItems, _alignSelf, _alignContent, _justifyContent,
                        _grow, _shrink, _basis, _gridColumns, _gridRows,
                        _gridAutoFlow, _gridAutoRows, _gridAutoFillMin, _gridColSpan, _gridRowSpan),
                    new Paint(_bg, _border, _radii, ShadowVal),
                    _role,
                    children,
                    PointerCmd,
                    WheelCmd,
                    tooltipNode),
                NodeKind.Text => new TextNode(common, TextContent, TextStyleToken, TextWrap, TextMaxLines, TextSelectable, TextAxes, TextFeatures, TextPalette, TextEllipsis, TextSpans),
                NodeKind.Image => new ImageNode(common, TextStyleToken, TextSecondaryStr, ImageFitVal, TextContent, tooltipNode),
                NodeKind.Button => new ButtonNode(common, children, CommandPrimary!, BoolPrimary, BoolSecondary, tooltipNode, ButtonArg),
                NodeKind.Toggle => new ToggleNode(common, BoolPrimary, CommandPrimary!, EnabledVal),
                NodeKind.Slider => new SliderNode(common, NumMin, NumMax, NumStep, ScalarVal, CommandPrimary!, CommandSecondary, EnabledVal),
                NodeKind.TextInput => new TextInputNode(common, IsMultiline, InputKindVal, TextContent, TextSecondary, CommandPrimary!, CommandSecondary, EnabledVal, ReadOnlyVal, MaxLengthVal),
                NodeKind.Select => new SelectNode(common, Options!, BindVal!, CommandPrimary!, EnabledVal),
                NodeKind.Repeat => new RepeatNode(common, Collection!, KeyMember!, children[0]),
                NodeKind.Overlay => new OverlayNode(common, AnchorVal!, ModalVal, CommandPrimary!, children),
                NodeKind.Plot => new PlotNode(
                    common, BindVal!, PlotMarkVal, OptXMin, OptXMax, OptYMin, OptYMax, DimWidth, DimHeight, PointerCmd, WheelCmd,
                    PlotStrokePaint, PlotFillPaint, PlotStrokeWidth, PlotGlow, PlotGuideColor, PlotPeakMarker,
                    PlotExtraSeries is { Count: > 0 } ? PlotExtraSeries.ToImmutableArray() : null),
                NodeKind.Embed => new EmbedNode(common, TextStyleToken, TextSecondaryStr, NumMin, NumMax),
                NodeKind.Use => new UseNode(common, Composition!, Args),
                NodeKind.Slot => new SlotNode(SlotParam!),
                _ => throw new InvalidOperationException($"Unsupported node kind {Kind}."),
            };
        }

        private ImmutableArray<Node> BuildChildren()
        {
            var arr = ImmutableArray.CreateBuilder<Node>(ChildBuilders.Count);
            foreach (var child in ChildBuilders) arr.Add(child.Build());
            return arr.MoveToImmutable();
        }
    }

    /// <summary>Fluent builder for Thing 3 vector <see cref="PathNode"/>.</summary>
    public sealed class PathBuilder : INodeBuilder
    {
        private readonly NodeBuilder _inner;
        private readonly double _width;
        private readonly double _height;
        private readonly List<PathOp> _ops = new();
        private long? _cacheKey;
        private FillPaint? _fill;
        private StrokeStyle? _stroke;
        private FillPaint? _strokePaint;

        internal PathBuilder(AuthoringContext ctx, string id, double width, double height)
        {
            _inner = new NodeBuilder(id, NodeKind.Path, ctx);
            _width = width;
            _height = height;
        }

        public PathBuilder MoveTo(double x, double y) { _ops.Add(new PathMoveTo(x, y)); return this; }
        public PathBuilder LineTo(double x, double y) { _ops.Add(new PathLineTo(x, y)); return this; }
        public PathBuilder QuadTo(double cx, double cy, double x, double y) { _ops.Add(new PathQuadTo(cx, cy, x, y)); return this; }
        public PathBuilder CubicTo(double c1x, double c1y, double c2x, double c2y, double x, double y) { _ops.Add(new PathCubicTo(c1x, c1y, c2x, c2y, x, y)); return this; }
        public PathBuilder Close() { _ops.Add(PathOp.Close); return this; }
        public PathBuilder Line(double x0, double y0, double w0, double x1, double y1, double w1, StrokeCap? cap = null) { _ops.Add(new PathLine(x0, y0, w0, x1, y1, w1, cap ?? StrokeCap.Butt)); return this; }
        public PathBuilder Rect(double x, double y, double w, double h, double? strokeWidth = null) { _ops.Add(new PathRect(x, y, w, h, strokeWidth)); return this; }
        public PathBuilder Circle(double cx, double cy, double r, double? strokeWidth = null) { _ops.Add(new PathCircle(cx, cy, r, strokeWidth)); return this; }
        public PathBuilder RoundedRect(double x, double y, double w, double h, CornerRadii radii, double? strokeWidth = null) { _ops.Add(new PathRoundedRect(x, y, w, h, radii, strokeWidth)); return this; }

        public PathBuilder Arc(double cx, double cy, double r, double startRad, ValFiniteF64 endRad, ValFiniteF64 strokeWidth)
        {
            _ops.Add(new PathArc(
                cx,
                cy,
                r,
                startRad,
                endRad ?? throw new ArgumentNullException(nameof(endRad)),
                strokeWidth ?? throw new ArgumentNullException(nameof(strokeWidth))));
            return this;
        }

        public PathBuilder Fill(FillPaint fill) { _fill = fill ?? throw new ArgumentNullException(nameof(fill)); return this; }

        public PathBuilder Stroke(
            double width,
            FillPaint paint,
            StrokeCap? cap = null,
            StrokeJoin? join = null,
            double miterLimit = 4.0)
        {
            _stroke = new StrokeStyle(width, cap ?? StrokeCap.Butt, join ?? StrokeJoin.Miter, miterLimit);
            _strokePaint = paint ?? throw new ArgumentNullException(nameof(paint));
            return this;
        }

        public PathBuilder CacheKey(long? cacheKey) { _cacheKey = cacheKey; return this; }

        public PathBuilder Id(string id) { _inner.Id(id); return this; }
        public PathBuilder Visible(ValBool visible) { _inner.Visible(visible); return this; }
        public PathBuilder Opacity(ValOpacity opacity) { _inner.Opacity(opacity); return this; }
        public PathBuilder A11yLabel(ValString label) { _inner.A11yLabel(label); return this; }
        public PathBuilder Tooltip(ValString tooltip) { _inner.Tooltip(tooltip); return this; }
        public PathBuilder TooltipNode(Node node) { _inner.TooltipNode(node); return this; }
        public PathBuilder TooltipNode(Action<UiScope> build) { _inner.TooltipNode(build); return this; }
        public PathBuilder HitMode(HitMode hitMode) { _inner.HitMode(hitMode); return this; }
        public PathBuilder Cursor(CursorIcon cursor) { _inner.Cursor(cursor); return this; }
        public PathBuilder Shadow(ValFiniteF64 offsetX, ValFiniteF64 offsetY, ValFiniteF64 blurPx, ColorVal color) { _inner.Shadow(offsetX, offsetY, blurPx, color); return this; }
        public PathBuilder Shadow(DropShadow shadow) { _inner.Shadow(shadow); return this; }
        public PathBuilder OnPointer(CommandRef command) { _inner.OnPointer(command); return this; }
        public PathBuilder OnWheel(CommandRef command) { _inner.OnWheel(command); return this; }
        public PathBuilder Hover(Action<StyleOverrideBuilder> configure) { _inner.Hover(configure); return this; }
        public PathBuilder Active(Action<StyleOverrideBuilder> configure) { _inner.Active(configure); return this; }
        public PathBuilder Focus(Action<StyleOverrideBuilder> configure) { _inner.Focus(configure); return this; }
        public PathBuilder Disabled(Action<StyleOverrideBuilder> configure) { _inner.Disabled(configure); return this; }
        public PathBuilder DragOver(Action<StyleOverrideBuilder> configure) { _inner.DragOver(configure); return this; }
        public PathBuilder Dragging(Action<StyleOverrideBuilder> configure) { _inner.Dragging(configure); return this; }
        public PathBuilder SelectedStyle(Action<StyleOverrideBuilder> configure) { _inner.SelectedStyle(configure); return this; }
        public PathBuilder Translate(ValFiniteF64 x, ValFiniteF64 y) { _inner.Translate(x, y); return this; }
        public PathBuilder ZOrder(ValFiniteF64 zOrder) { _inner.ZOrder(zOrder); return this; }
        public PathBuilder Selected(ValBool selected) { _inner.Selected(selected); return this; }
        public PathBuilder StyleClass(string styleClass) { _inner.StyleClass(styleClass); return this; }
        public PathBuilder Drag(DragConfig drag) { _inner.Drag(drag); return this; }
        public PathBuilder Drag(
            ValString payload,
            CommandRef onDrop,
            bool hideOffSurface = false,
            double thresholdPx = 4.0,
            double? ghostOpacity = null,
            CommandRef? onDragStart = null,
            CommandRef? onCancel = null)
        {
            _inner.Drag(payload, onDrop, hideOffSurface, thresholdPx, ghostOpacity, onDragStart, onCancel);
            return this;
        }

        Node INodeBuilder.Build() => Build();

        internal Node Build() =>
            new PathNode(
                _inner.BuildCommon(),
                _width,
                _height,
                _ops.ToImmutableArray(),
                _cacheKey,
                _fill,
                _stroke,
                _strokePaint,
                _inner.ShadowVal,
                _inner.PointerCmd,
                _inner.WheelCmd,
                _inner.BuildTooltipNode());
    }

    /// <summary>Fluent builder for strictly static 0ms <see cref="StyleOverride"/> overrides.</summary>
    public sealed class StyleOverrideBuilder
    {
        private StaticFillPaint? _background;
        private StaticBorder? _border;
        private StaticCornerRadii? _radii;
        private StaticDropShadow? _shadow;
        private double? _opacity;
        private ColorRef? _textColor;
        private StaticFillPaint? _pathFill;
        private StaticFillPaint? _pathStrokePaint;
        private CursorIcon? _cursor;

        internal StyleOverrideBuilder() { }

        public StyleOverrideBuilder Bg(StaticFillPaint fill) { _background = fill ?? throw new ArgumentNullException(nameof(fill)); return this; }
        public StyleOverrideBuilder Border(double width, StaticFillPaint fill) { _border = new StaticBorder(fill ?? throw new ArgumentNullException(nameof(fill)), width); return this; }
        public StyleOverrideBuilder Radius(double all) { _radii = new StaticCornerRadii(all, all, all, all); return this; }
        public StyleOverrideBuilder Radius(double tl, double tr, double br, double bl) { _radii = new StaticCornerRadii(tl, tr, br, bl); return this; }
        public StyleOverrideBuilder Shadow(double offsetX, double offsetY, double blurPx, ColorRef color) { _shadow = new StaticDropShadow(offsetX, offsetY, blurPx, color); return this; }
        public StyleOverrideBuilder Opacity(double opacity) { _opacity = opacity; return this; }
        public StyleOverrideBuilder TextColor(ColorRef color) { _textColor = color ?? throw new ArgumentNullException(nameof(color)); return this; }
        public StyleOverrideBuilder PathFill(StaticFillPaint fill) { _pathFill = fill ?? throw new ArgumentNullException(nameof(fill)); return this; }
        public StyleOverrideBuilder PathStrokePaint(StaticFillPaint fill) { _pathStrokePaint = fill ?? throw new ArgumentNullException(nameof(fill)); return this; }
        public StyleOverrideBuilder Cursor(CursorIcon cursor) { _cursor = cursor ?? throw new ArgumentNullException(nameof(cursor)); return this; }

        internal StyleOverride Build() =>
            new(_background, _border, _radii, _shadow, _opacity, _textColor, _pathFill, _pathStrokePaint, _cursor);
    }

    /// <summary>Fluent builder for named reusable <see cref="StyleClass"/> definitions on a surface.</summary>
    public sealed class StyleClassBuilder
    {
        private readonly string _name;
        private StyleOverrideBuilder? _base;
        private StyleOverride? _hover;
        private StyleOverride? _active;
        private StyleOverride? _focus;
        private StyleOverride? _disabled;
        private StyleOverride? _dragOver;
        private StyleOverride? _dragging;
        private StyleOverride? _selected;

        internal StyleClassBuilder(string name)
        {
            _name = name;
        }

        private StyleOverrideBuilder BaseSlot() => _base ??= new StyleOverrideBuilder();

        public StyleClassBuilder Bg(StaticFillPaint fill) { BaseSlot().Bg(fill); return this; }
        public StyleClassBuilder Border(double width, StaticFillPaint fill) { BaseSlot().Border(width, fill); return this; }
        public StyleClassBuilder Radius(double all) { BaseSlot().Radius(all); return this; }
        public StyleClassBuilder Radius(double tl, double tr, double br, double bl) { BaseSlot().Radius(tl, tr, br, bl); return this; }
        public StyleClassBuilder Shadow(double offsetX, double offsetY, double blurPx, ColorRef color) { BaseSlot().Shadow(offsetX, offsetY, blurPx, color); return this; }
        public StyleClassBuilder Opacity(double opacity) { BaseSlot().Opacity(opacity); return this; }
        public StyleClassBuilder TextColor(ColorRef color) { BaseSlot().TextColor(color); return this; }
        public StyleClassBuilder PathFill(StaticFillPaint fill) { BaseSlot().PathFill(fill); return this; }
        public StyleClassBuilder PathStrokePaint(StaticFillPaint fill) { BaseSlot().PathStrokePaint(fill); return this; }
        public StyleClassBuilder Cursor(CursorIcon cursor) { BaseSlot().Cursor(cursor); return this; }

        public StyleClassBuilder Hover(Action<StyleOverrideBuilder> configure) { _hover = BuildOverride(configure); return this; }
        public StyleClassBuilder Active(Action<StyleOverrideBuilder> configure) { _active = BuildOverride(configure); return this; }
        public StyleClassBuilder Focus(Action<StyleOverrideBuilder> configure) { _focus = BuildOverride(configure); return this; }
        public StyleClassBuilder Disabled(Action<StyleOverrideBuilder> configure) { _disabled = BuildOverride(configure); return this; }
        public StyleClassBuilder DragOver(Action<StyleOverrideBuilder> configure) { _dragOver = BuildOverride(configure); return this; }
        public StyleClassBuilder Dragging(Action<StyleOverrideBuilder> configure) { _dragging = BuildOverride(configure); return this; }
        public StyleClassBuilder Selected(Action<StyleOverrideBuilder> configure) { _selected = BuildOverride(configure); return this; }

        private static StyleOverride BuildOverride(Action<StyleOverrideBuilder> configure)
        {
            if (configure is null) throw new ArgumentNullException(nameof(configure));
            var b = new StyleOverrideBuilder();
            configure(b);
            return b.Build();
        }

        internal StyleClass Build()
        {
            InteractionStyles? states = _hover is null && _active is null && _focus is null && _disabled is null && _dragOver is null && _dragging is null && _selected is null
                ? null
                : new InteractionStyles(_hover, _active, _focus, _disabled, _dragOver, _dragging, _selected);
            return new StyleClass(_name, _base?.Build(), states);
        }
    }
}
