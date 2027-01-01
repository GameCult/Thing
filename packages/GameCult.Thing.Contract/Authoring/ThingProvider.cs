using System;
using System.Collections.Generic;
using System.Collections.Immutable;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.WebSockets;
using System.Reflection;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using GameCult.Caching;
using GameCult.Caching.MessagePack;
using GameCult.Thing.Contract.Wire;
using MessagePack;

namespace GameCult.Thing.Contract.Authoring
{
    /// <summary>
    /// Stateful Thing 3 WebSocket provider: emits schema catalogs, surfaces, and manifests once on connect,
    /// byte-diffs state records on telemetry updates, and routes <c>0x10 CommandInvocation</c> frames.
    /// </summary>
    public sealed class ThingProvider
    {
        private readonly object _gate = new();
        private readonly SemaphoreSlim _broadcastLock = new(1, 1);
        private readonly List<ThingProviderSession> _sessions = new();
        private readonly Dictionary<string, byte[]> _surfacePayloads = new(StringComparer.Ordinal);
        private readonly Dictionary<string, (string SchemaName, string RecordKey, byte[] Payload)> _contracts = new(StringComparer.Ordinal);
        private readonly Dictionary<string, SchemaCatalogWsFrame> _stateSchemas = new(StringComparer.Ordinal);
        private readonly Dictionary<(string SchemaName, string RecordKey), byte[]> _statePayloads = new();
        private readonly Dictionary<Type, Func<object, byte[]>> _stateEncoders = new();
        private readonly CultDocumentRegistry _stateRegistry = CultDocumentRegistry.ForTypes(Array.Empty<Type>());

        private WidgetManifest? _manifest;
        private string? _primarySurfaceKey;
        private volatile Func<CommandInvocation, CancellationToken, Task<CommandResult>>? _commandHandler;
        private int _maxClients = 64;
        private int _keepAliveIntervalMs = 30_000;
        private int _frameAssemblyTimeoutMs = 15_000;

        public ThingProvider(string providerId, string? displayName = null)
        {
            if (string.IsNullOrWhiteSpace(providerId))
            {
                throw new ArgumentException("ProviderId must be non-empty.", nameof(providerId));
            }

            ProviderId = providerId;
            if (displayName is not null)
            {
                _manifest = WidgetManifest.Create(providerId, displayName);
            }
        }

        public string ProviderId { get; }

        public int MaxClients
        {
            get => _maxClients;
            set
            {
                if (value < 1)
                {
                    throw new ArgumentOutOfRangeException(nameof(value), "MaxClients must be at least 1.");
                }

                _maxClients = value;
            }
        }

        public int KeepAliveIntervalMs
        {
            get => Volatile.Read(ref _keepAliveIntervalMs);
            set
            {
                if (value < 1)
                {
                    throw new ArgumentOutOfRangeException(nameof(value), "KeepAliveIntervalMs must be at least 1.");
                }

                Volatile.Write(ref _keepAliveIntervalMs, value);
            }
        }

        public int FrameAssemblyTimeoutMs
        {
            get => Volatile.Read(ref _frameAssemblyTimeoutMs);
            set
            {
                if (value < 1)
                {
                    throw new ArgumentOutOfRangeException(nameof(value), "FrameAssemblyTimeoutMs must be at least 1.");
                }

                Volatile.Write(ref _frameAssemblyTimeoutMs, value);
            }
        }

        public IReadOnlyCollection<string>? AllowedOrigins { get; set; }

        public ThingProvider AddSurface(ProviderSurface surface)
        {
            if (surface is null) throw new ArgumentNullException(nameof(surface));
            return AddSurface(surface.Document);
        }

        public ThingProvider AddSurface(SurfaceDocument surface)
        {
            if (surface is null) throw new ArgumentNullException(nameof(surface));
            if (!string.Equals(surface.ProviderId, ProviderId, StringComparison.Ordinal))
            {
                throw new ArgumentException(
                    $"Surface provider '{surface.ProviderId}' does not match ThingProvider '{ProviderId}'.",
                    nameof(surface));
            }

            var bytes = CultDocumentMessagePackSerialization.SerializeUntyped(
                surface, typeof(SurfaceDocument), Ui.ContractRegistry);
            lock (_gate)
            {
                _primarySurfaceKey ??= surface.RecordKey;
                _surfacePayloads[surface.RecordKey] = bytes;
                _contracts[surface.RecordKey] = (SurfaceDocument.SchemaName, surface.RecordKey, bytes);
            }

            return this;
        }

        public Task UpdateSurfaceAsync(ProviderSurface surface, CancellationToken ct = default)
        {
            if (surface is null) throw new ArgumentNullException(nameof(surface));
            return UpdateSurfaceAsync(surface.Document, ct);
        }

        public async Task UpdateSurfaceAsync(SurfaceDocument surface, CancellationToken ct = default)
        {
            if (surface is null) throw new ArgumentNullException(nameof(surface));
            if (!string.Equals(surface.ProviderId, ProviderId, StringComparison.Ordinal))
            {
                throw new ArgumentException(
                    $"Surface provider '{surface.ProviderId}' does not match ThingProvider '{ProviderId}'.",
                    nameof(surface));
            }

            var bytes = CultDocumentMessagePackSerialization.SerializeUntyped(
                surface, typeof(SurfaceDocument), Ui.ContractRegistry);
            var frameBytes = ThingWsFrame.Encode(new AdmitContractWsFrame(
                ProviderId,
                SurfaceDocument.SchemaName,
                surface.RecordKey,
                DateTimeOffset.UtcNow.ToString("O"),
                bytes));

            await _broadcastLock.WaitAsync(ct).ConfigureAwait(false);
            try
            {
                ThingProviderSession[] sessions;
                lock (_gate)
                {
                    _primarySurfaceKey ??= surface.RecordKey;
                    _surfacePayloads[surface.RecordKey] = bytes;
                    _contracts[surface.RecordKey] = (SurfaceDocument.SchemaName, surface.RecordKey, bytes);
                    sessions = _sessions.ToArray();
                }

                foreach (var session in sessions)
                {
                    session.TryEnqueue(frameBytes);
                }
            }
            finally
            {
                _broadcastLock.Release();
            }
        }

        public ThingProvider AddComposition(CompositionDocument composition)
        {
            if (composition is null) throw new ArgumentNullException(nameof(composition));
            if (!string.Equals(composition.Publisher, ProviderId, StringComparison.Ordinal))
            {
                throw new ArgumentException(
                    $"Composition publisher '{composition.Publisher}' does not match ThingProvider '{ProviderId}'.",
                    nameof(composition));
            }

            var bytes = CultDocumentMessagePackSerialization.SerializeUntyped(
                composition, typeof(CompositionDocument), Ui.ContractRegistry);
            lock (_gate)
            {
                _contracts[composition.RecordKey] = (CompositionDocument.SchemaName, composition.RecordKey, bytes);
            }

            return this;
        }

        public ThingProvider AddAssetCatalog(AssetCatalog catalog)
        {
            if (catalog is null) throw new ArgumentNullException(nameof(catalog));
            if (!string.Equals(catalog.ProviderId, ProviderId, StringComparison.Ordinal))
            {
                throw new ArgumentException(
                    $"AssetCatalog provider '{catalog.ProviderId}' does not match ThingProvider '{ProviderId}'.",
                    nameof(catalog));
            }

            var bytes = CultDocumentMessagePackSerialization.SerializeUntyped(
                catalog, typeof(AssetCatalog), Ui.ContractRegistry);
            lock (_gate)
            {
                _contracts[catalog.RecordKey] = (AssetCatalog.SchemaName, catalog.RecordKey, bytes);
            }

            return this;
        }

