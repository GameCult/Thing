using System;
using System.Buffers;
using System.Buffers.Binary;
using System.Collections.Generic;
using System.Collections.Immutable;
using System.IO;
using System.Text;
using GameCult.Caching;
using MessagePack;

namespace GameCult.Thing.Contract.Wire;

/// <summary>Failure categories produced while encoding or decoding a <see cref="ThingWsFrame"/>.</summary>
public enum ThingWsFrameErrorKind
{
    EmptyFrame,
    FrameTooLarge,
    UnknownTag,
    UnexpectedEof,
    InvalidUtf8,
    TrailingBytes,
    MalformedCatalog,
}

/// <summary>Error raised when encoding or decoding a binary Thing WebSocket frame fails.</summary>
public sealed class ThingWsFrameException : Exception
{
    public ThingWsFrameException(ThingWsFrameErrorKind kind, string message, Exception? innerException = null)
        : base(message, innerException)
    {
        Kind = kind;
    }

    public ThingWsFrameErrorKind Kind { get; }
}

/// <summary>One row of a schema catalog frame, matching CultCache's 8-slot <c>SchemaCatalogMember</c> layout.</summary>
public sealed class ThingWsSchemaMember : IEquatable<ThingWsSchemaMember>
{
    public ThingWsSchemaMember(
        int slot,
        string memberName,
        string typeName,
        bool isReference = false,
        bool isMany = false,
        string? targetSchemaName = null,
        bool isName = false,
        string? indexAlias = null)
    {
        if (slot < 0) throw new ArgumentOutOfRangeException(nameof(slot), "Slot must be non-negative.");
        Slot = slot;
        MemberName = memberName ?? throw new ArgumentNullException(nameof(memberName));
        TypeName = typeName ?? throw new ArgumentNullException(nameof(typeName));
        IsReference = isReference;
        IsMany = isMany;
        TargetSchemaName = targetSchemaName;
        IsName = isName;
        IndexAlias = indexAlias;
    }

    public int Slot { get; }
    public string MemberName { get; }
    public string TypeName { get; }
    public bool IsReference { get; }
    public bool IsMany { get; }
    public string? TargetSchemaName { get; }
    public bool IsName { get; }
    public string? IndexAlias { get; }

    public static ThingWsSchemaMember FromCatalogEntry(CultSchemaMemberCatalogEntry entry)
    {
        if (entry is null) throw new ArgumentNullException(nameof(entry));
        if (string.IsNullOrEmpty(entry.MemberName))
        {
            throw new ArgumentException("Catalog entry MemberName must be non-empty.", nameof(entry));
        }

        if (string.IsNullOrEmpty(entry.TypeName))
        {
            throw new ArgumentException("Catalog entry TypeName must be non-empty.", nameof(entry));
        }

        return new ThingWsSchemaMember(
            entry.Slot,
            entry.MemberName,
            entry.TypeName,
            entry.IsReference,
            entry.IsMany,
            entry.TargetSchemaName,
            entry.IsName,
            entry.IndexAlias);
    }

    public CultSchemaMemberCatalogEntry ToCatalogEntry() => new()
    {
        Slot = Slot,
        MemberName = MemberName,
        TypeName = TypeName,
        IsReference = IsReference,
        IsMany = IsMany,
        TargetSchemaName = TargetSchemaName,
        IsName = IsName,
        IndexAlias = IndexAlias,
    };

    public bool Equals(ThingWsSchemaMember? other)
    {
        if (other is null) return false;
        if (ReferenceEquals(this, other)) return true;
        return Slot == other.Slot
            && string.Equals(MemberName, other.MemberName, StringComparison.Ordinal)
            && string.Equals(TypeName, other.TypeName, StringComparison.Ordinal)
            && IsReference == other.IsReference
            && IsMany == other.IsMany
            && string.Equals(TargetSchemaName, other.TargetSchemaName, StringComparison.Ordinal)
            && IsName == other.IsName
            && string.Equals(IndexAlias, other.IndexAlias, StringComparison.Ordinal);
    }

    public override bool Equals(object? obj) => Equals(obj as ThingWsSchemaMember);

    public override int GetHashCode()
    {
        var hash = new HashCode();
        hash.Add(Slot);
        hash.Add(MemberName, StringComparer.Ordinal);
        hash.Add(TypeName, StringComparer.Ordinal);
        hash.Add(IsReference);
        hash.Add(IsMany);
        hash.Add(TargetSchemaName, StringComparer.Ordinal);
        hash.Add(IsName);
        hash.Add(IndexAlias, StringComparer.Ordinal);
        return hash.ToHashCode();
    }
}

