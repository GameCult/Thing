using System;
using System.Collections.Immutable;
using System.Globalization;
using System.Linq.Expressions;
using GameCult.Thing.Contract.Authoring;

namespace GameCult.Thing.Contract.Authoring
{
    /// <summary>Compile-time typed wrapper around <see cref="GameCult.Thing.Contract.Bind"/>.</summary>
    public readonly struct Bind<T> : IEquatable<Bind<T>>
    {
        internal Bind(Bind inner)
        {
            Inner = inner ?? throw new ArgumentNullException(nameof(inner));
        }

        internal Bind? Inner { get; }

        public Bind ToBind() =>
            Inner ?? throw new InvalidOperationException("Default Bind<T> has no underlying Bind.");

        public StateSource Source => ToBind().Source;
        public MemberPath Member => ToBind().Member;
        public Format? ValueFormat => ToBind().Format;
        public ValueTransform? Transform => ToBind().Transform;

        public static implicit operator Bind(Bind<T> bind) => bind.ToBind();

        public Bind<U> Nested<U>(Expression<Func<T, U>> selector)
        {
            var current = ToBind();
            if (current.Format is not null)
            {
                throw new InvalidOperationException("Cannot navigate Nested member after Format has been applied.");
            }

            if (current.Transform is not null)
            {
                throw new InvalidOperationException("Cannot navigate Nested member after ValueTransform has been applied.");
            }

            var extra = StateRef<T>.ResolveMemberPath(selector);
            return new Bind<U>(new Bind(
                current.Source,
                new MemberPath(current.Member.Steps.AddRange(extra.Steps)),
                null,
                null));
        }

        public Bind<string> Format(Format format)
        {
            if (format is null) throw new ArgumentNullException(nameof(format));
            var current = ToBind();
            if (current.Transform is not null)
            {
                throw new InvalidOperationException("Bind cannot set both format and transform.");
            }

            if (current.Format is not null)
            {
                throw new InvalidOperationException("Bind already has a Format.");
            }

            return new Bind<string>(new Bind(current.Source, current.Member, format, null));
        }

        public bool Equals(Bind<T> other) => Equals(Inner, other.Inner);
        public override bool Equals(object? obj) => obj is Bind<T> other && Equals(other);
        public override int GetHashCode() => Inner?.GetHashCode() ?? 0;
        public static bool operator ==(Bind<T> left, Bind<T> right) => left.Equals(right);
        public static bool operator !=(Bind<T> left, Bind<T> right) => !left.Equals(right);
    }

    /// <summary>Type-checked <see cref="ValueTransform"/> authoring extensions on <see cref="Bind{T}"/>.</summary>
    public static class BindExtensions
    {
        private static Bind<U> WithTransform<T, U>(Bind<T> bind, ValueTransform transform)
        {
            var inner = bind.ToBind();
            if (inner.Format is not null)
            {
                throw new InvalidOperationException("Bind cannot set both format and transform.");
            }

            if (inner.Transform is not null)
            {
                throw new InvalidOperationException("Bind already has a ValueTransform.");
            }

            return new Bind<U>(new Bind(inner.Source, inner.Member, null, transform));
        }

        private static Bind<double> MapRangeCore<T>(
            Bind<T> bind,
            double inMin,
            double inMax,
            double outMin,
            double outMax,
            bool clamp)
        {
            if (double.IsNaN(inMin) || double.IsInfinity(inMin))
            {
                throw new ArgumentOutOfRangeException(nameof(inMin), inMin, "LinearMap inMin must be finite.");
            }

            if (double.IsNaN(inMax) || double.IsInfinity(inMax))
            {
                throw new ArgumentOutOfRangeException(nameof(inMax), inMax, "LinearMap inMax must be finite.");
            }

            if (inMin == inMax)
            {
                throw new ArgumentOutOfRangeException(nameof(inMax), inMax, "LinearMap inMin and inMax must be distinct.");
            }

            return WithTransform<T, double>(bind, new LinearMap(inMin, inMax, outMin, outMax, clamp));
        }

