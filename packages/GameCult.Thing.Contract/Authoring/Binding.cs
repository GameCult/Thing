using System;
using System.Collections.Generic;
using System.Collections.Immutable;
using System.Linq;
using System.Linq.Expressions;
using System.Reflection;
using GameCult.Caching;
using MessagePack;

namespace GameCult.Thing.Contract.Authoring;

internal static class AstMemberBinder
{
    private readonly struct AstSegment
    {
        public AstSegment(MemberInfo member)
        {
            Member = member;
            Index = -1;
        }

        public AstSegment(int index)
        {
            Member = null;
            Index = index;
        }

        public MemberInfo? Member { get; }
        public int Index { get; }
        public bool IsMember => Member is not null;
    }

    internal static (MemberPath Path, MemberInfo? LeafMember) ResolvePath(
        LambdaExpression selector,
        Type sourceType,
        bool topLevelDocumentMembers,
        bool allowEmptyPath,
        IReadOnlyList<CultDocumentMemberView>? declaredMembers)
    {
        if (selector is null) throw new ArgumentNullException(nameof(selector));
        if (selector.Parameters.Count != 1)
        {
            throw new ArgumentException("Selector must have exactly one parameter.", nameof(selector));
        }

        var rootParam = selector.Parameters[0];
        var segments = new List<AstSegment>();
        Expression? current = selector.Body;

        while (current is not null && current != rootParam)
        {
            switch (current)
            {
                case MemberExpression memberExpr:
                    if (memberExpr.Expression is null)
                    {
                        throw new ArgumentException("Selector cannot reference static members.", nameof(selector));
                    }

                    segments.Add(new AstSegment(memberExpr.Member));
                    current = memberExpr.Expression;
                    break;

                case BinaryExpression { NodeType: ExpressionType.ArrayIndex } arrayIndex:
                    segments.Add(new AstSegment(ExtractConstantIndex(arrayIndex.Right, nameof(selector))));
                    current = arrayIndex.Left;
                    break;

                case MethodCallExpression { Method.Name: "get_Item", Object: not null, Arguments.Count: 1 } getItem:
                    segments.Add(new AstSegment(ExtractConstantIndex(getItem.Arguments[0], nameof(selector))));
                    current = getItem.Object;
                    break;

                case IndexExpression { Object: not null, Arguments.Count: 1 } indexExpr:
                    segments.Add(new AstSegment(ExtractConstantIndex(indexExpr.Arguments[0], nameof(selector))));
                    current = indexExpr.Object;
                    break;

                default:
                    throw new ArgumentException(
                        "Selector must be a chain of member accesses and constant integer indexers.",
                        nameof(selector));
            }
        }

        if (current != rootParam)
        {
            throw new ArgumentException("Selector must start from the lambda parameter.", nameof(selector));
        }

        if (segments.Count == 0)
        {
            if (!allowEmptyPath)
            {
                throw new ArgumentException("Selector must access at least one member on the state document.", nameof(selector));
            }

            return (new MemberPath(Array.Empty<MemberStep>()), null);
        }

        segments.Reverse();
        var steps = new List<MemberStep>(segments.Count);

        for (var i = 0; i < segments.Count; i++)
        {
            var seg = segments[i];
            if (i == 0 && topLevelDocumentMembers)
            {
                if (!seg.IsMember || seg.Member is null)
                {
                    throw new ArgumentException("Top-level document selector must begin with a member access.", nameof(selector));
                }

                var member = seg.Member;
                if (member.IsDefined(typeof(IgnoreMemberAttribute), inherit: true))
                {
                    throw new ArgumentException($"Member '{sourceType.Name}.{member.Name}' is marked [IgnoreMember] and cannot be bound.", nameof(selector));
                }

                var declared = declaredMembers ?? ThingWire.Default.SchemaMembers(sourceType);
                if (!declared.Any(m => string.Equals(m.MemberName, member.Name, StringComparison.Ordinal)))
                {
                    throw new ArgumentException(
                        $"Member '{sourceType.Name}.{member.Name}' is not a declared CultDocument member.",
                        nameof(selector));
                }

                steps.Add(new MemberName(member.Name));
            }
            else if (seg.IsMember && seg.Member is not null)
            {
                var member = seg.Member;
                if (member.IsDefined(typeof(IgnoreMemberAttribute), inherit: true))
                {
                    throw new ArgumentException($"Member '{member.DeclaringType?.Name}.{member.Name}' is marked [IgnoreMember] and cannot be bound.", nameof(selector));
                }

                var keyAttr = member.GetCustomAttribute<KeyAttribute>(inherit: true);
                if (keyAttr?.IntKey is not int slot)
                {
                    throw new ArgumentException(
                        $"Nested member '{member.DeclaringType?.Name}.{member.Name}' must carry an integer [Key(n)] attribute.",
                        nameof(selector));
                }

                steps.Add(new MemberIndex(slot));
            }
            else
            {
                steps.Add(new MemberIndex(seg.Index));
            }
        }

        var leafMember = segments[segments.Count - 1].Member;
        return (new MemberPath(steps), leafMember);
    }

