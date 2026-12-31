using System.Reflection;
using System.Text;
using GameCult.Caching;
using GameCult.Caching.MessagePack;
using GameCult.Thing.Contract.Wire;
using MessagePack;

namespace GameCult.Thing.Contract.Tests;

public sealed class WsFrameTests
{
    [CultDocument("s", "s")]
    [MessagePackObject]
    public sealed class SampleHitsState
    {
        [Key(0)]
        public long Hits { get; set; }
    }

    [CultDocument("game.test.ref_state", "game.test.ref_state.v1")]
    [MessagePackObject]
    public sealed class SampleRefState
    {
        [Key(0)]
        [CultName]
        public string Title { get; set; } = string.Empty;

        [Key(1)]
        [CultIndex("hits_alias")]
        public int Count { get; set; }

        [Key(2)]
        [CultReference(typeof(SampleHitsState))]
        public CultRecordRef<SampleHitsState> Target { get; set; }
    }

    private static ThingWsSchemaMember SampleMember() =>
        new(
            slot: 0,
            memberName: "hits",
            typeName: "System.Int64",
            isReference: false,
            isMany: false,
            targetSchemaName: null,
            isName: false,
            indexAlias: null);

    [Test]
    public void DocumentTypeSchemaNameAndSchemaVersionMatchOptionATriples()
    {
        var cases = new (Type DocType, string DocumentType, string SchemaName, string SchemaVersion, string ExpectedDocType, string ExpectedSchemaName, string ExpectedSchemaVersion)[]
        {
            (typeof(SurfaceDocument), SurfaceDocument.DocumentType, SurfaceDocument.SchemaName, SurfaceDocument.SchemaVersion, "gamecult.thing3.surface", "gamecult.thing3.surface", "gamecult.thing3.surface.v1"),
            (typeof(CompositionDocument), CompositionDocument.DocumentType, CompositionDocument.SchemaName, CompositionDocument.SchemaVersion, "gamecult.thing3.composition", "gamecult.thing3.composition", "gamecult.thing3.composition.v1"),
            (typeof(CommandInvocation), CommandInvocation.DocumentType, CommandInvocation.SchemaName, CommandInvocation.SchemaVersion, "gamecult.thing3.command_invocation", "gamecult.thing3.command_invocation", "gamecult.thing3.command_invocation.v1"),
            (typeof(CommandResult), CommandResult.DocumentType, CommandResult.SchemaName, CommandResult.SchemaVersion, "gamecult.thing3.command_result", "gamecult.thing3.command_result", "gamecult.thing3.command_result.v1"),
            (typeof(AssetCatalog), AssetCatalog.DocumentType, AssetCatalog.SchemaName, AssetCatalog.SchemaVersion, "gamecult.thing3.asset_catalog", "gamecult.thing3.asset_catalog", "gamecult.thing3.asset_catalog.v1"),
            (typeof(WidgetManifest), WidgetManifest.DocumentType, WidgetManifest.SchemaName, WidgetManifest.SchemaVersion, "gamecult.thing3.widget_manifest.v1", "gamecult.thing3.widget_manifest.v1", "gamecult.thing3.widget_manifest.v1"),
        };

        foreach (var (docType, docTypeConst, schemaNameConst, schemaVersionConst, expectedDocType, expectedSchemaName, expectedSchemaVersion) in cases)
        {
            Assert.That(docTypeConst, Is.EqualTo(expectedDocType), docType.Name);
            Assert.That(schemaNameConst, Is.EqualTo(expectedSchemaName), docType.Name);
            Assert.That(schemaVersionConst, Is.EqualTo(expectedSchemaVersion), docType.Name);
            var attr = docType.GetCustomAttribute<CultDocumentAttribute>(inherit: false);
            Assert.That(attr, Is.Not.Null, docType.Name);
            Assert.That(attr!.SchemaName, Is.EqualTo(docTypeConst), docType.Name);
            Assert.That(attr.SchemaVersion, Is.EqualTo(schemaVersionConst), docType.Name);
        }

        Assert.That(ThingKeys.EmptyPayloadSchema, Is.EqualTo("gamecult.thing3.empty.v1"));
        Assert.That(ThingKeys.PointerEventSchema, Is.EqualTo("gamecult.thing3.pointer_event.v1"));
        Assert.That(ThingKeys.WheelEventSchema, Is.EqualTo("gamecult.thing3.wheel_event.v1"));
        Assert.That(PointerEventPayload.SchemaName, Is.EqualTo(ThingKeys.PointerEventSchema));
        Assert.That(WheelEventPayload.SchemaName, Is.EqualTo(ThingKeys.WheelEventSchema));
    }

