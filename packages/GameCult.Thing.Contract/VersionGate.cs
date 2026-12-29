using System;
using System.Collections.Generic;
using System.Reflection;
using GameCult.Caching;
using GameCult.Caching.MessagePack;

namespace GameCult.Thing.Contract;

/// <summary>
/// Consumer-side schemaVersion gate for the five Thing contract document kinds. Mirrors Rust
/// <c>thing_state::store::{verify_contract_version, verify_contract_catalog, verify_store_catalog}</c>
/// outside CultCache compatible-drift resolution.
/// </summary>
public static class ThingVersionGate
{
    private readonly struct ContractKind
    {
        public readonly string SchemaName;
        public readonly string SchemaVersion;

        public ContractKind(Type documentType)
        {
            var attribute = documentType.GetCustomAttribute<CultDocumentAttribute>(inherit: false)
                ?? throw new InvalidOperationException($"Type '{documentType.Name}' is missing [CultDocument].");
            SchemaName = attribute.SchemaName;
            SchemaVersion = attribute.SchemaVersion;
        }
    }

    private static readonly ContractKind[] ContractKinds =
    {
        new(typeof(SurfaceDocument)),
        new(typeof(CompositionDocument)),
        new(typeof(CommandInvocation)),
        new(typeof(CommandResult)),
        new(typeof(AssetCatalog)),
    };

    private static readonly Dictionary<string, string> ExpectedVersions = BuildExpectedVersions();

    private static Dictionary<string, string> BuildExpectedVersions()
    {
        var map = new Dictionary<string, string>(ContractKinds.Length, StringComparer.Ordinal);
        foreach (var kind in ContractKinds)
            map[kind.SchemaName] = kind.SchemaVersion;
        return map;
    }

    /// <summary>Returns whether <paramref name="contractKind"/> is one of the five Thing contract schema names.</summary>
    public static bool IsContractKind(string? contractKind) =>
        contractKind is not null && ExpectedVersions.ContainsKey(contractKind);

    /// <summary>
    /// Verifies that <paramref name="catalog"/> publishes <typeparamref name="T"/> (resolving <paramref name="entryId"/>
    /// first when provided, then <c>T</c>'s <c>SchemaName</c> through <c>SchemaId</c>, <c>CompatibleSchemaIds</c>,
    /// and <c>SchemaName</c>) with exact <c>SchemaVersion</c>.
    /// </summary>
    public static void VerifyContractVersion<T>(IReadOnlyList<CultSchemaCatalogEntry> catalog, string? entryId = null) where T : class
    {
        if (catalog is null) throw new ArgumentNullException(nameof(catalog));
        var attribute = typeof(T).GetCustomAttribute<CultDocumentAttribute>(inherit: false)
            ?? throw new InvalidOperationException($"Type '{typeof(T).Name}' is missing [CultDocument].");
        VerifyExpected(catalog, attribute.SchemaName, attribute.SchemaVersion, entryId);
    }

    /// <summary>
    /// Gates a Thing contract <paramref name="contractKind"/> against <paramref name="catalog"/> before payload decoding.
    /// Non-Thing schema names pass through untouched.
    /// </summary>
    public static void VerifyContractCatalog(IReadOnlyList<CultSchemaCatalogEntry> catalog, string contractKind) =>
        VerifyContractCatalogEntry(catalog, contractKind, null);

    /// <summary>
    /// Gates a Thing contract <paramref name="contractKind"/> (optionally preferring an envelope's <paramref name="entryId"/>,
    /// e.g. <c>sha256:...</c>) against <paramref name="catalog"/> before payload decoding. Non-Thing schema names pass through untouched.
    /// </summary>
    public static void VerifyContractCatalogEntry(IReadOnlyList<CultSchemaCatalogEntry> catalog, string contractKind, string? entryId)
    {
        if (catalog is null) throw new ArgumentNullException(nameof(catalog));
        if (contractKind is null) throw new ArgumentNullException(nameof(contractKind));
        if (!ExpectedVersions.TryGetValue(contractKind, out var expected)) return;
        VerifyExpected(catalog, contractKind, expected, entryId);
    }