    private static int ExtractConstantIndex(Expression indexExpr, string paramName)
    {
        if (indexExpr is ConstantExpression { Value: int index })
        {
            if (index < 0)
            {
                throw new ArgumentException("Collection index in selector must be non-negative.", paramName);
            }

            return index;
        }

        throw new ArgumentException("Collection index in selector must be a constant integer.", paramName);
    }
}

/// <summary>Typed handle to a <c>[CultDocument]</c> state record published by a provider.</summary>
public sealed class StateHandle<T> where T : class
{
    private readonly IReadOnlyList<CultDocumentMemberView>? _declaredMembers;

    public StateHandle(string key, string? providerId = null)
        : this(key, providerId, null)
    {
    }

    internal StateHandle(string key, string? providerId, IReadOnlyList<CultDocumentMemberView>? declaredMembers)
    {
        if (string.IsNullOrWhiteSpace(key)) throw new ArgumentException("State key must be non-empty.", nameof(key));
        Schema = ThingWire.StateSchemaOf<T>();
        Key = key;
        ProviderId = providerId;
        _declaredMembers = declaredMembers;
        Source = new StateRef(providerId, Schema, key);
    }

    public string Key { get; }
    public string Schema { get; }
    public string? ProviderId { get; }
    public StateSource Source { get; }

    /// <summary>Binds a member (or nested member path) of <typeparamref name="T"/> via pure AST inspection.</summary>
    public BoundValue<TVal> Bind<TVal>(Expression<Func<T, TVal>> selector)
    {
        var (path, leaf) = AstMemberBinder.ResolvePath(
            selector,
            typeof(T),
            topLevelDocumentMembers: true,
            allowEmptyPath: false,
            _declaredMembers);
        return new BoundValue<TVal>(Source, path, leaf);
    }

    public CollectionRef<TItem> Collection<TItem>(Expression<Func<T, IReadOnlyList<TItem>>> selector) =>
        CollectionCore<TItem>(selector);

    public CollectionRef<TItem> Collection<TItem>(Expression<Func<T, ImmutableArray<TItem>>> selector) =>
        CollectionCore<TItem>(selector);

    public CollectionRef<TItem> Collection<TItem>(Expression<Func<T, List<TItem>>> selector) =>
        CollectionCore<TItem>(selector);

    public CollectionRef<TItem> Collection<TItem>(Expression<Func<T, TItem[]>> selector) =>
        CollectionCore<TItem>(selector);

    private CollectionRef<TItem> CollectionCore<TItem>(LambdaExpression selector)
    {
        var (path, _) = AstMemberBinder.ResolvePath(
            selector,
            typeof(T),
            topLevelDocumentMembers: true,
            allowEmptyPath: false,
            _declaredMembers);
        return new CollectionRef<TItem>(new CollectionSourceMember(Source, path, null), isRecordSource: false);
    }
}

/// <summary>Typed handle to the current item inside a <c>Repeat</c> template.</summary>
public sealed class ItemStateHandle<TItem>
{
    private readonly IReadOnlyList<CultDocumentMemberView>? _declaredMembers;

    internal ItemStateHandle(bool isRecordSource, IReadOnlyList<CultDocumentMemberView>? declaredMembers = null)
    {
        IsRecordSource = isRecordSource;
        _declaredMembers = declaredMembers;
        Source = new StateSourceItem();
    }

    public bool IsRecordSource { get; }
    public StateSource Source { get; }

