using System;
using System.Collections.Immutable;
using System.Globalization;
using System.Linq.Expressions;
using GameCult.Thing.Contract.Authoring;

namespace GameCult.Thing.Contract.Authoring
{
    /// <summary>Ergonomic RGBA color value with strict <c>#RRGGBB</c> / <c>#RRGGBBAA</c> hex parsing.</summary>
    public readonly struct Rgba : IEquatable<Rgba>
    {
        public Rgba(byte r, byte g, byte b, byte a = 255)
        {
            R = r;
            G = g;
            B = b;
            A = a;
        }

        public byte R { get; }
        public byte G { get; }
        public byte B { get; }
        public byte A { get; }

        public static Rgba From(byte r, byte g, byte b, byte a = 255) => new(r, g, b, a);

        public static Rgba Hex(string hex)
        {
            if (hex is null || hex.Length is not (7 or 9) || hex[0] != '#')
            {
                throw new ArgumentException("Hex color must match '#RRGGBB' or '#RRGGBBAA'.", nameof(hex));
            }

            var r = ParseHexByte(hex, 1);
            var g = ParseHexByte(hex, 3);
            var b = ParseHexByte(hex, 5);
            var a = hex.Length == 9 ? ParseHexByte(hex, 7) : (byte)255;
            return new Rgba(r, g, b, a);
        }

        public ColorVal ToColorVal() => new ColorValRgba(R, G, B, A);
        public ColorRef ToColorRef() => new ColorRefRgba(R, G, B, A);

        public bool Equals(Rgba other) => R == other.R && G == other.G && B == other.B && A == other.A;
        public override bool Equals(object? obj) => obj is Rgba other && Equals(other);

        public override int GetHashCode() => HashCode.Combine(R, G, B, A);

        public override string ToString() => $"#{R:x2}{G:x2}{B:x2}{A:x2}";

        public static bool operator ==(Rgba left, Rgba right) => left.Equals(right);
        public static bool operator !=(Rgba left, Rgba right) => !left.Equals(right);

        private static byte ParseHexByte(string hex, int offset)
        {
            if (!byte.TryParse(hex.AsSpan(offset, 2), NumberStyles.AllowHexSpecifier, CultureInfo.InvariantCulture, out var value))
            {
                throw new ArgumentException("Hex color contains non-hexadecimal digits.", nameof(hex));
            }

            return value;
        }
    }

    /// <summary>Concise builders for Thing 3 reactive dimensions, tokens, parameters, and Repeat item bindings.</summary>
    public static class Val
    {
        public static DimensionVal Px(ValFiniteF64 value) => new DimensionValPx(value);
        public static DimensionVal Pct(ValFiniteF64 value) => new DimensionValPercent(value);
        public static DimensionVal Fr(ValFiniteF64 value) => new DimensionValFr(value);
        public static DimensionVal Auto => DimensionVal.Auto;
        public static DimensionVal Content => DimensionVal.Content;

        public static ColorRef Token(string name) => new ColorRefToken(name);
        public static ParamName Param(string name) => new(name);

        public static Bind Item(string memberName, Format? format = null)
        {
            if (string.IsNullOrWhiteSpace(memberName))
            {
                throw new ArgumentException("Member name must be non-empty.", nameof(memberName));
            }

            return new Bind(
                StateSource.Item,
                new MemberPath(ImmutableArray.Create<MemberStep>(new MemberName(memberName))),
                format);
        }

        public static Bind Item<TItem, TProp>(Expression<Func<TItem, TProp>> selector, Format? format = null) =>
            new(StateSource.Item, StateRef<TItem>.ResolveMemberPath(selector), format);
    }
}

namespace GameCult.Thing.Contract
{
    public abstract partial class ValString
    {
        public static implicit operator ValString(string value) => new ValStringConst(value);
        public static implicit operator ValString(Bind bind) =>
            bind is null ? throw new ArgumentNullException(nameof(bind)) : new ValStringBind(bind.Source, bind.Member, bind.Format, bind.Transform);
        public static implicit operator ValString(ParamName param) =>
            param is null ? throw new ArgumentNullException(nameof(param)) : new ValStringParam(param.Name);
    }

    public abstract partial class ValBool
    {
        public static implicit operator ValBool(bool value) => new ValBoolConst(value);
        public static implicit operator ValBool(Bind bind) =>
            bind is null ? throw new ArgumentNullException(nameof(bind)) : new ValBoolBind(bind.Source, bind.Member, bind.Format, bind.Transform);
        public static implicit operator ValBool(ParamName param) =>
            param is null ? throw new ArgumentNullException(nameof(param)) : new ValBoolParam(param.Name);
    }

    public abstract partial class ValFiniteF64
    {
        public static implicit operator ValFiniteF64(double value) => new ValFiniteF64Const(value);
        public static implicit operator ValFiniteF64(int value) => new ValFiniteF64Const(value);
        public static implicit operator ValFiniteF64(Bind bind) =>
            bind is null ? throw new ArgumentNullException(nameof(bind)) : new ValFiniteF64Bind(bind.Source, bind.Member, bind.Format, bind.Transform);
        public static implicit operator ValFiniteF64(ParamName param) =>
            param is null ? throw new ArgumentNullException(nameof(param)) : new ValFiniteF64Param(param.Name);
    }