        public ThingProvider AddCard(
            ProviderSurface surface,
            WidgetSpan span,
            string? id = null,
            string? title = null,
            int? order = null)
        {
            if (surface is null) throw new ArgumentNullException(nameof(surface));
            return AddCard(surface.Document, span, id, title, order);
        }

        public ThingProvider AddCard(
            SurfaceDocument surface,
            WidgetSpan span,
            string? id = null,
            string? title = null,
            int? order = null)
        {
            if (surface is null) throw new ArgumentNullException(nameof(surface));
            lock (_gate)
            {
                if (!_contracts.ContainsKey(surface.RecordKey))
                {
                    AddSurface(surface);
                }

                _manifest = (_manifest ?? WidgetManifest.Create(ProviderId, ProviderId))
                    .AddCard(surface, span, id, title, order);
            }

            return this;
        }

        public ThingProvider AllowModal(ProviderSurface surface)
        {
            if (surface is null) throw new ArgumentNullException(nameof(surface));
            lock (_gate)
            {
                if (!_contracts.ContainsKey(surface.RecordKey))
                {
                    AddSurface(surface);
                }

                _manifest = (_manifest ?? WidgetManifest.Create(ProviderId, ProviderId)).AllowModal(surface);
            }

            return this;
        }

        public ThingProvider AllowModal(string surfaceKey)
        {
            lock (_gate)
            {
                _manifest = (_manifest ?? WidgetManifest.Create(ProviderId, ProviderId)).AllowModal(surfaceKey);
            }

            return this;
        }

        public ThingProvider SetManifest(WidgetManifest manifest)
        {
            if (manifest is null) throw new ArgumentNullException(nameof(manifest));
            manifest.Validate(ProviderId, WidgetManifest.CanonicalRecordKey);
            lock (_gate)
            {
                if (_sessions.Count > 0)
                {
                    throw new InvalidOperationException("Cannot change manifest while sessions are active.");
                }

                _manifest = manifest;
            }

            return this;
        }

        public ThingProvider RegisterStateSchema<TState>(string? schemaName = null) where TState : class
        {
            var resolved = StateRef.ResolveSchemaName(typeof(TState), schemaName);
            if (string.Equals(resolved, WidgetManifest.SchemaName, StringComparison.Ordinal))
            {
                throw new ArgumentException(
                    $"Cannot publish {WidgetManifest.SchemaName} via RegisterStateSchema; configure WidgetManifest on ThingProvider.",
                    nameof(schemaName));
            }

            lock (_gate)
            {
                EnsureStateRegisteredLocked(typeof(TState), resolved);
            }

            return this;
        }

        public ThingProvider AddState<TState>(StateRef<TState> stateRef, TState initialValue) where TState : class
        {
            if (stateRef is null) throw new ArgumentNullException(nameof(stateRef));
            if (initialValue is null) throw new ArgumentNullException(nameof(initialValue));
            ValidateStateOwnership(stateRef);

            Func<object, byte[]> encoder;
            lock (_gate)
            {
                encoder = EnsureStateRegisteredLocked(typeof(TState), stateRef.SchemaName);
            }

            var bytes = encoder(initialValue);
            lock (_gate)
            {
                _statePayloads[(stateRef.SchemaName, stateRef.RecordKey)] = bytes;
            }

            return this;
        }

        public ThingProvider OnCommand(Func<CommandInvocation, CancellationToken, Task<CommandResult>> handler)
        {
            _commandHandler = handler ?? throw new ArgumentNullException(nameof(handler));
            return this;
        }

        public ThingProvider OnCommand(Func<CommandInvocation, CommandResult> handler)
        {
            if (handler is null) throw new ArgumentNullException(nameof(handler));
            _commandHandler = (inv, _) => Task.FromResult(handler(inv));
            return this;
        }

        public async Task<bool> EmitAsync<TState>(
            StateRef<TState> stateRef,
            TState value,
            CancellationToken ct = default) where TState : class
        {
            if (stateRef is null) throw new ArgumentNullException(nameof(stateRef));
            if (value is null) throw new ArgumentNullException(nameof(value));
            ValidateStateOwnership(stateRef);

            Func<object, byte[]> encoder;
            lock (_gate)
            {
                encoder = ResolveStateEncoderLocked(typeof(TState));
            }

            var bytes = encoder(value);
            await _broadcastLock.WaitAsync(ct).ConfigureAwait(false);
            try
            {
                SchemaCatalogWsFrame? newCatalog = null;
                var key = (stateRef.SchemaName, stateRef.RecordKey);
                lock (_gate)
                {
                    if (!_stateSchemas.ContainsKey(stateRef.SchemaName))
                    {
                        newCatalog = BuildSchemaCatalog(typeof(TState), stateRef.SchemaName);
                    }

                    if (newCatalog is null && _statePayloads.TryGetValue(key, out var prev) && prev.AsSpan().SequenceEqual(bytes))
                    {
                        return false;
                    }
                }

                // Encode all outbound frames BEFORE mutating _stateSchemas / _statePayloads so an
                // oversized (>16 MiB) or invalid frame throws cleanly without poisoning caches.
                var encodedFrame = ThingWsFrame.Encode(
                    new AdmitStateWsFrame(ProviderId, stateRef.SchemaName, stateRef.RecordKey, bytes));
                var catalogBytes = newCatalog is not null ? ThingWsFrame.Encode(newCatalog) : null;

                ThingProviderSession[] sessions;
                lock (_gate)
                {
                    if (newCatalog is not null)
                    {
                        _stateSchemas[stateRef.SchemaName] = newCatalog;
                    }

                    _statePayloads[key] = bytes;
                    sessions = _sessions.ToArray();
                }

                if (sessions.Length > 0)
                {
                    if (catalogBytes is not null)
                    {
                        foreach (var session in sessions)
                        {
                            session.TryEnqueuePair(catalogBytes, encodedFrame);
                        }
                    }
                    else
                    {
                        foreach (var session in sessions)
                        {
                            session.TryEnqueue(encodedFrame);
                        }
                    }
                }

                return true;
            }
            finally
            {
                _broadcastLock.Release();
            }
        }

        public async Task<bool> RemoveStateAsync(string schemaName, string recordKey, CancellationToken ct = default)
        {
            if (string.IsNullOrWhiteSpace(schemaName)) throw new ArgumentException("SchemaName required.", nameof(schemaName));
            if (string.IsNullOrWhiteSpace(recordKey)) throw new ArgumentException("RecordKey required.", nameof(recordKey));
            if (IsReservedSchema(schemaName))
            {
                throw new ArgumentException(
                    $"Cannot remove reserved schema '{schemaName}' via RemoveStateAsync; configure it via ThingProvider.",
                    nameof(schemaName));
            }

            await _broadcastLock.WaitAsync(ct).ConfigureAwait(false);
            try
            {
                var key = (schemaName, recordKey);
                lock (_gate)
                {
                    if (!_statePayloads.ContainsKey(key))
                    {
                        return false;
                    }
                }

                var encoded = ThingWsFrame.Encode(new RemoveRecordWsFrame(ProviderId, schemaName, recordKey));
                ThingProviderSession[] sessions;
                lock (_gate)
                {
                    if (!_statePayloads.Remove(key))
                    {
                        return false;
                    }

                    sessions = _sessions.ToArray();
                }

                foreach (var session in sessions)
                {
                    session.TryEnqueue(encoded);
                }

                return true;
            }
            finally
            {
                _broadcastLock.Release();
            }
        }

        public Task ServeAsync(WebSocket ws, CancellationToken ct = default)
        {
            ValidateManifest();
            return new ThingProviderSession(this, widgetMode: false).ServeAsync(ws, ct);
        }

        public Task ServeAsync(WebSocket ws, bool widgetMode, CancellationToken ct = default)
        {
            ValidateManifest();
            return new ThingProviderSession(this, widgetMode).ServeAsync(ws, ct);
        }