        private static Bind<Rgba> ThresholdColorCore<T>(
            Bind<T> bind,
            Rgba defaultColor,
            (double Min, Rgba Color)[] stops)
        {
            if (stops is null) throw new ArgumentNullException(nameof(stops));
            var wireDefault = new Contract.Rgba(defaultColor.R, defaultColor.G, defaultColor.B, defaultColor.A);
            var wireStops = ImmutableArray.CreateBuilder<ColorStop>(stops.Length);
            foreach (var (min, color) in stops)
            {
                wireStops.Add(new ColorStop(min, new Contract.Rgba(color.R, color.G, color.B, color.A)));
            }

            return WithTransform<T, Rgba>(bind, new ThresholdColor(wireDefault, wireStops.MoveToImmutable()));
        }

        private static Bind<Rgba> ThresholdColorCore<T>(
            Bind<T> bind,
            Contract.Rgba defaultColor,
            (double Min, Contract.Rgba Color)[] stops)
        {
            if (defaultColor is null) throw new ArgumentNullException(nameof(defaultColor));
            if (stops is null) throw new ArgumentNullException(nameof(stops));
            var wireStops = ImmutableArray.CreateBuilder<ColorStop>(stops.Length);
            foreach (var (min, color) in stops)
            {
                if (color is null) throw new ArgumentException("ThresholdColor stop color cannot be null.", nameof(stops));
                wireStops.Add(new ColorStop(min, color));
            }

            return WithTransform<T, Rgba>(bind, new ThresholdColor(defaultColor, wireStops.MoveToImmutable()));
        }

        private static Bind<bool> CompareCore<T>(Bind<T> bind, CompareOp op, double value) =>
            WithTransform<T, bool>(bind, new CompareBool(op, value));

        public static Bind<double> MapRange(this Bind<double> bind, double inMin, double inMax, double outMin, double outMax, bool clamp = true) =>
            MapRangeCore(bind, inMin, inMax, outMin, outMax, clamp);
        public static Bind<double> MapRange(this Bind<float> bind, double inMin, double inMax, double outMin, double outMax, bool clamp = true) =>
            MapRangeCore(bind, inMin, inMax, outMin, outMax, clamp);
        public static Bind<double> MapRange(this Bind<int> bind, double inMin, double inMax, double outMin, double outMax, bool clamp = true) =>
            MapRangeCore(bind, inMin, inMax, outMin, outMax, clamp);
        public static Bind<double> MapRange(this Bind<long> bind, double inMin, double inMax, double outMin, double outMax, bool clamp = true) =>
            MapRangeCore(bind, inMin, inMax, outMin, outMax, clamp);

        public static Bind<Rgba> ThresholdColor(this Bind<double> bind, Rgba defaultColor, params (double Min, Rgba Color)[] stops) =>
            ThresholdColorCore(bind, defaultColor, stops);
        public static Bind<Rgba> ThresholdColor(this Bind<float> bind, Rgba defaultColor, params (double Min, Rgba Color)[] stops) =>
            ThresholdColorCore(bind, defaultColor, stops);
        public static Bind<Rgba> ThresholdColor(this Bind<int> bind, Rgba defaultColor, params (double Min, Rgba Color)[] stops) =>
            ThresholdColorCore(bind, defaultColor, stops);
        public static Bind<Rgba> ThresholdColor(this Bind<long> bind, Rgba defaultColor, params (double Min, Rgba Color)[] stops) =>
            ThresholdColorCore(bind, defaultColor, stops);

