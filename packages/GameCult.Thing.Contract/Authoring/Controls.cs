using System;
using System.Collections.Generic;
using System.Globalization;

namespace GameCult.Thing.Contract.Authoring;

/// <summary>Zero-state context unit used by non-generic <see cref="ProviderSurface"/>.</summary>
public readonly struct Unit : IEquatable<Unit>
{
    public static readonly Unit Value = new();

    public bool Equals(Unit other) => true;
    public override bool Equals(object? obj) => obj is Unit;
    public override int GetHashCode() => 0;
    public override string ToString() => "()";
    public static bool operator ==(Unit left, Unit right) => true;
    public static bool operator !=(Unit left, Unit right) => false;
}

/// <summary>Base handle to a node declared during surface building.</summary>
public class NodeHandle
{
    private readonly NodeSpec _spec;

    internal NodeHandle(NodeSpec spec)
    {
        _spec = spec ?? throw new ArgumentNullException(nameof(spec));
    }

    internal NodeSpec Spec => _spec;

    /// <summary>Final resolved <see cref="NodeCommon.Id"/> (or explicit ID before build).</summary>
    public string Id =>
        _spec.ResolvedId
        ?? _spec.ExplicitId
        ?? throw new InvalidOperationException("Node ID is not resolved until the surface has finished building.");

    internal void SetExplicitId(string id) => _spec.SetExplicitId(id);
    internal void SetVisible(UiBool visible) => _spec.SetVisible(visible);
    internal void SetA11y(UiText label) => _spec.SetA11y(label);
    internal void SetHitMode(HitMode hitMode) => _spec.SetHitMode(hitMode);
}

/// <summary>Typed handle to an input control capable of being captured and unpacked as <typeparamref name="T"/>.</summary>
public sealed class InputHandle<T> : NodeHandle
{
    internal InputHandle(NodeSpec spec) : base(spec)
    {
    }

    internal T Unpack(InputValue raw) => InputValueUnpacker.Unpack<T>(raw, Id);
}

/// <summary>Handle returned by <c>Inspect</c> exposing the generated section and per-member handles.</summary>
public sealed class InspectorHandle : NodeHandle
{
    internal InspectorHandle(NodeSpec spec, IReadOnlyDictionary<string, NodeHandle> members) : base(spec)
    {
        Members = members ?? throw new ArgumentNullException(nameof(members));
    }

    public IReadOnlyDictionary<string, NodeHandle> Members { get; }
}

/// <summary>Fluent modifiers on <see cref="NodeHandle"/> and <see cref="InputHandle{T}"/> preserving the concrete handle type.</summary>
public static class NodeHandleExtensions
{
    public static THandle WithId<THandle>(this THandle handle, string id) where THandle : NodeHandle
    {
        if (handle is null) throw new ArgumentNullException(nameof(handle));
        handle.SetExplicitId(id);
        return handle;
    }

    public static THandle Visible<THandle>(this THandle handle, UiBool visible) where THandle : NodeHandle
    {
        if (handle is null) throw new ArgumentNullException(nameof(handle));
        if (visible is null) throw new ArgumentNullException(nameof(visible));
        handle.SetVisible(visible);
        return handle;
    }

    public static THandle A11y<THandle>(this THandle handle, UiText label) where THandle : NodeHandle
    {
        if (handle is null) throw new ArgumentNullException(nameof(handle));
        if (label is null) throw new ArgumentNullException(nameof(label));
        handle.SetA11y(label);
        return handle;
    }

    public static THandle HitMode<THandle>(this THandle handle, HitMode hitMode) where THandle : NodeHandle
    {
        if (handle is null) throw new ArgumentNullException(nameof(handle));
        if (hitMode is null) throw new ArgumentNullException(nameof(hitMode));
        handle.SetHitMode(hitMode);
        return handle;
    }
}

/// <summary>Handle to a command declared on the surface (usable as <c>OpenExternal</c> resume target).</summary>
public sealed class CommandHandle
{
    private readonly CommandSpec _spec;

    internal CommandHandle(CommandSpec spec)
    {
        _spec = spec ?? throw new ArgumentNullException(nameof(spec));
    }

    internal CommandSpec Spec => _spec;

    public string Id =>
        _spec.ResolvedId
        ?? _spec.ExplicitId
        ?? throw new InvalidOperationException("Command ID is not resolved until the surface has finished building.");
}