/// <summary>
/// Shared Thing 2 binary WebSocket frame envelope matching Rust <c>thing_contract::wire::ws</c>.
/// Every frame is a 1-byte tag followed by big-endian <c>u32</c> length-prefixed UTF-8 strings
/// and raw byte slices, capped at <see cref="MaxFrameBytes"/> (16 MiB).
/// </summary>
public abstract class ThingWsFrame
{
    public const int MaxFrameBytes = 16 * 1024 * 1024;

    public const byte TagSchemaCatalog = 0x01;
    public const byte TagAdmitContract = 0x02;
    public const byte TagAdmitState = 0x03;
    public const byte TagRemoveRecord = 0x04;
    public const byte TagMountSurface = 0x05;
    public const byte TagCommandInvocation = 0x10;

    private const int SchemaCatalogMemberFieldCount = 8;
    private const int MaximumCatalogDepth = 256;

    private static readonly UTF8Encoding Utf8Strict = new(encoderShouldEmitUTF8Identifier: false, throwOnInvalidBytes: true);

    internal ThingWsFrame() { }

    public abstract byte Tag { get; }

    /// <summary>Encodes <paramref name="frame"/> into its canonical binary WebSocket envelope.</summary>
    public static byte[] Encode(ThingWsFrame frame)
    {
        if (frame is null) throw new ArgumentNullException(nameof(frame));

        byte[]? catalogBytes = null;
        long totalLen;

        try
        {
            switch (frame)
            {
                case SchemaCatalogWsFrame catalog:
                    var schemaHeaderLen = 1L + FieldLen(catalog.SchemaName) + 4L;
                    if (schemaHeaderLen > MaxFrameBytes)
                    {
                        throw new ThingWsFrameException(
                            ThingWsFrameErrorKind.FrameTooLarge,
                            $"WS frame size {schemaHeaderLen} exceeds {MaxFrameBytes}");
                    }

                    catalogBytes = EncodeSchemaCatalogMembers(catalog.Members);
                    totalLen = schemaHeaderLen + catalogBytes.Length;
                    break;
                case AdmitContractWsFrame contract:
                    totalLen = 1L + FieldLen(contract.ProviderId) + FieldLen(contract.SchemaName)
                        + FieldLen(contract.RecordKey) + FieldLen(contract.StoredAt)
                        + 4L + contract.Payload.Length;
                    break;
                case AdmitStateWsFrame state:
                    totalLen = 1L + FieldLen(state.ProviderId) + FieldLen(state.SchemaName)
                        + FieldLen(state.RecordKey) + 4L + state.Payload.Length;
                    break;
                case RemoveRecordWsFrame remove:
                    totalLen = 1L + FieldLen(remove.ProviderId) + FieldLen(remove.SchemaName)
                        + FieldLen(remove.RecordKey);
                    break;
                case MountSurfaceWsFrame mount:
                    totalLen = 1L + FieldLen(mount.ProviderId) + FieldLen(mount.SurfaceKey);
                    break;
                case CommandInvocationWsFrame invocation:
                    totalLen = 1L + FieldLen(invocation.ProviderId) + 4L + invocation.Payload.Length;
                    break;
                default:
                    throw new ThingWsFrameException(ThingWsFrameErrorKind.UnknownTag, $"unknown WS frame tag 0x{frame.Tag:x2}");
            }
        }
        catch (EncoderFallbackException ex)
        {
            throw new ThingWsFrameException(ThingWsFrameErrorKind.InvalidUtf8, "invalid UTF-8 in WS frame", ex);
        }

        if (totalLen > MaxFrameBytes)
        {
            throw new ThingWsFrameException(
                ThingWsFrameErrorKind.FrameTooLarge,
                $"WS frame size {totalLen} exceeds {MaxFrameBytes}");
        }

        var buffer = new byte[(int)totalLen];
        buffer[0] = frame.Tag;
        var pos = 1;

        try
        {
            switch (frame)
            {
                case SchemaCatalogWsFrame catalog:
                    WriteString(buffer, ref pos, catalog.SchemaName);
                    WriteBytes(buffer, ref pos, catalogBytes!);
                    break;
                case AdmitContractWsFrame contract:
                    WriteString(buffer, ref pos, contract.ProviderId);
                    WriteString(buffer, ref pos, contract.SchemaName);
                    WriteString(buffer, ref pos, contract.RecordKey);
                    WriteString(buffer, ref pos, contract.StoredAt);
                    WriteBytes(buffer, ref pos, contract.Payload.Span);
                    break;
                case AdmitStateWsFrame state:
                    WriteString(buffer, ref pos, state.ProviderId);
                    WriteString(buffer, ref pos, state.SchemaName);
                    WriteString(buffer, ref pos, state.RecordKey);
                    WriteBytes(buffer, ref pos, state.Payload.Span);
                    break;
                case RemoveRecordWsFrame remove:
                    WriteString(buffer, ref pos, remove.ProviderId);
                    WriteString(buffer, ref pos, remove.SchemaName);
                    WriteString(buffer, ref pos, remove.RecordKey);
                    break;
                case MountSurfaceWsFrame mount:
                    WriteString(buffer, ref pos, mount.ProviderId);
                    WriteString(buffer, ref pos, mount.SurfaceKey);
                    break;
                case CommandInvocationWsFrame invocation:
                    WriteString(buffer, ref pos, invocation.ProviderId);
                    WriteBytes(buffer, ref pos, invocation.Payload.Span);
                    break;
            }
        }
        catch (EncoderFallbackException ex)
        {
            throw new ThingWsFrameException(ThingWsFrameErrorKind.InvalidUtf8, "invalid UTF-8 in WS frame", ex);
        }

        return buffer;
    }