        /// <summary>
        /// Serves Thing 3 WebSocket sessions over an explicit loopback <see cref="HttpListener"/> prefix
        /// (for example <c>http://127.0.0.1:8080/ws/</c>). Non-loopback or wildcard prefixes are refused.
        /// </summary>
        public async Task ServeAsync(
            string httpPrefix,
            CancellationToken ct = default,
            IReadOnlyCollection<string>? allowedOrigins = null,
            int? maxClients = null)
        {
            ValidateManifest();
            var normalizedPrefix = NormalizeAndValidateLoopbackPrefix(httpPrefix);
            var boundUri = new Uri(normalizedPrefix, UriKind.Absolute);
            var normalizedWsPath = NormalizeHttpPath(boundUri.AbsolutePath);
            var boundHost = boundUri.Host;
            var boundPort = boundUri.Port;
            var effectiveMaxClients = maxClients ?? _maxClients;
            if (effectiveMaxClients < 1)
            {
                throw new ArgumentOutOfRangeException(nameof(maxClients), "MaxClients must be at least 1.");
            }
            var effectiveAllowedOrigins = allowedOrigins ?? AllowedOrigins;
            var keepAliveInterval = TimeSpan.FromMilliseconds(KeepAliveIntervalMs);

            using var listener = new HttpListener();
            listener.Prefixes.Add(normalizedPrefix);
            listener.Start();

            using var reg = ct.Register(() =>
            {
                try { listener.Stop(); } catch (ObjectDisposedException) { }
            });

            var clientTasks = new List<Task>();
            var activeClients = 0;
            try
            {
                while (!ct.IsCancellationRequested)
                {
                    HttpListenerContext ctx;
                    try
                    {
                        ctx = await listener.GetContextAsync().ConfigureAwait(false);
                    }
                    catch (HttpListenerException) when (ct.IsCancellationRequested)
                    {
                        break;
                    }
                    catch (ObjectDisposedException) when (ct.IsCancellationRequested)
                    {
                        break;
                    }

                    if (!string.Equals(NormalizeHttpPath(ctx.Request.Url?.AbsolutePath), normalizedWsPath, StringComparison.Ordinal))
                    {
                        ctx.Response.StatusCode = 404;
                        ctx.Response.StatusDescription = "Not Found";
                        TryCloseResponse(ctx.Response);
                        continue;
                    }

                    if (!ctx.Request.IsWebSocketRequest)
                    {
                        ctx.Response.StatusCode = 400;
                        TryCloseResponse(ctx.Response);
                        continue;
                    }

                    if (!IsAllowedOrigin(
                            ctx.Request.Headers.GetValues("Origin"),
                            ctx.Request.Headers.GetValues("Host"),
                            ctx.Request.IsSecureConnection,
                            boundHost,
                            boundPort,
                            effectiveAllowedOrigins))
                    {
                        ctx.Response.StatusCode = 403;
                        ctx.Response.StatusDescription = "Forbidden";
                        TryCloseResponse(ctx.Response);
                        continue;
                    }

                    if (!TryAcquireClientSlot(ref activeClients, effectiveMaxClients))
                    {
                        ctx.Response.StatusCode = 503;
                        ctx.Response.StatusDescription = "Service Unavailable";
                        TryCloseResponse(ctx.Response);
                        continue;
                    }

                    var modeValues = ctx.Request.QueryString.GetValues("mode");
                    var widgetMode = modeValues is not null
                        && string.Equals(modeValues[modeValues.Length - 1], "widgets", StringComparison.Ordinal);

                    clientTasks.Add(Task.Run(
                        () => AcceptAndRunClientAsync(
                            ctx,
                            widgetMode,
                            keepAliveInterval,
                            ct,
                            () => Interlocked.Decrement(ref activeClients)),
                        CancellationToken.None));
                    clientTasks.RemoveAll(static t => t.IsCompleted);
                }
            }
            finally
            {
                try { listener.Stop(); } catch (ObjectDisposedException) { }
                if (clientTasks.Count > 0)
                {
                    await Task.WhenAll(clientTasks).ConfigureAwait(false);
                }
            }
        }

        private async Task AcceptAndRunClientAsync(
            HttpListenerContext ctx,
            bool widgetMode,
            TimeSpan keepAliveInterval,
            CancellationToken ct,
            Action onRelease)
        {
            const int HandshakeTimeoutMs = 5000;
            HttpListenerWebSocketContext? wsCtx = null;
            try
            {
                var acceptTask = ctx.AcceptWebSocketAsync(subProtocol: null, keepAliveInterval: keepAliveInterval);
                using var timeoutCts = CancellationTokenSource.CreateLinkedTokenSource(ct);
                var delayTask = Task.Delay(HandshakeTimeoutMs, timeoutCts.Token);
                var completed = await Task.WhenAny(acceptTask, delayTask).ConfigureAwait(false);
                if (completed != acceptTask)
                {
                    try { ctx.Response.Abort(); } catch { }
                    _ = acceptTask.ContinueWith(
                        static t =>
                        {
                            if (t.Status == TaskStatus.RanToCompletion)
                            {
                                try { t.Result.WebSocket.Dispose(); } catch { }
                            }
                            else
                            {
                                _ = t.Exception;
                            }
                        },
                        CancellationToken.None,
                        TaskContinuationOptions.ExecuteSynchronously,
                        TaskScheduler.Default);
                    return;
                }

                timeoutCts.Cancel();
                wsCtx = await acceptTask.ConfigureAwait(false);
                await RunClientSessionAsync(wsCtx.WebSocket, widgetMode, ct).ConfigureAwait(false);
            }
            catch (Exception ex) when (
                ex is OperationCanceledException
                or WebSocketException
                or HttpListenerException
                or ObjectDisposedException
                or InvalidOperationException)
            {
                try { ctx.Response.Abort(); } catch { }
            }
            finally
            {
                wsCtx?.WebSocket.Dispose();
                onRelease();
            }
        }

        private async Task RunClientSessionAsync(
            WebSocket ws,
            bool widgetMode,
            CancellationToken ct,
            Action? onRelease = null)
        {
            try
            {
                await new ThingProviderSession(this, widgetMode).ServeAsync(ws, ct).ConfigureAwait(false);
            }
            catch (Exception ex) when (
                ex is OperationCanceledException
                or WebSocketException
                or IOException
                or ThingWsFrameException
                or MessagePackSerializationException
                or InvalidDataException
                or InvalidOperationException
                or OverflowException
                or DecoderFallbackException
                or EndOfStreamException
                or ThingDomainException
                or ArgumentException)
            {
            }
            finally
            {
                ws.Dispose();
                onRelease?.Invoke();
            }
        }

        internal (
            List<SchemaCatalogWsFrame> Catalogs,
            List<(string SchemaName, string RecordKey, byte[] Payload)> Contracts,
            List<(string SchemaName, string RecordKey, byte[] Payload)> States,
            string? PrimarySurfaceKey)
            AttachSessionSnapshot(ThingProviderSession session)
        {
            lock (_gate)
            {
                ValidateManifestLocked();
                _sessions.Add(session);

                var catalogs = new List<SchemaCatalogWsFrame>(_stateSchemas.Count + 1);
                if (_manifest is not null)
                {
                    catalogs.Add(_manifest.SchemaCatalogFrame());
                }

                catalogs.AddRange(_stateSchemas.Values);

                var contracts = _contracts.Values.ToList();
                var states = new List<(string SchemaName, string RecordKey, byte[] Payload)>(_statePayloads.Count + 1);
                if (_manifest is not null)
                {
                    states.Add((WidgetManifest.SchemaName, WidgetManifest.CanonicalRecordKey, _manifest.EncodePayload()));
                }

                foreach (var kv in _statePayloads)
                {
                    states.Add((kv.Key.SchemaName, kv.Key.RecordKey, kv.Value));
                }

                return (catalogs, contracts, states, _primarySurfaceKey);
            }
        }

