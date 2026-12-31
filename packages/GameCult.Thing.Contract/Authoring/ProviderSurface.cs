using System;
using System.Collections.Generic;
using MessagePack;

namespace GameCult.Thing.Contract.Authoring;

/// <summary>
/// Stateless provider surface owning a built <see cref="SurfaceDocument"/>, an isolated
/// <see cref="ThingWire"/>, and a deterministic command dispatch table with strict
/// <c>SurfaceKey</c> and <c>SurfaceVersion</c> checking.
/// </summary>
public sealed class ProviderSurface<TContext>
{
    private readonly struct CommandDispatchEntry
    {
        public CommandDispatchEntry(Func<object?, CommandInvocation, int, CommandResult> handler, HashSet<int> allowedRepeatDepths)
        {
            Handler = handler;
            AllowedRepeatDepths = allowedRepeatDepths;
        }

        public Func<object?, CommandInvocation, int, CommandResult> Handler { get; }
        public HashSet<int> AllowedRepeatDepths { get; }
    }

    private readonly IReadOnlyDictionary<string, CommandDispatchEntry> _handlers;

    private ProviderSurface(
        SurfaceDocument document,
        ThingWire wire,
        IReadOnlyDictionary<string, CommandDispatchEntry> handlers)
    {
        Document = document ?? throw new ArgumentNullException(nameof(document));
        Wire = wire ?? throw new ArgumentNullException(nameof(wire));
        _handlers = handlers ?? throw new ArgumentNullException(nameof(handlers));
    }

    public SurfaceDocument Document { get; }
    public ThingWire Wire { get; }

    /// <summary>Builds a <see cref="ProviderSurface{TContext}"/> from a declarative UI callback.</summary>
    public static ProviderSurface<TContext> Define(
        string providerId,
        string label,
        long version,
        string title,
        Action<UiBuilder<TContext>> build,
        ThingWire? wire = null)
    {
        ThingDomain.Present(providerId, nameof(providerId));
        ThingDomain.Segment(label);
        ThingDomain.Version(version);
        ThingDomain.Present(title, nameof(title));
        if (build is null) throw new ArgumentNullException(nameof(build));

        var resolvedWire = wire ?? ThingWire.ForTypes(Array.Empty<Type>());
        var context = new SurfaceBuildContext(resolvedWire);
        var rootNodes = new List<NodeSpec>();

        build(new UiBuilder<TContext>(context, rootNodes));

        if (rootNodes.Count == 0)
        {
            throw new InvalidOperationException("Surface must define at least one root node.");
        }

        NodeSpec rootSpec = rootNodes.Count == 1
            ? rootNodes[0]
            : new BoxSpec(
                new LayoutStyle { Direction = new DirectionColumn(), Gap = 8 }.ToBoxStyle(),
                new LayoutStyle().ToPaint(),
                new RoleGroup(),
                rootNodes,
                explicitId: null,
                isRootContainer: true);

        var allocator = new IdAllocator();
        allocator.ReserveExplicitIds(rootSpec, context.Commands);
        allocator.AllocateNodeIds(rootSpec, parentPath: null, siblingIndex: 0, repeatPath: null);
        foreach (var shortcut in context.Shortcuts)
        {
            shortcut.Command.AttachedRepeatDepths.Add(0);
        }

        allocator.AllocateCommandIds(context.Commands);

        var root = rootSpec.BuildNode();

        var decls = new List<CommandDecl>(context.Commands.Count);
        var handlers = new Dictionary<string, CommandDispatchEntry>(StringComparer.Ordinal);
        foreach (var cmd in context.Commands)
        {
            var resolvedId = cmd.ResolvedId!;
            var captureIds = new string[cmd.Captures.Count];
            for (var i = 0; i < cmd.Captures.Count; i++)
            {
                captureIds[i] = cmd.Captures[i].ResolvedId!;
            }

            decls.Add(new CommandDecl(resolvedId, cmd.PayloadSchema, captureIds, cmd.Confirm));
            var allowedDepths = cmd.AttachedRepeatDepths.Count > 0
                ? cmd.AttachedRepeatDepths
                : new HashSet<int> { cmd.RepeatDepth };
            handlers[resolvedId] = new CommandDispatchEntry(
                cmd.Handler ?? throw new InvalidOperationException($"Command '{resolvedId}' has no registered handler."),
                allowedDepths);
        }

        var shortcuts = new ShortcutDecl[context.Shortcuts.Count];
        for (var i = 0; i < context.Shortcuts.Count; i++)
        {
            shortcuts[i] = context.Shortcuts[i].BuildDecl();
        }

        var document = new SurfaceDocument(providerId, label, version, title, root, decls, shortcuts);
        return new ProviderSurface<TContext>(document, resolvedWire, handlers);
    }