    /// <summary>Binds a member of the repeat item (or <c>x =&gt; x</c> for scalar items) via pure AST inspection.</summary>
    public BoundValue<TVal> Bind<TVal>(Expression<Func<TItem, TVal>> selector)
    {
        var (path, leaf) = AstMemberBinder.ResolvePath(
            selector,
            typeof(TItem),
            topLevelDocumentMembers: IsRecordSource,
            allowEmptyPath: true,
            _declaredMembers);
        return new BoundValue<TVal>(Source, path, leaf);
    }

    public CollectionRef<TChild> Collection<TChild>(Expression<Func<TItem, IReadOnlyList<TChild>>> selector) =>
        CollectionCore<TChild>(selector);

    public CollectionRef<TChild> Collection<TChild>(Expression<Func<TItem, ImmutableArray<TChild>>> selector) =>
        CollectionCore<TChild>(selector);

    public CollectionRef<TChild> Collection<TChild>(Expression<Func<TItem, List<TChild>>> selector) =>
        CollectionCore<TChild>(selector);

    public CollectionRef<TChild> Collection<TChild>(Expression<Func<TItem, TChild[]>> selector) =>
        CollectionCore<TChild>(selector);

    private CollectionRef<TChild> CollectionCore<TChild>(LambdaExpression selector)
    {
        var (path, _) = AstMemberBinder.ResolvePath(
            selector,
            typeof(TItem),
            topLevelDocumentMembers: IsRecordSource,
            allowEmptyPath: false,
            _declaredMembers);
        return new CollectionRef<TChild>(new CollectionSourceMember(Source, path, null), isRecordSource: false);
    }
}

/// <summary>Typed reference to a record stream or member collection for <c>Repeat</c> and <c>BoundOptions</c>.</summary>
public sealed class CollectionRef<TItem>
{
    internal CollectionRef(CollectionSource source, bool isRecordSource, IReadOnlyList<CultDocumentMemberView>? recordMembers = null)
    {
        Source = source ?? throw new ArgumentNullException(nameof(source));
        IsRecordSource = isRecordSource;
        RecordMembers = recordMembers;
    }

    public CollectionSource Source { get; }
    public bool IsRecordSource { get; }
    internal IReadOnlyList<CultDocumentMemberView>? RecordMembers { get; }
}

/// <summary>Strongly-typed pointer to a member within a Thing state source.</summary>
public sealed class BoundValue<TVal>
{
    internal BoundValue(StateSource source, MemberPath path, MemberInfo? member)
    {
        Source = source ?? throw new ArgumentNullException(nameof(source));
        Path = path ?? throw new ArgumentNullException(nameof(path));
        Member = member;
    }

    public StateSource Source { get; }
    public MemberPath Path { get; }
    internal MemberInfo? Member { get; }

    public Bind ToBind(Format? format = null) => new(Source, Path, format);
}

/// <summary>A bound value paired with a wire <see cref="Format"/> that safely converts it to display text.</summary>
public sealed class FormattedValue
{
    internal FormattedValue(StateSource source, MemberPath path, Format format, MemberInfo? member)
    {
        Source = source ?? throw new ArgumentNullException(nameof(source));
        Path = path ?? throw new ArgumentNullException(nameof(path));
        Format = format ?? throw new ArgumentNullException(nameof(format));
        Member = member;
    }

    public StateSource Source { get; }
    public MemberPath Path { get; }
    public Format Format { get; }
    internal MemberInfo? Member { get; }

    public Bind ToBind() => new(Source, Path, Format);
    public TextSource ToTextSource() => new TextSourceBound(Source, Path, Format);
}

/// <summary>
/// Text value for UI sites: accepts string literals, <c>BoundValue&lt;string&gt;</c>, or explicitly
/// formatted values (<see cref="FormattedValue"/>). Unformatted numeric or boolean bindings do not convert.
/// </summary>
public sealed class UiText
{
    internal UiText(TextSource source, MemberInfo? member = null)
    {
        Source = source ?? throw new ArgumentNullException(nameof(source));
        Member = member;
    }

    public TextSource Source { get; }
    internal MemberInfo? Member { get; }

    public TextSource ToTextSource() => Source;

    public static implicit operator UiText(string value)
    {
        if (value is null) throw new ArgumentNullException(nameof(value));
        return new UiText(new TextLiteral(value));
    }

    public static implicit operator UiText(BoundValue<string> bound)
    {
        if (bound is null) throw new ArgumentNullException(nameof(bound));
        return new UiText(new TextSourceBound(bound.Source, bound.Path, null), bound.Member);
    }