        internal void DetachSession(ThingProviderSession session)
        {
            lock (_gate)
            {
                _sessions.Remove(session);
            }
        }

        internal async Task<CommandResult> DispatchCommandAsync(CommandInvocation invocation, CancellationToken ct)
        {
            bool ownsSurface;
            lock (_gate)
            {
                ownsSurface = string.Equals(ProviderOfSurfaceKey(invocation.SurfaceKey), ProviderId, StringComparison.Ordinal)
                    && _surfacePayloads.ContainsKey(invocation.SurfaceKey);
            }
            if (!ownsSurface)
            {
                return CommandResult.Denied(invocation, 1, "surface not owned by provider", null);
            }

            var handler = _commandHandler;
            if (handler is null)
            {
                return CommandResult.Denied(invocation, 1, "No command handler registered.", null);
            }

            try
            {
                return await handler(invocation, ct).ConfigureAwait(false);
            }
            catch (OperationCanceledException)
            {
                throw;
            }
            catch (Exception ex)
            {
                return CommandResult.Failed(invocation, 1, ex.Message);
            }
        }

        private static bool IsReservedSchema(string schemaName) =>
            string.Equals(schemaName, WidgetManifest.SchemaName, StringComparison.Ordinal)
            || string.Equals(schemaName, SurfaceDocument.SchemaName, StringComparison.Ordinal)
            || string.Equals(schemaName, CompositionDocument.SchemaName, StringComparison.Ordinal)
            || string.Equals(schemaName, AssetCatalog.SchemaName, StringComparison.Ordinal)
            || string.Equals(schemaName, CommandInvocation.SchemaName, StringComparison.Ordinal)
            || string.Equals(schemaName, CommandResult.SchemaName, StringComparison.Ordinal);

        internal void ValidateManifest()
        {
            lock (_gate)
            {
                ValidateManifestLocked();
            }
        }

        private void ValidateManifestLocked()
        {
            if (_manifest is null)
            {
                return;
            }

            _manifest.Validate(ProviderId, WidgetManifest.CanonicalRecordKey);
            foreach (var widget in _manifest.Widgets)
            {
                if (!_surfacePayloads.ContainsKey(widget.SurfaceKey))
                {
                    throw new InvalidOperationException(
                        $"Widget '{widget.Id}' references unpublished surface_key '{widget.SurfaceKey}'.");
                }
            }
        }

        private void ValidateStateOwnership<TState>(StateRef<TState> stateRef)
        {
            if (string.Equals(stateRef.SchemaName, WidgetManifest.SchemaName, StringComparison.Ordinal))
            {
                throw new ArgumentException(
                    $"Cannot publish {WidgetManifest.SchemaName} via AddState/EmitAsync; configure WidgetManifest on ThingProvider.",
                    nameof(stateRef));
            }

            if (stateRef.ProviderId is not null &&
                !string.Equals(stateRef.ProviderId, ProviderId, StringComparison.Ordinal))
            {
                throw new ArgumentException(
                    $"StateRef provider '{stateRef.ProviderId}' does not match ThingProvider '{ProviderId}'.",
                    nameof(stateRef));
            }
        }

        private Func<object, byte[]> EnsureStateRegisteredLocked(Type stateType, string schemaName)
        {
            var encoder = ResolveStateEncoderLocked(stateType);
            if (!_stateSchemas.ContainsKey(schemaName))
            {
                _stateSchemas[schemaName] = BuildSchemaCatalog(stateType, schemaName);
            }

            return encoder;
        }

        private Func<object, byte[]> ResolveStateEncoderLocked(Type stateType)
        {
            if (!_stateEncoders.TryGetValue(stateType, out var encoder))
            {
                if (stateType.GetCustomAttribute<CultDocumentAttribute>() is not null)
                {
                    _stateRegistry.GetRequired(stateType);
                    encoder = value => CultDocumentMessagePackSerialization.SerializeUntyped(value, stateType, _stateRegistry);
                }
                else
                {
                    ReflectSchemaMembers(stateType);
                    encoder = value =>
                    {
                        var bytes = MessagePackSerializer.Serialize(stateType, value, CultDocumentMessagePackSerialization.Options);
                        CultPayloadDepth.Check(bytes, stateType, PayloadDirection.Write);
                        return bytes;
                    };
                }

                _stateEncoders[stateType] = encoder;
            }

            return encoder;
        }

        private SchemaCatalogWsFrame BuildSchemaCatalog(Type stateType, string schemaName)
        {
            if (stateType.GetCustomAttribute<CultDocumentAttribute>() is not null)
            {
                var members = _stateRegistry.GetRequired(stateType).ToCatalogEntry().Members;
                return new SchemaCatalogWsFrame(schemaName, members);
            }

            return new SchemaCatalogWsFrame(schemaName, ReflectSchemaMembers(stateType));
        }

        private static ImmutableArray<ThingWsSchemaMember> ReflectSchemaMembers(Type stateType)
        {
            var msgPackObj = stateType.GetCustomAttribute<MessagePackObjectAttribute>();
            if (msgPackObj is not null && msgPackObj.KeyAsPropertyName)
            {
                throw new InvalidOperationException(
                    $"State type {stateType.FullName} uses KeyAsPropertyName=true, which is unsupported; use integer [Key(n)] properties.");
            }

            var members = new List<ThingWsSchemaMember>();
            var usedSlots = new HashSet<int>();
            foreach (var prop in stateType.GetProperties(BindingFlags.Public | BindingFlags.Instance))
            {
                if (prop.GetCustomAttribute<IgnoreMemberAttribute>() is not null) continue;
                var key = prop.GetCustomAttribute<KeyAttribute>();
                if (key?.IntKey is not int slot) continue;
                if (!usedSlots.Add(slot))
                {
                    throw new InvalidOperationException(
                        $"Duplicate MessagePack [Key({slot})] on {stateType.FullName}.");
                }

                members.Add(new ThingWsSchemaMember(
                    slot,
                    prop.Name,
                    FormatSchemaTypeName(prop.PropertyType)));
            }

            if (members.Count == 0)
            {
                throw new InvalidOperationException(
                    $"State type {stateType.FullName} has no [Key(n)] properties.");
            }

            members.Sort(static (a, b) => a.Slot.CompareTo(b.Slot));
            return members.ToImmutableArray();
        }

        private static string FormatSchemaTypeName(Type type)
        {
            if (type.IsArray)
            {
                return FormatSchemaTypeName(type.GetElementType()!) + "[]";
            }

            if (type.IsGenericType)
            {
                var definition = type.GetGenericTypeDefinition();
                var name = definition.FullName ?? definition.Name;
                var tickIndex = name.IndexOf('`');
                if (tickIndex >= 0)
                {
                    name = name.Substring(0, tickIndex);
                }

                var arguments = string.Join(", ", type.GetGenericArguments().Select(FormatSchemaTypeName));
                return $"{name}<{arguments}>";
            }

            return type.FullName ?? type.Name;
        }

        private static string? ProviderOfSurfaceKey(string? key)
        {
            if (string.IsNullOrEmpty(key)) return null;
            const string prefix = "thing:surface:";
            if (!key.StartsWith(prefix, StringComparison.Ordinal)) return null;
            var rest = key.Substring(prefix.Length);
            var lastDot = rest.LastIndexOf('.');
            if (lastDot <= 0 || lastDot >= rest.Length - 1) return null;
            var provider = rest.Substring(0, lastDot);
            var label = rest.Substring(lastDot + 1);
            if (string.IsNullOrWhiteSpace(provider) || string.IsNullOrWhiteSpace(label)) return null;
            return provider;
        }

