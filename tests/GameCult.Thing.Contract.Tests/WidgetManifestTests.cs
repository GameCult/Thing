using System.Collections.Immutable;
using System.IO;
using GameCult.Thing.Contract.Wire;
using MessagePack;

namespace GameCult.Thing.Contract.Tests;

public sealed class WidgetManifestTests
{
    private static WidgetManifest CanonicalManifest() =>
        WidgetManifest.Create("ygg.dash", "Yggdrasil Dashboard")
            .AddWidget("traffic", "Website Traffic", "thing:surface:ygg.dash.traffic", WidgetSpan.S2X2, 0)
            .AddWidget("host", "Host & Services", "thing:surface:ygg.dash.host", WidgetSpan.S1X1, 1)
            .AllowModal("thing:surface:ygg.dash.inspector");

    [Test]
    public void PayloadFramesAndSchemaCatalogRoundTripCleanly()
    {
        var manifest = CanonicalManifest();
        Assert.That(manifest.RecordKey, Is.EqualTo(WidgetManifest.CanonicalRecordKey));

        var payload = manifest.EncodePayload();
        var decoded = WidgetManifest.FromStatePayload("ygg.dash", WidgetManifest.CanonicalRecordKey, payload);
        Assert.That(decoded, Is.EqualTo(manifest));

        var members = WidgetManifest.SchemaCatalogMembers();
        Assert.That(members, Has.Length.EqualTo(5));
        Assert.That(members[0], Is.EqualTo(new ThingWsSchemaMember(0, "ManifestVersion", "System.Int32")));
        Assert.That(members[1], Is.EqualTo(new ThingWsSchemaMember(1, "ProviderId", "System.String")));
        Assert.That(members[2], Is.EqualTo(new ThingWsSchemaMember(2, "DisplayName", "System.String")));
        Assert.That(members[3], Is.EqualTo(new ThingWsSchemaMember(
            3,
            "Widgets",
            "System.Collections.Immutable.ImmutableArray<GameCult.Thing.Contract.WidgetDescriptor>")));
        Assert.That(members[4], Is.EqualTo(new ThingWsSchemaMember(
            4,
            "AllowedModalKeys",
            "System.Collections.Immutable.ImmutableArray<System.String>")));

        var frames = manifest.EncodeFrames();
        Assert.That(frames, Has.Length.EqualTo(2));

        var decodedCatalog = (SchemaCatalogWsFrame)ThingWsFrame.Decode(frames[0]);
        Assert.That(decodedCatalog.SchemaName, Is.EqualTo(WidgetManifest.SchemaName));
        Assert.That(decodedCatalog.Members, Is.EqualTo(members));

        var decodedState = (AdmitStateWsFrame)ThingWsFrame.Decode(frames[1]);
        Assert.That(decodedState.ProviderId, Is.EqualTo("ygg.dash"));
        Assert.That(decodedState.SchemaName, Is.EqualTo(WidgetManifest.SchemaName));
        Assert.That(decodedState.RecordKey, Is.EqualTo(WidgetManifest.CanonicalRecordKey));
        Assert.That(decodedState.Payload.ToArray(), Is.EqualTo(payload));
    }

