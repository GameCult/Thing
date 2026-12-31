using GameCult.Thing.Contract.Authoring;
using MessagePack;

namespace GameCult.Thing.Contract.Tests;

public sealed class InteractionTests
{
    [Test]
    public void PointerEventPayloadRoundTripsAndRejectsBadSchemaTrailingDepthAndNonFinite()
    {
        var items = new List<string> { "track-1", "clip-4" };
        var target = new PointerHitTarget("drop-slot", items, 0.25, 0.75, 30.0, 45.0, 120.0, 60.0);
        items.Add("mutated");
        Assert.That(target.Items.ToArray(), Is.EqualTo(new[] { "track-1", "clip-4" }));

        var payload = new PointerEventPayload(
            new PointerPhaseDown(),
            new PointerButtonSecondary(),
            120.5,
            84.25,
            12.5,
            4.25,
            240.0,
            160.0,
            new KeyModifiers(true, false, true, false),
            310.5,
            192.25,
            true,
            target);

        var record = ThingWire.Default.EncodePointerEvent(payload);
        Assert.That(record.Schema, Is.EqualTo(PointerEventPayload.SchemaName));

        var decoded = ThingWire.Default.DecodePointerEvent(record);
        Assert.That(decoded.Phase, Is.TypeOf<PointerPhaseDown>());
        Assert.That(decoded.Button, Is.TypeOf<PointerButtonSecondary>());
        Assert.That((decoded.X, decoded.Y, decoded.LocalX, decoded.LocalY, decoded.Width, decoded.Height),
            Is.EqualTo((120.5, 84.25, 12.5, 4.25, 240.0, 160.0)));
        Assert.That((decoded.Modifiers.Shift, decoded.Modifiers.Ctrl, decoded.Modifiers.Alt, decoded.Modifiers.Meta),
            Is.EqualTo((true, false, true, false)));
        Assert.That((decoded.SurfaceX, decoded.SurfaceY, decoded.OverSurface), Is.EqualTo((310.5, 192.25, true)));
        Assert.That(decoded.Target, Is.Not.Null);
        Assert.That(decoded.Target!.Node, Is.EqualTo("drop-slot"));
        Assert.That(decoded.Target.Items.ToArray(), Is.EqualTo(new[] { "track-1", "clip-4" }));
        Assert.That((decoded.Target.X, decoded.Target.Y, decoded.Target.LocalX, decoded.Target.LocalY, decoded.Target.Width, decoded.Target.Height),
            Is.EqualTo((0.25, 0.75, 30.0, 45.0, 120.0, 60.0)));
        Assert.That(ThingWire.Default.EncodePointerEvent(decoded).Bytes.ToArray(), Is.EqualTo(record.Bytes.ToArray()));

        var nullTarget = new PointerEventPayload(
            new PointerPhaseMove(),
            new PointerButtonPrimary(),
            0, 0, 0, 0, 10, 10,
            KeyModifiers.None,
            -5.0, -10.0, false, null);
        var decodedNull = ThingWire.Default.DecodePointerEvent(ThingWire.Default.EncodePointerEvent(nullTarget));
        Assert.That(decodedNull.OverSurface, Is.False);
        Assert.That(decodedNull.Target, Is.Null);

        // Wrong schema refused.
        Assert.Throws<InvalidOperationException>(() =>
            ThingWire.Default.DecodePointerEvent(new RecordPayload(WheelEventPayload.SchemaName, record.Bytes)));

        // Empty bytes refused.
        Assert.Throws<MessagePackSerializationException>(() =>
            ThingWire.Default.DecodePointerEvent(new RecordPayload(PointerEventPayload.SchemaName, Array.Empty<byte>())));

        // Trailing bytes refused.
        var trailing = record.Bytes.ToArray().Concat(new byte[] { 0x00 }).ToArray();
        var trailingErr = Assert.Throws<MessagePackSerializationException>(() =>
            ThingWire.Default.DecodePointerEvent(new RecordPayload(PointerEventPayload.SchemaName, trailing)))!;
        Assert.That(trailingErr.Message, Does.Contain("trailing"));

        // Depth > 256 refused.
        var deep = Enumerable.Repeat((byte)0x91, 257).Append((byte)0xc0).ToArray();
        Assert.Throws<MessagePackSerializationException>(() =>
            ThingWire.Default.DecodePointerEvent(new RecordPayload(PointerEventPayload.SchemaName, deep)));

        // Non-finite doubles refused on ctor and raw decode (including surfaceX/surfaceY and PointerHitTarget).
        foreach (var bad in new[] { double.NaN, double.PositiveInfinity, double.NegativeInfinity })
        {
            Assert.Throws<ThingDomainException>(() => new PointerEventPayload(new PointerPhaseDown(), new PointerButtonPrimary(), bad, 0, 0, 0, 1, 1, KeyModifiers.None, 0, 0, true, null));
            Assert.Throws<ThingDomainException>(() => new PointerEventPayload(new PointerPhaseDown(), new PointerButtonPrimary(), 0, bad, 0, 0, 1, 1, KeyModifiers.None, 0, 0, true, null));
            Assert.Throws<ThingDomainException>(() => new PointerEventPayload(new PointerPhaseDown(), new PointerButtonPrimary(), 0, 0, bad, 0, 1, 1, KeyModifiers.None, 0, 0, true, null));
            Assert.Throws<ThingDomainException>(() => new PointerEventPayload(new PointerPhaseDown(), new PointerButtonPrimary(), 0, 0, 0, bad, 1, 1, KeyModifiers.None, 0, 0, true, null));
            Assert.Throws<ThingDomainException>(() => new PointerEventPayload(new PointerPhaseDown(), new PointerButtonPrimary(), 0, 0, 0, 0, bad, 1, KeyModifiers.None, 0, 0, true, null));
            Assert.Throws<ThingDomainException>(() => new PointerEventPayload(new PointerPhaseDown(), new PointerButtonPrimary(), 0, 0, 0, 0, 1, bad, KeyModifiers.None, 0, 0, true, null));
            Assert.Throws<ThingDomainException>(() => new PointerEventPayload(new PointerPhaseDown(), new PointerButtonPrimary(), 0, 0, 0, 0, 1, 1, KeyModifiers.None, bad, 0, true, null));
            Assert.Throws<ThingDomainException>(() => new PointerEventPayload(new PointerPhaseDown(), new PointerButtonPrimary(), 0, 0, 0, 0, 1, 1, KeyModifiers.None, 0, bad, true, null));

            Assert.Throws<ThingDomainException>(() => new PointerHitTarget("t", Array.Empty<string>(), bad, 0, 0, 0, 1, 1));
            Assert.Throws<ThingDomainException>(() => new PointerHitTarget("t", Array.Empty<string>(), 0, bad, 0, 0, 1, 1));
            Assert.Throws<ThingDomainException>(() => new PointerHitTarget("t", Array.Empty<string>(), 0, 0, bad, 0, 1, 1));
            Assert.Throws<ThingDomainException>(() => new PointerHitTarget("t", Array.Empty<string>(), 0, 0, 0, bad, 1, 1));
            Assert.Throws<ThingDomainException>(() => new PointerHitTarget("t", Array.Empty<string>(), 0, 0, 0, 0, bad, 1));
            Assert.Throws<ThingDomainException>(() => new PointerHitTarget("t", Array.Empty<string>(), 0, 0, 0, 0, 1, bad));

            var rawBad = RawPointerBytes(badX: bad);
            Assert.Throws<MessagePackSerializationException>(() =>
                ThingWire.Default.DecodePointerEvent(new RecordPayload(PointerEventPayload.SchemaName, rawBad)));

            var rawBadSurfaceX = RawPointerBytes(badSurfaceX: bad);
            Assert.Throws<MessagePackSerializationException>(() =>
                ThingWire.Default.DecodePointerEvent(new RecordPayload(PointerEventPayload.SchemaName, rawBadSurfaceX)));

            var rawBadTargetX = RawPointerBytes(badTargetX: bad);
            Assert.Throws<MessagePackSerializationException>(() =>
                ThingWire.Default.DecodePointerEvent(new RecordPayload(PointerEventPayload.SchemaName, rawBadTargetX)));
        }
    }

