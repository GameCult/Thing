using System;
using System.Buffers.Binary;
using System.Collections.Generic;
using System.Collections.Immutable;
using System.Linq;
using System.Reflection;
using GameCult.Caching;
using GameCult.Caching.MessagePack;
using GameCult.Thing.Contract.Wire;
using MessagePack;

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

    /// <summary>Encodes a <see cref="PointerEventPayload"/> as a depth-checked raw <see cref="RecordPayload"/>.</summary>
    public RecordPayload EncodePointerEvent(PointerEventPayload payload) =>
        EncodeRawPayload(payload, PointerEventPayload.SchemaName);

    /// <summary>Decodes a depth-checked raw <see cref="RecordPayload"/> into a <see cref="PointerEventPayload"/>.</summary>
    public PointerEventPayload DecodePointerEvent(RecordPayload payload) =>
        DecodeRawPayload<PointerEventPayload>(payload, PointerEventPayload.SchemaName);

    /// <summary>Encodes a <see cref="WheelEventPayload"/> as a depth-checked raw <see cref="RecordPayload"/>.</summary>
    public RecordPayload EncodeWheelEvent(WheelEventPayload payload) =>
        EncodeRawPayload(payload, WheelEventPayload.SchemaName);

    /// <summary>Decodes a depth-checked raw <see cref="RecordPayload"/> into a <see cref="WheelEventPayload"/>.</summary>
    public WheelEventPayload DecodeWheelEvent(RecordPayload payload) =>
        DecodeRawPayload<WheelEventPayload>(payload, WheelEventPayload.SchemaName);

    private static readonly MessagePackSerializerOptions ContractRawOptions =
        CultDocumentMessagePackSerialization.OptionsFor(typeof(CommandResult).Assembly);

    private static RecordPayload EncodeRawPayload<T>(T value, string schemaName) where T : class
    {
        if (value is null) throw new ArgumentNullException(nameof(value));
        var bytes = MessagePackSerializer.Serialize(value, ContractRawOptions);
        CheckRawPayloadDepth(bytes, typeof(T));
        return new RecordPayload(schemaName, bytes);
    }

    private static T DecodeRawPayload<T>(RecordPayload payload, string expectedSchema) where T : class
    {
        if (payload is null) throw new ArgumentNullException(nameof(payload));
        if (!string.Equals(payload.Schema, expectedSchema, StringComparison.Ordinal))
        {
            throw new InvalidOperationException(
                $"{typeof(T).Name} payload schema mismatch: got '{payload.Schema}', expected '{expectedSchema}'.");
        }
        if (payload.Bytes.IsEmpty)
        {
            throw new MessagePackSerializationException($"{typeof(T).Name} payload bytes are empty.");
        }
        CheckRawPayloadDepth(payload.Bytes.Span, typeof(T));
        var decoded = MessagePackSerializer.Deserialize<T>(payload.Bytes, ContractRawOptions, out var bytesRead);
        if (bytesRead != payload.Bytes.Length)
        {
            throw new MessagePackSerializationException(
                $"{typeof(T).Name} payload has {payload.Bytes.Length - bytesRead} trailing bytes.");
        }
        return decoded ?? throw new MessagePackSerializationException($"{typeof(T).Name} payload decoded to null.");
    }

    private static void CheckRawPayloadDepth(ReadOnlySpan<byte> bytes, Type type)
    {
        const int limit = CultMessagePackSecurity.MaximumPayloadDepth;
        Span<long> remaining = stackalloc long[limit];
        var depth = 0;
        long position = 0;
        while (position < bytes.Length)
        {
            var code = bytes[(int)position];
            long children = 0;
            long header = 0;
            long skip = 0;
            var container = false;
            switch (code)
            {
                case <= 0x7f or >= 0xe0 or 0xc0 or 0xc1 or 0xc2 or 0xc3: skip = 1; break;
                case <= 0x8f: container = true; header = 1; children = 2L * (code & 0x0f); break;
                case <= 0x9f: container = true; header = 1; children = code & 0x0f; break;
                case <= 0xbf: skip = 1 + (code & 0x1f); break;
                case 0xc4 or 0xd9: if (!TryReadLength(bytes, position, 1, out var l8)) return; skip = 2 + l8; break;
                case 0xc5 or 0xda: if (!TryReadLength(bytes, position, 2, out var l16)) return; skip = 3 + l16; break;
                case 0xc6 or 0xdb: if (!TryReadLength(bytes, position, 4, out var l32)) return; skip = 5 + l32; break;
                case 0xc7: if (!TryReadLength(bytes, position, 1, out var e8)) return; skip = 3 + e8; break;
                case 0xc8: if (!TryReadLength(bytes, position, 2, out var e16)) return; skip = 4 + e16; break;
                case 0xc9: if (!TryReadLength(bytes, position, 4, out var e32)) return; skip = 6 + e32; break;
                case 0xca or 0xce or 0xd2: skip = 5; break;
                case 0xcb or 0xcf or 0xd3: skip = 9; break;
                case 0xcc or 0xd0: skip = 2; break;
                case 0xcd or 0xd1 or 0xd4: skip = 3; break;
                case 0xd5: skip = 4; break;
                case 0xd6: skip = 6; break;
                case 0xd7: skip = 10; break;
                case 0xd8: skip = 18; break;
                case 0xdc: if (!TryReadLength(bytes, position, 2, out var a16)) return; container = true; header = 3; children = a16; break;
                case 0xdd: if (!TryReadLength(bytes, position, 4, out var a32)) return; container = true; header = 5; children = a32; break;
                case 0xde: if (!TryReadLength(bytes, position, 2, out var m16)) return; container = true; header = 3; children = 2 * m16; break;
                default: if (!TryReadLength(bytes, position, 4, out var m32)) return; container = true; header = 5; children = 2 * m32; break;
            }

            if (container)
            {
                if (depth == limit)
                {
                    throw new MessagePackSerializationException(
                        $"{type.FullName} payload nests {limit + 1} MessagePack containers deep; the limit is {limit}.");
                }
                position += header;
                if (children > 0)
                {
                    remaining[depth++] = children;
                    continue;
                }
            }
            else
            {
                position += skip;
                if (position > bytes.Length) return;
            }

            while (depth > 0 && --remaining[depth - 1] == 0) depth--;
            if (depth == 0)
            {
                if (position < bytes.Length)
                {
                    throw new MessagePackSerializationException(
                        $"{type.FullName} payload has {bytes.Length - position} trailing bytes.");
                }
                return;
            }
        }
    }

    private static bool TryReadLength(ReadOnlySpan<byte> bytes, long position, int width, out long length)
    {
        length = 0;
        if (position + 1 + width > bytes.Length) return false;
        var field = bytes.Slice((int)position + 1, width);
        length = width switch
        {
            1 => field[0],
            2 => BinaryPrimitives.ReadUInt16BigEndian(field),
            _ => BinaryPrimitives.ReadUInt32BigEndian(field),
        };
        return true;
    }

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
