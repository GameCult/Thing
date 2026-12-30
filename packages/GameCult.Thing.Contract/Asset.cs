using System.Collections.Generic;
using System.Collections.Immutable;
using GameCult.Caching;
using MessagePack;

namespace GameCult.Thing.Contract;

[MessagePackObject]
public sealed class AssetEntry
{
    [Key(0)] public string Id { get; }
    [Key(1)] public string MediaType { get; }
    [Key(2)] public string Uri { get; }
    [Key(3)] public int Width { get; }
    [Key(4)] public int Height { get; }

    public AssetEntry(string id, string mediaType, string uri, int width, int height)
    {
        Id = ThingDomain.Present(id, "Id");
        MediaType = ThingDomain.Present(mediaType, "MediaType");
        Uri = ThingDomain.Present(uri, "Uri");
        Width = ThingDomain.Count(width);
        Height = ThingDomain.Count(height);
    }
}

[CultDocument(DocumentType, SchemaName)]
[MessagePackObject]
public sealed class AssetCatalog
{
    public const string DocumentType = "gamecult.thing.asset_catalog";
    /// <summary>Versioned wire schema ID (<c>[CultDocument].SchemaVersion</c>, matching Rust <c>SCHEMA_NAME</c> and <c>ThingWire.StateSchemaOf&lt;T&gt;()</c>).</summary>
    public const string SchemaName = "gamecult.thing.asset_catalog.v1";

    [Key(0)] public string ProviderId { get; }
    [Key(1)] public string CatalogId { get; }
    [Key(2)] public long Version { get; }
    [Key(3)] public ImmutableArray<AssetEntry> Assets { get; }

    public AssetCatalog(string providerId, string catalogId, long version, IReadOnlyList<AssetEntry> assets)
    {
        ProviderId = ThingDomain.Present(providerId, "ProviderId");
        CatalogId = ThingDomain.Segment(catalogId);
        Version = ThingDomain.Version(version);
        Assets = ThingDomain.Items(assets, "Assets");
    }

    [IgnoreMember] public string RecordKey => ThingKeys.AssetCatalogKey(ProviderId, CatalogId);
}