    [Test]
    public void SpanConstructorAndBuilderRejectInvalidWhitespaceDefaultArraysAndForeignSurfaces()
    {
        Assert.Throws<ThingDomainException>(() => new WidgetSpan(0, 1));
        Assert.Throws<ThingDomainException>(() => new WidgetSpan(7, 1));
        Assert.Throws<ThingDomainException>(() => new WidgetSpan(1, 0));
        Assert.Throws<ThingDomainException>(() => new WidgetSpan(1, 7));

        for (var c = 1; c <= 6; c++)
        {
            for (var r = 1; r <= 6; r++)
            {
                var span = new WidgetSpan(c, r);
                Assert.That((span.Cols, span.Rows), Is.EqualTo((c, r)));
            }
        }

        Assert.Throws<ThingDomainException>(() =>
            new WidgetManifest(1, "p", "P", default(ImmutableArray<WidgetDescriptor>), ImmutableArray<string>.Empty));
        Assert.Throws<ThingDomainException>(() =>
            new WidgetManifest(1, "p", "P", ImmutableArray<WidgetDescriptor>.Empty, default(ImmutableArray<string>)));

        foreach (var blank in new[] { "", " ", "\t\n" })
        {
            Assert.Throws<ArgumentException>(() =>
                WidgetManifest.Create("p", "P").AddWidget(blank, "Title", "thing:surface:p.a", WidgetSpan.S1X1));
            Assert.Throws<ArgumentException>(() =>
                WidgetManifest.Create("p", "P").AddWidget("a", blank, "thing:surface:p.a", WidgetSpan.S1X1));
            Assert.Throws<ArgumentException>(() =>
                WidgetManifest.Create("p", "P").AddWidget("a", "Title", blank, WidgetSpan.S1X1));
            Assert.Throws<ArgumentException>(() =>
                WidgetManifest.Create("p", "P").AllowModal(blank));
            Assert.Throws<InvalidOperationException>(() =>
                WidgetManifest.Create(blank, "P").AddWidget("a", "Title", "thing:surface:p.a", WidgetSpan.S1X1));
        }

        Assert.Throws<ArgumentException>(() =>
            WidgetManifest.Create("p", "P").AddWidget("a", "Title", "thing:surface:p.   ", WidgetSpan.S1X1));
        Assert.Throws<InvalidOperationException>(() =>
            WidgetManifest.Create(" ", "P").AddWidget("a", "Title", "thing:surface: .a", WidgetSpan.S1X1));

        Assert.Throws<ArgumentException>(() =>
            WidgetManifest.Create("ygg.dash", "Ygg").AddWidget("c", "C", "thing:surface:evil.other.card", WidgetSpan.S1X1));
        Assert.Throws<ArgumentException>(() =>
            WidgetManifest.Create("ygg.dash", "Ygg").AllowModal("thing:surface:evil.other.modal"));
    }