        public static Bind<Rgba> ThresholdColor(this Bind<double> bind, Contract.Rgba defaultColor, params (double Min, Contract.Rgba Color)[] stops) =>
            ThresholdColorCore(bind, defaultColor, stops);
        public static Bind<Rgba> ThresholdColor(this Bind<float> bind, Contract.Rgba defaultColor, params (double Min, Contract.Rgba Color)[] stops) =>
            ThresholdColorCore(bind, defaultColor, stops);
        public static Bind<Rgba> ThresholdColor(this Bind<int> bind, Contract.Rgba defaultColor, params (double Min, Contract.Rgba Color)[] stops) =>
            ThresholdColorCore(bind, defaultColor, stops);
        public static Bind<Rgba> ThresholdColor(this Bind<long> bind, Contract.Rgba defaultColor, params (double Min, Contract.Rgba Color)[] stops) =>
            ThresholdColorCore(bind, defaultColor, stops);

        public static Bind<bool> Gt(this Bind<double> bind, double value) => CompareCore(bind, CompareOp.Gt, value);
        public static Bind<bool> Gt(this Bind<float> bind, double value) => CompareCore(bind, CompareOp.Gt, value);
        public static Bind<bool> Gt(this Bind<int> bind, double value) => CompareCore(bind, CompareOp.Gt, value);
        public static Bind<bool> Gt(this Bind<long> bind, double value) => CompareCore(bind, CompareOp.Gt, value);

        public static Bind<bool> Gte(this Bind<double> bind, double value) => CompareCore(bind, CompareOp.Gte, value);
        public static Bind<bool> Gte(this Bind<float> bind, double value) => CompareCore(bind, CompareOp.Gte, value);
        public static Bind<bool> Gte(this Bind<int> bind, double value) => CompareCore(bind, CompareOp.Gte, value);
        public static Bind<bool> Gte(this Bind<long> bind, double value) => CompareCore(bind, CompareOp.Gte, value);

        public static Bind<bool> Lt(this Bind<double> bind, double value) => CompareCore(bind, CompareOp.Lt, value);
        public static Bind<bool> Lt(this Bind<float> bind, double value) => CompareCore(bind, CompareOp.Lt, value);
        public static Bind<bool> Lt(this Bind<int> bind, double value) => CompareCore(bind, CompareOp.Lt, value);
        public static Bind<bool> Lt(this Bind<long> bind, double value) => CompareCore(bind, CompareOp.Lt, value);

        public static Bind<bool> Lte(this Bind<double> bind, double value) => CompareCore(bind, CompareOp.Lte, value);
        public static Bind<bool> Lte(this Bind<float> bind, double value) => CompareCore(bind, CompareOp.Lte, value);
        public static Bind<bool> Lte(this Bind<int> bind, double value) => CompareCore(bind, CompareOp.Lte, value);
        public static Bind<bool> Lte(this Bind<long> bind, double value) => CompareCore(bind, CompareOp.Lte, value);

        public static Bind<bool> EqNum(this Bind<double> bind, double value) => CompareCore(bind, CompareOp.Eq, value);
        public static Bind<bool> EqNum(this Bind<float> bind, double value) => CompareCore(bind, CompareOp.Eq, value);
        public static Bind<bool> EqNum(this Bind<int> bind, double value) => CompareCore(bind, CompareOp.Eq, value);
        public static Bind<bool> EqNum(this Bind<long> bind, double value) => CompareCore(bind, CompareOp.Eq, value);

        public static Bind<bool> NeqNum(this Bind<double> bind, double value) => CompareCore(bind, CompareOp.Neq, value);
        public static Bind<bool> NeqNum(this Bind<float> bind, double value) => CompareCore(bind, CompareOp.Neq, value);
        public static Bind<bool> NeqNum(this Bind<int> bind, double value) => CompareCore(bind, CompareOp.Neq, value);
        public static Bind<bool> NeqNum(this Bind<long> bind, double value) => CompareCore(bind, CompareOp.Neq, value);

        public static Bind<bool> EqStr(this Bind<string> bind, string value)
        {
            if (value is null) throw new ArgumentNullException(nameof(value));
            return WithTransform<string, bool>(bind, new StringEq(value, invert: false));
        }

        public static Bind<bool> NeqStr(this Bind<string> bind, string value)
        {
            if (value is null) throw new ArgumentNullException(nameof(value));
            return WithTransform<string, bool>(bind, new StringEq(value, invert: true));
        }

