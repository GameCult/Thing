using System.Buffers;
using System.Collections.Immutable;
using System.IO;
using GameCult.Thing.Contract.Authoring;
using GameCult.Thing.Contract.Wire;
using MessagePack;

namespace GameCult.Thing.Contract.Tests;

public sealed class WidgetManifestTests
{
    private static readonly byte[] GoldenPayload =
    {
        0x95, 0x01, 0xa8, 0x79, 0x67, 0x67, 0x2e, 0x64, 0x61, 0x73, 0x68, 0xb3, 0x59, 0x67, 0x67, 0x64,
        0x72, 0x61, 0x73, 0x69, 0x6c, 0x20, 0x44, 0x61, 0x73, 0x68, 0x62, 0x6f, 0x61, 0x72, 0x64, 0x92,
        0x95, 0xa7, 0x74, 0x72, 0x61, 0x66, 0x66, 0x69, 0x63, 0xaf, 0x57, 0x65, 0x62, 0x73, 0x69, 0x74,
        0x65, 0x20, 0x54, 0x72, 0x61, 0x66, 0x66, 0x69, 0x63, 0xbe, 0x74, 0x68, 0x69, 0x6e, 0x67, 0x3a,
        0x73, 0x75, 0x72, 0x66, 0x61, 0x63, 0x65, 0x3a, 0x79, 0x67, 0x67, 0x2e, 0x64, 0x61, 0x73, 0x68,
        0x2e, 0x74, 0x72, 0x61, 0x66, 0x66, 0x69, 0x63, 0x92, 0x02, 0x02, 0x00, 0x95, 0xa4, 0x68, 0x6f,
        0x73, 0x74, 0xaf, 0x48, 0x6f, 0x73, 0x74, 0x20, 0x26, 0x20, 0x53, 0x65, 0x72, 0x76, 0x69, 0x63,
        0x65, 0x73, 0xbb, 0x74, 0x68, 0x69, 0x6e, 0x67, 0x3a, 0x73, 0x75, 0x72, 0x66, 0x61, 0x63, 0x65,
        0x3a, 0x79, 0x67, 0x67, 0x2e, 0x64, 0x61, 0x73, 0x68, 0x2e, 0x68, 0x6f, 0x73, 0x74, 0x92, 0x01,
        0x01, 0x01, 0x91, 0xd9, 0x20, 0x74, 0x68, 0x69, 0x6e, 0x67, 0x3a, 0x73, 0x75, 0x72, 0x66, 0x61,
        0x63, 0x65, 0x3a, 0x79, 0x67, 0x67, 0x2e, 0x64, 0x61, 0x73, 0x68, 0x2e, 0x69, 0x6e, 0x73, 0x70,
        0x65, 0x63, 0x74, 0x6f, 0x72,
    };