        private static string NormalizeAndValidateLoopbackPrefix(string httpPrefix)
        {
            if (string.IsNullOrWhiteSpace(httpPrefix))
            {
                throw new ArgumentException("HTTP listener prefix must be non-empty.", nameof(httpPrefix));
            }

            var normalized = httpPrefix.EndsWith("/", StringComparison.Ordinal) ? httpPrefix : httpPrefix + "/";
            if (!Uri.TryCreate(normalized, UriKind.Absolute, out var uri) ||
                (uri.Scheme != Uri.UriSchemeHttp && uri.Scheme != Uri.UriSchemeHttps))
            {
                throw new ArgumentException(
                    $"HTTP listener prefix '{httpPrefix}' must be a valid http:// or https:// URI.",
                    nameof(httpPrefix));
            }

            var host = uri.Host;
            var isLoopback = string.Equals(host, "localhost", StringComparison.OrdinalIgnoreCase)
                || (IPAddress.TryParse(host, out var ip) && IPAddress.IsLoopback(ip));
            if (!isLoopback)
            {
                throw new ArgumentException(
                    $"ThingProvider loopback ServeAsync refuses non-loopback or wildcard prefix '{httpPrefix}'.",
                    nameof(httpPrefix));
            }

            return normalized;
        }

        private static bool TryAcquireClientSlot(ref int activeClients, int maxClients)
        {
            while (true)
            {
                var current = Volatile.Read(ref activeClients);
                if (current >= maxClients)
                {
                    return false;
                }

                if (Interlocked.CompareExchange(ref activeClients, current + 1, current) == current)
                {
                    return true;
                }
            }
        }

        private static void TryCloseResponse(HttpListenerResponse response)
        {
            try
            {
                response.Close();
            }
            catch (HttpListenerException)
            {
            }
            catch (ObjectDisposedException)
            {
            }
        }

        private static string NormalizeHttpPath(string? path)
        {
            if (string.IsNullOrEmpty(path))
            {
                return "/";
            }

            return path.Length > 1 && path[path.Length - 1] == '/'
                ? path.Substring(0, path.Length - 1)
                : path;
        }

        private static bool HasExplicitPort(string authority)
        {
            if (authority.Length > 0 && authority[0] == '[')
            {
                var closeIdx = authority.IndexOf(']');
                return closeIdx >= 0 && closeIdx + 1 < authority.Length && authority[closeIdx + 1] == ':';
            }

            return authority.IndexOf(':') >= 0;
        }

        private static bool IsBoundHost(
            string reqHost,
            int reqPort,
            string boundHost,
            int boundPort)
        {
            if (reqPort != boundPort)
            {
                return false;
            }

            return HostsEqual(reqHost, "localhost")
                || HostsEqual(reqHost, "127.0.0.1")
                || HostsEqual(reqHost, "[::1]")
                || (TryParseAuthority(boundHost, boundPort, out var normBoundHost, out _) && HostsEqual(reqHost, normBoundHost));
        }

        private static bool MatchesAllowedOriginHost(
            string reqHost,
            int reqPort,
            bool explicitPort,
            string allowedOrigin)
        {
            return TryParseOriginAuthority(allowedOrigin, out var allowedScheme, out var allowedHost, out var allowedPort)
                && HostsEqual(reqHost, allowedHost)
                && (reqPort == allowedPort
                    || (string.Equals(allowedScheme, "https", StringComparison.Ordinal) && allowedPort == 443 && !explicitPort));
        }

        private static bool IsAllowedOrigin(
            string[]? originValues,
            string[]? hostValues,
            bool isSecureConnection,
            string boundHost,
            int boundPort,
            IReadOnlyCollection<string>? allowedOrigins)
        {
            if (hostValues is null || hostValues.Length != 1)
            {
                return false;
            }

            var hostTrimmed = hostValues[0].Trim();
            if (!TryParseAuthority(hostTrimmed, isSecureConnection ? 443 : 80, out var reqHost, out var reqPort))
            {
                return false;
            }

            var explicitPort = HasExplicitPort(hostTrimmed);
            var boundOk = IsBoundHost(reqHost, reqPort, boundHost, boundPort);

            if (originValues is null || originValues.Length == 0)
            {
                if (boundOk)
                {
                    return true;
                }

                if (allowedOrigins is not null)
                {
                    foreach (var allowed in allowedOrigins)
                    {
                        if (MatchesAllowedOriginHost(reqHost, reqPort, explicitPort, allowed))
                        {
                            return true;
                        }
                    }
                }

                return false;
            }

            if (originValues.Length > 1)
            {
                return false;
            }

            var raw = originValues[0];
            if (!TryParseOriginAuthority(raw, out var originScheme, out var originHost, out var originPort))
            {
                return false;
            }

            if (allowedOrigins is not null)
            {
                foreach (var allowed in allowedOrigins)
                {
                    if (TryParseOriginAuthority(allowed, out var aScheme, out var aHost, out var aPort)
                        && string.Equals(aScheme, originScheme, StringComparison.Ordinal)
                        && HostsEqual(aHost, originHost)
                        && aPort == originPort
                        && (boundOk || MatchesAllowedOriginHost(reqHost, reqPort, explicitPort, allowed)))
                    {
                        return true;
                    }
                }
            }

            var expectedScheme = isSecureConnection ? "https" : "http";
            return boundOk
                && string.Equals(originScheme, expectedScheme, StringComparison.Ordinal)
                && HostsEqual(originHost, reqHost)
                && originPort == reqPort;
        }

        private static bool TryParseOriginAuthority(string raw, out string scheme, out string normalizedHost, out int port)
        {
            scheme = string.Empty;
            normalizedHost = string.Empty;
            port = 0;

            if (string.IsNullOrWhiteSpace(raw)
                || string.Equals(raw, "null", StringComparison.OrdinalIgnoreCase))
            {
                return false;
            }

            int schemeLen;
            int defaultPort;
            if (raw.StartsWith("http://", StringComparison.OrdinalIgnoreCase))
            {
                scheme = "http";
                schemeLen = 7;
                defaultPort = 80;
            }
            else if (raw.StartsWith("https://", StringComparison.OrdinalIgnoreCase))
            {
                scheme = "https";
                schemeLen = 8;
                defaultPort = 443;
            }
            else
            {
                return false;
            }

            var authority = raw.Substring(schemeLen);
            return TryParseAuthority(authority, defaultPort, out normalizedHost, out port);
        }