    [Test]
    public void WheelEventPayloadRoundTripsAndRejectsBadSchemaTrailingDepthAndNonFinite()
    {
        var payload = new WheelEventPayload(
            10.0,
            20.0,
            5.0,
            6.0,
            100.0,
            200.0,
            -1.5,
            3.25,
            new WheelUnitLines(),
            new KeyModifiers(false, true, false, true));

        var record = ThingWire.Default.EncodeWheelEvent(payload);
        Assert.That(record.Schema, Is.EqualTo(WheelEventPayload.SchemaName));

        var decoded = ThingWire.Default.DecodeWheelEvent(record);
        Assert.That(decoded.Unit, Is.TypeOf<WheelUnitLines>());
        Assert.That((decoded.X, decoded.Y, decoded.LocalX, decoded.LocalY, decoded.Width, decoded.Height, decoded.DeltaX, decoded.DeltaY),
            Is.EqualTo((10.0, 20.0, 5.0, 6.0, 100.0, 200.0, -1.5, 3.25)));
        Assert.That((decoded.Modifiers.Shift, decoded.Modifiers.Ctrl, decoded.Modifiers.Alt, decoded.Modifiers.Meta),
            Is.EqualTo((false, true, false, true)));
        Assert.That(ThingWire.Default.EncodeWheelEvent(decoded).Bytes.ToArray(), Is.EqualTo(record.Bytes.ToArray()));

        // Wrong schema refused.
        Assert.Throws<InvalidOperationException>(() =>
            ThingWire.Default.DecodeWheelEvent(new RecordPayload(PointerEventPayload.SchemaName, record.Bytes)));

        // Trailing bytes refused.
        var trailing = record.Bytes.ToArray().Concat(new byte[] { 0xc0 }).ToArray();
        Assert.Throws<MessagePackSerializationException>(() =>
            ThingWire.Default.DecodeWheelEvent(new RecordPayload(WheelEventPayload.SchemaName, trailing)));

        // Depth > 256 refused.
        var deep = Enumerable.Repeat((byte)0x91, 257).Append((byte)0xc0).ToArray();
        Assert.Throws<MessagePackSerializationException>(() =>
            ThingWire.Default.DecodeWheelEvent(new RecordPayload(WheelEventPayload.SchemaName, deep)));

        // Non-finite doubles refused on ctor and raw decode.
        foreach (var bad in new[] { double.NaN, double.PositiveInfinity, double.NegativeInfinity })
        {
            Assert.Throws<ThingDomainException>(() => new WheelEventPayload(0, 0, 0, 0, 1, 1, bad, 0, new WheelUnitUnits(), KeyModifiers.None));
            Assert.Throws<ThingDomainException>(() => new WheelEventPayload(0, 0, 0, 0, 1, 1, 0, bad, new WheelUnitUnits(), KeyModifiers.None));
            var rawBad = RawWheelBytes(bad);
            Assert.Throws<MessagePackSerializationException>(() =>
                ThingWire.Default.DecodeWheelEvent(new RecordPayload(WheelEventPayload.SchemaName, rawBad)));
        }
    }