    public static implicit operator UiText(FormattedValue formatted)
    {
        if (formatted is null) throw new ArgumentNullException(nameof(formatted));
        return new UiText(formatted.ToTextSource(), formatted.Member);
    }
}

/// <summary>Boolean value for UI sites: accepts <c>bool</c> or <c>BoundValue&lt;bool&gt;</c>.</summary>
public sealed class UiBool
{
    internal UiBool(BoolSource source, MemberInfo? member = null)
    {
        Source = source ?? throw new ArgumentNullException(nameof(source));
        Member = member;
    }

    public BoolSource Source { get; }
    internal MemberInfo? Member { get; }

    public BoolSource ToBoolSource() => Source;

    public static implicit operator UiBool(bool value) => new(new BoolLiteral(value));

    public static implicit operator UiBool(BoundValue<bool> bound)
    {
        if (bound is null) throw new ArgumentNullException(nameof(bound));
        return new UiBool(new BoolSourceBound(bound.Source, bound.Path, null), bound.Member);
    }
}

/// <summary>Numeric value for UI sites: accepts numbers or numeric <c>BoundValue&lt;T&gt;</c>.</summary>
public sealed class UiNumber
{
    internal UiNumber(NumberSource source, MemberInfo? member = null)
    {
        Source = source ?? throw new ArgumentNullException(nameof(source));
        Member = member;
    }

    public NumberSource Source { get; }
    internal MemberInfo? Member { get; }

    public NumberSource ToNumberSource() => Source;

    private static UiNumber FromBound<T>(BoundValue<T> bound)
    {
        if (bound is null) throw new ArgumentNullException(nameof(bound));
        return new UiNumber(new NumberSourceBound(bound.Source, bound.Path, null), bound.Member);
    }

    public static implicit operator UiNumber(double value) => new(new NumberLiteral(value));
    public static implicit operator UiNumber(float value) => new(new NumberLiteral(value));
    public static implicit operator UiNumber(int value) => new(new NumberLiteral(value));
    public static implicit operator UiNumber(long value) => new(new NumberLiteral(value));
    public static implicit operator UiNumber(short value) => new(new NumberLiteral(value));
    public static implicit operator UiNumber(byte value) => new(new NumberLiteral(value));
    public static implicit operator UiNumber(sbyte value) => new(new NumberLiteral(value));
    public static implicit operator UiNumber(uint value) => new(new NumberLiteral(value));
    public static implicit operator UiNumber(ushort value) => new(new NumberLiteral(value));
    public static implicit operator UiNumber(ulong value) => new(new NumberLiteral(value));
    public static implicit operator UiNumber(decimal value) => new(new NumberLiteral((double)value));

    public static implicit operator UiNumber(BoundValue<double> bound) => FromBound(bound);
    public static implicit operator UiNumber(BoundValue<float> bound) => FromBound(bound);
    public static implicit operator UiNumber(BoundValue<int> bound) => FromBound(bound);
    public static implicit operator UiNumber(BoundValue<long> bound) => FromBound(bound);
    public static implicit operator UiNumber(BoundValue<short> bound) => FromBound(bound);
    public static implicit operator UiNumber(BoundValue<byte> bound) => FromBound(bound);
    public static implicit operator UiNumber(BoundValue<sbyte> bound) => FromBound(bound);
    public static implicit operator UiNumber(BoundValue<uint> bound) => FromBound(bound);
    public static implicit operator UiNumber(BoundValue<ushort> bound) => FromBound(bound);
    public static implicit operator UiNumber(BoundValue<ulong> bound) => FromBound(bound);
    public static implicit operator UiNumber(BoundValue<decimal> bound) => FromBound(bound);
}

/// <summary>Numeric list binding for <c>Plot</c> series.</summary>
public sealed class UiSeries
{
    internal UiSeries(StateSource source, MemberPath path, MemberInfo? member = null)
    {
        Source = source ?? throw new ArgumentNullException(nameof(source));
        Path = path ?? throw new ArgumentNullException(nameof(path));
        Member = member;
    }

    public StateSource Source { get; }
    public MemberPath Path { get; }
    internal MemberInfo? Member { get; }

    public Bind ToBind() => new(Source, Path, null);

    private static UiSeries FromBound<T>(BoundValue<T> bound)
    {
        if (bound is null) throw new ArgumentNullException(nameof(bound));
        return new UiSeries(bound.Source, bound.Path, bound.Member);
    }