    private static readonly byte[] GoldenSchemaFrame =
    {
        0x01, 0x00, 0x00, 0x00, 0x21, 0x67, 0x61, 0x6d, 0x65, 0x63, 0x75, 0x6c, 0x74, 0x2e, 0x74, 0x68,
        0x69, 0x6e, 0x67, 0x2e, 0x77, 0x69, 0x64, 0x67, 0x65, 0x74, 0x5f, 0x6d, 0x61, 0x6e, 0x69, 0x66,
        0x65, 0x73, 0x74, 0x2e, 0x76, 0x31, 0x00, 0x00, 0x01, 0x26, 0x95, 0x98, 0x00, 0xaf, 0x4d, 0x61,
        0x6e, 0x69, 0x66, 0x65, 0x73, 0x74, 0x56, 0x65, 0x72, 0x73, 0x69, 0x6f, 0x6e, 0xad, 0x53, 0x79,
        0x73, 0x74, 0x65, 0x6d, 0x2e, 0x55, 0x49, 0x6e, 0x74, 0x33, 0x32, 0xc2, 0xc2, 0xc0, 0xc2, 0xc0,
        0x98, 0x01, 0xaa, 0x50, 0x72, 0x6f, 0x76, 0x69, 0x64, 0x65, 0x72, 0x49, 0x64, 0xad, 0x53, 0x79,
        0x73, 0x74, 0x65, 0x6d, 0x2e, 0x53, 0x74, 0x72, 0x69, 0x6e, 0x67, 0xc2, 0xc2, 0xc0, 0xc2, 0xc0,
        0x98, 0x02, 0xab, 0x44, 0x69, 0x73, 0x70, 0x6c, 0x61, 0x79, 0x4e, 0x61, 0x6d, 0x65, 0xad, 0x53,
        0x79, 0x73, 0x74, 0x65, 0x6d, 0x2e, 0x53, 0x74, 0x72, 0x69, 0x6e, 0x67, 0xc2, 0xc2, 0xc0, 0xc2,
        0xc0, 0x98, 0x03, 0xa7, 0x57, 0x69, 0x64, 0x67, 0x65, 0x74, 0x73, 0xd9, 0x5a, 0x53, 0x79, 0x73,
        0x74, 0x65, 0x6d, 0x2e, 0x43, 0x6f, 0x6c, 0x6c, 0x65, 0x63, 0x74, 0x69, 0x6f, 0x6e, 0x73, 0x2e,
        0x49, 0x6d, 0x6d, 0x75, 0x74, 0x61, 0x62, 0x6c, 0x65, 0x2e, 0x49, 0x6d, 0x6d, 0x75, 0x74, 0x61,
        0x62, 0x6c, 0x65, 0x41, 0x72, 0x72, 0x61, 0x79, 0x3c, 0x47, 0x61, 0x6d, 0x65, 0x43, 0x75, 0x6c,
        0x74, 0x2e, 0x54, 0x68, 0x69, 0x6e, 0x67, 0x2e, 0x43, 0x6f, 0x6e, 0x74, 0x72, 0x61, 0x63, 0x74,
        0x2e, 0x57, 0x69, 0x72, 0x65, 0x2e, 0x57, 0x69, 0x64, 0x67, 0x65, 0x74, 0x44, 0x65, 0x73, 0x63,
        0x72, 0x69, 0x70, 0x74, 0x6f, 0x72, 0x3e, 0xc2, 0xc2, 0xc0, 0xc2, 0xc0, 0x98, 0x04, 0xb0, 0x41,
        0x6c, 0x6c, 0x6f, 0x77, 0x65, 0x64, 0x4d, 0x6f, 0x64, 0x61, 0x6c, 0x4b, 0x65, 0x79, 0x73, 0xd9,
        0x3a, 0x53, 0x79, 0x73, 0x74, 0x65, 0x6d, 0x2e, 0x43, 0x6f, 0x6c, 0x6c, 0x65, 0x63, 0x74, 0x69,
        0x6f, 0x6e, 0x73, 0x2e, 0x49, 0x6d, 0x6d, 0x75, 0x74, 0x61, 0x62, 0x6c, 0x65, 0x2e, 0x49, 0x6d,
        0x6d, 0x75, 0x74, 0x61, 0x62, 0x6c, 0x65, 0x41, 0x72, 0x72, 0x61, 0x79, 0x3c, 0x53, 0x79, 0x73,
        0x74, 0x65, 0x6d, 0x2e, 0x53, 0x74, 0x72, 0x69, 0x6e, 0x67, 0x3e, 0xc2, 0xc2, 0xc0, 0xc2, 0xc0,
    };

    private static readonly byte[] GoldenAdmitStateFrame =
    {
        0x03, 0x00, 0x00, 0x00, 0x08, 0x79, 0x67, 0x67, 0x2e, 0x64, 0x61, 0x73, 0x68, 0x00, 0x00, 0x00,
        0x21, 0x67, 0x61, 0x6d, 0x65, 0x63, 0x75, 0x6c, 0x74, 0x2e, 0x74, 0x68, 0x69, 0x6e, 0x67, 0x2e,
        0x77, 0x69, 0x64, 0x67, 0x65, 0x74, 0x5f, 0x6d, 0x61, 0x6e, 0x69, 0x66, 0x65, 0x73, 0x74, 0x2e,
        0x76, 0x31, 0x00, 0x00, 0x00, 0x0d, 0x74, 0x68, 0x69, 0x6e, 0x67, 0x3a, 0x77, 0x69, 0x64, 0x67,
        0x65, 0x74, 0x73, 0x00, 0x00, 0x00, 0xb5,
    };

