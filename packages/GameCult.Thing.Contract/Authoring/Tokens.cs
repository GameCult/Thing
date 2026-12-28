using System;
using System.Collections.Generic;

namespace GameCult.Thing.Contract.Authoring;

/// <summary>Typed color reference mapping to canonical <c>Theme::std()</c> tokens or literal RGBA.</summary>
public sealed class ColorToken
{
    private readonly ColorRef _value;

    private ColorToken(ColorRef value)
    {
        _value = value ?? throw new ArgumentNullException(nameof(value));
    }

    public static ColorToken Surface { get; } = Custom("thing.surface");
    public static ColorToken ControlText { get; } = Custom("thing.control.text");
    public static ColorToken ControlFill { get; } = Custom("thing.control.fill");
    public static ColorToken ControlBorder { get; } = Custom("thing.control.border");
    public static ColorToken ControlDisabled { get; } = Custom("thing.control.disabled");
    public static ColorToken ControlAccent { get; } = Custom("thing.control.accent");
    public static ColorToken Error { get; } = Custom("thing.error");
    public static ColorToken Placeholder { get; } = Custom("thing.placeholder");
    public static ColorToken Scrim { get; } = Custom("thing.scrim");
    public static ColorToken Focus { get; } = Custom("thing.focus");
    public static ColorToken Selection { get; } = Custom("thing.selection");
    public static ColorToken PlotMark { get; } = Custom("thing.plot.mark");
    public static ColorToken ScrollbarThumb { get; } = Custom("thing.scrollbar.thumb");
    public static ColorToken Caret { get; } = Custom("thing.caret");
    public static ColorToken Composition { get; } = Custom("thing.composition");

    public static ColorToken Custom(string name)
    {
        if (string.IsNullOrWhiteSpace(name)) throw new ArgumentException("Color token name must be non-empty.", nameof(name));
        return new ColorToken(new ThemeToken(name));
    }

    public static ColorToken FromRgba(byte r, byte g, byte b, byte a = 255) => new(new Rgba(r, g, b, a));

    public ColorRef ToColorRef() => _value;

    public static implicit operator ColorRef(ColorToken token)
    {
        if (token is null) throw new ArgumentNullException(nameof(token));
        return token._value;
    }
}

/// <summary>Typed text style token matching <c>Theme::std()</c> text styles.</summary>
public sealed class TextToken
{
    private TextToken(string name)
    {
        if (string.IsNullOrWhiteSpace(name)) throw new ArgumentException("Text token name must be non-empty.", nameof(name));
        Name = name;
    }

    public string Name { get; }

    public static TextToken Title { get; } = new("title");
    public static TextToken Body { get; } = new("body");
    public static TextToken Text { get; } = new("thing.text");
    public static TextToken Placeholder { get; } = new("thing.text.placeholder");

    public static TextToken Custom(string name) => new(name);

    public override string ToString() => Name;
}

/// <summary>Dimension factories for Thing layout styles.</summary>
public static class Dim
{
    public static Dimension Px(double value) => new DimensionPx(value);
    public static Dimension Percent(double value) => new DimensionPercent(value);
    public static Dimension Fr(double value) => new DimensionFr(value);
    public static Dimension Auto => new DimensionAuto();
    public static Dimension Content => new DimensionContent();
    public static Dimension Zero => new DimensionPx(0.0);
}

/// <summary>Edge thickness factories for padding, margin, and inset.</summary>
public static class Pad
{
    public static Edges Zero => All(0.0);

    public static Edges All(double px) => All(Dim.Px(px));

    public static Edges All(Dimension value)
    {
        if (value is null) throw new ArgumentNullException(nameof(value));
        return new Edges(value, value, value, value);
    }

    public static Edges Symmetric(double horizontalPx, double verticalPx) =>
        Symmetric(Dim.Px(horizontalPx), Dim.Px(verticalPx));

    public static Edges Symmetric(Dimension horizontal, Dimension vertical)
    {
        if (horizontal is null) throw new ArgumentNullException(nameof(horizontal));
        if (vertical is null) throw new ArgumentNullException(nameof(vertical));
        return new Edges(vertical, horizontal, vertical, horizontal);
    }

    public static Edges Only(Dimension? top = null, Dimension? right = null, Dimension? bottom = null, Dimension? left = null) =>
        new(top ?? Dim.Zero, right ?? Dim.Zero, bottom ?? Dim.Zero, left ?? Dim.Zero);
}