    /// <summary>Decodes a binary WebSocket frame envelope, rejecting malformed or oversized inputs.</summary>
    public static ThingWsFrame Decode(byte[] bytes)
    {
        if (bytes is null) throw new ArgumentNullException(nameof(bytes));
        return Decode(bytes.AsSpan());
    }

    /// <summary>Decodes a binary WebSocket frame envelope, rejecting malformed or oversized inputs.</summary>
    public static ThingWsFrame Decode(ReadOnlySpan<byte> bytes)
    {
        if (bytes.IsEmpty)
        {
            throw new ThingWsFrameException(ThingWsFrameErrorKind.EmptyFrame, "empty WS frame");
        }

        if (bytes.Length > MaxFrameBytes)
        {
            throw new ThingWsFrameException(
                ThingWsFrameErrorKind.FrameTooLarge,
                $"WS frame size {bytes.Length} exceeds {MaxFrameBytes}");
        }

        var tag = bytes[0];
        var pos = 1;

        ThingWsFrame frame = tag switch
        {
            TagSchemaCatalog => new SchemaCatalogWsFrame(
                ReadString(bytes, ref pos),
                DecodeSchemaCatalogMembers(ReadBytes(bytes, ref pos))),
            TagAdmitContract => new AdmitContractWsFrame(
                ReadString(bytes, ref pos),
                ReadString(bytes, ref pos),
                ReadString(bytes, ref pos),
                ReadString(bytes, ref pos),
                ReadBytes(bytes, ref pos).ToArray()),
            TagAdmitState => new AdmitStateWsFrame(
                ReadString(bytes, ref pos),
                ReadString(bytes, ref pos),
                ReadString(bytes, ref pos),
                ReadBytes(bytes, ref pos).ToArray()),
            TagRemoveRecord => new RemoveRecordWsFrame(
                ReadString(bytes, ref pos),
                ReadString(bytes, ref pos),
                ReadString(bytes, ref pos)),
            TagMountSurface => new MountSurfaceWsFrame(
                ReadString(bytes, ref pos),
                ReadString(bytes, ref pos)),
            TagCommandInvocation => new CommandInvocationWsFrame(
                ReadString(bytes, ref pos),
                ReadBytes(bytes, ref pos).ToArray()),
            _ => throw new ThingWsFrameException(
                ThingWsFrameErrorKind.UnknownTag,
                $"unknown WS frame tag 0x{tag:x2}"),
        };

        if (pos != bytes.Length)
        {
            var trailing = bytes.Length - pos;
            throw new ThingWsFrameException(
                ThingWsFrameErrorKind.TrailingBytes,
                $"{trailing} trailing bytes in WS frame");
        }

        return frame;
    }

    internal static ImmutableArray<ThingWsSchemaMember> CopyMembers(IReadOnlyList<ThingWsSchemaMember> members)
    {
        if (members is null || members is ImmutableArray<ThingWsSchemaMember> { IsDefault: true })
        {
            throw new ArgumentNullException(nameof(members));
        }

        var builder = ImmutableArray.CreateBuilder<ThingWsSchemaMember>(members.Count);
        foreach (var member in members)
        {
            if (member is null) throw new ArgumentException("Collection cannot contain null entries.", nameof(members));
            builder.Add(member);
        }

        return builder.MoveToImmutable();
    }

    internal static bool MembersEqual(ImmutableArray<ThingWsSchemaMember> left, ImmutableArray<ThingWsSchemaMember> right)
    {
        if (left.Length != right.Length) return false;
        for (var i = 0; i < left.Length; i++)
        {
            if (!left[i].Equals(right[i])) return false;
        }

        return true;
    }