    private static WidgetManifest CanonicalManifest() =>
        WidgetManifest.Create("ygg.dash", "Yggdrasil Dashboard")
            .AddWidget("traffic", "Website Traffic", "thing:surface:ygg.dash.traffic", WidgetSpan.S2X2, 0)
            .AddWidget("host", "Host & Services", "thing:surface:ygg.dash.host", WidgetSpan.S1X1, 1)
            .AllowModal("thing:surface:ygg.dash.inspector");

    [Test]
    public void GoldenPayloadFramesAndSchemaCatalogMatchRustByteForByte()
    {
        var manifest = CanonicalManifest();
        var payload = manifest.EncodePayload();
        Assert.That(payload, Is.EqualTo(GoldenPayload));

        var decoded = WidgetManifest.DecodePayload(payload);
        Assert.That(decoded, Is.EqualTo(manifest));
        decoded.Validate("ygg.dash", WidgetManifest.RecordKey);

        var members = WidgetManifest.SchemaCatalogMembers();
        Assert.That(members, Has.Length.EqualTo(5));
        Assert.That(members[0], Is.EqualTo(new ThingWsSchemaMember(0, "ManifestVersion", "System.UInt32")));
        Assert.That(members[1], Is.EqualTo(new ThingWsSchemaMember(1, "ProviderId", "System.String")));
        Assert.That(members[2], Is.EqualTo(new ThingWsSchemaMember(2, "DisplayName", "System.String")));
        Assert.That(members[3], Is.EqualTo(new ThingWsSchemaMember(
            3,
            "Widgets",
            "System.Collections.Immutable.ImmutableArray<GameCult.Thing.Contract.Wire.WidgetDescriptor>")));
        Assert.That(members[4], Is.EqualTo(new ThingWsSchemaMember(
            4,
            "AllowedModalKeys",
            "System.Collections.Immutable.ImmutableArray<System.String>")));

        var frames = manifest.EncodeFrames();
        Assert.That(frames, Has.Length.EqualTo(2));
        Assert.That(frames[0], Is.EqualTo(GoldenSchemaFrame));
        Assert.That(frames[1], Is.EqualTo(GoldenAdmitStateFrame.Concat(GoldenPayload).ToArray()));

        var decodedCatalog = (SchemaCatalogWsFrame)ThingWsFrame.Decode(frames[0]);
        Assert.That(decodedCatalog.SchemaName, Is.EqualTo(WidgetManifest.SchemaName));
        Assert.That(decodedCatalog.Members, Is.EqualTo(members));

        var decodedState = (AdmitStateWsFrame)ThingWsFrame.Decode(frames[1]);
        Assert.That(decodedState.ProviderId, Is.EqualTo("ygg.dash"));
        Assert.That(decodedState.SchemaName, Is.EqualTo(WidgetManifest.SchemaName));
        Assert.That(decodedState.RecordKey, Is.EqualTo(WidgetManifest.RecordKey));
        Assert.That(decodedState.Payload.ToArray(), Is.EqualTo(GoldenPayload));
    }