    [Test]
    public void GoldenAllSixTagsBytesMatchRustPinnedVectors()
    {
        var schemaCatFrame = new SchemaCatalogWsFrame("s", new[] { SampleMember() });
        var expectedCat = new byte[]
        {
            0x01,
            0, 0, 0, 1, (byte)'s',
            0, 0, 0, 26,
            0x91, 0x98, 0x00,
            0xa4, (byte)'h', (byte)'i', (byte)'t', (byte)'s',
            0xac, (byte)'S', (byte)'y', (byte)'s', (byte)'t', (byte)'e', (byte)'m', (byte)'.', (byte)'I', (byte)'n', (byte)'t', (byte)'6', (byte)'4',
            0xc2, 0xc2, 0xc0, 0xc2, 0xc0,
        };
        Assert.That(ThingWsFrame.Encode(schemaCatFrame), Is.EqualTo(expectedCat));
        Assert.That(ThingWsFrame.Decode(expectedCat), Is.EqualTo(schemaCatFrame));

        var admitContractFrame = new AdmitContractWsFrame(
            providerId: "p",
            schemaName: "sc",
            recordKey: "k",
            storedAt: "t",
            payload: new byte[] { 0x91, 0x01 });
        var expectedAdmitContract = new byte[]
        {
            0x02,
            0, 0, 0, 1, (byte)'p',
            0, 0, 0, 2, (byte)'s', (byte)'c',
            0, 0, 0, 1, (byte)'k',
            0, 0, 0, 1, (byte)'t',
            0, 0, 0, 2, 0x91, 0x01,
        };
        Assert.That(ThingWsFrame.Encode(admitContractFrame), Is.EqualTo(expectedAdmitContract));
        Assert.That(ThingWsFrame.Decode(expectedAdmitContract), Is.EqualTo(admitContractFrame));

        var admitStateFrame = new AdmitStateWsFrame(
            providerId: "p",
            schemaName: "sc",
            recordKey: "k",
            payload: new byte[] { 0x91, 0x2a });
        var expectedAdmitState = new byte[]
        {
            0x03,
            0, 0, 0, 1, (byte)'p',
            0, 0, 0, 2, (byte)'s', (byte)'c',
            0, 0, 0, 1, (byte)'k',
            0, 0, 0, 2, 0x91, 0x2a,
        };
        Assert.That(ThingWsFrame.Encode(admitStateFrame), Is.EqualTo(expectedAdmitState));
        Assert.That(ThingWsFrame.Decode(expectedAdmitState), Is.EqualTo(admitStateFrame));

        var removeFrame = new RemoveRecordWsFrame(
            providerId: "p",
            schemaName: "sc",
            recordKey: "k");
        var expectedRemove = new byte[]
        {
            0x04,
            0, 0, 0, 1, (byte)'p',
            0, 0, 0, 2, (byte)'s', (byte)'c',
            0, 0, 0, 1, (byte)'k',
        };
        Assert.That(ThingWsFrame.Encode(removeFrame), Is.EqualTo(expectedRemove));
        Assert.That(ThingWsFrame.Decode(expectedRemove), Is.EqualTo(removeFrame));

        var mountFrame = new MountSurfaceWsFrame(
            providerId: "ygg.dash",
            surfaceKey: "thing:surface:ygg.dash.main");
        var expectedMount = new byte[]
        {
            0x05,
            0, 0, 0, 8, (byte)'y', (byte)'g', (byte)'g', (byte)'.', (byte)'d', (byte)'a', (byte)'s', (byte)'h',
            0, 0, 0, 27,
            (byte)'t', (byte)'h', (byte)'i', (byte)'n', (byte)'g', (byte)':', (byte)'s', (byte)'u', (byte)'r', (byte)'f', (byte)'a', (byte)'c', (byte)'e', (byte)':',
            (byte)'y', (byte)'g', (byte)'g', (byte)'.', (byte)'d', (byte)'a', (byte)'s', (byte)'h', (byte)'.', (byte)'m', (byte)'a', (byte)'i', (byte)'n',
        };
        Assert.That(ThingWsFrame.Encode(mountFrame), Is.EqualTo(expectedMount));
        Assert.That(ThingWsFrame.Decode(expectedMount), Is.EqualTo(mountFrame));

        var invocationFrame = new CommandInvocationWsFrame(
            providerId: "p1",
            payload: new byte[] { 0x91, 0x07 });
        var expectedInvocation = new byte[]
        {
            0x10, 0, 0, 0, 2, (byte)'p', (byte)'1', 0, 0, 0, 2, 0x91, 0x07,
        };
        Assert.That(ThingWsFrame.Encode(invocationFrame), Is.EqualTo(expectedInvocation));
        Assert.That(ThingWsFrame.Decode(expectedInvocation), Is.EqualTo(invocationFrame));
    }

