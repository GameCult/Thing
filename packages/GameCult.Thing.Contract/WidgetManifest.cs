using System;
using System.Collections.Generic;
using System.Collections.Immutable;
using System.Diagnostics.CodeAnalysis;
using System.IO;
using GameCult.Thing.Contract.Authoring;
using MessagePack;

namespace GameCult.Thing.Contract.Wire;

/// <summary>Canonical <c>(cols, rows)</c> bento grid span (<c>1 &lt;= cols &lt;= 6</c>, <c>1 &lt;= rows &lt;= 6</c>).</summary>
[MessagePackObject]
public sealed class WidgetSpan : IEquatable<WidgetSpan>
{
    public const int MinSpan = 1;
    public const int MaxSpan = 6;

    public static readonly WidgetSpan S1X1 = new(1, 1);
    public static readonly WidgetSpan S2X1 = new(2, 1);
    public static readonly WidgetSpan S1X2 = new(1, 2);
    public static readonly WidgetSpan S2X2 = new(2, 2);
    public static readonly WidgetSpan S3X1 = new(3, 1);
    public static readonly WidgetSpan S3X2 = new(3, 2);

    [Key(0)]
    public ushort Cols { get; }

    [Key(1)]
    public ushort Rows { get; }

    [SerializationConstructor]
    public WidgetSpan(ushort cols, ushort rows)
    {
        if (cols < MinSpan || cols > MaxSpan)
        {
            throw new ArgumentOutOfRangeException(
                nameof(cols),
                $"Widget span cols must be in {MinSpan}..{MaxSpan}, got {cols}.");
        }

        if (rows < MinSpan || rows > MaxSpan)
        {
            throw new ArgumentOutOfRangeException(
                nameof(rows),
                $"Widget span rows must be in {MinSpan}..{MaxSpan}, got {rows}.");
        }

        Cols = cols;
        Rows = rows;
    }

    public bool Equals(WidgetSpan? other)
    {
        if (other is null) return false;
        if (ReferenceEquals(this, other)) return true;
        return Cols == other.Cols && Rows == other.Rows;
    }

    public override bool Equals(object? obj) => Equals(obj as WidgetSpan);

    public override int GetHashCode() => HashCode.Combine(Cols, Rows);

    public override string ToString() => $"{Cols}x{Rows}";
}

/// <summary>One card widget entry declared by a provider's <see cref="WidgetManifest"/>.</summary>
[MessagePackObject]
public sealed class WidgetDescriptor : IEquatable<WidgetDescriptor>
{
    [Key(0)]
    public string Id { get; }

    [Key(1)]
    public string Title { get; }

    [Key(2)]
    public string SurfaceKey { get; }

    [Key(3)]
    public WidgetSpan Span { get; }

    [Key(4)]
    public int Order { get; }

    [SerializationConstructor]
    public WidgetDescriptor(string id, string title, string surfaceKey, WidgetSpan span, int order)
    {
        Id = id ?? throw new ArgumentNullException(nameof(id));
        Title = title ?? throw new ArgumentNullException(nameof(title));
        SurfaceKey = surfaceKey ?? throw new ArgumentNullException(nameof(surfaceKey));
        Span = span ?? throw new ArgumentNullException(nameof(span));
        Order = order;
    }

    public bool Equals(WidgetDescriptor? other)
    {
        if (other is null) return false;
        if (ReferenceEquals(this, other)) return true;
        return string.Equals(Id, other.Id, StringComparison.Ordinal)
            && string.Equals(Title, other.Title, StringComparison.Ordinal)
            && string.Equals(SurfaceKey, other.SurfaceKey, StringComparison.Ordinal)
            && Span.Equals(other.Span)
            && Order == other.Order;
    }

    public override bool Equals(object? obj) => Equals(obj as WidgetDescriptor);

    public override int GetHashCode()
    {
        var hash = new HashCode();
        hash.Add(Id, StringComparer.Ordinal);
        hash.Add(Title, StringComparer.Ordinal);
        hash.Add(SurfaceKey, StringComparer.Ordinal);
        hash.Add(Span);
        hash.Add(Order);
        return hash.ToHashCode();
    }
}