    /// <summary>
    /// Deserializes a single-file store snapshot (letting <see cref="CultStoreUnreadableException"/> propagate on
    /// corrupt, legacy, or catalog-less bytes) and fails closed if any catalog entry claiming a Thing contract kind
    /// carries a mismatched or empty <c>SchemaVersion</c>.
    /// </summary>
    public static IReadOnlyList<CultSchemaCatalogEntry> VerifyStoreCatalog(byte[] storeBytes)
    {
        if (storeBytes is null) throw new ArgumentNullException(nameof(storeBytes));
        var snapshot = CultDocumentMessagePackSerialization.DeserializeSnapshot(storeBytes);
        VerifyStoreCatalog(snapshot.SchemaCatalog);
        return snapshot.SchemaCatalog;
    }

    /// <summary>
    /// Fails closed if any entry in <paramref name="catalog"/> claiming a Thing contract kind (via <c>SchemaId</c>,
    /// <c>SchemaName</c>, or <c>CompatibleSchemaIds</c>) carries a mismatched or empty <c>SchemaVersion</c>.
    /// </summary>
    public static void VerifyStoreCatalog(IReadOnlyList<CultSchemaCatalogEntry> catalog)
    {
        if (catalog is null) throw new ArgumentNullException(nameof(catalog));
        foreach (var entry in catalog)
        {
            if (entry is null) continue;
            CheckEntryKey(entry, entry.SchemaId);
            CheckEntryKey(entry, entry.SchemaName);
            if (entry.CompatibleSchemaIds is not null)
            {
                foreach (var compatibleId in entry.CompatibleSchemaIds)
                    CheckEntryKey(entry, compatibleId);
            }
        }
    }

    private static void CheckEntryKey(CultSchemaCatalogEntry entry, string? key)
    {
        if (key is null || !ExpectedVersions.TryGetValue(key, out var expected)) return;
        if (!string.Equals(entry.SchemaVersion, expected, StringComparison.Ordinal))
        {
            throw new InvalidOperationException(
                $"{entry.SchemaId}: schemaVersion mismatch (got '{entry.SchemaVersion}', expected '{expected}').");
        }
    }

    private static void VerifyExpected(IReadOnlyList<CultSchemaCatalogEntry> catalog, string type, string expected, string? entryId)
    {
        var entry = ResolveEntry(catalog, type, entryId);
        var label = entryId ?? type;
        if (entry is null)
        {
            throw new InvalidOperationException($"{label}: missing catalog schemaVersion (expected '{expected}').");
        }

        if (!string.Equals(entry.SchemaVersion, expected, StringComparison.Ordinal))
        {
            throw new InvalidOperationException(
                $"{label}: schemaVersion mismatch (got '{entry.SchemaVersion}', expected '{expected}').");
        }
    }

    private static CultSchemaCatalogEntry? ResolveEntry(IReadOnlyList<CultSchemaCatalogEntry> catalog, string type, string? entryId)
    {
        if (entryId is not null)
        {
            foreach (var candidate in catalog)
                if (candidate is not null && string.Equals(candidate.SchemaId, entryId, StringComparison.Ordinal))
                    return candidate;
            foreach (var candidate in catalog)
                if (candidate is not null && ContainsId(candidate.CompatibleSchemaIds, entryId))
                    return candidate;
        }

        foreach (var candidate in catalog)
            if (candidate is not null && string.Equals(candidate.SchemaId, type, StringComparison.Ordinal))
                return candidate;
        foreach (var candidate in catalog)
            if (candidate is not null && ContainsId(candidate.CompatibleSchemaIds, type))
                return candidate;
        foreach (var candidate in catalog)
            if (candidate is not null &&
                (string.Equals(candidate.SchemaName, type, StringComparison.Ordinal) ||
                 string.Equals(candidate.SchemaId, type, StringComparison.Ordinal)))
                return candidate;

        return null;
    }

    private static bool ContainsId(string[]? ids, string target)
    {
        if (ids is null) return false;
        foreach (var id in ids)
            if (string.Equals(id, target, StringComparison.Ordinal))
                return true;
        return false;
    }
}