    internal static void AddBytesHash(ref HashCode hash, ReadOnlySpan<byte> bytes)
    {
        hash.Add(bytes.Length);
        foreach (var b in bytes)
        {
            hash.Add(b);
        }
    }

    private static long FieldLen(string value) => 4L + Utf8Strict.GetByteCount(value);

    private static void WriteString(byte[] buffer, ref int pos, string value)
    {
        var byteCount = Utf8Strict.GetByteCount(value);
        BinaryPrimitives.WriteUInt32BigEndian(buffer.AsSpan(pos, 4), (uint)byteCount);
        pos += 4;
        if (byteCount > 0)
        {
            var written = Utf8Strict.GetBytes(value, 0, value.Length, buffer, pos);
            pos += written;
        }
    }

    private static void WriteBytes(byte[] buffer, ref int pos, ReadOnlySpan<byte> value)
    {
        BinaryPrimitives.WriteUInt32BigEndian(buffer.AsSpan(pos, 4), (uint)value.Length);
        pos += 4;
        if (!value.IsEmpty)
        {
            value.CopyTo(buffer.AsSpan(pos, value.Length));
            pos += value.Length;
        }
    }

    private static ReadOnlySpan<byte> ReadBytes(ReadOnlySpan<byte> buf, ref int pos)
    {
        if (buf.Length - pos < 4)
        {
            throw new ThingWsFrameException(ThingWsFrameErrorKind.UnexpectedEof, "unexpected EOF in WS frame");
        }

        var lenU32 = BinaryPrimitives.ReadUInt32BigEndian(buf.Slice(pos, 4));
        pos += 4;
        var remaining = buf.Length - pos;
        if ((ulong)lenU32 > (ulong)remaining)
        {
            throw new ThingWsFrameException(ThingWsFrameErrorKind.UnexpectedEof, "unexpected EOF in WS frame");
        }

        var len = (int)lenU32;
        var slice = buf.Slice(pos, len);
        pos += len;
        return slice;
    }

    private static string ReadString(ReadOnlySpan<byte> buf, ref int pos)
    {
        var slice = ReadBytes(buf, ref pos);
        if (slice.IsEmpty) return string.Empty;
        try
        {
            return Utf8Strict.GetString(slice);
        }
        catch (DecoderFallbackException ex)
        {
            throw new ThingWsFrameException(ThingWsFrameErrorKind.InvalidUtf8, "invalid UTF-8 in WS frame", ex);
        }
    }

    private static byte[] EncodeSchemaCatalogMembers(ImmutableArray<ThingWsSchemaMember> members)
    {
        var buffer = new ArrayBufferWriter<byte>(Math.Max(16, members.Length * 32));
        var writer = new MessagePackWriter(buffer);
        writer.WriteArrayHeader(members.Length);
        foreach (var member in members)
        {
            writer.WriteArrayHeader(SchemaCatalogMemberFieldCount);
            writer.Write(member.Slot);
            WriteStrictMsgPackString(ref writer, member.MemberName);
            WriteStrictMsgPackString(ref writer, member.TypeName);
            writer.Write(member.IsReference);
            writer.Write(member.IsMany);
            WriteStrictMsgPackString(ref writer, member.TargetSchemaName);
            writer.Write(member.IsName);
            WriteStrictMsgPackString(ref writer, member.IndexAlias);
        }

        writer.Flush();
        return buffer.WrittenSpan.ToArray();
    }

    internal static void WriteStrictMsgPackString(ref MessagePackWriter writer, string? value)
    {
        if (value is null)
        {
            writer.WriteNil();
            return;
        }

        var utf8 = Utf8Strict.GetBytes(value);
        writer.WriteString(utf8);
    }