        public static Bind<Rgba> AsColor(this Bind<string> bind)
        {
            var inner = bind.ToBind();
            if (inner.Format is not null)
            {
                throw new InvalidOperationException("AsColor cannot be called on a formatted Bind.");
            }

            if (inner.Transform is not null)
            {
                throw new InvalidOperationException("AsColor cannot be called on a transformed Bind.");
            }

            return new Bind<Rgba>(inner);
        }

        public static Bind<string> FormatNumber(this Bind<double> bind, int precision, bool percent = false, string? unit = null) =>
            bind.Format(new NumberFormat(precision, percent, unit));
        public static Bind<string> FormatNumber(this Bind<float> bind, int precision, bool percent = false, string? unit = null) =>
            bind.Format(new NumberFormat(precision, percent, unit));
        public static Bind<string> FormatNumber(this Bind<int> bind, int precision, bool percent = false, string? unit = null) =>
            bind.Format(new NumberFormat(precision, percent, unit));
        public static Bind<string> FormatNumber(this Bind<long> bind, int precision, bool percent = false, string? unit = null) =>
            bind.Format(new NumberFormat(precision, percent, unit));

        public static Bind<string> NumberFormat(this Bind<double> bind, int precision, bool percent = false, string? unit = null) =>
            bind.Format(new NumberFormat(precision, percent, unit));
        public static Bind<string> NumberFormat(this Bind<float> bind, int precision, bool percent = false, string? unit = null) =>
            bind.Format(new NumberFormat(precision, percent, unit));
        public static Bind<string> NumberFormat(this Bind<int> bind, int precision, bool percent = false, string? unit = null) =>
            bind.Format(new NumberFormat(precision, percent, unit));
        public static Bind<string> NumberFormat(this Bind<long> bind, int precision, bool percent = false, string? unit = null) =>
            bind.Format(new NumberFormat(precision, percent, unit));

        public static Bind<string> Duration(this Bind<double> bind) => bind.Format(Contract.Format.Duration);
        public static Bind<string> Duration(this Bind<float> bind) => bind.Format(Contract.Format.Duration);
        public static Bind<string> Duration(this Bind<int> bind) => bind.Format(Contract.Format.Duration);
        public static Bind<string> Duration(this Bind<long> bind) => bind.Format(Contract.Format.Duration);

        public static Bind<string> Timestamp(this Bind<double> bind) => bind.Format(Contract.Format.Timestamp);
        public static Bind<string> Timestamp(this Bind<float> bind) => bind.Format(Contract.Format.Timestamp);
        public static Bind<string> Timestamp(this Bind<int> bind) => bind.Format(Contract.Format.Timestamp);
        public static Bind<string> Timestamp(this Bind<long> bind) => bind.Format(Contract.Format.Timestamp);

        public static Bind<string> Affix(this Bind<string> bind, string prefix, string suffix) =>
            bind.Format(new AffixFormat(prefix, suffix));
        public static Bind<string> Affix(this Bind<double> bind, string prefix, string suffix) =>
            bind.Format(new AffixFormat(prefix, suffix));
        public static Bind<string> Affix(this Bind<float> bind, string prefix, string suffix) =>
            bind.Format(new AffixFormat(prefix, suffix));
        public static Bind<string> Affix(this Bind<int> bind, string prefix, string suffix) =>
            bind.Format(new AffixFormat(prefix, suffix));
        public static Bind<string> Affix(this Bind<long> bind, string prefix, string suffix) =>
            bind.Format(new AffixFormat(prefix, suffix));
    }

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

        public static Bind Item(string memberName)
        {
            if (string.IsNullOrWhiteSpace(memberName))
            {
                throw new ArgumentException("Member name must be non-empty.", nameof(memberName));
            }

            return new Bind(
                StateSource.Item,
                new MemberPath(ImmutableArray.Create<MemberStep>(new MemberName(memberName))),
                null);
        }