/// <summary>
/// Provider-declared widget catalog and modal surface allowlist riding
/// <c>0x01 SchemaCatalog</c> + <c>0x03 AdmitState</c> at canonical key <c>"thing:widgets"</c>.
/// </summary>
[MessagePackObject]
public sealed class WidgetManifest : IEquatable<WidgetManifest>
{
    public const string SchemaName = "gamecult.thing.widget_manifest.v1";
    public const string RecordKey = "thing:widgets";
    public const int CurrentVersion = 1;

    private const string SurfaceKeyPrefix = "thing:surface:";

    [Key(0)]
    public int ManifestVersion { get; }

    [Key(1)]
    public string ProviderId { get; }

    [Key(2)]
    public string DisplayName { get; }

    [Key(3)]
    public ImmutableArray<WidgetDescriptor> Widgets { get; }

    [Key(4)]
    public ImmutableArray<string> AllowedModalKeys { get; }

    public WidgetManifest(string providerId, string displayName)
        : this(
            CurrentVersion,
            providerId,
            displayName,
            ImmutableArray<WidgetDescriptor>.Empty,
            ImmutableArray<string>.Empty)
    {
    }

    [SerializationConstructor]
    public WidgetManifest(
        int manifestVersion,
        string providerId,
        string displayName,
        ImmutableArray<WidgetDescriptor> widgets,
        ImmutableArray<string> allowedModalKeys)
    {
        if (providerId is null) throw new ArgumentNullException(nameof(providerId));
        if (displayName is null) throw new ArgumentNullException(nameof(displayName));
        if (widgets.IsDefault)
        {
            throw new ArgumentException("Widgets array cannot be default/nil.", nameof(widgets));
        }

        if (allowedModalKeys.IsDefault)
        {
            throw new ArgumentException("AllowedModalKeys array cannot be default/nil.", nameof(allowedModalKeys));
        }

        foreach (var widget in widgets)
        {
            if (widget is null)
            {
                throw new ArgumentException("Widgets cannot contain null entries.", nameof(widgets));
            }
        }

        foreach (var modalKey in allowedModalKeys)
        {
            if (modalKey is null)
            {
                throw new ArgumentException("AllowedModalKeys cannot contain null entries.", nameof(allowedModalKeys));
            }
        }

        ManifestVersion = manifestVersion;
        ProviderId = providerId;
        DisplayName = displayName;
        Widgets = widgets;
        AllowedModalKeys = allowedModalKeys;
    }

    public static WidgetManifest Create(string providerId, string displayName) =>
        new(providerId, displayName);

    public WidgetManifest AddWidget(string id, string title, string surfaceKey, WidgetSpan span, int? order = null)
    {
        if (string.IsNullOrEmpty(id))
        {
            throw new ArgumentException("Widget id must be non-empty.", nameof(id));
        }

        if (string.IsNullOrEmpty(title))
        {
            throw new ArgumentException("Widget title must be non-empty.", nameof(title));
        }

        if (string.IsNullOrEmpty(surfaceKey))
        {
            throw new ArgumentException("Widget surfaceKey must be non-empty.", nameof(surfaceKey));
        }

        if (span is null) throw new ArgumentNullException(nameof(span));

        var resolvedOrder = order ?? Widgets.Length;
        var descriptor = new WidgetDescriptor(id, title, surfaceKey, span, resolvedOrder);
        return new WidgetManifest(
            ManifestVersion,
            ProviderId,
            DisplayName,
            Widgets.Add(descriptor),
            AllowedModalKeys);
    }

    public WidgetManifest AddCard<TContext>(string id, string title, WidgetSpan span, ProviderSurface<TContext> surface)
    {
        if (surface is null) throw new ArgumentNullException(nameof(surface));
        return AddWidget(id, title, surface.Document.RecordKey, span, Widgets.Length);
    }

    public WidgetManifest AddCard(string id, string title, WidgetSpan span, ProviderSurface surface)
    {
        if (surface is null) throw new ArgumentNullException(nameof(surface));
        return AddWidget(id, title, surface.Document.RecordKey, span, Widgets.Length);
    }

    public WidgetManifest AllowModal(string surfaceKey)
    {
        if (string.IsNullOrEmpty(surfaceKey))
        {
            throw new ArgumentException("Allowed modal surfaceKey must be non-empty.", nameof(surfaceKey));
        }

        return new WidgetManifest(
            ManifestVersion,
            ProviderId,
            DisplayName,
            Widgets,
            AllowedModalKeys.Add(surfaceKey));
    }