        private static bool TryParseAuthority(string authority, int defaultPort, out string normalizedHost, out int port)
        {
            normalizedHost = string.Empty;
            port = defaultPort;

            if (string.IsNullOrEmpty(authority)
                || authority.IndexOf('@') >= 0
                || authority.IndexOf(',') >= 0
                || authority.IndexOf('\\') >= 0
                || authority.IndexOf('/') >= 0
                || authority.IndexOf('?') >= 0
                || authority.IndexOf('#') >= 0
                || authority.Any(static c => char.IsControl(c) || char.IsWhiteSpace(c)))
            {
                return false;
            }

            string rawHost;
            if (authority[0] == '[')
            {
                var closeIdx = authority.IndexOf(']');
                if (closeIdx <= 1)
                {
                    return false;
                }

                var ipv6Str = authority.Substring(1, closeIdx - 1);
                if (!IPAddress.TryParse(ipv6Str, out var ip)
                    || ip.AddressFamily != System.Net.Sockets.AddressFamily.InterNetworkV6
                    || ip.IsIPv4MappedToIPv6)
                {
                    return false;
                }

                if (closeIdx + 1 < authority.Length)
                {
                    if (authority[closeIdx + 1] != ':')
                    {
                        return false;
                    }

                    var portStr = authority.Substring(closeIdx + 2);
                    if (!TryParsePortDigits(portStr, out port))
                    {
                        return false;
                    }
                }

                normalizedHost = "[" + ip + "]";
                return true;
            }

            var colonIdx = authority.IndexOf(':');
            if (colonIdx >= 0)
            {
                if (colonIdx == 0 || authority.IndexOf(':', colonIdx + 1) >= 0)
                {
                    return false;
                }

                var portStr = authority.Substring(colonIdx + 1);
                if (!TryParsePortDigits(portStr, out port))
                {
                    return false;
                }

                rawHost = authority.Substring(0, colonIdx);
            }
            else
            {
                rawHost = authority;
            }

            if (string.IsNullOrEmpty(rawHost))
            {
                return false;
            }

            if (Uri.CheckHostName(rawHost) == UriHostNameType.Unknown)
            {
                return false;
            }

            // Reject non-canonical IPv4 forms such as octal (0177.0.0.1) or single-integer (2130706433).
            if (IPAddress.TryParse(rawHost, out var parsedIp))
            {
                if (parsedIp.AddressFamily != System.Net.Sockets.AddressFamily.InterNetwork
                    || !string.Equals(rawHost, parsedIp.ToString(), StringComparison.Ordinal))
                {
                    return false;
                }

                normalizedHost = parsedIp.ToString();
                return true;
            }

            normalizedHost = rawHost.ToLowerInvariant();
            return true;
        }

        private static bool HostsEqual(string a, string b) =>
            string.Equals(a, b, StringComparison.Ordinal);

        private static bool TryParsePortDigits(string portStr, out int port)
        {
            port = 0;
            return portStr.Length > 0
                && portStr.All(static c => c >= '0' && c <= '9')
                && ushort.TryParse(portStr, out var parsed)
                && (port = parsed) >= 0;
        }
    }

    /// <summary>One live WebSocket connection bound to a <see cref="ThingProvider"/>.</summary>
    public sealed class ThingProviderSession
    {
        private const int BroadcastSendTimeoutMs = 5000;
        private const int SlowConsumerCloseTimeoutMs = 250;
        private const int OutboundQueueCapacity = 256;
        private const int MaxReplyQueueCapacity = 64;
        private const int MaxOutboundQueueBytes = 16 * 1024 * 1024;
        private const int ReceiveStreamShrinkThresholdBytes = 65536;
        private const int MaxMessageFragments = 1024;
        private readonly ThingProvider _provider;
        private readonly bool _widgetMode;
        private readonly object _queueLock = new();
        private readonly Queue<(byte[] Bytes, bool IsReply)> _outboundQueue = new();
        private readonly SemaphoreSlim _outboundSignal = new(0);
        private readonly SemaphoreSlim _sendLock = new(1, 1);
        private int _nonReplyCount;
        private int _replyCount;
        private long _outboundQueueBytes;
        private WebSocket? _ws;
        private CancellationTokenSource? _sessionCts;
        private bool _closed;
        private bool _slowConsumer;
        private int _slowCloseHandled;

        public ThingProviderSession(ThingProvider provider)
            : this(provider, widgetMode: false)
        {
        }

        internal ThingProviderSession(ThingProvider provider, bool widgetMode)
        {
            _provider = provider ?? throw new ArgumentNullException(nameof(provider));
            _widgetMode = widgetMode;
        }

        public Task ServeAsync(WebSocket ws, CancellationToken ct = default)
        {
            if (ws is null) throw new ArgumentNullException(nameof(ws));
            _provider.ValidateManifest();
            return ServeValidatedAsync(ws, ct);
        }

        private async Task ServeValidatedAsync(WebSocket ws, CancellationToken ct)
        {
            _ws = ws;
            using var sessionCts = CancellationTokenSource.CreateLinkedTokenSource(ct);
            _sessionCts = sessionCts;
            Task? sendLoopTask = null;

            try
            {
                await _sendLock.WaitAsync(ct).ConfigureAwait(false);
                try
                {
                    var (catalogs, contracts, states, primarySurfaceKey) = _provider.AttachSessionSnapshot(this);
                    var nowStamp = DateTimeOffset.UtcNow.ToString("O");

                    foreach (var catalog in catalogs)
                    {
                        await SendRawWithTimeoutAsync(ThingWsFrame.Encode(catalog), sessionCts.Token).ConfigureAwait(false);
                    }

                    foreach (var (schemaName, recordKey, payload) in contracts)
                    {
                        await SendRawWithTimeoutAsync(
                            ThingWsFrame.Encode(new AdmitContractWsFrame(_provider.ProviderId, schemaName, recordKey, nowStamp, payload)),
                            sessionCts.Token).ConfigureAwait(false);
                    }

                    foreach (var (schemaName, recordKey, payload) in states)
                    {
                        await SendRawWithTimeoutAsync(
                            ThingWsFrame.Encode(new AdmitStateWsFrame(_provider.ProviderId, schemaName, recordKey, payload)),
                            sessionCts.Token).ConfigureAwait(false);
                    }

                    if (!_widgetMode && primarySurfaceKey is not null)
                    {
                        await SendRawWithTimeoutAsync(
                            ThingWsFrame.Encode(new MountSurfaceWsFrame(_provider.ProviderId, primarySurfaceKey)),
                            sessionCts.Token).ConfigureAwait(false);
                    }
                }
                catch (OperationCanceledException) when (ct.IsCancellationRequested)
                {
                    DetachAndAbort();
                    throw;
                }
                catch (Exception ex) when (ex is WebSocketException or InvalidOperationException or ObjectDisposedException or OperationCanceledException)
                {
                    DetachAndAbort();
                    return;
                }
                finally
                {
                    _sendLock.Release();
                }

                sendLoopTask = SendLoopAsync(sessionCts.Token);
                try
                {
                    await ReceiveLoopAsync(ws, sessionCts.Token).ConfigureAwait(false);
                }
                catch (OperationCanceledException) when (ct.IsCancellationRequested)
                {
                    throw;
                }
                catch (Exception ex) when (ex is WebSocketException or InvalidOperationException or ObjectDisposedException or OperationCanceledException)
                {
                    if (Volatile.Read(ref _slowCloseHandled) == 0)
                    {
                        DetachAndAbort();
                    }
                }
            }
            finally
            {
                lock (_queueLock)
                {
                    _closed = true;
                    _outboundQueue.Clear();
                    _nonReplyCount = 0;
                    _replyCount = 0;
                    _outboundQueueBytes = 0;
                }

                sessionCts.Cancel();
                _sessionCts = null;
                if (sendLoopTask is not null)
                {
                    try
                    {
                        await sendLoopTask.ConfigureAwait(false);
                    }
                    catch (OperationCanceledException)
                    {
                    }
                }

                _provider.DetachSession(this);
                _ws = null;
            }
        }

        internal bool TryEnqueue(byte[] frameBytes)
        {
            var overflow = false;
            lock (_queueLock)
            {
                if (_closed)
                {
                    return false;
                }

                if (_nonReplyCount >= OutboundQueueCapacity
                    || _outboundQueueBytes + frameBytes.Length > MaxOutboundQueueBytes)
                {
                    _closed = true;
                    _slowConsumer = true;
                    _outboundQueue.Clear();
                    _nonReplyCount = 0;
                    _replyCount = 0;
                    _outboundQueueBytes = 0;
                    _outboundSignal.Release();
                    overflow = true;
                }
                else
                {
                    _outboundQueue.Enqueue((frameBytes, false));
                    _nonReplyCount++;
                    _outboundQueueBytes += frameBytes.Length;
                    _outboundSignal.Release();
                }
            }

            if (overflow)
            {
                DetachAndCloseSlowConsumer();
                return false;
            }

            return true;
        }