/// <summary>Ergonomic layout and paint options with Thing-compatible defaults.</summary>
public sealed class LayoutStyle
{
    public Display? Display { get; set; }
    public Direction? Direction { get; set; }
    public Wrap? Wrap { get; set; }
    public double? Gap { get; set; }
    public Dimension? GapX { get; set; }
    public Dimension? GapY { get; set; }
    public Edges? Padding { get; set; }
    public Edges? Margin { get; set; }
    public Edges? Inset { get; set; }
    public Dimension? Width { get; set; }
    public Dimension? Height { get; set; }
    public Dimension? MinWidth { get; set; }
    public Dimension? MinHeight { get; set; }
    public Dimension? MaxWidth { get; set; }
    public Dimension? MaxHeight { get; set; }
    public Position? Position { get; set; }
    public Overflow? Overflow { get; set; }
    public ItemAlign? AlignItems { get; set; }
    public ItemAlign? AlignSelf { get; set; }
    public ContentAlign? AlignContent { get; set; }
    public ContentAlign? JustifyContent { get; set; }
    public double Grow { get; set; }
    public double Shrink { get; set; } = 1.0;
    public Dimension? Basis { get; set; }
    public IReadOnlyList<Dimension>? GridColumns { get; set; }
    public IReadOnlyList<Dimension>? GridRows { get; set; }
    public GridAutoFlow? GridAutoFlow { get; set; }
    public Dimension? GridAutoRows { get; set; }
    public Dimension? GridAutoFillMin { get; set; }
    public int? GridColumnSpan { get; set; }
    public int? GridRowSpan { get; set; }

    public ColorToken? Background { get; set; }
    public ColorToken? BorderColor { get; set; }
    public double BorderWidth { get; set; }
    public double Radius { get; set; }
    public Role? Role { get; set; }

    internal BoxStyle ToBoxStyle(
        Display? defaultDisplay = null,
        Direction? defaultDirection = null,
        Dimension? defaultGapX = null,
        Dimension? defaultGapY = null,
        IReadOnlyList<Dimension>? defaultGridColumns = null,
        IReadOnlyList<Dimension>? defaultGridRows = null,
        Dimension? defaultWidth = null,
        Dimension? defaultHeight = null,
        GridAutoFlow? defaultGridAutoFlow = null,
        Dimension? defaultGridAutoRows = null,
        Dimension? defaultGridAutoFillMin = null,
        Display? forceDisplay = null,
        GridAutoFlow? forceGridAutoFlow = null)
    {
        var gapScalar = Gap.HasValue ? Dim.Px(Gap.Value) : null;
        var gapX = GapX ?? gapScalar ?? defaultGapX ?? Dim.Zero;
        var gapY = GapY ?? gapScalar ?? defaultGapY ?? Dim.Zero;

        return new BoxStyle(
            forceDisplay ?? Display ?? defaultDisplay ?? new DisplayFlex(),
            Direction ?? defaultDirection ?? new DirectionColumn(),
            Wrap ?? new WrapNoWrap(),
            new Size2(gapX, gapY),
            Padding ?? Pad.Zero,
            Margin ?? Pad.Zero,
            new Size2(Width ?? defaultWidth ?? Dim.Auto, Height ?? defaultHeight ?? Dim.Auto),
            new Size2(MinWidth ?? Dim.Zero, MinHeight ?? Dim.Zero),
            new Size2(MaxWidth ?? Dim.Auto, MaxHeight ?? Dim.Auto),
            Position ?? new PositionRelative(),
            Inset ?? new Edges(Dim.Auto, Dim.Auto, Dim.Auto, Dim.Auto),
            Overflow ?? new OverflowVisible(),
            AlignItems ?? new ItemAlignStretch(),
            AlignSelf ?? new ItemAlignAuto(),
            AlignContent ?? new ContentAlignStart(),
            JustifyContent ?? new ContentAlignStart(),
            Grow,
            Shrink,
            Basis ?? Dim.Auto,
            GridColumns ?? defaultGridColumns ?? Array.Empty<Dimension>(),
            GridRows ?? defaultGridRows ?? Array.Empty<Dimension>(),
            forceGridAutoFlow ?? GridAutoFlow ?? defaultGridAutoFlow ?? new GridAutoFlowRow(),
            GridAutoRows ?? defaultGridAutoRows ?? Dim.Auto,
            GridAutoFillMin ?? defaultGridAutoFillMin ?? Dim.Auto,
            GridColumnSpan ?? 0,
            GridRowSpan ?? 0);
    }

    internal Paint ToPaint(ColorToken? defaultBackground = null, ColorToken? defaultBorderColor = null, double defaultBorderWidth = 0.0, double defaultRadius = 0.0)
    {
        var bg = (Background ?? defaultBackground)?.ToColorRef();
        var borderColor = BorderColor ?? defaultBorderColor;
        var borderWidth = BorderColor is not null ? BorderWidth : (defaultBorderColor is not null ? (BorderWidth > 0 ? BorderWidth : defaultBorderWidth) : 0.0);
        Border? border = borderColor is not null ? new Border(borderColor.ToColorRef(), borderWidth) : null;
        var radius = Radius > 0 ? Radius : defaultRadius;
        return new Paint(bg, border, radius);
    }

    internal Role ToRole(Role? defaultRole = null) => Role ?? defaultRole ?? new RoleGroup();
}