    [Test]
    public void RoundTripsAllSixFrameTagsAndEmptyFinalFields()
    {
        ThingWsFrame[] frames =
        {
            new SchemaCatalogWsFrame("ygg.traffic.v1", new[] { SampleMember() }),
            new AdmitContractWsFrame("ygg.dash", SurfaceDocument.SchemaName, "thing:surface:ygg.dash.main", "2026-12-28T00:00:00Z", new byte[] { 0x91, 0x01 }),
            new AdmitStateWsFrame("ygg.dash", "ygg.traffic.v1", "state:main", new byte[] { 0x91, 0x2a }),
            new RemoveRecordWsFrame("ygg.dash", "ygg.traffic.v1", "state:main"),
            new MountSurfaceWsFrame("ygg.dash", "thing:surface:ygg.dash.main"),
            new CommandInvocationWsFrame("ygg.dash", new byte[] { 0x92, 0xa2, (byte)'o', (byte)'k', 0x01 }),
        };

        foreach (var frame in frames)
        {
            var encoded = ThingWsFrame.Encode(frame);
            var decoded = ThingWsFrame.Decode(encoded);
            Assert.That(decoded, Is.EqualTo(frame));
            Assert.That(decoded.GetHashCode(), Is.EqualTo(frame.GetHashCode()));
        }

        ThingWsFrame[] emptyFinal =
        {
            new CommandInvocationWsFrame("p", Array.Empty<byte>()),
            new MountSurfaceWsFrame("p", string.Empty),
            new RemoveRecordWsFrame("p", "s", string.Empty),
            new AdmitStateWsFrame("p", "s", "k", ReadOnlyMemory<byte>.Empty),
            new AdmitContractWsFrame("p", "s", "k", string.Empty, ReadOnlyMemory<byte>.Empty),
        };

        foreach (var frame in emptyFinal)
        {
            var encoded = ThingWsFrame.Encode(frame);
            Assert.That(encoded[^4..], Is.EqualTo(new byte[] { 0, 0, 0, 0 }));
            Assert.That(ThingWsFrame.Decode(encoded), Is.EqualTo(frame));
        }
    }

