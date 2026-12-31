using System.Reflection;
using GameCult.Caching;
using GameCult.Caching.MessagePack;
using MessagePack;

namespace GameCult.Thing.Contract.Tests;

public sealed class Thing3ParityTests
{
    private static string ParityPath(string file) => Path.Combine(AppContext.BaseDirectory, "parity", file);
    private static string VectorPath(string file) => Path.Combine(AppContext.BaseDirectory, "vectors", file);

    private static readonly Type[] AllDocumentTypes =
    {
        typeof(SurfaceDocument),
        typeof(CompositionDocument),
        typeof(CommandInvocation),
        typeof(CommandResult),
        typeof(AssetCatalog),
        typeof(WidgetManifest),
    };

    [Test]
    public void AllSixThing3VectorsDecodeAndReEncodeByteForByte()
    {
        var registry = CultDocumentRegistry.ForTypes(AllDocumentTypes);
        var cases = new (Type DocType, string File, string ExpectedKey)[]
        {
            (typeof(SurfaceDocument), "surface.msgpack", "thing:surface:ygg.dash.main"),
            (typeof(CompositionDocument), "composition.msgpack", "thing:composition:ygg.dash.card.v1"),
            (typeof(CommandInvocation), "invocation.msgpack", "thing:invocation:3f2b8c1e-5d44-4a6b-9a07-1c2d3e4f5a6b"),
            (typeof(CommandResult), "result.msgpack", "thing:result:3f2b8c1e-5d44-4a6b-9a07-1c2d3e4f5a6b.2"),
            (typeof(AssetCatalog), "asset_catalog.msgpack", "thing:asset_catalog:ygg.dash.icons"),
            (typeof(WidgetManifest), "widget_manifest.msgpack", "thing:widgets"),
        };

        foreach (var (docType, file, expectedKey) in cases)
        {
            var raw = File.ReadAllBytes(VectorPath(file));
            var decoded = CultDocumentMessagePackSerialization.DeserializeUntyped(docType, raw, registry);
            var reEncoded = CultDocumentMessagePackSerialization.SerializeUntyped(decoded, docType, registry);
            Assert.That(reEncoded, Is.EqualTo(raw), file);

            var actualKey = (string)docType.GetProperty("RecordKey")!.GetValue(decoded)!;
            Assert.That(actualKey, Is.EqualTo(expectedKey), file);
        }

        // Also check WidgetManifest.DecodePayload / EncodePayload direct parity
        var wmBytes = File.ReadAllBytes(VectorPath("widget_manifest.msgpack"));
        var wm = WidgetManifest.FromStatePayload("ygg.dash", WidgetManifest.CanonicalRecordKey, wmBytes);
        Assert.That(wm.EncodePayload(), Is.EqualTo(wmBytes));

        // Spot check Thing 3 fields decoded from surface.msgpack
        var surface = (SurfaceDocument)CultDocumentMessagePackSerialization.DeserializeUntyped(
            typeof(SurfaceDocument),
            File.ReadAllBytes(VectorPath("surface.msgpack")),
            registry);
        Assert.That(surface.Title, Is.EqualTo("Thing 3 Parity Surface"));
        var rootBox = (BoxNode)surface.Root;
        Assert.That(rootBox.Common.Cursor, Is.EqualTo(CursorIcon.Grab));
        Assert.That(rootBox.Common.HitMode, Is.EqualTo(HitMode.DropTarget));
        Assert.That(rootBox.Common.Tooltip, Is.Not.Null);
        Assert.That(rootBox.Common.States?.Hover?.Cursor, Is.EqualTo(CursorIcon.Grabbing));
        Assert.That(rootBox.Style.Inset.Top, Is.Not.Null);
        Assert.That(rootBox.Style.Inset.Right, Is.Null);
        Assert.That(rootBox.Children.Last(), Is.TypeOf<PathNode>());
        var pathNode = (PathNode)rootBox.Children.Last();
        Assert.That(pathNode.Fill, Is.Not.Null);
        Assert.That(pathNode.Stroke, Is.Not.Null);
        Assert.That(pathNode.StrokePaint, Is.Not.Null);
    }

    [Test]
    public void CatalogMembersMatchGeneratedParityTsv()
    {
        var registry = CultDocumentRegistry.ForTypes(AllDocumentTypes);
        var actualRows = new List<string>
        {
            "type_id\tschema\tversion\tslot\tmember_name\ttype_name\tis_reference\tis_many\ttarget_schema_name\tis_name\tindex_alias",
        };

        foreach (var type in AllDocumentTypes.OrderBy(t => registry.GetRequired(t).ToCatalogEntry().SchemaName, StringComparer.Ordinal))
        {
            var entry = registry.GetRequired(type).ToCatalogEntry();
            foreach (var m in entry.Members)
            {
                actualRows.Add(
                    $"{entry.SchemaName}\t{entry.SchemaName}\t{entry.SchemaVersion}\t{m.Slot}\t{m.MemberName}\t{m.TypeName}\t"
                    + $"{(m.IsReference ? "true" : "false")}\t{(m.IsMany ? "true" : "false")}\t{m.TargetSchemaName ?? ""}\t{(m.IsName ? "true" : "false")}\t{m.IndexAlias ?? ""}");
            }
        }

        var expectedRows = File.ReadAllLines(ParityPath("catalog-members.tsv")).Where(l => l.Length > 0).ToArray();
        Assert.That(actualRows.ToArray(), Is.EqualTo(expectedRows));
    }