    [Test]
    public void BuilderHelpersAssignOrderAndDeriveSurfaceKeys()
    {
        var s1 = ProviderSurface<string>.Define(
            "org.example.p",
            "alpha",
            1,
            "Alpha",
            ui => ui.Text("hello"));
        var s2 = ProviderSurface.Define(
            "org.example.p",
            "beta",
            1,
            "Beta",
            ui => ui.Text("world"));
        var modal = ProviderSurface<string>.Define(
            "org.example.p",
            "modal",
            1,
            "Modal",
            ui => ui.Text("modal"));

        var manifest = WidgetManifest.Create("org.example.p", "Example Provider")
            .AddCard("alpha", "Alpha Card", WidgetSpan.S3X2, s1)
            .AddCard("beta", "Beta Card", WidgetSpan.S3X1, s2)
            .AllowModalSurface(modal);

        Assert.That(manifest.Widgets, Has.Length.EqualTo(2));
        Assert.That(manifest.Widgets[0].SurfaceKey, Is.EqualTo("thing:surface:org.example.p.alpha"));
        Assert.That(manifest.Widgets[0].Order, Is.EqualTo(0));
        Assert.That(manifest.Widgets[0].Span, Is.EqualTo(WidgetSpan.S3X2));
        Assert.That(manifest.Widgets[1].SurfaceKey, Is.EqualTo("thing:surface:org.example.p.beta"));
        Assert.That(manifest.Widgets[1].Order, Is.EqualTo(1));
        Assert.That(manifest.Widgets[1].Span, Is.EqualTo(WidgetSpan.S3X1));
        Assert.That(manifest.AllowedModalKeys, Is.EqualTo(new[] { "thing:surface:org.example.p.modal" }));

        manifest.Validate("org.example.p", WidgetManifest.RecordKey);
    }

    [Test]
    public void SpanConstructorAndBuilderRejectInvalidWhitespaceDefaultArraysAndForeignSurfaces()
    {
        Assert.Throws<ArgumentOutOfRangeException>(() => new WidgetSpan(0, 1));
        Assert.Throws<ArgumentOutOfRangeException>(() => new WidgetSpan(7, 1));
        Assert.Throws<ArgumentOutOfRangeException>(() => new WidgetSpan(1, 0));
        Assert.Throws<ArgumentOutOfRangeException>(() => new WidgetSpan(1, 7));

        for (ushort c = 1; c <= 6; c++)
        {
            for (ushort r = 1; r <= 6; r++)
            {
                var span = new WidgetSpan(c, r);
                Assert.That((span.Cols, span.Rows), Is.EqualTo((c, r)));
            }
        }

        Assert.Throws<ArgumentException>(() =>
            new WidgetManifest(1u, "p", "P", default(ImmutableArray<WidgetDescriptor>), ImmutableArray<string>.Empty));
        Assert.Throws<ArgumentException>(() =>
            new WidgetManifest(1u, "p", "P", ImmutableArray<WidgetDescriptor>.Empty, default(ImmutableArray<string>)));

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

        // Foreign provider fails fast at builder time
        var foreignSurface = ProviderSurface<string>.Define(
            "evil.other",
            "card",
            1,
            "Evil",
            ui => ui.Text("evil"));
        var foreignZeroCtx = ProviderSurface.Define(
            "evil.other",
            "card2",
            1,
            "Evil2",
            ui => ui.Text("evil2"));

        Assert.Throws<ArgumentException>(() =>
            WidgetManifest.Create("ygg.dash", "Ygg").AddCard("c", "C", WidgetSpan.S1X1, foreignSurface));
        Assert.Throws<ArgumentException>(() =>
            WidgetManifest.Create("ygg.dash", "Ygg").AddCard("c", "C", WidgetSpan.S1X1, foreignZeroCtx));
        Assert.Throws<ArgumentException>(() =>
            WidgetManifest.Create("ygg.dash", "Ygg").AddWidget("c", "C", "thing:surface:evil.other.card", WidgetSpan.S1X1));
        Assert.Throws<ArgumentException>(() =>
            WidgetManifest.Create("ygg.dash", "Ygg").AllowModalSurface(foreignSurface));
        Assert.Throws<ArgumentException>(() =>
            WidgetManifest.Create("ygg.dash", "Ygg").AllowModalSurface(foreignZeroCtx));
        Assert.Throws<ArgumentException>(() =>
            WidgetManifest.Create("ygg.dash", "Ygg").AllowModal("thing:surface:evil.other.modal"));
    }