    private static ImmutableArray<ThingWsSchemaMember> DecodeSchemaCatalogMembers(ReadOnlySpan<byte> membersBytes)
    {
        if (membersBytes.IsEmpty)
        {
            throw new ThingWsFrameException(
                ThingWsFrameErrorKind.MalformedCatalog,
                "malformed schema catalog: empty members payload");
        }

        CheckCatalogDepthAndSingleValue(membersBytes);

        var ownedBytes = membersBytes.ToArray();
        try
        {
            var reader = new MessagePackReader(ownedBytes);
            if (reader.NextMessagePackType != MessagePackType.Array)
            {
                throw new ThingWsFrameException(
                    ThingWsFrameErrorKind.MalformedCatalog,
                    "malformed schema catalog: members payload is not a MessagePack array");
            }

            var memberCount = reader.ReadArrayHeader();
            var remainingBytes = ownedBytes.Length - reader.Consumed;
            if (memberCount < 0 || memberCount > remainingBytes)
            {
                throw new ThingWsFrameException(
                    ThingWsFrameErrorKind.MalformedCatalog,
                    "malformed schema catalog: member count exceeds remaining bytes");
            }

            var builder = ImmutableArray.CreateBuilder<ThingWsSchemaMember>(memberCount);
            for (var i = 0; i < memberCount; i++)
            {
                if (reader.NextMessagePackType != MessagePackType.Array)
                {
                    throw new ThingWsFrameException(
                        ThingWsFrameErrorKind.MalformedCatalog,
                        "malformed schema catalog: member entry is not a MessagePack array");
                }

                var fieldCount = reader.ReadArrayHeader();
                if (fieldCount != SchemaCatalogMemberFieldCount)
                {
                    throw new ThingWsFrameException(
                        ThingWsFrameErrorKind.MalformedCatalog,
                        $"malformed schema catalog: expected {SchemaCatalogMemberFieldCount} member fields, got {fieldCount}");
                }

                var rawSlot = reader.ReadUInt32();
                if (rawSlot > int.MaxValue)
                {
                    throw new ThingWsFrameException(
                        ThingWsFrameErrorKind.MalformedCatalog,
                        $"malformed schema catalog: slot {rawSlot} exceeds Int32.MaxValue");
                }

                var slot = (int)rawSlot;
                var memberName = ReadRequiredMsgPackString(ref reader, "member_name");
                var typeName = ReadRequiredMsgPackString(ref reader, "type_name");
                var isReference = reader.ReadBoolean();
                var isMany = reader.ReadBoolean();
                var targetSchemaName = ReadOptionalMsgPackString(ref reader);
                var isName = reader.ReadBoolean();
                var indexAlias = ReadOptionalMsgPackString(ref reader);

                builder.Add(new ThingWsSchemaMember(
                    slot,
                    memberName,
                    typeName,
                    isReference,
                    isMany,
                    targetSchemaName,
                    isName,
                    indexAlias));
            }

            if (reader.Consumed != ownedBytes.Length)
            {
                var trailing = ownedBytes.Length - reader.Consumed;
                throw new ThingWsFrameException(
                    ThingWsFrameErrorKind.MalformedCatalog,
                    $"malformed schema catalog: {trailing} trailing bytes in members payload");
            }

            return builder.MoveToImmutable();
        }
        catch (ThingWsFrameException)
        {
            throw;
        }
        catch (Exception ex) when (ex is MessagePackSerializationException
            or EndOfStreamException
            or InvalidOperationException
            or OverflowException
            or DecoderFallbackException)
        {
            throw new ThingWsFrameException(
                ThingWsFrameErrorKind.MalformedCatalog,
                $"malformed schema catalog: {ex.Message}",
                ex);
        }
    }

    private static string ReadRequiredMsgPackString(ref MessagePackReader reader, string fieldName) =>
        ReadRequiredMsgPackString(
            ref reader,
            fieldName,
            static message => new ThingWsFrameException(ThingWsFrameErrorKind.MalformedCatalog, $"malformed schema catalog: {message}"));

    internal static string ReadRequiredMsgPackString(
        ref MessagePackReader reader,
        string fieldName,
        Func<string, Exception> createException)
    {
        var value = ReadOptionalMsgPackString(ref reader, createException);
        return value ?? throw createException($"required string field '{fieldName}' was nil");
    }

    private static string? ReadOptionalMsgPackString(ref MessagePackReader reader) =>
        ReadOptionalMsgPackString(
            ref reader,
            static message => new ThingWsFrameException(ThingWsFrameErrorKind.MalformedCatalog, $"malformed schema catalog: {message}"));

    private static string? ReadOptionalMsgPackString(ref MessagePackReader reader, Func<string, Exception> createException)
    {
        if (reader.TryReadNil()) return null;
        var sequence = reader.ReadStringSequence()
            ?? throw createException("expected string");
        if (sequence.IsEmpty) return string.Empty;
        return sequence.IsSingleSegment
            ? Utf8Strict.GetString(sequence.FirstSpan)
            : Utf8Strict.GetString(sequence.ToArray());
    }

    private static void CheckCatalogDepthAndSingleValue(ReadOnlySpan<byte> bytes)
    {
        CheckMessagePackDepthAndSingleValue(
            bytes,
            "members payload",
            message => new ThingWsFrameException(
                ThingWsFrameErrorKind.MalformedCatalog,
                $"malformed schema catalog: {message}"));
    }