        public static Bind<string> Item(string memberName, Format format)
        {
            if (string.IsNullOrWhiteSpace(memberName))
            {
                throw new ArgumentException("Member name must be non-empty.", nameof(memberName));
            }

            return new Bind<string>(new Bind(
                StateSource.Item,
                new MemberPath(ImmutableArray.Create<MemberStep>(new MemberName(memberName))),
                format ?? throw new ArgumentNullException(nameof(format))));
        }

        public static Bind<TProp> Item<TProp>(string memberName)
        {
            if (string.IsNullOrWhiteSpace(memberName))
            {
                throw new ArgumentException("Member name must be non-empty.", nameof(memberName));
            }

            return new Bind<TProp>(new Bind(
                StateSource.Item,
                new MemberPath(ImmutableArray.Create<MemberStep>(new MemberName(memberName))),
                null));
        }

        public static Bind<TProp> Item<TItem, TProp>(Expression<Func<TItem, TProp>> selector) =>
            new(new Bind(StateSource.Item, StateRef<TItem>.ResolveMemberPath(selector), null));

        public static Bind<string> Item<TItem, TProp>(Expression<Func<TItem, TProp>> selector, Format format) =>
            new(new Bind(
                StateSource.Item,
                StateRef<TItem>.ResolveMemberPath(selector),
                format ?? throw new ArgumentNullException(nameof(format))));

        public static Bind<string> Item<TItem, TProp>(
            Expression<Func<TItem, TProp>> selector,
            int precision,
            bool percent = false,
            string? unit = null) =>
            new(new Bind(
                StateSource.Item,
                StateRef<TItem>.ResolveMemberPath(selector),
                new NumberFormat(precision, percent, unit)));
    }
}

namespace GameCult.Thing.Contract
{
    internal static class TypedBindHelpers
    {
        public static ValStringBind ToValStringBind<T>(Bind<T> bind)
        {
            var b = bind.ToBind();
            return new ValStringBind(b.Source, b.Member, b.Format, b.Transform);
        }

        public static ValBoolBind ToValBoolBind<T>(Bind<T> bind)
        {
            var b = bind.ToBind();
            return new ValBoolBind(b.Source, b.Member, b.Format, b.Transform);
        }

        public static ValFiniteF64Bind ToValF64Bind<T>(Bind<T> bind)
        {
            var b = bind.ToBind();
            return new ValFiniteF64Bind(b.Source, b.Member, b.Format, b.Transform);
        }

        public static ValOpacityBind ToValOpacityBind<T>(Bind<T> bind)
        {
            var b = bind.ToBind();
            return new ValOpacityBind(b.Source, b.Member, b.Format, b.Transform);
        }

        public static ColorValBind ToColorValBind<T>(Bind<T> bind)
        {
            var b = bind.ToBind();
            return new ColorValBind(b.Source, b.Member, b.Format, b.Transform);
        }
    }

    public abstract partial class ValString
    {
        public static implicit operator ValString(string value) => new ValStringConst(value);
        public static implicit operator ValString(Bind<string> bind) => TypedBindHelpers.ToValStringBind(bind);
        public static implicit operator ValString(ParamName param) =>
            param is null ? throw new ArgumentNullException(nameof(param)) : new ValStringParam(param.Name);
    }

    public abstract partial class ValBool
    {
        public static implicit operator ValBool(bool value) => new ValBoolConst(value);
        public static implicit operator ValBool(Bind<bool> bind) => TypedBindHelpers.ToValBoolBind(bind);
        public static implicit operator ValBool(ParamName param) =>
            param is null ? throw new ArgumentNullException(nameof(param)) : new ValBoolParam(param.Name);
    }