    [Test]
    public void ValidateRejectsEveryTamperedWhitespaceOverlappingOrSpoofedManifest()
    {
        var baseManifest = CanonicalManifest();

        // 1. Wrong version
        var badVersion = new WidgetManifest(2u, baseManifest.ProviderId, baseManifest.DisplayName, baseManifest.Widgets, baseManifest.AllowedModalKeys);
        Assert.Throws<InvalidOperationException>(() => badVersion.Validate("ygg.dash", WidgetManifest.RecordKey));

        // 2. Wrong record key
        Assert.Throws<InvalidOperationException>(() => baseManifest.Validate("ygg.dash", "thing:other"));

        // 3. Mismatched, empty, or whitespace-only provider_id
        Assert.Throws<InvalidOperationException>(() => baseManifest.Validate("other.provider", WidgetManifest.RecordKey));
        foreach (var blank in new[] { "", "   " })
        {
            var blankProvider = new WidgetManifest(1u, blank, baseManifest.DisplayName, baseManifest.Widgets, baseManifest.AllowedModalKeys);
            Assert.Throws<InvalidOperationException>(() => blankProvider.Validate(blank, WidgetManifest.RecordKey));
        }

        // 4. Empty or whitespace-only display_name
        foreach (var blank in new[] { "", " \t " })
        {
            var blankDisplayName = new WidgetManifest(1u, "ygg.dash", blank, baseManifest.Widgets, baseManifest.AllowedModalKeys);
            Assert.Throws<InvalidOperationException>(() => blankDisplayName.Validate("ygg.dash", WidgetManifest.RecordKey));
        }

        // 5a. Empty, whitespace, or duplicate widget id
        foreach (var blank in new[] { "", "   " })
        {
            var blankId = new WidgetManifest(
                1u,
                "ygg.dash",
                "Dash",
                ImmutableArray.Create(new WidgetDescriptor(blank, "Title", "thing:surface:ygg.dash.a", WidgetSpan.S1X1, 0)),
                ImmutableArray<string>.Empty);
            Assert.Throws<InvalidOperationException>(() => blankId.Validate("ygg.dash", WidgetManifest.RecordKey));
        }

        var dupId = baseManifest.AddWidget("traffic", "Other", "thing:surface:ygg.dash.other", WidgetSpan.S1X1);
        Assert.Throws<InvalidOperationException>(() => dupId.Validate("ygg.dash", WidgetManifest.RecordKey));

        // 5b. Empty or whitespace widget title
        foreach (var blank in new[] { "", "  " })
        {
            var blankTitle = new WidgetManifest(
                1u,
                "ygg.dash",
                "Dash",
                ImmutableArray.Create(new WidgetDescriptor("a", blank, "thing:surface:ygg.dash.a", WidgetSpan.S1X1, 0)),
                ImmutableArray<string>.Empty);
            Assert.Throws<InvalidOperationException>(() => blankTitle.Validate("ygg.dash", WidgetManifest.RecordKey));
        }

        // 5c. Empty, whitespace, duplicate, or spoofed widget surface_key
        foreach (var badKey in new[] { "", "  ", "thing:surface:ygg.dash.  ", "thing:surface:evil.dash.card", "thing:composition:ygg.dash.c.v1" })
        {
            var badWidget = new WidgetManifest(
                1u,
                "ygg.dash",
                "Dash",
                ImmutableArray.Create(new WidgetDescriptor("a", "A", badKey, WidgetSpan.S1X1, 0)),
                ImmutableArray<string>.Empty);
            Assert.Throws<InvalidOperationException>(() => badWidget.Validate("ygg.dash", WidgetManifest.RecordKey));
        }

        var dupSurfaceKey = baseManifest.AddWidget("extra", "Extra", "thing:surface:ygg.dash.traffic", WidgetSpan.S1X1);
        Assert.Throws<InvalidOperationException>(() => dupSurfaceKey.Validate("ygg.dash", WidgetManifest.RecordKey));

        // 6. Spoofed / empty / whitespace / duplicate / overlapping allowed_modal_keys
        foreach (var badModal in new[] { "", "   ", "thing:surface:ygg.dash. ", "thing:surface:evil.dash.inspector" })
        {
            var badModalManifest = new WidgetManifest(
                1u,
                "ygg.dash",
                "Dash",
                baseManifest.Widgets,
                ImmutableArray.Create(badModal));
            Assert.Throws<InvalidOperationException>(() => badModalManifest.Validate("ygg.dash", WidgetManifest.RecordKey));
        }

        var dupModal = baseManifest.AllowModal("thing:surface:ygg.dash.inspector");
        Assert.Throws<InvalidOperationException>(() => dupModal.Validate("ygg.dash", WidgetManifest.RecordKey));

        var overlapModal = baseManifest.AllowModal("thing:surface:ygg.dash.traffic");
        Assert.Throws<InvalidOperationException>(() => overlapModal.Validate("ygg.dash", WidgetManifest.RecordKey));
    }