    /// <summary>Encodes <see cref="Document"/> with <see cref="Wire"/> and returns its record key and payload bytes.</summary>
    public (string Key, byte[] Payload) EncodeSurface() => (Document.RecordKey, Wire.EncodeSurface(Document));

    /// <summary>
    /// Validates <see cref="CommandInvocation.SurfaceKey"/> and <see cref="CommandInvocation.SurfaceVersion"/>
    /// before dispatching to the declared command handler.
    /// </summary>
    public CommandResult HandleInvocation(TContext context, CommandInvocation invocation, int seq = 1)
    {
        if (invocation is null) throw new ArgumentNullException(nameof(invocation));
        ThingDomain.Seq(seq);

        if (!string.Equals(invocation.SurfaceKey, Document.RecordKey, StringComparison.Ordinal))
        {
            return CommandResult.Failed(invocation, seq, "surface_key mismatch");
        }

        if (invocation.SurfaceVersion != Document.Version)
        {
            return CommandResult.Failed(invocation, seq, "surface_version mismatch");
        }

        if (!_handlers.TryGetValue(invocation.Command, out var entry))
        {
            return CommandResult.Failed(invocation, seq, "unknown command");
        }

        if (!entry.AllowedRepeatDepths.Contains(invocation.Items.Length))
        {
            return CommandResult.Failed(invocation, seq, "repeat items depth mismatch");
        }

        try
        {
            return entry.Handler(context, invocation, seq);
        }
        catch (ThingDomainException ex)
        {
            return CommandResult.Failed(invocation, seq, ex.Message);
        }
        catch (InvalidOperationException ex)
        {
            return CommandResult.Failed(invocation, seq, ex.Message);
        }
        catch (MessagePackSerializationException ex)
        {
            return CommandResult.Failed(invocation, seq, ex.Message);
        }
    }

    /// <summary>Decodes an encoded <see cref="CommandInvocation"/>, dispatches it, and returns the encoded <see cref="CommandResult"/>.</summary>
    public (string Key, byte[] Payload) HandleInvocationWire(TContext context, byte[] invocationBytes, int seq = 1)
    {
        if (invocationBytes is null) throw new ArgumentNullException(nameof(invocationBytes));
        var invocation = Wire.DecodeInvocation(invocationBytes);
        var result = HandleInvocation(context, invocation, seq);
        return (result.RecordKey, Wire.EncodeResult(result));
    }
}

/// <summary>Zero-context provider surface delegating to <see cref="ProviderSurface{Unit}"/>.</summary>
public sealed class ProviderSurface
{
    private readonly ProviderSurface<Unit> _inner;

    private ProviderSurface(ProviderSurface<Unit> inner)
    {
        _inner = inner;
    }

    public SurfaceDocument Document => _inner.Document;
    public ThingWire Wire => _inner.Wire;

    public static ProviderSurface Define(
        string providerId,
        string label,
        long version,
        string title,
        Action<UiBuilder> build,
        ThingWire? wire = null)
    {
        if (build is null) throw new ArgumentNullException(nameof(build));
        var inner = ProviderSurface<Unit>.Define(
            providerId,
            label,
            version,
            title,
            ui => build(new UiBuilder(ui)),
            wire);
        return new ProviderSurface(inner);
    }

    public (string Key, byte[] Payload) EncodeSurface() => _inner.EncodeSurface();

    public CommandResult HandleInvocation(CommandInvocation invocation, int seq = 1) =>
        _inner.HandleInvocation(Unit.Value, invocation, seq);

    public (string Key, byte[] Payload) HandleInvocationWire(byte[] invocationBytes, int seq = 1) =>
        _inner.HandleInvocationWire(Unit.Value, invocationBytes, seq);
}