    public static implicit operator UiSeries(BoundValue<double[]> bound) => FromBound(bound);
    public static implicit operator UiSeries(BoundValue<List<double>> bound) => FromBound(bound);
    public static implicit operator UiSeries(BoundValue<ImmutableArray<double>> bound) => FromBound(bound);
    public static implicit operator UiSeries(BoundValue<IReadOnlyList<double>> bound) => FromBound(bound);

    public static implicit operator UiSeries(BoundValue<float[]> bound) => FromBound(bound);
    public static implicit operator UiSeries(BoundValue<List<float>> bound) => FromBound(bound);
    public static implicit operator UiSeries(BoundValue<ImmutableArray<float>> bound) => FromBound(bound);
    public static implicit operator UiSeries(BoundValue<IReadOnlyList<float>> bound) => FromBound(bound);

    public static implicit operator UiSeries(BoundValue<int[]> bound) => FromBound(bound);
    public static implicit operator UiSeries(BoundValue<List<int>> bound) => FromBound(bound);
    public static implicit operator UiSeries(BoundValue<ImmutableArray<int>> bound) => FromBound(bound);
    public static implicit operator UiSeries(BoundValue<IReadOnlyList<int>> bound) => FromBound(bound);

    public static implicit operator UiSeries(BoundValue<long[]> bound) => FromBound(bound);
    public static implicit operator UiSeries(BoundValue<List<long>> bound) => FromBound(bound);
    public static implicit operator UiSeries(BoundValue<ImmutableArray<long>> bound) => FromBound(bound);
    public static implicit operator UiSeries(BoundValue<IReadOnlyList<long>> bound) => FromBound(bound);
}

/// <summary>Explicit formatting extensions for <see cref="BoundValue{TVal}"/>.</summary>
public static class BoundValueExtensions
{
    private static FormattedValue WithFormat<T>(BoundValue<T> bound, Format format)
    {
        if (bound is null) throw new ArgumentNullException(nameof(bound));
        if (format is null) throw new ArgumentNullException(nameof(format));
        return new FormattedValue(bound.Source, bound.Path, format, bound.Member);
    }

    private static FormattedValue WithNumberFormat<T>(BoundValue<T> bound, int precision, bool percent, string? unit) =>
        WithFormat(bound, new NumberFormat(precision, percent, unit));

    public static FormattedValue Format(this BoundValue<byte> bound, int precision = 0, bool percent = false, string? unit = null) => WithNumberFormat(bound, precision, percent, unit);
    public static FormattedValue Format(this BoundValue<sbyte> bound, int precision = 0, bool percent = false, string? unit = null) => WithNumberFormat(bound, precision, percent, unit);
    public static FormattedValue Format(this BoundValue<short> bound, int precision = 0, bool percent = false, string? unit = null) => WithNumberFormat(bound, precision, percent, unit);
    public static FormattedValue Format(this BoundValue<ushort> bound, int precision = 0, bool percent = false, string? unit = null) => WithNumberFormat(bound, precision, percent, unit);
    public static FormattedValue Format(this BoundValue<int> bound, int precision = 0, bool percent = false, string? unit = null) => WithNumberFormat(bound, precision, percent, unit);
    public static FormattedValue Format(this BoundValue<uint> bound, int precision = 0, bool percent = false, string? unit = null) => WithNumberFormat(bound, precision, percent, unit);
    public static FormattedValue Format(this BoundValue<long> bound, int precision = 0, bool percent = false, string? unit = null) => WithNumberFormat(bound, precision, percent, unit);
    public static FormattedValue Format(this BoundValue<ulong> bound, int precision = 0, bool percent = false, string? unit = null) => WithNumberFormat(bound, precision, percent, unit);
    public static FormattedValue Format(this BoundValue<float> bound, int precision = 2, bool percent = false, string? unit = null) => WithNumberFormat(bound, precision, percent, unit);
    public static FormattedValue Format(this BoundValue<double> bound, int precision = 2, bool percent = false, string? unit = null) => WithNumberFormat(bound, precision, percent, unit);
    public static FormattedValue Format(this BoundValue<decimal> bound, int precision = 2, bool percent = false, string? unit = null) => WithNumberFormat(bound, precision, percent, unit);