    [Test]
    public void EncodeRejectsLoneSurrogatesAndDecodeRejectsMalformedAritiesUtf8VersionAndDepth()
    {
        var unpairedSurrogate = "\uD800";
        var badManifest = new WidgetManifest(
            1u,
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

        var trailing = GoldenPayload.Concat(new byte[] { 0x00 }).ToArray();
        Assert.Throws<InvalidDataException>(() => WidgetManifest.DecodePayload(trailing));

        var deep = Enumerable.Repeat((byte)0x91, 300).ToArray();
        Assert.Throws<InvalidDataException>(() => WidgetManifest.DecodePayload(deep));

        // Nil widgets array (slot 3 = 0xc0)
        var nilWidgets = MessagePackSerializer.Serialize(new object?[]
        {
            1, "ygg.dash", "Dash", null, Array.Empty<string>(),
        });
        Assert.Throws<InvalidDataException>(() => WidgetManifest.DecodePayload(nilWidgets));

        // 6-element manifest, 4-element manifest, 6-element descriptor, 4-element descriptor, 3-element span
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

        // Out-of-range span in raw payload (cols = 0, cols = 7, rows = 0, rows = 7)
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

        // u32 ManifestVersion: -1 rejected as InvalidDataException, 0x80000000u decoded cleanly and rejected by Validate
        var negVersionBytes = MessagePackSerializer.Serialize(new object?[]
        {
            -1, "ygg.dash", "Dash", Array.Empty<object>(), Array.Empty<string>(),
        });
        Assert.Throws<InvalidDataException>(() => WidgetManifest.DecodePayload(negVersionBytes));

        var highVersionBytes = MessagePackSerializer.Serialize(new object?[]
        {
            0x8000_0000u, "ygg.dash", "Dash", Array.Empty<object>(), Array.Empty<string>(),
        });
        var decodedHighVersion = WidgetManifest.DecodePayload(highVersionBytes);
        Assert.That(decodedHighVersion.ManifestVersion, Is.EqualTo(0x8000_0000u));
        Assert.Throws<InvalidOperationException>(() => decodedHighVersion.Validate("ygg.dash", WidgetManifest.RecordKey));

        // Invalid UTF-8 bytes inside display_name (0xff, 0xc3 0x28, overlong 0xc0 0xaf)
        foreach (var badUtf8 in new[] { new byte[] { 0xff }, new byte[] { 0xc3, 0x28 }, new byte[] { 0xc0, 0xaf } })
        {
            var raw = new List<byte> { 0x95, 0x01, 0xa1, (byte)'p', (byte)(0xa0 | badUtf8.Length) };
            raw.AddRange(badUtf8);
            raw.AddRange(new byte[] { 0x90, 0x90 });
            Assert.Throws<InvalidDataException>(() => WidgetManifest.DecodePayload(raw.ToArray()));
        }
    }
}