    [Test]
    public void CultCacheCatalogMembersIntegrateWithSchemaCatalogWsFrame()
    {
        var registry = CultDocumentRegistry.ForTypes(new[] { typeof(SampleHitsState), typeof(SampleRefState) });

        var refEntry = registry.GetRequired(typeof(SampleRefState)).ToCatalogEntry();
        var frame = new SchemaCatalogWsFrame(refEntry.SchemaName, refEntry.Members);
        var roundTripped = (SchemaCatalogWsFrame)ThingWsFrame.Decode(ThingWsFrame.Encode(frame));
        Assert.That(roundTripped, Is.EqualTo(frame));
        Assert.That(roundTripped.SchemaName, Is.EqualTo("game.test.ref_state"));
        Assert.That(roundTripped.Members, Has.Length.EqualTo(3));
        Assert.That(roundTripped.Members[0].IsName, Is.True);
        Assert.That(roundTripped.Members[1].IndexAlias, Is.EqualTo("hits_alias"));
        Assert.That(roundTripped.Members[2].IsReference, Is.True);
        Assert.That(roundTripped.Members[2].TargetSchemaName, Is.EqualTo("s"));

        Assert.Throws<ArgumentNullException>(() => ThingWsSchemaMember.FromCatalogEntry(null!));
        Assert.Throws<ArgumentException>(() => ThingWsSchemaMember.FromCatalogEntry(new CultSchemaMemberCatalogEntry { MemberName = null!, TypeName = "System.Int32" }));
        Assert.Throws<ArgumentException>(() => ThingWsSchemaMember.FromCatalogEntry(new CultSchemaMemberCatalogEntry { MemberName = "", TypeName = "System.Int32" }));
        Assert.Throws<ArgumentException>(() => ThingWsSchemaMember.FromCatalogEntry(new CultSchemaMemberCatalogEntry { MemberName = "x", TypeName = null! }));
        Assert.Throws<ArgumentException>(() => ThingWsSchemaMember.FromCatalogEntry(new CultSchemaMemberCatalogEntry { MemberName = "x", TypeName = "" }));
        Assert.Throws<ArgumentOutOfRangeException>(() => ThingWsSchemaMember.FromCatalogEntry(new CultSchemaMemberCatalogEntry { Slot = -1, MemberName = "x", TypeName = "System.Int32" }));
    }

