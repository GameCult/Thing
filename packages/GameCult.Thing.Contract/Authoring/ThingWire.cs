using System;
using System.Collections.Generic;
using System.Collections.Immutable;
using System.Linq;
using System.Reflection;
using GameCult.Caching;
using GameCult.Caching.MessagePack;
using GameCult.Thing.Contract.Wire;

namespace GameCult.Thing.Contract.Authoring;

/// <summary>
/// Isolated CultCache document registry and MessagePack wire serializer for Thing contract
/// documents and provider state records. Routes all serialization through
/// <see cref="CultDocumentMessagePackSerialization"/>.
/// </summary>
public sealed class ThingWire
{
    private static readonly Type[] ContractDocumentTypes =
    {
        typeof(SurfaceDocument),
        typeof(CompositionDocument),
        typeof(CommandInvocation),
        typeof(CommandResult),
        typeof(AssetCatalog),
    };

    private readonly object _gate = new();
    private readonly CultDocumentRegistry _registry;

    /// <summary>Default wire instance seeded with the five Thing contract document types.</summary>
    public static ThingWire Default { get; } = new(Array.Empty<Type>());

    private ThingWire(IEnumerable<Type> stateTypes)
    {
        if (stateTypes is null) throw new ArgumentNullException(nameof(stateTypes));

        var allTypes = new List<Type>(ContractDocumentTypes);
        foreach (var type in stateTypes)
        {
            if (type is null) throw new ArgumentException("State types cannot contain null entries.", nameof(stateTypes));
            allTypes.Add(type);
        }

        _registry = CultDocumentRegistry.ForTypes(allTypes);
    }

    /// <summary>Creates a new isolated <see cref="ThingWire"/> seeded with the five contract types and <paramref name="stateTypes"/>.</summary>
    public static ThingWire ForTypes(params Type[] stateTypes) => ForTypes((IEnumerable<Type>)stateTypes);

    /// <summary>Creates a new isolated <see cref="ThingWire"/> seeded with the five contract types and <paramref name="stateTypes"/>.</summary>
    public static ThingWire ForTypes(IEnumerable<Type> stateTypes) => new(stateTypes);

    /// <summary>The underlying isolated document registry.</summary>
    public CultDocumentRegistry Registry => _registry;

    /// <summary>Registers a <c>[CultDocument]</c> state type on this wire instance in a thread-safe manner.</summary>
    public ThingWire Register<T>() where T : class => Register(typeof(T));

    /// <summary>Registers a <c>[CultDocument]</c> state type on this wire instance in a thread-safe manner.</summary>
    public ThingWire Register(Type stateType)
    {
        if (stateType is null) throw new ArgumentNullException(nameof(stateType));
        lock (_gate)
        {
            _registry.GetRequired(stateType);
        }

        return this;
    }

    /// <summary>Reads the <c>[CultDocument].SchemaVersion</c> of <typeparamref name="T"/>, or throws <see cref="InvalidOperationException"/> if missing.</summary>
    public static string StateSchemaOf<T>() where T : class => StateSchemaOf(typeof(T));

    /// <summary>Reads the <c>[CultDocument].SchemaVersion</c> of <paramref name="stateType"/>, or throws <see cref="InvalidOperationException"/> if missing.</summary>
    public static string StateSchemaOf(Type stateType)
    {
        if (stateType is null) throw new ArgumentNullException(nameof(stateType));
        var attribute = stateType.GetCustomAttribute<CultDocumentAttribute>(inherit: false);
        if (attribute is null)
        {
            throw new InvalidOperationException($"Type '{stateType.Name}' is missing [CultDocument].");
        }

        return attribute.SchemaVersion;
    }

    /// <summary>Returns the CultCache <see cref="CultDocumentMemberView"/> catalog for <typeparamref name="T"/>.</summary>
    public IReadOnlyList<CultDocumentMemberView> SchemaMembers<T>() where T : class => SchemaMembers(typeof(T));

    /// <summary>Returns the CultCache <see cref="CultDocumentMemberView"/> catalog for <paramref name="stateType"/>.</summary>
    public IReadOnlyList<CultDocumentMemberView> SchemaMembers(Type stateType)
    {
        if (stateType is null) throw new ArgumentNullException(nameof(stateType));
        lock (_gate)
        {
            return _registry.GetRequired(stateType).DeclaredMembers;
        }
    }

    /// <summary>Returns the 8-slot <see cref="ThingWsSchemaMember"/> catalog rows for <typeparamref name="T"/>.</summary>
    public ImmutableArray<ThingWsSchemaMember> SchemaCatalogMembers<T>() where T : class => SchemaCatalogMembers(typeof(T));