    [Test]
    public void ValidateRejectsEveryTamperedWhitespaceOverlappingOrSpoofedManifest()
    {
        var baseManifest = CanonicalManifest();

        var badVersion = new WidgetManifest(2, baseManifest.ProviderId, baseManifest.DisplayName, baseManifest.Widgets, baseManifest.AllowedModalKeys);
        Assert.Throws<InvalidOperationException>(() => badVersion.ValidateOwnership("ygg.dash", WidgetManifest.CanonicalRecordKey));

        Assert.Throws<InvalidOperationException>(() => baseManifest.ValidateOwnership("ygg.dash", "thing:other"));

        Assert.Throws<InvalidOperationException>(() => baseManifest.ValidateOwnership("other.provider", WidgetManifest.CanonicalRecordKey));
        foreach (var blank in new[] { "", "   " })
        {
            var blankProvider = new WidgetManifest(1, blank, baseManifest.DisplayName, baseManifest.Widgets, baseManifest.AllowedModalKeys);
            Assert.Throws<InvalidOperationException>(() => blankProvider.ValidateOwnership(blank, WidgetManifest.CanonicalRecordKey));
        }

        foreach (var blank in new[] { "", " \t " })
        {
            var blankDisplayName = new WidgetManifest(1, "ygg.dash", blank, baseManifest.Widgets, baseManifest.AllowedModalKeys);
            Assert.Throws<InvalidOperationException>(() => blankDisplayName.ValidateOwnership("ygg.dash", WidgetManifest.CanonicalRecordKey));
        }

        foreach (var blank in new[] { "", "   " })
        {
            var blankId = new WidgetManifest(
                1,
                "ygg.dash",
                "Dash",
                ImmutableArray.Create(new WidgetDescriptor(blank, "Title", "thing:surface:ygg.dash.a", WidgetSpan.S1X1, 0)),
                ImmutableArray<string>.Empty);
            Assert.Throws<InvalidOperationException>(() => blankId.ValidateOwnership("ygg.dash", WidgetManifest.CanonicalRecordKey));
        }

        var dupId = baseManifest.AddWidget("traffic", "Other", "thing:surface:ygg.dash.other", WidgetSpan.S1X1);
        Assert.Throws<InvalidOperationException>(() => dupId.ValidateOwnership("ygg.dash", WidgetManifest.CanonicalRecordKey));

        foreach (var blank in new[] { "", "  " })
        {
            var blankTitle = new WidgetManifest(
                1,
                "ygg.dash",
                "Dash",
                ImmutableArray.Create(new WidgetDescriptor("a", blank, "thing:surface:ygg.dash.a", WidgetSpan.S1X1, 0)),
                ImmutableArray<string>.Empty);
            Assert.Throws<InvalidOperationException>(() => blankTitle.ValidateOwnership("ygg.dash", WidgetManifest.CanonicalRecordKey));
        }

        foreach (var badKey in new[] { "", "  ", "thing:surface:ygg.dash.  ", "thing:surface:evil.dash.card", "thing:composition:ygg.dash.c.v1" })
        {
            var badWidget = new WidgetManifest(
                1,
                "ygg.dash",
                "Dash",
                ImmutableArray.Create(new WidgetDescriptor("a", "A", badKey, WidgetSpan.S1X1, 0)),
                ImmutableArray<string>.Empty);
            Assert.Throws<InvalidOperationException>(() => badWidget.ValidateOwnership("ygg.dash", WidgetManifest.CanonicalRecordKey));
        }

        var dupSurfaceKey = baseManifest.AddWidget("extra", "Extra", "thing:surface:ygg.dash.traffic", WidgetSpan.S1X1);
        Assert.Throws<InvalidOperationException>(() => dupSurfaceKey.ValidateOwnership("ygg.dash", WidgetManifest.CanonicalRecordKey));

        foreach (var badModal in new[] { "", "   ", "thing:surface:ygg.dash. ", "thing:surface:evil.dash.inspector" })
        {
            var badModalManifest = new WidgetManifest(
                1,
                "ygg.dash",
                "Dash",
                baseManifest.Widgets,
                ImmutableArray.Create(badModal));
            Assert.Throws<InvalidOperationException>(() => badModalManifest.ValidateOwnership("ygg.dash", WidgetManifest.CanonicalRecordKey));
        }

        var dupModal = baseManifest.AllowModal("thing:surface:ygg.dash.inspector");
        Assert.Throws<InvalidOperationException>(() => dupModal.ValidateOwnership("ygg.dash", WidgetManifest.CanonicalRecordKey));

        var overlapModal = baseManifest.AllowModal("thing:surface:ygg.dash.traffic");
        Assert.Throws<InvalidOperationException>(() => overlapModal.ValidateOwnership("ygg.dash", WidgetManifest.CanonicalRecordKey));
    }