/// <summary>Handle to a declared pointer event command (<see cref="PointerEventPayload"/>).</summary>
public readonly struct PointerCommandHandle : IEquatable<PointerCommandHandle>
{
    private readonly CommandSpec? _spec;

    internal PointerCommandHandle(CommandSpec spec)
    {
        _spec = spec ?? throw new ArgumentNullException(nameof(spec));
    }

    internal CommandSpec? Spec => _spec;

    public string Id
    {
        get
        {
            var spec = _spec ?? throw new InvalidOperationException("Uninitialized PointerCommandHandle.");
            return spec.ResolvedId
                ?? spec.ExplicitId
                ?? throw new InvalidOperationException("Command ID is not resolved until the surface has finished building.");
        }
    }

    public bool Equals(PointerCommandHandle other) => ReferenceEquals(_spec, other._spec);
    public override bool Equals(object? obj) => obj is PointerCommandHandle other && Equals(other);
    public override int GetHashCode() => _spec is null ? 0 : System.Runtime.CompilerServices.RuntimeHelpers.GetHashCode(_spec);
    public static bool operator ==(PointerCommandHandle left, PointerCommandHandle right) => left.Equals(right);
    public static bool operator !=(PointerCommandHandle left, PointerCommandHandle right) => !left.Equals(right);
}

/// <summary>Handle to a declared wheel event command (<see cref="WheelEventPayload"/>).</summary>
public readonly struct WheelCommandHandle : IEquatable<WheelCommandHandle>
{
    private readonly CommandSpec? _spec;

    internal WheelCommandHandle(CommandSpec spec)
    {
        _spec = spec ?? throw new ArgumentNullException(nameof(spec));
    }

    internal CommandSpec? Spec => _spec;

    public string Id
    {
        get
        {
            var spec = _spec ?? throw new InvalidOperationException("Uninitialized WheelCommandHandle.");
            return spec.ResolvedId
                ?? spec.ExplicitId
                ?? throw new InvalidOperationException("Command ID is not resolved until the surface has finished building.");
        }
    }

    public bool Equals(WheelCommandHandle other) => ReferenceEquals(_spec, other._spec);
    public override bool Equals(object? obj) => obj is WheelCommandHandle other && Equals(other);
    public override int GetHashCode() => _spec is null ? 0 : System.Runtime.CompilerServices.RuntimeHelpers.GetHashCode(_spec);
    public static bool operator ==(WheelCommandHandle left, WheelCommandHandle right) => left.Equals(right);
    public static bool operator !=(WheelCommandHandle left, WheelCommandHandle right) => !left.Equals(right);
}

/// <summary>Typed provider reply lowered into <see cref="CommandResult"/> via its closed factories.</summary>
public sealed class CommandReply
{
    private readonly Func<CommandInvocation, int, CommandResult> _lower;

    internal CommandReply(Func<CommandInvocation, int, CommandResult> lower)
    {
        _lower = lower ?? throw new ArgumentNullException(nameof(lower));
    }

    internal CommandResult ToResult(CommandInvocation invocation, int seq) => _lower(invocation, seq);
}

/// <summary>Closed factory surface for <see cref="CommandReply"/>.</summary>
public static class Reply
{
    public static CommandReply Complete(long? sourceVersion = null, bool clearDrafts = true) =>
        new((invocation, seq) => CommandResult.Completed(invocation, seq, sourceVersion, clearDrafts, null));

    public static CommandReply Deny(string reason, NodeHandle? target = null)
    {
        ThingDomain.Present(reason, nameof(reason));
        return new CommandReply((invocation, seq) => CommandResult.Denied(invocation, seq, reason, target?.Id));
    }

    public static CommandReply Fail(string reason)
    {
        ThingDomain.Present(reason, nameof(reason));
        return new CommandReply((invocation, seq) => CommandResult.Failed(invocation, seq, reason));
    }

    public static CommandReply Pending(string message)
    {
        ThingDomain.Present(message, nameof(message));
        return new CommandReply((invocation, seq) => CommandResult.Pending(invocation, seq, message));
    }

    private const string SurfaceKeyPrefix = "thing:surface:";