    public abstract partial class ValOpacity
    {
        public static implicit operator ValOpacity(double value) => new ValOpacityConst(value);
        public static implicit operator ValOpacity(Bind bind) =>
            bind is null ? throw new ArgumentNullException(nameof(bind)) : new ValOpacityBind(bind.Source, bind.Member, bind.Format, bind.Transform);
        public static implicit operator ValOpacity(ParamName param) =>
            param is null ? throw new ArgumentNullException(nameof(param)) : new ValOpacityParam(param.Name);
    }

    public abstract partial class ColorRef
    {
        public static implicit operator ColorRef(Authoring.Rgba rgba) => new ColorRefRgba(rgba.R, rgba.G, rgba.B, rgba.A);
        public static implicit operator ColorRef(Rgba rgba) =>
            rgba is null ? throw new ArgumentNullException(nameof(rgba)) : new ColorRefRgba(rgba.R, rgba.G, rgba.B, rgba.A);
    }

    public abstract partial class ColorVal
    {
        public static implicit operator ColorVal(Authoring.Rgba rgba) => new ColorValRgba(rgba.R, rgba.G, rgba.B, rgba.A);
        public static implicit operator ColorVal(Rgba rgba) =>
            rgba is null ? throw new ArgumentNullException(nameof(rgba)) : new ColorValRgba(rgba.R, rgba.G, rgba.B, rgba.A);
        public static implicit operator ColorVal(ColorRef colorRef) => colorRef switch
        {
            null => throw new ArgumentNullException(nameof(colorRef)),
            ColorRefToken token => new ColorValToken(token.Name),
            ColorRefRgba rgba => new ColorValRgba(rgba.R, rgba.G, rgba.B, rgba.A),
            _ => throw new ArgumentException($"Unsupported ColorRef type: {colorRef.GetType().Name}", nameof(colorRef)),
        };
        public static implicit operator ColorVal(Bind bind) =>
            bind is null ? throw new ArgumentNullException(nameof(bind)) : new ColorValBind(bind.Source, bind.Member, bind.Format, bind.Transform);
        public static implicit operator ColorVal(ParamName param) =>
            param is null ? throw new ArgumentNullException(nameof(param)) : new ColorValParam(param.Name);
    }

    public abstract partial class DimensionVal
    {
        public static implicit operator DimensionVal(double px) => new DimensionValPx(new ValFiniteF64Const(px));
        public static implicit operator DimensionVal(int px) => new DimensionValPx(new ValFiniteF64Const(px));
        public static implicit operator DimensionVal(Bind bind) =>
            bind is null ? throw new ArgumentNullException(nameof(bind)) : new DimensionValPx(bind);
        public static implicit operator DimensionVal(ParamName param) =>
            param is null ? throw new ArgumentNullException(nameof(param)) : new DimensionValPx(param);
    }

    public abstract partial class CommandRef
    {
        public static implicit operator CommandRef(string id) => new CommandIdRef(id);
        public static implicit operator CommandRef(ParamName param) =>
            param is null ? throw new ArgumentNullException(nameof(param)) : new CommandRefParam(param.Name);
    }

    public abstract partial class FillPaint
    {
        public static implicit operator FillPaint(ColorVal color) => new SolidFill(color);
        public static implicit operator FillPaint(ColorRef colorRef) => new SolidFill(colorRef);
        public static implicit operator FillPaint(Authoring.Rgba rgba) => new SolidFill(rgba);
        public static implicit operator FillPaint(Rgba rgba) => new SolidFill(rgba);
        public static implicit operator FillPaint(Bind bind) => new SolidFill(bind);
        public static implicit operator FillPaint(ParamName param) => new SolidFill(param);
    }

    public abstract partial class StaticFillPaint
    {
        public static implicit operator StaticFillPaint(ColorRef colorRef) => new StaticSolidFill(colorRef);
        public static implicit operator StaticFillPaint(Authoring.Rgba rgba) => new StaticSolidFill(rgba);
        public static implicit operator StaticFillPaint(Rgba rgba) => new StaticSolidFill(rgba);
    }

    public sealed partial class WidgetManifest
    {
        public WidgetManifest AddCard(
            ProviderSurface surface,
            WidgetSpan span,
            string? id = null,
            string? title = null,
            int? order = null)
        {
            if (surface is null) throw new ArgumentNullException(nameof(surface));
            return AddCard(surface.Document, span, id, title, order);
        }

        public WidgetManifest AddCard(
            SurfaceDocument surface,
            WidgetSpan span,
            string? id = null,
            string? title = null,
            int? order = null)
        {
            if (surface is null) throw new ArgumentNullException(nameof(surface));
            return AddWidget(id ?? surface.Label, title ?? surface.Title, surface.RecordKey, span, order);
        }

        public WidgetManifest AllowModal(ProviderSurface surface)
        {
            if (surface is null) throw new ArgumentNullException(nameof(surface));
            return AllowModal(surface.RecordKey);
        }

        public WidgetManifest AllowModal(SurfaceDocument surface)
        {
            if (surface is null) throw new ArgumentNullException(nameof(surface));
            return AllowModal(surface.RecordKey);
        }
    }
}