    public abstract partial class ValFiniteF64
    {
        public static implicit operator ValFiniteF64(double value) => new ValFiniteF64Const(value);
        public static implicit operator ValFiniteF64(int value) => new ValFiniteF64Const(value);
        public static implicit operator ValFiniteF64(Bind<double> bind) => TypedBindHelpers.ToValF64Bind(bind);
        public static implicit operator ValFiniteF64(Bind<float> bind) => TypedBindHelpers.ToValF64Bind(bind);
        public static implicit operator ValFiniteF64(Bind<int> bind) => TypedBindHelpers.ToValF64Bind(bind);
        public static implicit operator ValFiniteF64(Bind<long> bind) => TypedBindHelpers.ToValF64Bind(bind);
        public static implicit operator ValFiniteF64(ParamName param) =>
            param is null ? throw new ArgumentNullException(nameof(param)) : new ValFiniteF64Param(param.Name);
    }

    public abstract partial class ValOpacity
    {
        public static implicit operator ValOpacity(double value) => new ValOpacityConst(value);
        public static implicit operator ValOpacity(Bind<double> bind) => TypedBindHelpers.ToValOpacityBind(bind);
        public static implicit operator ValOpacity(Bind<float> bind) => TypedBindHelpers.ToValOpacityBind(bind);
        public static implicit operator ValOpacity(Bind<int> bind) => TypedBindHelpers.ToValOpacityBind(bind);
        public static implicit operator ValOpacity(Bind<long> bind) => TypedBindHelpers.ToValOpacityBind(bind);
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
        public static implicit operator ColorVal(Bind<Authoring.Rgba> bind) => TypedBindHelpers.ToColorValBind(bind);
        public static implicit operator ColorVal(Bind<Rgba> bind) => TypedBindHelpers.ToColorValBind(bind);
        public static implicit operator ColorVal(Bind<ColorRef> bind) => TypedBindHelpers.ToColorValBind(bind);
        public static implicit operator ColorVal(Bind<string> bind) => TypedBindHelpers.ToColorValBind(bind);
        public static implicit operator ColorVal(ParamName param) =>
            param is null ? throw new ArgumentNullException(nameof(param)) : new ColorValParam(param.Name);
    }

    public abstract partial class DimensionVal
    {
        public static implicit operator DimensionVal(double px) => new DimensionValPx(new ValFiniteF64Const(px));
        public static implicit operator DimensionVal(int px) => new DimensionValPx(new ValFiniteF64Const(px));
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
        public static implicit operator FillPaint(Bind<Authoring.Rgba> bind) => new SolidFill(bind);
        public static implicit operator FillPaint(Bind<Rgba> bind) => new SolidFill(bind);
        public static implicit operator FillPaint(Bind<ColorRef> bind) => new SolidFill(bind);
        public static implicit operator FillPaint(Bind<string> bind) => new SolidFill(bind);
        public static implicit operator FillPaint(ParamName param) => new SolidFill(param);
    }

    public abstract partial class StaticFillPaint
    {
        public static implicit operator StaticFillPaint(ColorRef colorRef) => new StaticSolidFill(colorRef);
        public static implicit operator StaticFillPaint(Authoring.Rgba rgba) => new StaticSolidFill(rgba);
        public static implicit operator StaticFillPaint(Rgba rgba) => new StaticSolidFill(rgba);
    }

    public sealed partial class TextSpan
    {
        public static TextSpan Of(
            ValString text,
            string? styleToken = null,
            ColorVal? color = null,
            bool? bold = null,
            bool? italic = null,
            bool? underline = null) =>
            new(text ?? throw new ArgumentNullException(nameof(text)), styleToken, color, bold, italic, underline);

        public static TextSpan Bind(
            Bind bind,
            string? styleToken = null,
            ColorVal? color = null,
            bool? bold = null,
            bool? italic = null,
            bool? underline = null)
        {
            if (bind is null) throw new ArgumentNullException(nameof(bind));
            return new(
                new ValStringBind(bind.Source, bind.Member, bind.Format, bind.Transform),
                styleToken,
                color,
                bold,
                italic,
                underline);
        }

        public static TextSpan Bind<T>(
            Authoring.Bind<T> bind,
            string? styleToken = null,
            ColorVal? color = null,
            bool? bold = null,
            bool? italic = null,
            bool? underline = null) =>
            Bind(bind.ToBind(), styleToken, color, bold, italic, underline);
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