    internal static void CheckMessagePackDepthAndSingleValue(
        ReadOnlySpan<byte> bytes,
        string payloadName,
        Func<string, Exception> createException)
    {
        Span<long> remaining = stackalloc long[MaximumCatalogDepth];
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
                case 0xc1:
                    throw createException("invalid MessagePack opcode 0xc1");
                case <= 0x7f or >= 0xe0 or 0xc0 or 0xc2 or 0xc3:
                    skip = 1;
                    break;
                case <= 0x8f:
                    container = true;
                    header = 1;
                    children = 2L * (code & 0x0f);
                    break;
                case <= 0x9f:
                    container = true;
                    header = 1;
                    children = code & 0x0f;
                    break;
                case <= 0xbf:
                    skip = 1 + (code & 0x1f);
                    break;
                case 0xc4 or 0xd9:
                    if (!TryReadLength(bytes, position, 1, out var l8)) return;
                    skip = 2 + l8;
                    break;
                case 0xc5 or 0xda:
                    if (!TryReadLength(bytes, position, 2, out var l16)) return;
                    skip = 3 + l16;
                    break;
                case 0xc6 or 0xdb:
                    if (!TryReadLength(bytes, position, 4, out var l32)) return;
                    skip = 5 + l32;
                    break;
                case 0xc7:
                    if (!TryReadLength(bytes, position, 1, out var e8)) return;
                    skip = 3 + e8;
                    break;
                case 0xc8:
                    if (!TryReadLength(bytes, position, 2, out var e16)) return;
                    skip = 4 + e16;
                    break;
                case 0xc9:
                    if (!TryReadLength(bytes, position, 4, out var e32)) return;
                    skip = 6 + e32;
                    break;
                case 0xca or 0xce or 0xd2:
                    skip = 5;
                    break;
                case 0xcb or 0xcf or 0xd3:
                    skip = 9;
                    break;
                case 0xcc or 0xd0:
                    skip = 2;
                    break;
                case 0xcd or 0xd1 or 0xd4:
                    skip = 3;
                    break;
                case 0xd5:
                    skip = 4;
                    break;
                case 0xd6:
                    skip = 6;
                    break;
                case 0xd7:
                    skip = 10;
                    break;
                case 0xd8:
                    skip = 18;
                    break;
                case 0xdc:
                    if (!TryReadLength(bytes, position, 2, out var a16)) return;
                    container = true;
                    header = 3;
                    children = a16;
                    break;
                case 0xdd:
                    if (!TryReadLength(bytes, position, 4, out var a32)) return;
                    container = true;
                    header = 5;
                    children = a32;
                    break;
                case 0xde:
                    if (!TryReadLength(bytes, position, 2, out var m16)) return;
                    container = true;
                    header = 3;
                    children = 2L * m16;
                    break;
                default:
                    if (!TryReadLength(bytes, position, 4, out var m32)) return;
                    container = true;
                    header = 5;
                    children = 2L * m32;
                    break;
            }