        internal bool TryEnqueuePair(byte[] firstBytes, byte[] secondBytes)
        {
            var overflow = false;
            lock (_queueLock)
            {
                if (_closed)
                {
                    return false;
                }

                var addedBytes = (long)firstBytes.Length + secondBytes.Length;
                if (_nonReplyCount + 2 > OutboundQueueCapacity
                    || _outboundQueueBytes + addedBytes > MaxOutboundQueueBytes)
                {
                    _closed = true;
                    _slowConsumer = true;
                    _outboundQueue.Clear();
                    _nonReplyCount = 0;
                    _replyCount = 0;
                    _outboundQueueBytes = 0;
                    _outboundSignal.Release();
                    overflow = true;
                }
                else
                {
                    _outboundQueue.Enqueue((firstBytes, false));
                    _outboundQueue.Enqueue((secondBytes, false));
                    _nonReplyCount += 2;
                    _outboundQueueBytes += addedBytes;
                    _outboundSignal.Release(2);
                }
            }

            if (overflow)
            {
                DetachAndCloseSlowConsumer();
                return false;
            }

            return true;
        }

        internal void EnqueueReply(byte[] replyBytes)
        {
            var overflow = false;
            lock (_queueLock)
            {
                if (_closed)
                {
                    return;
                }

                if (_replyCount >= MaxReplyQueueCapacity
                    || _outboundQueueBytes + replyBytes.Length > MaxOutboundQueueBytes)
                {
                    _closed = true;
                    _slowConsumer = true;
                    _outboundQueue.Clear();
                    _nonReplyCount = 0;
                    _replyCount = 0;
                    _outboundQueueBytes = 0;
                    _outboundSignal.Release();
                    overflow = true;
                }
                else
                {
                    _outboundQueue.Enqueue((replyBytes, true));
                    _replyCount++;
                    _outboundQueueBytes += replyBytes.Length;
                    _outboundSignal.Release();
                }
            }

            if (overflow)
            {
                DetachAndCloseSlowConsumer();
            }
        }

        private async Task SendLoopAsync(CancellationToken sessionCt)
        {
            while (!sessionCt.IsCancellationRequested)
            {
                await _outboundSignal.WaitAsync(sessionCt).ConfigureAwait(false);

                byte[]? frameBytes;
                var isSlow = false;
                lock (_queueLock)
                {
                    if (_slowConsumer)
                    {
                        isSlow = true;
                        frameBytes = null;
                    }
                    else if (_closed)
                    {
                        break;
                    }
                    else if (_outboundQueue.Count > 0)
                    {
                        var item = _outboundQueue.Dequeue();
                        frameBytes = item.Bytes;
                        if (item.IsReply)
                        {
                            _replyCount--;
                        }
                        else
                        {
                            _nonReplyCount--;
                        }

                        _outboundQueueBytes -= frameBytes.Length;
                    }
                    else
                    {
                        continue;
                    }
                }

                if (isSlow)
                {
                    await CloseSlowConsumerFromSendLoopAsync().ConfigureAwait(false);
                    break;
                }

                using var sendTimeoutCts = CancellationTokenSource.CreateLinkedTokenSource(sessionCt);
                sendTimeoutCts.CancelAfter(BroadcastSendTimeoutMs);
                var lockAcquired = false;
                try
                {
                    await _sendLock.WaitAsync(sendTimeoutCts.Token).ConfigureAwait(false);
                    lockAcquired = true;
                    await SendRawLockedAsync(frameBytes!, sendTimeoutCts.Token).ConfigureAwait(false);

                    bool becameSlow;
                    lock (_queueLock)
                    {
                        becameSlow = _slowConsumer;
                    }

                    if (becameSlow)
                    {
                        var ws = _ws;
                        if (ws is null || !await TrySendSlowConsumerCloseLockedAsync(ws).ConfigureAwait(false))
                        {
                            DetachAndAbort();
                        }

                        break;
                    }
                }
                catch (OperationCanceledException) when (sessionCt.IsCancellationRequested)
                {
                    break;
                }
                catch (Exception ex) when (ex is WebSocketException or InvalidOperationException or ObjectDisposedException or OperationCanceledException)
                {
                    DetachAndAbort();
                    break;
                }
                finally
                {
                    if (lockAcquired)
                    {
                        _sendLock.Release();
                    }
                }
            }
        }

        private async Task SendRawWithTimeoutAsync(byte[] frameBytes, CancellationToken sessionCt)
        {
            using var sendTimeoutCts = CancellationTokenSource.CreateLinkedTokenSource(sessionCt);
            sendTimeoutCts.CancelAfter(BroadcastSendTimeoutMs);
            await SendRawLockedAsync(frameBytes, sendTimeoutCts.Token).ConfigureAwait(false);
        }

        private async Task<bool> TrySendSlowConsumerCloseLockedAsync(WebSocket ws)
        {
            if (Interlocked.Exchange(ref _slowCloseHandled, 1) != 0)
            {
                return true;
            }

            using var closeCts = new CancellationTokenSource(SlowConsumerCloseTimeoutMs);
            try
            {
                if (ws.State == WebSocketState.Open || ws.State == WebSocketState.CloseReceived)
                {
                    await ws.CloseOutputAsync(
                        WebSocketCloseStatus.PolicyViolation,
                        "Slow consumer",
                        closeCts.Token).ConfigureAwait(false);
                }

                try { _sessionCts?.Cancel(); } catch (ObjectDisposedException) { }
                return true;
            }
            catch (Exception ex) when (ex is WebSocketException or OperationCanceledException or ObjectDisposedException or InvalidOperationException)
            {
                DetachAndAbort();
                return false;
            }
        }

        private async Task CloseSlowConsumerFromSendLoopAsync()
        {
            var ws = _ws;
            if (ws is null)
            {
                return;
            }

            using var lockCts = new CancellationTokenSource(SlowConsumerCloseTimeoutMs);
            var lockAcquired = false;
            var closeSent = false;
            try
            {
                if (await _sendLock.WaitAsync(SlowConsumerCloseTimeoutMs, lockCts.Token).ConfigureAwait(false))
                {
                    lockAcquired = true;
                    closeSent = await TrySendSlowConsumerCloseLockedAsync(ws).ConfigureAwait(false);
                }
            }
            catch (Exception ex) when (ex is OperationCanceledException or ObjectDisposedException)
            {
            }
            finally
            {
                if (lockAcquired)
                {
                    _sendLock.Release();
                }

                if (!closeSent && Volatile.Read(ref _slowCloseHandled) == 0)
                {
                    DetachAndAbort();
                }
            }
        }

        private void DetachAndCloseSlowConsumer()
        {
            _provider.DetachSession(this);
            var ws = _ws;
            if (ws is null)
            {
                return;
            }

            _ = Task.Run(async () =>
            {
                using var lockCts = new CancellationTokenSource(SlowConsumerCloseTimeoutMs);
                var lockAcquired = false;
                var closeSent = false;
                try
                {
                    if (await _sendLock.WaitAsync(SlowConsumerCloseTimeoutMs, lockCts.Token).ConfigureAwait(false))
                    {
                        lockAcquired = true;
                        closeSent = await TrySendSlowConsumerCloseLockedAsync(ws).ConfigureAwait(false);
                    }
                }
                catch (Exception ex) when (ex is OperationCanceledException or ObjectDisposedException)
                {
                }
                finally
                {
                    if (lockAcquired)
                    {
                        _sendLock.Release();
                    }

                    if (!closeSent && Volatile.Read(ref _slowCloseHandled) == 0)
                    {
                        DetachAndAbort();
                    }
                }
            });
        }