    [Test]
    public void CharKeyAndFunctionKeyEnforceSingleDoorValidation()
    {
        foreach (var valid in new[] { "a", "Z", "0", "/", "é", "Ω", "\U0001F600" })
        {
            var ck = new CharKey(valid);
            Assert.That(ck.Ch, Is.EqualTo(valid));
            var bytes = MessagePackSerializer.Serialize(ck, Wire.Options);
            Assert.That(MessagePackSerializer.Deserialize<CharKey>(bytes, Wire.Options).Ch, Is.EqualTo(valid));
        }

        foreach (var invalid in new[] { "", " ", "ab", "\0", "\n", "\r", "\t", "\x1f", "\x7f", "\u0080", "\u009f", "\uD800", Wire.Canary })
        {
            var err = Assert.Throws<ThingDomainException>(() => new CharKey(invalid))!;
            Assert.That(err.Domain, Is.EqualTo("CharKey"));
            Assert.That(err.ToString(), Does.Not.Contain(Wire.Canary));

            if (invalid != "\uD800")
            {
                var buf = new System.Buffers.ArrayBufferWriter<byte>();
                var w = new MessagePackWriter(buf);
                w.WriteArrayHeader(1);
                w.Write(invalid);
                w.Flush();
                var de = Assert.Throws<MessagePackSerializationException>(() =>
                    MessagePackSerializer.Deserialize<CharKey>(buf.WrittenSpan.ToArray(), Wire.Options))!;
                Assert.That(Wire.Flatten(de), Does.Contain("CharKey"));
                Assert.That(Wire.Flatten(de), Does.Not.Contain(Wire.Canary));
            }
        }

        for (var n = 1; n <= 24; n++)
        {
            var fk = new FunctionKey(n);
            Assert.That(fk.Number, Is.EqualTo(n));
            var bytes = MessagePackSerializer.Serialize(fk, Wire.Options);
            Assert.That(MessagePackSerializer.Deserialize<FunctionKey>(bytes, Wire.Options).Number, Is.EqualTo(n));
        }

        foreach (var bad in new[] { int.MinValue, -1, 0, 25, 100, int.MaxValue })
        {
            var err = Assert.Throws<ThingDomainException>(() => new FunctionKey(bad))!;
            Assert.That(err.Domain, Is.EqualTo("FunctionKey"));
            var buf = new System.Buffers.ArrayBufferWriter<byte>();
            var w = new MessagePackWriter(buf);
            w.WriteArrayHeader(1);
            w.Write(bad);
            w.Flush();
            var de = Assert.Throws<MessagePackSerializationException>(() =>
                MessagePackSerializer.Deserialize<FunctionKey>(buf.WrittenSpan.ToArray(), Wire.Options))!;
            Assert.That(Wire.Flatten(de), Does.Contain("FunctionKey"));
        }
    }