    public WidgetManifest AllowModalSurface<TContext>(ProviderSurface<TContext> surface)
    {
        if (surface is null) throw new ArgumentNullException(nameof(surface));
        return AllowModal(surface.Document.RecordKey);
    }

    public WidgetManifest AllowModalSurface(ProviderSurface surface)
    {
        if (surface is null) throw new ArgumentNullException(nameof(surface));
        return AllowModal(surface.Document.RecordKey);
    }

    /// <summary>Encodes this manifest into canonical MessagePack array bytes matching Rust <c>WidgetManifest::encode_payload</c>.</summary>
    public byte[] EncodePayload() =>
        MessagePackSerializer.Serialize(this, MessagePackSerializerOptions.Standard);

    /// <summary>
    /// Depth-checks and decodes a <see cref="WidgetManifest"/> from canonical MessagePack array bytes,
    /// refusing empty, overly deep (&gt; 256 containers), malformed, or trailing-byte payloads.
    /// </summary>
    public static WidgetManifest DecodePayload(ReadOnlySpan<byte> payload)
    {
        if (payload.IsEmpty)
        {
            throw new InvalidDataException("Widget manifest payload is empty.");
        }

        ThingWsFrame.CheckMessagePackDepthAndSingleValue(
            payload,
            "widget manifest payload",
            static message => new InvalidDataException($"Invalid widget manifest payload: {message}"));

        var owned = payload.ToArray();
        var decoded = MessagePackSerializer.Deserialize<WidgetManifest>(owned, MessagePackSerializerOptions.Standard);
        return decoded ?? throw new InvalidDataException("Widget manifest payload decoded to nil.");
    }

    /// <summary>Returns the 5-row schema catalog matching Rust <c>wire::schema_members::&lt;WidgetManifest&gt;()</c>.</summary>
    public static ImmutableArray<ThingWsSchemaMember> SchemaCatalogMembers() => ImmutableArray.Create(
        new ThingWsSchemaMember(0, "ManifestVersion", "System.UInt32"),
        new ThingWsSchemaMember(1, "ProviderId", "System.String"),
        new ThingWsSchemaMember(2, "DisplayName", "System.String"),
        new ThingWsSchemaMember(
            3,
            "Widgets",
            "System.Collections.Immutable.ImmutableArray<GameCult.Thing.Contract.Wire.WidgetDescriptor>"),
        new ThingWsSchemaMember(
            4,
            "AllowedModalKeys",
            "System.Collections.Immutable.ImmutableArray<System.String>"));

    public SchemaCatalogWsFrame SchemaCatalogFrame() => new(SchemaName, SchemaCatalogMembers());

    public AdmitStateWsFrame AdmitStateFrame() =>
        new(ProviderId, SchemaName, RecordKey, EncodePayload());

    public ImmutableArray<byte[]> EncodeFrames() =>
        ImmutableArray.Create(
            ThingWsFrame.Encode(SchemaCatalogFrame()),
            ThingWsFrame.Encode(AdmitStateFrame()));

    public void Validate(string frameProviderId, string recordKey)
    {
        if (!TryValidate(frameProviderId, recordKey, out var error))
        {
            throw new InvalidOperationException(error);
        }
    }