            if (container)
            {
                if (depth == MaximumCatalogDepth)
                {
                    throw createException(
                        $"depth refused: payload nests {MaximumCatalogDepth + 1} MessagePack containers deep; limit is {MaximumCatalogDepth}");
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
            }

            while (depth > 0 && --remaining[depth - 1] == 0) depth--;
            if (depth == 0)
            {
                if (position < bytes.Length)
                {
                    throw createException(
                        $"{bytes.Length - position} trailing bytes in {payloadName}");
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
}

/// <summary><c>0x01</c>: schema catalog member rows (<see cref="Members"/> MessagePack-encoded).</summary>
public sealed class SchemaCatalogWsFrame : ThingWsFrame, IEquatable<SchemaCatalogWsFrame>
{
    public SchemaCatalogWsFrame(string schemaName, IReadOnlyList<ThingWsSchemaMember> members)
    {
        SchemaName = schemaName ?? throw new ArgumentNullException(nameof(schemaName));
        Members = CopyMembers(members);
    }

    public SchemaCatalogWsFrame(string schemaName, IReadOnlyList<CultSchemaMemberCatalogEntry> members)
    {
        SchemaName = schemaName ?? throw new ArgumentNullException(nameof(schemaName));
        if (members is null || members is ImmutableArray<CultSchemaMemberCatalogEntry> { IsDefault: true })
        {
            throw new ArgumentNullException(nameof(members));
        }

        var builder = ImmutableArray.CreateBuilder<ThingWsSchemaMember>(members.Count);
        foreach (var entry in members)
        {
            if (entry is null) throw new ArgumentException("Collection cannot contain null entries.", nameof(members));
            builder.Add(ThingWsSchemaMember.FromCatalogEntry(entry));
        }

        Members = builder.MoveToImmutable();
    }

    public override byte Tag => TagSchemaCatalog;
    public string SchemaName { get; }
    public ImmutableArray<ThingWsSchemaMember> Members { get; }

    public bool Equals(SchemaCatalogWsFrame? other)
    {
        if (other is null) return false;
        if (ReferenceEquals(this, other)) return true;
        return string.Equals(SchemaName, other.SchemaName, StringComparison.Ordinal)
            && MembersEqual(Members, other.Members);
    }

    public override bool Equals(object? obj) => Equals(obj as SchemaCatalogWsFrame);

    public override int GetHashCode()
    {
        var hash = new HashCode();
        hash.Add(Tag);
        hash.Add(SchemaName, StringComparer.Ordinal);
        foreach (var member in Members) hash.Add(member);
        return hash.ToHashCode();
    }
}

/// <summary><c>0x02</c>: a contract record (<c>SurfaceDocument</c>, <c>CompositionDocument</c>, <c>CommandResult</c>, <c>AssetCatalog</c>).</summary>
public sealed class AdmitContractWsFrame : ThingWsFrame, IEquatable<AdmitContractWsFrame>
{
    public AdmitContractWsFrame(
        string providerId,
        string schemaName,
        string recordKey,
        string storedAt,
        ReadOnlyMemory<byte> payload)
    {
        ProviderId = providerId ?? throw new ArgumentNullException(nameof(providerId));
        SchemaName = schemaName ?? throw new ArgumentNullException(nameof(schemaName));
        RecordKey = recordKey ?? throw new ArgumentNullException(nameof(recordKey));
        StoredAt = storedAt ?? throw new ArgumentNullException(nameof(storedAt));
        Payload = payload.ToArray();
    }

    public override byte Tag => TagAdmitContract;
    public string ProviderId { get; }
    public string SchemaName { get; }
    public string RecordKey { get; }
    public string StoredAt { get; }
    public ReadOnlyMemory<byte> Payload { get; }

    public bool Equals(AdmitContractWsFrame? other)
    {
        if (other is null) return false;
        if (ReferenceEquals(this, other)) return true;
        return string.Equals(ProviderId, other.ProviderId, StringComparison.Ordinal)
            && string.Equals(SchemaName, other.SchemaName, StringComparison.Ordinal)
            && string.Equals(RecordKey, other.RecordKey, StringComparison.Ordinal)
            && string.Equals(StoredAt, other.StoredAt, StringComparison.Ordinal)
            && Payload.Span.SequenceEqual(other.Payload.Span);
    }

    public override bool Equals(object? obj) => Equals(obj as AdmitContractWsFrame);

    public override int GetHashCode()
    {
        var hash = new HashCode();
        hash.Add(Tag);
        hash.Add(ProviderId, StringComparer.Ordinal);
        hash.Add(SchemaName, StringComparer.Ordinal);
        hash.Add(RecordKey, StringComparer.Ordinal);
        hash.Add(StoredAt, StringComparer.Ordinal);
        AddBytesHash(ref hash, Payload.Span);
        return hash.ToHashCode();
    }
}

/// <summary><c>0x03</c>: a provider-owned state record decoded via a previously registered schema.</summary>
public sealed class AdmitStateWsFrame : ThingWsFrame, IEquatable<AdmitStateWsFrame>
{
    public AdmitStateWsFrame(
        string providerId,
        string schemaName,
        string recordKey,
        ReadOnlyMemory<byte> payload)
    {
        ProviderId = providerId ?? throw new ArgumentNullException(nameof(providerId));
        SchemaName = schemaName ?? throw new ArgumentNullException(nameof(schemaName));
        RecordKey = recordKey ?? throw new ArgumentNullException(nameof(recordKey));
        Payload = payload.ToArray();
    }

    public override byte Tag => TagAdmitState;
    public string ProviderId { get; }
    public string SchemaName { get; }
    public string RecordKey { get; }
    public ReadOnlyMemory<byte> Payload { get; }

    public bool Equals(AdmitStateWsFrame? other)
    {
        if (other is null) return false;
        if (ReferenceEquals(this, other)) return true;
        return string.Equals(ProviderId, other.ProviderId, StringComparison.Ordinal)
            && string.Equals(SchemaName, other.SchemaName, StringComparison.Ordinal)
            && string.Equals(RecordKey, other.RecordKey, StringComparison.Ordinal)
            && Payload.Span.SequenceEqual(other.Payload.Span);
    }

    public override bool Equals(object? obj) => Equals(obj as AdmitStateWsFrame);

    public override int GetHashCode()
    {
        var hash = new HashCode();
        hash.Add(Tag);
        hash.Add(ProviderId, StringComparer.Ordinal);
        hash.Add(SchemaName, StringComparer.Ordinal);
        hash.Add(RecordKey, StringComparer.Ordinal);
        AddBytesHash(ref hash, Payload.Span);
        return hash.ToHashCode();
    }
}

/// <summary><c>0x04</c>: remove a contract or state record by address.</summary>
public sealed class RemoveRecordWsFrame : ThingWsFrame, IEquatable<RemoveRecordWsFrame>
{
    public RemoveRecordWsFrame(string providerId, string schemaName, string recordKey)
    {
        ProviderId = providerId ?? throw new ArgumentNullException(nameof(providerId));
        SchemaName = schemaName ?? throw new ArgumentNullException(nameof(schemaName));
        RecordKey = recordKey ?? throw new ArgumentNullException(nameof(recordKey));
    }

    public override byte Tag => TagRemoveRecord;
    public string ProviderId { get; }
    public string SchemaName { get; }
    public string RecordKey { get; }

    public bool Equals(RemoveRecordWsFrame? other)
    {
        if (other is null) return false;
        if (ReferenceEquals(this, other)) return true;
        return string.Equals(ProviderId, other.ProviderId, StringComparison.Ordinal)
            && string.Equals(SchemaName, other.SchemaName, StringComparison.Ordinal)
            && string.Equals(RecordKey, other.RecordKey, StringComparison.Ordinal);
    }

    public override bool Equals(object? obj) => Equals(obj as RemoveRecordWsFrame);

    public override int GetHashCode()
    {
        var hash = new HashCode();
        hash.Add(Tag);
        hash.Add(ProviderId, StringComparer.Ordinal);
        hash.Add(SchemaName, StringComparer.Ordinal);
        hash.Add(RecordKey, StringComparer.Ordinal);
        return hash.ToHashCode();
    }
}

/// <summary><c>0x05</c>: instruct the host to mount/show the named surface key from <see cref="ProviderId"/>.</summary>
public sealed class MountSurfaceWsFrame : ThingWsFrame, IEquatable<MountSurfaceWsFrame>
{
    public MountSurfaceWsFrame(string providerId, string surfaceKey)
    {
        ProviderId = providerId ?? throw new ArgumentNullException(nameof(providerId));
        SurfaceKey = surfaceKey ?? throw new ArgumentNullException(nameof(surfaceKey));
    }

    public override byte Tag => TagMountSurface;
    public string ProviderId { get; }
    public string SurfaceKey { get; }

    public bool Equals(MountSurfaceWsFrame? other)
    {
        if (other is null) return false;
        if (ReferenceEquals(this, other)) return true;
        return string.Equals(ProviderId, other.ProviderId, StringComparison.Ordinal)
            && string.Equals(SurfaceKey, other.SurfaceKey, StringComparison.Ordinal);
    }

    public override bool Equals(object? obj) => Equals(obj as MountSurfaceWsFrame);

    public override int GetHashCode()
    {
        var hash = new HashCode();
        hash.Add(Tag);
        hash.Add(ProviderId, StringComparer.Ordinal);
        hash.Add(SurfaceKey, StringComparer.Ordinal);
        return hash.ToHashCode();
    }
}

/// <summary><c>0x10</c>: outbound <c>CommandInvocation</c> bytes from host to <see cref="ProviderId"/>.</summary>
public sealed class CommandInvocationWsFrame : ThingWsFrame, IEquatable<CommandInvocationWsFrame>
{
    public CommandInvocationWsFrame(string providerId, ReadOnlyMemory<byte> payload)
    {
        ProviderId = providerId ?? throw new ArgumentNullException(nameof(providerId));
        Payload = payload.ToArray();
    }

    public override byte Tag => TagCommandInvocation;
    public string ProviderId { get; }
    public ReadOnlyMemory<byte> Payload { get; }

    public bool Equals(CommandInvocationWsFrame? other)
    {
        if (other is null) return false;
        if (ReferenceEquals(this, other)) return true;
        return string.Equals(ProviderId, other.ProviderId, StringComparison.Ordinal)
            && Payload.Span.SequenceEqual(other.Payload.Span);
    }

    public override bool Equals(object? obj) => Equals(obj as CommandInvocationWsFrame);

    public override int GetHashCode()
    {
        var hash = new HashCode();
        hash.Add(Tag);
        hash.Add(ProviderId, StringComparer.Ordinal);
        AddBytesHash(ref hash, Payload.Span);
        return hash.ToHashCode();
    }
}