    public static CommandReply OpenSurface(string surfaceKey, long? sourceVersion = null, bool clearDrafts = true)
    {
        ThingDomain.Present(surfaceKey, nameof(surfaceKey));
        if (!surfaceKey.StartsWith(SurfaceKeyPrefix, StringComparison.Ordinal)
            || surfaceKey.Length == SurfaceKeyPrefix.Length
            || string.IsNullOrWhiteSpace(surfaceKey.Substring(SurfaceKeyPrefix.Length)))
        {
            throw new ArgumentException($"Surface key must start with '{SurfaceKeyPrefix}' followed by a non-empty surface name.", nameof(surfaceKey));
        }

        return new CommandReply((invocation, seq) =>
            CommandResult.Completed(invocation, seq, sourceVersion, clearDrafts, new OpenSurfaceEffect(surfaceKey)));
    }

    public static CommandReply OpenExternal(string url, CommandHandle resume, long? sourceVersion = null, bool clearDrafts = true)
    {
        ThingDomain.Present(url, nameof(url));
        if (resume is null) throw new ArgumentNullException(nameof(resume));
        return new CommandReply((invocation, seq) =>
            CommandResult.Completed(invocation, seq, sourceVersion, clearDrafts, new OpenExternalEffect(url, new CommandIdRef(resume.Id))));
    }
}

/// <summary>Typed view of one <see cref="CommandInvocation"/> delivered to command handlers.</summary>
public class CommandCall
{
    internal CommandCall(CommandInvocation invocation)
    {
        Invocation = invocation ?? throw new ArgumentNullException(nameof(invocation));
    }

    public CommandInvocation Invocation { get; }
    public string Source => Invocation.Source;
    public IReadOnlyList<string> Items => Invocation.Items;
    public string? ItemKey => Invocation.Items.Length > 0 ? Invocation.Items[Invocation.Items.Length - 1] : null;
    public string Client => Invocation.Client;
    public string IssuedAt => Invocation.IssuedAt;
    public string? Delegation => Invocation.Delegation;

    public TVal Get<TVal>(InputHandle<TVal> handle)
    {
        if (handle is null) throw new ArgumentNullException(nameof(handle));
        if (!TryGet(handle, out var value))
        {
            throw new InvalidOperationException($"Captured input '{handle.Id}' was not present on invocation.");
        }

        return value;
    }

    public bool TryGet<TVal>(InputHandle<TVal> handle, out TVal value)
    {
        if (handle is null) throw new ArgumentNullException(nameof(handle));
        var targetId = handle.Id;
        foreach (var captured in Invocation.Captured)
        {
            if (string.Equals(captured.Node, targetId, StringComparison.Ordinal))
            {
                value = handle.Unpack(captured.Value);
                return true;
            }
        }

        value = default!;
        return false;
    }
}

/// <summary>Context-bearing command invocation passed to <see cref="ProviderSurface{TContext}"/> handlers.</summary>
public sealed class CommandCall<TContext> : CommandCall
{
    internal CommandCall(TContext context, CommandInvocation invocation) : base(invocation)
    {
        Context = context;
    }

    public TContext Context { get; }
}

internal static class InputValueUnpacker
{
    internal static T Unpack<T>(InputValue raw, string nodeId) => (T)UnpackObject(typeof(T), raw, nodeId);

    internal static object UnpackObject(Type targetType, InputValue raw, string nodeId)
    {
        if (raw is null) throw new ArgumentNullException(nameof(raw));

        if (targetType == typeof(string))
        {
            return raw switch
            {
                TextValue text => text.Value,
                ChoiceValue choice => choice.Value,
                _ => throw new InvalidOperationException($"Captured input '{nodeId}' expected text or choice value."),
            };
        }

        if (targetType == typeof(bool))
        {
            if (raw is BoolValue boolean) return boolean.Value;
            throw new InvalidOperationException($"Captured input '{nodeId}' expected boolean value.");
        }

        if (targetType.IsEnum)
        {
            if (raw is not ChoiceValue choice)
            {
                throw new InvalidOperationException($"Captured input '{nodeId}' expected choice value for enum {targetType.Name}.");
            }

            return ParseEnumChoice(targetType, choice.Value, nodeId);
        }

        if (IsNumericType(targetType))
        {
            if (raw is not NumberValue number)
            {
                throw new InvalidOperationException($"Captured input '{nodeId}' expected numeric value for {targetType.Name}.");
            }

            return ConvertNumber(targetType, number.Value, nodeId);
        }