    [Test]
    public void RejectsAllSevenErrorCasesWithExactKindsAndBoundaries()
    {
        Assert.That(ThingWsFrame.MaxFrameBytes, Is.EqualTo(16 * 1024 * 1024));

        // 1. EmptyFrame
        var emptyEx = Assert.Throws<ThingWsFrameException>(() => ThingWsFrame.Decode(ReadOnlySpan<byte>.Empty))!;
        Assert.That(emptyEx.Kind, Is.EqualTo(ThingWsFrameErrorKind.EmptyFrame));

        // 2. FrameTooLarge on Decode and Encode + exact MaxFrameBytes boundary
        var oversized = new byte[ThingWsFrame.MaxFrameBytes + 1];
        oversized[0] = ThingWsFrame.TagMountSurface;
        var decodeTooLarge = Assert.Throws<ThingWsFrameException>(() => ThingWsFrame.Decode(oversized))!;
        Assert.That(decodeTooLarge.Kind, Is.EqualTo(ThingWsFrameErrorKind.FrameTooLarge));

        var exactPayload = new byte[ThingWsFrame.MaxFrameBytes - 9];
        Array.Fill(exactPayload, (byte)0x55);
        var exactFrame = new CommandInvocationWsFrame(string.Empty, exactPayload);
        var exactEncoded = ThingWsFrame.Encode(exactFrame);
        Assert.That(exactEncoded, Has.Length.EqualTo(ThingWsFrame.MaxFrameBytes));
        Assert.That(ThingWsFrame.Decode(exactEncoded), Is.EqualTo(exactFrame));

        var oneTooBig = new CommandInvocationWsFrame(string.Empty, new byte[ThingWsFrame.MaxFrameBytes - 8]);
        var encodeTooLarge = Assert.Throws<ThingWsFrameException>(() => ThingWsFrame.Encode(oneTooBig))!;
        Assert.That(encodeTooLarge.Kind, Is.EqualTo(ThingWsFrameErrorKind.FrameTooLarge));

        var hugeSchemaName = new string('a', ThingWsFrame.MaxFrameBytes);
        var oversizedSchemaCatalog = Assert.Throws<ThingWsFrameException>(() =>
            ThingWsFrame.Encode(new SchemaCatalogWsFrame(hugeSchemaName, new[] { SampleMember() })))!;
        Assert.That(oversizedSchemaCatalog.Kind, Is.EqualTo(ThingWsFrameErrorKind.FrameTooLarge));

        // 3. UnknownTag
        var unknownEx = Assert.Throws<ThingWsFrameException>(() => ThingWsFrame.Decode(new byte[] { 0x7f }))!;
        Assert.That(unknownEx.Kind, Is.EqualTo(ThingWsFrameErrorKind.UnknownTag));

        // 4. UnexpectedEof
        var mountBytes = ThingWsFrame.Encode(new MountSurfaceWsFrame("p", "thing:surface:p.s"));
        Assert.That(
            Assert.Throws<ThingWsFrameException>(() => ThingWsFrame.Decode(mountBytes.AsSpan(0, mountBytes.Length - 1)))!.Kind,
            Is.EqualTo(ThingWsFrameErrorKind.UnexpectedEof));
        Assert.That(
            Assert.Throws<ThingWsFrameException>(() => ThingWsFrame.Decode(new byte[] { ThingWsFrame.TagMountSurface }))!.Kind,
            Is.EqualTo(ThingWsFrameErrorKind.UnexpectedEof));
        Assert.That(
            Assert.Throws<ThingWsFrameException>(() => ThingWsFrame.Decode(new byte[] { ThingWsFrame.TagMountSurface, 0, 0 }))!.Kind,
            Is.EqualTo(ThingWsFrameErrorKind.UnexpectedEof));
        Assert.That(
            Assert.Throws<ThingWsFrameException>(() => ThingWsFrame.Decode(new byte[] { ThingWsFrame.TagMountSurface, 0, 0, 1 }))!.Kind,
            Is.EqualTo(ThingWsFrameErrorKind.UnexpectedEof));
        Assert.That(
            Assert.Throws<ThingWsFrameException>(() => ThingWsFrame.Decode(new byte[] { ThingWsFrame.TagCommandInvocation, 0xff, 0xff, 0xff, 0xff }))!.Kind,
            Is.EqualTo(ThingWsFrameErrorKind.UnexpectedEof));

        // 5. TrailingBytes
        var twoTrailing = mountBytes.Concat(new byte[] { 0xaa, 0xbb }).ToArray();
        var trailingEx = Assert.Throws<ThingWsFrameException>(() => ThingWsFrame.Decode(twoTrailing))!;
        Assert.That(trailingEx.Kind, Is.EqualTo(ThingWsFrameErrorKind.TrailingBytes));
        Assert.That(trailingEx.Message, Does.Contain("2 trailing"));

        // 6. InvalidUtf8
        var badUtf8 = new byte[] { ThingWsFrame.TagMountSurface, 0, 0, 0, 1, 0xff, 0, 0, 0, 1, (byte)'a' };
        var utf8Ex = Assert.Throws<ThingWsFrameException>(() => ThingWsFrame.Decode(badUtf8))!;
        Assert.That(utf8Ex.Kind, Is.EqualTo(ThingWsFrameErrorKind.InvalidUtf8));

        var unpairedSurrogate = "\uD800";
        var encodeBadUtf8 = Assert.Throws<ThingWsFrameException>(() =>
            ThingWsFrame.Encode(new MountSurfaceWsFrame(unpairedSurrogate, "s")))!;
        Assert.That(encodeBadUtf8.Kind, Is.EqualTo(ThingWsFrameErrorKind.InvalidUtf8));

        var encodeBadMemberUtf8 = Assert.Throws<ThingWsFrameException>(() =>
            ThingWsFrame.Encode(new SchemaCatalogWsFrame("s", new[] { new ThingWsSchemaMember(0, unpairedSurrogate, "b") })))!;
        Assert.That(encodeBadMemberUtf8.Kind, Is.EqualTo(ThingWsFrameErrorKind.InvalidUtf8));

        // 7a: Trailing byte inside members MessagePack payload (via CultPayloadDepth.Check)
        var validCat = ThingWsFrame.Encode(new SchemaCatalogWsFrame("bad.schema.v1", new[] { SampleMember() }));
        var trailingMemberPayload = validCat.Concat(new byte[] { 0x01 }).ToArray();
        var schemaNameLen = 13; // "bad.schema.v1"
        var membersLenOffset = 1 + 4 + schemaNameLen;
        trailingMemberPayload[membersLenOffset + 3] = 27;
        Assert.That(
            Assert.Throws<ThingWsFrameException>(() => ThingWsFrame.Decode(trailingMemberPayload))!.Kind,
            Is.EqualTo(ThingWsFrameErrorKind.MalformedCatalog));

        // 7b: Exact depth 256 allowed vs 257 containers deep refused via CultPayloadDepth.Check
        var deep256 = Enumerable.Repeat((byte)0x91, 256).Concat(new byte[] { 0xc0 }).ToArray();
        Assert.DoesNotThrow(() => CultPayloadDepth.Check(deep256, "members payload", PayloadDirection.Read));
        var deep256Ex = Assert.Throws<ThingWsFrameException>(() => ThingWsFrame.Decode(BuildRawSchemaCatalogFrame("deep256.schema.v1", deep256)))!;
        Assert.That(deep256Ex.Kind, Is.EqualTo(ThingWsFrameErrorKind.MalformedCatalog));
        Assert.That(deep256Ex.Message, Does.Not.Contain("nests"));

        var deep257 = Enumerable.Repeat((byte)0x91, 257).Concat(new byte[] { 0xc0 }).ToArray();
        var deepPayload = BuildRawSchemaCatalogFrame("deep.schema.v1", deep257);
        var deepEx = Assert.Throws<ThingWsFrameException>(() => ThingWsFrame.Decode(deepPayload))!;
        Assert.That(deepEx.Kind, Is.EqualTo(ThingWsFrameErrorKind.MalformedCatalog));
        Assert.That(deepEx.Message, Does.Contain("257").And.Contain("256"));

        // 7c: 0xc1 never-used opcode refused
        Assert.That(
            Assert.Throws<ThingWsFrameException>(() => ThingWsFrame.Decode(BuildRawSchemaCatalogFrame("never", new byte[] { 0xc1 })))!.Kind,
            Is.EqualTo(ThingWsFrameErrorKind.MalformedCatalog));

        // 7d: Empty members bytes
        Assert.That(
            Assert.Throws<ThingWsFrameException>(() => ThingWsFrame.Decode(BuildRawSchemaCatalogFrame("empty", Array.Empty<byte>())))!.Kind,
            Is.EqualTo(ThingWsFrameErrorKind.MalformedCatalog));

        // 7e: Non-array members payload (nil)
        Assert.That(
            Assert.Throws<ThingWsFrameException>(() => ThingWsFrame.Decode(BuildRawSchemaCatalogFrame("nil", new byte[] { 0xc0 })))!.Kind,
            Is.EqualTo(ThingWsFrameErrorKind.MalformedCatalog));

        // 7f: Wrong member field count (7 instead of 8)
        var sevenFields = BuildRawSchemaCatalogFrame("short", new byte[]
        {
            0x91, 0x97, 0x00, 0xa1, (byte)'a', 0xa1, (byte)'b', 0xc2, 0xc2, 0xc0, 0xc2,
        });
        Assert.That(
            Assert.Throws<ThingWsFrameException>(() => ThingWsFrame.Decode(sevenFields))!.Kind,
            Is.EqualTo(ThingWsFrameErrorKind.MalformedCatalog));

        // 7g: Absurd array32 header count
        foreach (var malformedMembers in new[]
        {
            new byte[] { 0xdd, 0x7f, 0xff, 0xff, 0xff },
            new byte[] { 0xdd, 0x80, 0x00, 0x00, 0x00 },
            new byte[] { 0x91, 0xdd, 0x80, 0x00, 0x00, 0x00 },
        })
        {
            Assert.That(
                Assert.Throws<ThingWsFrameException>(() => ThingWsFrame.Decode(BuildRawSchemaCatalogFrame("oom", malformedMembers)))!.Kind,
                Is.EqualTo(ThingWsFrameErrorKind.MalformedCatalog));
        }

        // 7h: Negative or overflowing Slot
        Assert.Throws<ArgumentOutOfRangeException>(() => new ThingWsSchemaMember(-1, "a", "b"));
        foreach (var badSlotBytes in new[]
        {
            new byte[] { 0xff },
            new byte[] { 0xd2, 0x80, 0x00, 0x00, 0x00 },
            new byte[] { 0xce, 0x80, 0x00, 0x00, 0x00 },
            new byte[] { 0xce, 0xff, 0xff, 0xff, 0xff },
            new byte[] { 0xd3, 0x7f, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff },
            new byte[] { 0xcf, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff },
        })
        {
            var payload = new List<byte> { 0x91, 0x98 };
            payload.AddRange(badSlotBytes);
            payload.AddRange(new byte[] { 0xa1, (byte)'a', 0xa1, (byte)'b', 0xc2, 0xc2, 0xc0, 0xc2, 0xc0 });
            Assert.That(
                Assert.Throws<ThingWsFrameException>(() => ThingWsFrame.Decode(BuildRawSchemaCatalogFrame("slot", payload.ToArray())))!.Kind,
                Is.EqualTo(ThingWsFrameErrorKind.MalformedCatalog));
        }

        // 7i: Invalid UTF-8 inside MessagePack member string
        var badCatalogUtf8 = BuildRawSchemaCatalogFrame("badutf8", new byte[]
        {
            0x91, 0x98, 0x00,
            0xa1, 0xff,
            0xa1, (byte)'b',
            0xc2, 0xc2, 0xc0, 0xc2, 0xc0,
        });
        Assert.That(
            Assert.Throws<ThingWsFrameException>(() => ThingWsFrame.Decode(badCatalogUtf8))!.Kind,
            Is.EqualTo(ThingWsFrameErrorKind.MalformedCatalog));
    }

    private static byte[] BuildRawSchemaCatalogFrame(string schemaName, byte[] membersBytes)
    {
        var nameBytes = Encoding.UTF8.GetBytes(schemaName);
        var buf = new byte[1 + 4 + nameBytes.Length + 4 + membersBytes.Length];
        buf[0] = ThingWsFrame.TagSchemaCatalog;
        System.Buffers.Binary.BinaryPrimitives.WriteUInt32BigEndian(buf.AsSpan(1, 4), (uint)nameBytes.Length);
        nameBytes.CopyTo(buf, 5);
        var mOff = 5 + nameBytes.Length;
        System.Buffers.Binary.BinaryPrimitives.WriteUInt32BigEndian(buf.AsSpan(mOff, 4), (uint)membersBytes.Length);
        membersBytes.CopyTo(buf, mOff + 4);
        return buf;
    }
}