    [Test]
    public void SurfaceDocumentSixArgConstructorDefaultsShortcutsToEmpty()
    {
        var doc = new SurfaceDocument("p", "main", 1, "T", Builders.Boxed("r"), Array.Empty<CommandDecl>());
        Assert.That(doc.Shortcuts, Is.Empty);
    }

    private static byte[] RawPointerBytes(double badX = 0.0, double badSurfaceX = 0.0, double? badTargetX = null)
    {
        var buf = new System.Buffers.ArrayBufferWriter<byte>();
        var w = new MessagePackWriter(buf);
        w.WriteArrayHeader(13);
        w.WriteArrayHeader(2); w.Write(0); w.WriteArrayHeader(0);
        w.WriteArrayHeader(2); w.Write(0); w.WriteArrayHeader(0);
        w.Write(badX);
        w.Write(0.0);
        w.Write(0.0);
        w.Write(0.0);
        w.Write(1.0);
        w.Write(1.0);
        w.WriteArrayHeader(4); w.Write(false); w.Write(false); w.Write(false); w.Write(false);
        w.Write(badSurfaceX);
        w.Write(0.0);
        w.Write(true);
        if (badTargetX.HasValue)
        {
            w.WriteArrayHeader(8);
            w.Write("drop");
            w.WriteArrayHeader(0);
            w.Write(badTargetX.Value);
            w.Write(0.0);
            w.Write(0.0);
            w.Write(0.0);
            w.Write(1.0);
            w.Write(1.0);
        }
        else
        {
            w.WriteNil();
        }
        w.Flush();
        return buf.WrittenSpan.ToArray();
    }

    private static byte[] RawWheelBytes(double badDeltaY)
    {
        var buf = new System.Buffers.ArrayBufferWriter<byte>();
        var w = new MessagePackWriter(buf);
        w.WriteArrayHeader(10);
        w.Write(0.0);
        w.Write(0.0);
        w.Write(0.0);
        w.Write(0.0);
        w.Write(1.0);
        w.Write(1.0);
        w.Write(0.0);
        w.Write(badDeltaY);
        w.WriteArrayHeader(2); w.Write(0); w.WriteArrayHeader(0);
        w.WriteArrayHeader(4); w.Write(false); w.Write(false); w.Write(false); w.Write(false);
        w.Flush();
        return buf.WrittenSpan.ToArray();
    }
}