    /// <summary>Returns the 8-slot <see cref="ThingWsSchemaMember"/> catalog rows for <paramref name="stateType"/>.</summary>
    public ImmutableArray<ThingWsSchemaMember> SchemaCatalogMembers(Type stateType)
    {
        if (stateType is null) throw new ArgumentNullException(nameof(stateType));
        CultSchemaMemberCatalogEntry[] entries;
        lock (_gate)
        {
            entries = _registry.GetRequired(stateType).ToCatalogEntry().Members;
        }

        var builder = ImmutableArray.CreateBuilder<ThingWsSchemaMember>(entries.Length);
        foreach (var entry in entries)
        {
            builder.Add(ThingWsSchemaMember.FromCatalogEntry(entry));
        }

        return builder.MoveToImmutable();
    }

    /// <summary>Builds a <see cref="SchemaCatalogWsFrame"/> for <typeparamref name="T"/> from its <c>[CultDocument]</c> metadata.</summary>
    public SchemaCatalogWsFrame SchemaCatalogFrame<T>() where T : class => SchemaCatalogFrame(typeof(T));

    /// <summary>Builds a <see cref="SchemaCatalogWsFrame"/> for <paramref name="stateType"/> from its <c>[CultDocument]</c> metadata.</summary>
    public SchemaCatalogWsFrame SchemaCatalogFrame(Type stateType)
    {
        if (stateType is null) throw new ArgumentNullException(nameof(stateType));
        var schemaName = StateSchemaOf(stateType);
        return new SchemaCatalogWsFrame(schemaName, SchemaCatalogMembers(stateType));
    }

    /// <summary>Creates a <see cref="CultInspectorModel"/> backed by this wire's isolated registry and MessagePack codec.</summary>
    public CultInspectorModel CreateInspectorModel() => CultCacheMessagePack.CreateInspectorModel(_registry);

    public byte[] EncodeSurface(SurfaceDocument document) => Encode(document);
    public SurfaceDocument DecodeSurface(byte[] bytes) => Decode<SurfaceDocument>(bytes);

    public byte[] EncodeComposition(CompositionDocument document) => Encode(document);
    public CompositionDocument DecodeComposition(byte[] bytes) => Decode<CompositionDocument>(bytes);

    public byte[] EncodeInvocation(CommandInvocation invocation) => Encode(invocation);
    public CommandInvocation DecodeInvocation(byte[] bytes) => Decode<CommandInvocation>(bytes);

    public byte[] EncodeResult(CommandResult result) => Encode(result);
    public CommandResult DecodeResult(byte[] bytes) => Decode<CommandResult>(bytes);

    public byte[] EncodeAssetCatalog(AssetCatalog catalog) => Encode(catalog);
    public AssetCatalog DecodeAssetCatalog(byte[] bytes) => Decode<AssetCatalog>(bytes);

    /// <summary>Encodes a <c>[CultDocument]</c> state record and returns its key alongside the MessagePack payload.</summary>
    public (string Key, byte[] Payload) EncodeState<T>(string key, T value) where T : class
    {
        if (string.IsNullOrWhiteSpace(key)) throw new ArgumentException("State key must be non-empty.", nameof(key));
        return (key, EncodeState(value));
    }

    /// <summary>Encodes a <c>[CultDocument]</c> state record into MessagePack wire bytes.</summary>
    public byte[] EncodeState<T>(T value) where T : class
    {
        if (value is null) throw new ArgumentNullException(nameof(value));
        Register<T>();
        return CultDocumentMessagePackSerialization.SerializeUntyped(value, typeof(T), _registry);
    }

    /// <summary>Decodes a <c>[CultDocument]</c> state record from MessagePack wire bytes.</summary>
    public T DecodeState<T>(byte[] bytes) where T : class
    {
        if (bytes is null) throw new ArgumentNullException(nameof(bytes));
        Register<T>();
        return (T)CultDocumentMessagePackSerialization.DeserializeUntyped(typeof(T), bytes, _registry);
    }

    private byte[] Encode<T>(T value) where T : class
    {
        if (value is null) throw new ArgumentNullException(nameof(value));
        return CultDocumentMessagePackSerialization.SerializeUntyped(value, typeof(T), _registry);
    }

    private T Decode<T>(byte[] bytes) where T : class
    {
        if (bytes is null) throw new ArgumentNullException(nameof(bytes));
        return (T)CultDocumentMessagePackSerialization.DeserializeUntyped(typeof(T), bytes, _registry);
    }
}