    public static FormattedValue Format(this BoundValue<byte> bound, NumberFormat format) => WithFormat(bound, format);
    public static FormattedValue Format(this BoundValue<sbyte> bound, NumberFormat format) => WithFormat(bound, format);
    public static FormattedValue Format(this BoundValue<short> bound, NumberFormat format) => WithFormat(bound, format);
    public static FormattedValue Format(this BoundValue<ushort> bound, NumberFormat format) => WithFormat(bound, format);
    public static FormattedValue Format(this BoundValue<int> bound, NumberFormat format) => WithFormat(bound, format);
    public static FormattedValue Format(this BoundValue<uint> bound, NumberFormat format) => WithFormat(bound, format);
    public static FormattedValue Format(this BoundValue<long> bound, NumberFormat format) => WithFormat(bound, format);
    public static FormattedValue Format(this BoundValue<ulong> bound, NumberFormat format) => WithFormat(bound, format);
    public static FormattedValue Format(this BoundValue<float> bound, NumberFormat format) => WithFormat(bound, format);
    public static FormattedValue Format(this BoundValue<double> bound, NumberFormat format) => WithFormat(bound, format);
    public static FormattedValue Format(this BoundValue<decimal> bound, NumberFormat format) => WithFormat(bound, format);

    public static FormattedValue FormatDuration(this BoundValue<byte> bound) => WithFormat(bound, new FormatDuration());
    public static FormattedValue FormatDuration(this BoundValue<sbyte> bound) => WithFormat(bound, new FormatDuration());
    public static FormattedValue FormatDuration(this BoundValue<short> bound) => WithFormat(bound, new FormatDuration());
    public static FormattedValue FormatDuration(this BoundValue<ushort> bound) => WithFormat(bound, new FormatDuration());
    public static FormattedValue FormatDuration(this BoundValue<int> bound) => WithFormat(bound, new FormatDuration());
    public static FormattedValue FormatDuration(this BoundValue<uint> bound) => WithFormat(bound, new FormatDuration());
    public static FormattedValue FormatDuration(this BoundValue<long> bound) => WithFormat(bound, new FormatDuration());
    public static FormattedValue FormatDuration(this BoundValue<ulong> bound) => WithFormat(bound, new FormatDuration());
    public static FormattedValue FormatDuration(this BoundValue<float> bound) => WithFormat(bound, new FormatDuration());
    public static FormattedValue FormatDuration(this BoundValue<double> bound) => WithFormat(bound, new FormatDuration());
    public static FormattedValue FormatDuration(this BoundValue<decimal> bound) => WithFormat(bound, new FormatDuration());

    public static FormattedValue FormatTimestamp(this BoundValue<byte> bound) => WithFormat(bound, new FormatTimestamp());
    public static FormattedValue FormatTimestamp(this BoundValue<sbyte> bound) => WithFormat(bound, new FormatTimestamp());
    public static FormattedValue FormatTimestamp(this BoundValue<short> bound) => WithFormat(bound, new FormatTimestamp());
    public static FormattedValue FormatTimestamp(this BoundValue<ushort> bound) => WithFormat(bound, new FormatTimestamp());
    public static FormattedValue FormatTimestamp(this BoundValue<int> bound) => WithFormat(bound, new FormatTimestamp());
    public static FormattedValue FormatTimestamp(this BoundValue<uint> bound) => WithFormat(bound, new FormatTimestamp());
    public static FormattedValue FormatTimestamp(this BoundValue<long> bound) => WithFormat(bound, new FormatTimestamp());
    public static FormattedValue FormatTimestamp(this BoundValue<ulong> bound) => WithFormat(bound, new FormatTimestamp());
    public static FormattedValue FormatTimestamp(this BoundValue<float> bound) => WithFormat(bound, new FormatTimestamp());
    public static FormattedValue FormatTimestamp(this BoundValue<double> bound) => WithFormat(bound, new FormatTimestamp());
    public static FormattedValue FormatTimestamp(this BoundValue<decimal> bound) => WithFormat(bound, new FormatTimestamp());
    public static FormattedValue FormatTimestamp(this BoundValue<string> bound) => WithFormat(bound, new FormatTimestamp());

    public static FormattedValue Format(this BoundValue<string> bound, AffixFormat format) => WithFormat(bound, format);
    public static FormattedValue Format(this BoundValue<string> bound, string prefix, string suffix) => WithFormat(bound, new AffixFormat(prefix, suffix));
}