        private void DetachAndAbort()
        {
            lock (_queueLock)
            {
                _closed = true;
                _outboundQueue.Clear();
                _nonReplyCount = 0;
                _replyCount = 0;
                _outboundQueueBytes = 0;
                _outboundSignal.Release();
            }

            _provider.DetachSession(this);
            var ws = _ws;
            if (ws is not null)
            {
                try
                {
                    ws.Abort();
                }
                catch (ObjectDisposedException)
                {
                }
                catch (WebSocketException)
                {
                }
                catch (InvalidOperationException)
                {
                }
            }

            try { _sessionCts?.Cancel(); } catch (ObjectDisposedException) { }
        }

        private async Task SendRawLockedAsync(byte[] frameBytes, CancellationToken ct)
        {
            var ws = _ws;
            if (ws is null || ws.State != WebSocketState.Open) return;
            await ws.SendAsync(new ArraySegment<byte>(frameBytes), WebSocketMessageType.Binary, endOfMessage: true, ct)
                .ConfigureAwait(false);
        }

        private async Task ReceiveLoopAsync(WebSocket ws, CancellationToken ct)
        {
            var buffer = new byte[16 * 1024];
            var msg = new MemoryStream();
            try
            {
                while (!ct.IsCancellationRequested && ws.State == WebSocketState.Open)
                {
                    if (msg.Capacity > ReceiveStreamShrinkThresholdBytes)
                    {
                        msg.Dispose();
                        msg = new MemoryStream();
                    }
                    else
                    {
                        msg.SetLength(0);
                    }

                    var fragmentCount = 0;
                    var frameTimeoutMs = 0;
                    System.Diagnostics.Stopwatch? frameTimer = null;
                    WebSocketReceiveResult result;
                    do
                    {
                        if (frameTimer is null)
                        {
                            result = await ws.ReceiveAsync(new ArraySegment<byte>(buffer), ct).ConfigureAwait(false);
                        }
                        else
                        {
                            var remainingMs = frameTimeoutMs - (int)frameTimer.ElapsedMilliseconds;
                            if (remainingMs <= 0)
                            {
                                await CloseWithStatusAsync(ws, WebSocketCloseStatus.PolicyViolation, "Frame timeout")
                                    .ConfigureAwait(false);
                                DetachAndAbort();
                                return;
                            }

                            var recvTask = ws.ReceiveAsync(new ArraySegment<byte>(buffer), ct);
                            if (!recvTask.IsCompleted)
                            {
                                using var delayCts = CancellationTokenSource.CreateLinkedTokenSource(ct);
                                var delayTask = Task.Delay(remainingMs, delayCts.Token);
                                var completed = await Task.WhenAny(recvTask, delayTask).ConfigureAwait(false);
                                if (completed != recvTask)
                                {
                                    _ = recvTask.ContinueWith(
                                        static t => { _ = t.Exception; },
                                        CancellationToken.None,
                                        TaskContinuationOptions.OnlyOnFaulted | TaskContinuationOptions.ExecuteSynchronously,
                                        TaskScheduler.Default);
                                    if (!ct.IsCancellationRequested)
                                    {
                                        await CloseWithStatusAsync(ws, WebSocketCloseStatus.PolicyViolation, "Frame timeout")
                                            .ConfigureAwait(false);
                                    }

                                    DetachAndAbort();
                                    return;
                                }

                                delayCts.Cancel();
                            }

                            result = await recvTask.ConfigureAwait(false);
                        }

                        if (result.MessageType == WebSocketMessageType.Close)
                        {
                            if (ws.State == WebSocketState.CloseReceived)
                            {
                                await CloseWithStatusAsync(ws, WebSocketCloseStatus.NormalClosure, string.Empty)
                                    .ConfigureAwait(false);
                            }

                            return;
                        }

                        if (fragmentCount >= MaxMessageFragments)
                        {
                            if (!await CloseWithStatusAsync(ws, WebSocketCloseStatus.MessageTooBig, "Too many fragments").ConfigureAwait(false))
                            {
                                DetachAndAbort();
                            }
                            return;
                        }

                        fragmentCount++;

                        if (msg.Length + result.Count > ThingWsFrame.MaxFrameBytes)
                        {
                            await CloseProtocolErrorAsync(ws).ConfigureAwait(false);
                            return;
                        }

                        if (result.Count > 0)
                        {
                            msg.Write(buffer, 0, result.Count);
                        }

                        if (!result.EndOfMessage && frameTimer is null)
                        {
                            frameTimeoutMs = _provider.FrameAssemblyTimeoutMs;
                            frameTimer = System.Diagnostics.Stopwatch.StartNew();
                        }
                    }
                    while (!result.EndOfMessage);

                    if (result.MessageType != WebSocketMessageType.Binary)
                    {
                        await CloseProtocolErrorAsync(ws, "Binary frames only").ConfigureAwait(false);
                        return;
                    }

                    ThingWsFrame frame;
                    CommandInvocation invocation;
                    try
                    {
                        ReadOnlySpan<byte> msgSpan = msg.TryGetBuffer(out var seg)
                            ? seg.AsSpan()
                            : msg.ToArray();
                        frame = ThingWsFrame.Decode(msgSpan);
                        if (frame is not CommandInvocationWsFrame invFrame)
                        {
                            await CloseProtocolErrorAsync(ws, "Unexpected client frame tag").ConfigureAwait(false);
                            return;
                        }

                        if (!string.Equals(invFrame.ProviderId, _provider.ProviderId, StringComparison.Ordinal))
                        {
                            await CloseProtocolErrorAsync(ws, "providerId mismatch").ConfigureAwait(false);
                            return;
                        }

                        invocation = (CommandInvocation)CultDocumentMessagePackSerialization.DeserializeUntyped(
                            typeof(CommandInvocation),
                            invFrame.Payload.ToArray(),
                            Ui.ContractRegistry);
                    }
                    catch (Exception ex) when (
                        ex is ThingWsFrameException
                        or MessagePackSerializationException
                        or InvalidDataException
                        or InvalidOperationException
                        or OverflowException
                        or DecoderFallbackException
                        or EndOfStreamException
                        or ThingDomainException
                        or ArgumentException)
                    {
                        await CloseProtocolErrorAsync(ws).ConfigureAwait(false);
                        return;
                    }

                    var cmdResult = await _provider.DispatchCommandAsync(invocation, ct).ConfigureAwait(false);
                    var payload = CultDocumentMessagePackSerialization.SerializeUntyped(
                        cmdResult,
                        typeof(CommandResult),
                        Ui.ContractRegistry);
                    var reply = ThingWsFrame.Encode(new AdmitContractWsFrame(
                        _provider.ProviderId,
                        CommandResult.SchemaName,
                        cmdResult.RecordKey,
                        DateTimeOffset.UtcNow.ToString("O"),
                        payload));
                    EnqueueReply(reply);
                }
            }
            finally
            {
                msg.Dispose();
            }
        }

        private Task CloseProtocolErrorAsync(WebSocket ws, string reason = "Malformed Thing WS frame") =>
            CloseWithStatusAsync(ws, WebSocketCloseStatus.ProtocolError, reason);

        private async Task<bool> CloseWithStatusAsync(WebSocket ws, WebSocketCloseStatus status, string reason)
        {
            using var closeCts = new CancellationTokenSource(BroadcastSendTimeoutMs);
            var lockAcquired = false;
            try
            {
                await _sendLock.WaitAsync(closeCts.Token).ConfigureAwait(false);
                lockAcquired = true;
                if (ws.State == WebSocketState.Open || ws.State == WebSocketState.CloseReceived)
                {
                    await ws.CloseOutputAsync(
                        status,
                        reason,
                        closeCts.Token).ConfigureAwait(false);
                    return true;
                }

                return false;
            }
            catch (Exception ex) when (ex is WebSocketException or OperationCanceledException or ObjectDisposedException or InvalidOperationException)
            {
                return false;
            }
            finally
            {
                if (lockAcquired)
                {
                    _sendLock.Release();
                }
            }
        }
    }
}