    [Test]
    public void EncodeRejectsLoneSurrogatesAndDecodeRejectsMalformedAritiesUtf8VersionAndDepth()
    {
        var unpairedSurrogate = "\uD800";
        var badManifest = new WidgetManifest(
            1,
            "ygg.dash",
            unpairedSurrogate,
            ImmutableArray<WidgetDescriptor>.Empty,
            ImmutableArray<string>.Empty);
        var encodeEx = Assert.Throws<ThingWsFrameException>(() => badManifest.EncodePayload())!;
        Assert.That(encodeEx.Kind, Is.EqualTo(ThingWsFrameErrorKind.InvalidUtf8));

        var badModalManifest = WidgetManifest.Create("ygg.dash", "Dash")
            .AllowModal($"thing:surface:ygg.dash.{unpairedSurrogate}");
        Assert.That(
            Assert.Throws<ThingWsFrameException>(() => badModalManifest.EncodeFrames())!.Kind,
            Is.EqualTo(ThingWsFrameErrorKind.InvalidUtf8));

        Assert.Throws<InvalidDataException>(() => WidgetManifest.DecodePayload(ReadOnlySpan<byte>.Empty));

        var payload = CanonicalManifest().EncodePayload();
        var trailing = payload.Concat(new byte[] { 0x00 }).ToArray();
        var trailingEx = Assert.Throws<InvalidDataException>(() => WidgetManifest.DecodePayload(trailing))!;
        Assert.That(trailingEx.Message, Does.Contain("after its first MessagePack value"));

        // Depth 257 via CultPayloadDepth.Check
        var deep257 = Enumerable.Repeat((byte)0x91, 257).Concat(new byte[] { 0xc0 }).ToArray();
        var deepEx = Assert.Throws<InvalidDataException>(() => WidgetManifest.DecodePayload(deep257))!;
        Assert.That(deepEx.Message, Does.Contain("257").And.Contain("256"));

        // 0xc1 never-used opcode refused
        Assert.Throws<InvalidDataException>(() => WidgetManifest.DecodePayload(new byte[] { 0xc1 }));

        var nilWidgets = MessagePackSerializer.Serialize(new object?[]
        {
            1, "ygg.dash", "Dash", null, Array.Empty<string>(),
        });
        Assert.Throws<InvalidDataException>(() => WidgetManifest.DecodePayload(nilWidgets));

        var extraManifest = MessagePackSerializer.Serialize(new object?[]
        {
            1, "ygg.dash", "Dash", Array.Empty<object>(), Array.Empty<string>(), "extra",
        });
        Assert.Throws<InvalidDataException>(() => WidgetManifest.DecodePayload(extraManifest));

        var shortManifest = MessagePackSerializer.Serialize(new object?[]
        {
            1, "ygg.dash", "Dash", Array.Empty<object>(),
        });
        Assert.Throws<InvalidDataException>(() => WidgetManifest.DecodePayload(shortManifest));

        var extraDesc = MessagePackSerializer.Serialize(new object?[]
        {
            1, "ygg.dash", "Dash",
            new object?[] { new object?[] { "w", "W", "thing:surface:ygg.dash.w", new object?[] { 1, 1 }, 0, "extra" } },
            Array.Empty<string>(),
        });
        Assert.Throws<InvalidDataException>(() => WidgetManifest.DecodePayload(extraDesc));

        var shortDesc = MessagePackSerializer.Serialize(new object?[]
        {
            1, "ygg.dash", "Dash",
            new object?[] { new object?[] { "w", "W", "thing:surface:ygg.dash.w", new object?[] { 1, 1 } } },
            Array.Empty<string>(),
        });
        Assert.Throws<InvalidDataException>(() => WidgetManifest.DecodePayload(shortDesc));

        var extraSpan = MessagePackSerializer.Serialize(new object?[]
        {
            1, "ygg.dash", "Dash",
            new object?[] { new object?[] { "w", "W", "thing:surface:ygg.dash.w", new object?[] { 1, 1, 1 }, 0 } },
            Array.Empty<string>(),
        });
        Assert.Throws<InvalidDataException>(() => WidgetManifest.DecodePayload(extraSpan));

        foreach (var (cols, rows) in new[] { (0, 1), (7, 1), (1, 0), (1, 7) })
        {
            var badSpanBytes = MessagePackSerializer.Serialize(new object?[]
            {
                1,
                "ygg.dash",
                "Dash",
                new object?[]
                {
                    new object?[] { "w", "W", "thing:surface:ygg.dash.w", new object?[] { cols, rows }, 0 },
                },
                Array.Empty<string>(),
            });
            Assert.Throws<InvalidDataException>(() => WidgetManifest.DecodePayload(badSpanBytes));
        }

        var negVersionBytes = MessagePackSerializer.Serialize(new object?[]
        {
            -1, "ygg.dash", "Dash", Array.Empty<object>(), Array.Empty<string>(),
        });
        Assert.Throws<InvalidDataException>(() => WidgetManifest.DecodePayload(negVersionBytes));

        foreach (var badUtf8 in new[] { new byte[] { 0xff }, new byte[] { 0xc3, 0x28 }, new byte[] { 0xc0, 0xaf } })
        {
            var raw = new List<byte> { 0x95, 0x01, 0xa1, (byte)'p', (byte)(0xa0 | badUtf8.Length) };
            raw.AddRange(badUtf8);
            raw.AddRange(new byte[] { 0x90, 0x90 });
            Assert.Throws<InvalidDataException>(() => WidgetManifest.DecodePayload(raw.ToArray()));
        }
    }
}
