using System;
using System.Globalization;
using GameCult.Caching.MessagePack;
using MessagePack;

namespace GameCult.Thing.Contract;

/// <summary>
/// Canonical record key builders and Thing 3 auxiliary payload schema constants.
/// </summary>
public static class ThingKeys
{
    public const string EmptyPayloadSchema = "gamecult.thing3.empty.v1";
    public const string PointerEventSchema = "gamecult.thing3.pointer_event.v1";
    public const string WheelEventSchema = "gamecult.thing3.wheel_event.v1";
    public const string DragEventSchema = "gamecult.thing3.drag_event.v1";

    public static string SurfaceKey(string providerId, string label) =>
        $"thing:surface:{__CultgenDomain.Present(providerId, "ProviderId")}.{__CultgenDomain.ValidateSegment(__CultgenDomain.Present(label, "Label"))}";

    public static string CompositionKey(string publisher, string name, long version) =>
        $"thing:composition:{__CultgenDomain.Present(publisher, "Publisher")}.{__CultgenDomain.ValidateSegment(__CultgenDomain.Present(name, "Name"))}.v{__CultgenDomain.ValidateVersion(version).ToString(CultureInfo.InvariantCulture)}";

    public static string InvocationKey(string invocationId) =>
        $"thing:invocation:{__CultgenDomain.Present(invocationId, "InvocationId")}";

    public static string ResultKey(string invocationId, int seq) =>
        $"thing:result:{__CultgenDomain.Present(invocationId, "InvocationId")}.{__CultgenDomain.ValidateSeq(seq).ToString(CultureInfo.InvariantCulture)}";

    public static string AssetCatalogKey(string providerId, string catalogId) =>
        $"thing:asset_catalog:{__CultgenDomain.Present(providerId, "ProviderId")}.{__CultgenDomain.ValidateSegment(__CultgenDomain.Present(catalogId, "CatalogId"))}";
}

public sealed partial class SurfaceDocument
{
    [IgnoreMember]
    public string RecordKey => ThingKeys.SurfaceKey(ProviderId, Label);
}

public sealed partial class CompositionDocument
{
    [IgnoreMember]
    public string RecordKey => ThingKeys.CompositionKey(Publisher, Name, Version);
}

public sealed partial class CommandInvocation
{
    [IgnoreMember]
    public string RecordKey => ThingKeys.InvocationKey(InvocationId);
}

public sealed partial class AssetCatalog
{
    [IgnoreMember]
    public string RecordKey => ThingKeys.AssetCatalogKey(ProviderId, CatalogId);
}

public sealed partial class CompositionRef
{
    [IgnoreMember]
    public string RecordKey => ThingKeys.CompositionKey(Publisher, Name, Version);
}

public sealed partial class PointerEventPayload
{
    public const string SchemaName = ThingKeys.PointerEventSchema;
}

public sealed partial class WheelEventPayload
{
    public const string SchemaName = ThingKeys.WheelEventSchema;
}

public sealed partial class DragEventPayload
{
    public const string SchemaName = ThingKeys.DragEventSchema;

    public RecordPayload Encode()
    {
        var options = CultDocumentMessagePackSerialization.OptionsFor(typeof(DragEventPayload).Assembly);
        var bytes = MessagePackSerializer.Serialize(this, options);
        CultPayloadDepth.Check(bytes, typeof(DragEventPayload), PayloadDirection.Write);
        return new RecordPayload(SchemaName, bytes);
    }

    public static DragEventPayload Decode(RecordPayload payload)
    {
        if (payload is null) throw new ArgumentNullException(nameof(payload));
        if (!string.Equals(payload.Schema, SchemaName, StringComparison.Ordinal))
        {
            throw new ArgumentException(
                $"DragEventPayload schema mismatch: got '{payload.Schema}', expected '{SchemaName}'.",
                nameof(payload));
        }
        if (payload.Bytes.IsEmpty)
        {
            throw new ArgumentException("DragEventPayload bytes must be non-empty.", nameof(payload));
        }

        CultPayloadDepth.Check(payload.Bytes.Span, typeof(DragEventPayload), PayloadDirection.Read);
        var options = CultDocumentMessagePackSerialization.OptionsFor(typeof(DragEventPayload).Assembly);
        var decoded = MessagePackSerializer.Deserialize<DragEventPayload>(payload.Bytes, options, out var bytesRead);
        if (bytesRead != payload.Bytes.Length)
        {
            throw new MessagePackSerializationException(
                $"DragEventPayload has {payload.Bytes.Length - bytesRead} trailing bytes.");
        }
        return decoded;
    }
}

public sealed partial class KeyModifiers
{
    public static KeyModifiers None { get; } = new(false, false, false, false);
}