        throw new InvalidOperationException($"Unsupported captured input type '{targetType.Name}' on node '{nodeId}'.");
    }

    internal static bool IsNumericType(Type type) =>
        type == typeof(byte) || type == typeof(sbyte)
        || type == typeof(short) || type == typeof(ushort)
        || type == typeof(int) || type == typeof(uint)
        || type == typeof(long) || type == typeof(ulong)
        || type == typeof(float) || type == typeof(double)
        || type == typeof(decimal);

    private static object ParseEnumChoice(Type enumType, string rawValue, string nodeId)
    {
        var underlying = Enum.GetUnderlyingType(enumType);
        object? numeric;

        try
        {
            numeric = underlying switch
            {
                _ when underlying == typeof(sbyte) => sbyte.Parse(rawValue, NumberStyles.Integer, CultureInfo.InvariantCulture),
                _ when underlying == typeof(byte) => byte.Parse(rawValue, NumberStyles.Integer, CultureInfo.InvariantCulture),
                _ when underlying == typeof(short) => short.Parse(rawValue, NumberStyles.Integer, CultureInfo.InvariantCulture),
                _ when underlying == typeof(ushort) => ushort.Parse(rawValue, NumberStyles.Integer, CultureInfo.InvariantCulture),
                _ when underlying == typeof(int) => int.Parse(rawValue, NumberStyles.Integer, CultureInfo.InvariantCulture),
                _ when underlying == typeof(uint) => uint.Parse(rawValue, NumberStyles.Integer, CultureInfo.InvariantCulture),
                _ when underlying == typeof(long) => long.Parse(rawValue, NumberStyles.Integer, CultureInfo.InvariantCulture),
                _ when underlying == typeof(ulong) => ulong.Parse(rawValue, NumberStyles.Integer, CultureInfo.InvariantCulture),
                _ => throw new InvalidOperationException($"Unsupported enum underlying type '{underlying.Name}'."),
            };
        }
        catch (FormatException)
        {
            throw new InvalidOperationException($"Captured input '{nodeId}' is not a valid integer representation for enum {enumType.Name}.");
        }
        catch (OverflowException)
        {
            throw new InvalidOperationException($"Captured input '{nodeId}' is out of range for enum {enumType.Name}.");
        }

        var boxed = Enum.ToObject(enumType, numeric);
        if (!enumType.IsDefined(typeof(FlagsAttribute), false) && !Enum.IsDefined(enumType, boxed))
        {
            throw new InvalidOperationException($"Captured input '{nodeId}' is not a declared member of enum {enumType.Name}.");
        }

        return boxed;
    }

    private static object ConvertNumber(Type targetType, double value, string nodeId)
    {
        if (double.IsNaN(value) || double.IsInfinity(value))
        {
            throw new InvalidOperationException($"Captured input '{nodeId}' must be a finite number.");
        }

        if (targetType == typeof(double)) return value;
        if (targetType == typeof(float))
        {
            var f = (float)value;
            if (float.IsNaN(f) || float.IsInfinity(f))
            {
                throw new InvalidOperationException($"Captured input '{nodeId}' overflows Single.");
            }

            return f;
        }

        if (targetType == typeof(decimal))
        {
            if (value < (double)decimal.MinValue || value > (double)decimal.MaxValue)
            {
                throw new InvalidOperationException($"Captured input '{nodeId}' overflows Decimal.");
            }

            return (decimal)value;
        }

        try
        {
            if (targetType == typeof(byte)) return checked((byte)Math.Round(value));
            if (targetType == typeof(sbyte)) return checked((sbyte)Math.Round(value));
            if (targetType == typeof(short)) return checked((short)Math.Round(value));
            if (targetType == typeof(ushort)) return checked((ushort)Math.Round(value));
            if (targetType == typeof(int)) return checked((int)Math.Round(value));
            if (targetType == typeof(uint)) return checked((uint)Math.Round(value));
            if (targetType == typeof(long)) return checked((long)Math.Round(value));
            if (targetType == typeof(ulong)) return checked((ulong)Math.Round(value));
        }
        catch (OverflowException)
        {
            throw new InvalidOperationException($"Captured input '{nodeId}' is out of range for {targetType.Name}.");
        }

        throw new InvalidOperationException($"Unsupported numeric type '{targetType.Name}'.");
    }
}