    [Test]
    public void ExportedTypesMatchTypeNamesTxtAndExplicitHandWrittenSurface()
    {
        var generatedNames = File.ReadAllLines(ParityPath("type-names.txt"))
            .Where(l => l.Length > 0)
            .OrderBy(n => n, StringComparer.Ordinal)
            .ToArray();

        var assemblyTypes = typeof(CommandResult).Assembly.GetExportedTypes();
        var nsContract = assemblyTypes
            .Where(t => t.Namespace == "GameCult.Thing.Contract")
            .Select(t => t.Name)
            .OrderBy(n => n, StringComparer.Ordinal)
            .ToArray();

        // In GameCult.Thing.Contract namespace: generated types + ThingKeys only.
        var expectedContractNs = generatedNames.Append("ThingKeys").OrderBy(n => n, StringComparer.Ordinal).ToArray();
        Assert.That(nsContract, Is.EqualTo(expectedContractNs));

        // In GameCult.Thing.Contract.Wire namespace: WsFrame types only.
        var nsWire = assemblyTypes
            .Where(t => t.Namespace == "GameCult.Thing.Contract.Wire")
            .Select(t => t.Name)
            .OrderBy(n => n, StringComparer.Ordinal)
            .ToArray();
        var expectedWireNs = new[]
        {
            "AdmitContractWsFrame",
            "AdmitStateWsFrame",
            "CommandInvocationWsFrame",
            "MountSurfaceWsFrame",
            "RemoveRecordWsFrame",
            "SchemaCatalogWsFrame",
            "ThingWsFrame",
            "ThingWsFrameErrorKind",
            "ThingWsFrameException",
            "ThingWsSchemaMember",
        };
        Assert.That(nsWire, Is.EqualTo(expectedWireNs));

        // No other namespaces exported.
        Assert.That(assemblyTypes.Length, Is.EqualTo(expectedContractNs.Length + expectedWireNs.Length));
    }

    [Test]
    public void UnitArmsAndValueEqualityBehaveCorrectly()
    {
        Assert.That(CursorIcon.Pointer == new CursorIconPointer(), Is.True);
        Assert.That(CursorIcon.Pointer.Equals(new CursorIconPointer()), Is.True);
        Assert.That(CursorIcon.Default == new CursorIconDefault(), Is.True);
        Assert.That(CursorIcon.NwseResize == new CursorIconNwseResize(), Is.True);
        Assert.That(CursorIcon.Pointer == CursorIcon.Grab, Is.False);
        Assert.That(HitMode.DropTarget == new HitModeDropTarget(), Is.True);

        var c1 = new ColorRefRgba(10, 20, 30, 255);
        var c2 = new ColorRefRgba(10, 20, 30, 255);
        Assert.That(c1, Is.EqualTo(c2));
        Assert.That(c1.GetHashCode(), Is.EqualTo(c2.GetHashCode()));
    }

    [Test]
    public void CommandResultEnforcesFactoryOnlyAndDomains()
    {
        var pubCtors = typeof(CommandResult).GetConstructors(BindingFlags.Public | BindingFlags.Instance);
        var privCtors = typeof(CommandResult).GetConstructors(BindingFlags.NonPublic | BindingFlags.Instance);
        Assert.That(pubCtors, Is.Empty);
        Assert.That(privCtors, Has.Length.EqualTo(1));

        Assert.Throws<ThingDomainException>(() => CommandResult.Pending(null!, 1, "m"));
        Assert.Throws<ThingDomainException>(() => CommandResult.Completed(null!, 1, null, false, null));
        Assert.Throws<ThingDomainException>(() => CommandResult.Denied(null!, 1, "r", null));
        Assert.Throws<ThingDomainException>(() => CommandResult.Failed(null!, 1, "r"));

        var registry = CultDocumentRegistry.ForTypes(AllDocumentTypes);
        var inv = (CommandInvocation)CultDocumentMessagePackSerialization.DeserializeUntyped(
            typeof(CommandInvocation),
            File.ReadAllBytes(VectorPath("invocation.msgpack")),
            registry);

        Assert.Throws<ThingDomainException>(() => CommandResult.Failed(inv, 0, "r"));
        Assert.Throws<ThingDomainException>(() => CommandResult.Failed(inv, -1, "r"));

        // Wire decode also refuses seq = 0
        var badResultBytes = MessagePackSerializer.Serialize(new object?[]
        {
            inv.InvocationId,
            0,
            new object?[] { 3, new object?[] { "reason" } },
        });
        var ex = Assert.Throws<MessagePackSerializationException>(() =>
            CultDocumentMessagePackSerialization.DeserializeUntyped(typeof(CommandResult), badResultBytes, registry));
        Assert.That(ex!.InnerException, Is.TypeOf<ThingDomainException>());

        // Domain refusals across Thing 3 domains
        Assert.Throws<ThingDomainException>(() => new FontAxis("bad", 400.0));
        Assert.Throws<ThingDomainException>(() => new ShortcutKeyChar("ab"));
        Assert.Throws<ThingDomainException>(() => new ValOpacityConst(1.5));
        Assert.Throws<ThingDomainException>(() => new ValFiniteF64Const(double.NaN));
        Assert.Throws<ThingDomainException>(() => new StaticBorder(new StaticSolidFill(new ColorRefToken("a")), -1.0));
    }
}