    public bool TryValidate(string frameProviderId, string recordKey, [NotNullWhen(false)] out string? error)
    {
        if (ManifestVersion != CurrentVersion)
        {
            error = $"Unsupported widget manifest version {ManifestVersion}, expected {CurrentVersion}.";
            return false;
        }

        if (!string.Equals(recordKey, RecordKey, StringComparison.Ordinal))
        {
            error = $"Invalid widget manifest record key '{recordKey}', expected '{RecordKey}'.";
            return false;
        }

        if (string.IsNullOrEmpty(ProviderId) || !string.Equals(ProviderId, frameProviderId, StringComparison.Ordinal))
        {
            error = $"Widget manifest provider_id '{ProviderId}' does not match frame provider_id '{frameProviderId}'.";
            return false;
        }

        if (string.IsNullOrEmpty(DisplayName))
        {
            error = "Widget manifest display_name must be non-empty.";
            return false;
        }

        var seenIds = new HashSet<string>(StringComparer.Ordinal);
        var seenSurfaceKeys = new HashSet<string>(StringComparer.Ordinal);
        for (var i = 0; i < Widgets.Length; i++)
        {
            var widget = Widgets[i];
            if (string.IsNullOrEmpty(widget.Id))
            {
                error = $"Widget[{i}] id must be non-empty.";
                return false;
            }

            if (!seenIds.Add(widget.Id))
            {
                error = $"Duplicate widget id '{widget.Id}'.";
                return false;
            }

            if (string.IsNullOrEmpty(widget.Title))
            {
                error = $"Widget[{i}] ('{widget.Id}') title must be non-empty.";
                return false;
            }

            if (string.IsNullOrEmpty(widget.SurfaceKey))
            {
                error = $"Widget[{i}] ('{widget.Id}') surface_key must be non-empty.";
                return false;
            }

            if (!seenSurfaceKeys.Add(widget.SurfaceKey))
            {
                error = $"Duplicate widget surface_key '{widget.SurfaceKey}'.";
                return false;
            }

            if (!string.Equals(ProviderOfSurfaceKey(widget.SurfaceKey), frameProviderId, StringComparison.Ordinal))
            {
                error = $"Widget '{widget.Id}' surface_key '{widget.SurfaceKey}' is not owned by provider '{frameProviderId}'.";
                return false;
            }

            if (widget.Span.Cols < WidgetSpan.MinSpan || widget.Span.Cols > WidgetSpan.MaxSpan
                || widget.Span.Rows < WidgetSpan.MinSpan || widget.Span.Rows > WidgetSpan.MaxSpan)
            {
                error = $"Widget '{widget.Id}' invalid span {widget.Span}.";
                return false;
            }
        }

        var seenModalKeys = new HashSet<string>(StringComparer.Ordinal);
        for (var i = 0; i < AllowedModalKeys.Length; i++)
        {
            var key = AllowedModalKeys[i];
            if (string.IsNullOrEmpty(key))
            {
                error = $"AllowedModalKeys[{i}] must be non-empty.";
                return false;
            }

            if (!seenModalKeys.Add(key))
            {
                error = $"Duplicate allowed modal key '{key}'.";
                return false;
            }

            if (!string.Equals(ProviderOfSurfaceKey(key), frameProviderId, StringComparison.Ordinal))
            {
                error = $"Allowed modal key '{key}' is not owned by provider '{frameProviderId}'.";
                return false;
            }
        }

        error = null;
        return true;
    }

    public static string? ProviderOfSurfaceKey(string? surfaceKey)
    {
        if (string.IsNullOrEmpty(surfaceKey) || !surfaceKey.StartsWith(SurfaceKeyPrefix, StringComparison.Ordinal))
        {
            return null;
        }

        var rest = surfaceKey.Substring(SurfaceKeyPrefix.Length);
        var lastDot = rest.LastIndexOf('.');
        if (lastDot <= 0 || lastDot >= rest.Length - 1)
        {
            return null;
        }

        return rest.Substring(0, lastDot);
    }

    public bool Equals(WidgetManifest? other)
    {
        if (other is null) return false;
        if (ReferenceEquals(this, other)) return true;
        if (ManifestVersion != other.ManifestVersion
            || !string.Equals(ProviderId, other.ProviderId, StringComparison.Ordinal)
            || !string.Equals(DisplayName, other.DisplayName, StringComparison.Ordinal)
            || Widgets.Length != other.Widgets.Length
            || AllowedModalKeys.Length != other.AllowedModalKeys.Length)
        {
            return false;
        }

        for (var i = 0; i < Widgets.Length; i++)
        {
            if (!Widgets[i].Equals(other.Widgets[i])) return false;
        }

        for (var i = 0; i < AllowedModalKeys.Length; i++)
        {
            if (!string.Equals(AllowedModalKeys[i], other.AllowedModalKeys[i], StringComparison.Ordinal)) return false;
        }

        return true;
    }

    public override bool Equals(object? obj) => Equals(obj as WidgetManifest);

    public override int GetHashCode()
    {
        var hash = new HashCode();
        hash.Add(ManifestVersion);
        hash.Add(ProviderId, StringComparer.Ordinal);
        hash.Add(DisplayName, StringComparer.Ordinal);
        foreach (var widget in Widgets) hash.Add(widget);
        foreach (var key in AllowedModalKeys) hash.Add(key, StringComparer.Ordinal);
        return hash.ToHashCode();
    }
}
