using GameCult.Caching;
using GameCult.Caching.MessagePack;
using static GameCult.Thing.Contract.Tests.Builders;

namespace GameCult.Thing.Contract.Tests;

/// <summary>
/// Parity with the TypeScript package, both ways. written-by-ts.cc is a store @gamecult/thing-contract's CultCache wrote
/// from its own builders: this reads it through CultCacheMessagePack, whose reader compares member type names, and each of
/// its five records re-encodes to its value golden under the package's own key. written-by-cs.cc is the store this test
/// writes from the C# builders and the TypeScript package's parity.test.ts reads. THING_PARITY_WRITE=1 rewrites
/// written-by-cs.cc in tests/thing-contract-parity; every other run writes only a temp store.
/// </summary>
public sealed class ParityTests
{
    private static string ParityPath(string file) => Path.Combine(AppContext.BaseDirectory, "parity", file);

    internal static string SourceParityPath(string file)
    {
        for (var here = new DirectoryInfo(AppContext.BaseDirectory); here != null; here = here.Parent)
        {
            var candidate = Path.Combine(here.FullName, "tests", "thing-contract-parity");
            if (Directory.Exists(candidate)) return Path.Combine(candidate, file);
        }

        throw new DirectoryNotFoundException("tests/thing-contract-parity is not above the test output");
    }

    private static (object Value, string Golden, string Key)[] Records(CultCache cache) =>
        new (object, string, string)[]
        {
            (cache.GetAll<SurfaceDocument>().Single(), "surface-all-arms", "thing:surface:provider.a.main"),
            (cache.GetAll<CompositionDocument>().Single(), "composition-all-params", "thing:composition:provider.a.panel.v3"),
            (cache.GetAll<CommandInvocation>().Single(), "invocation-all-inputs", "thing:invocation:3f2b8c1e-5d44-4a6b-9a07-1c2d3e4f5a6b"),
            (cache.GetAll<CommandResult>().Single(), "result-pending", "thing:result:3f2b8c1e-5d44-4a6b-9a07-1c2d3e4f5a6b.1"),
            (cache.GetAll<AssetCatalog>().Single(), "asset-catalog", "thing:asset_catalog:provider.a.icons"),
        };

    // Stored under the package's own record key, the one keys.ts builds, so the other runtime finds each record by it.
    private static void Put(CultCacheBatch batch, object document) =>
        batch.Upsert(document.GetType(), document, new CultRecordKey((string)document.GetType().GetProperty("RecordKey")!.GetValue(document)!));

    private static void AssertFiveRecords(CultCache cache)
    {
        foreach (var (value, golden, key) in Records(cache))
        {
            Assert.That(Convert.ToHexString(Wire.Write(value)), Is.EqualTo(Convert.ToHexString(Wire.Golden($"{golden}.bin"))), golden);
            Assert.That((string)value.GetType().GetProperty("RecordKey")!.GetValue(value)!, Is.EqualTo(key), golden);
        }

        Assert.That(cache.GetAll<SurfaceDocument>().Count() + cache.GetAll<CompositionDocument>().Count() + cache.GetAll<CommandInvocation>().Count()
                    + cache.GetAll<CommandResult>().Count() + cache.GetAll<AssetCatalog>().Count(), Is.EqualTo(5));
    }

    private static CultCache OpenCopy(string source, out string scratch, byte[]? bytes = null)
    {
        scratch = Path.Combine(Path.GetTempPath(), $"thing-parity-{Guid.NewGuid():N}.cc");
        if (bytes == null) File.Copy(source, scratch);
        else File.WriteAllBytes(scratch, bytes);
        return CultCacheMessagePack.Create(scratch, new CultCacheOpenOptions { Registry = Wire.Registry, ReadOnly = true });
    }

    [Test]
    public void TheStoreTypeScriptWroteOpensToFiveRecordsThatReEncodeToTheGoldens()
    {
        using var cache = OpenCopy(ParityPath("written-by-ts.cc"), out var scratch);
        try
        {
            AssertFiveRecords(cache);
        }
        finally
        {
            cache.Dispose();
            File.Delete(scratch);
        }
    }

    [Test]
    public void AStoreTypeScriptWroteWithOneDriftedTypeNameIsRefused()
    {
        var written = File.ReadAllBytes(ParityPath("written-by-ts.cc"));
        var from = System.Text.Encoding.UTF8.GetBytes("System.Int64");
        var to = System.Text.Encoding.UTF8.GetBytes("System.Int32");
        var drifted = (byte[])written.Clone();
        var patched = 0;
        for (var i = 0; i + from.Length <= drifted.Length; i++)
        {
            if (!drifted.AsSpan(i, from.Length).SequenceEqual(from)) continue;
            to.CopyTo(drifted, i);
            patched++;
        }

        Assert.That(patched, Is.GreaterThan(0), "a member type name was recorded");
        var scratch = "";
        try
        {
            var error = Assert.Catch(() =>
            {
                using var cache = OpenCopy("", out scratch, drifted);
                cache.GetAll<AssetCatalog>().ToList();
            })!;
            Assert.That(Wire.Flatten(error), Does.Contain("changed type").And.Contain("System.Int32").And.Contain("System.Int64"));
        }
        finally
        {
            if (scratch != "") File.Delete(scratch);
        }
    }

    [Test]
    public void TheStoreThisPackageWritesReopensToFiveRecordsAndIsTheFixtureTypeScriptReads()
    {
        var scratch = Path.Combine(Path.GetTempPath(), $"thing-parity-{Guid.NewGuid():N}.cc");
        try
        {
            using (var cache = CultCacheMessagePack.Create(scratch, new CultCacheOpenOptions { Registry = Wire.Registry }))
            {
                cache.Commit(b =>
                {
                    Put(b, FullSurface());
                    Put(b, FullComposition());
                    Put(b, Invocation());
                    Put(b, Results(Invocation()).Single(r => r.Name == "result-pending").Result);
                    Put(b, FullAssetCatalog());
                });
                cache.FlushAsync().GetAwaiter().GetResult();
            }

            using (var reopened = CultCacheMessagePack.Create(scratch, new CultCacheOpenOptions { Registry = Wire.Registry, ReadOnly = true }))
            {
                AssertFiveRecords(reopened);
            }

            if (Environment.GetEnvironmentVariable("THING_PARITY_WRITE") == "1") File.Copy(scratch, SourceParityPath("written-by-cs.cc"), overwrite: true);
        }
        finally
        {
            File.Delete(scratch);
        }
    }
}
