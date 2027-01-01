import crypto from "node:crypto";
import http from "node:http";
import net from "node:net";
import type { Duplex } from "node:stream";
import {
  decodeDocumentPayload,
  documentPayloadBytes,
  documentPayloadFromBytes,
  encodeDocumentPayload,
  type CultCacheSchemaCatalogMember,
} from "@gamecult/cultcache-ts";
import {
  ASSET_CATALOG_SCHEMA_NAME,
  COMMAND_INVOCATION_SCHEMA_NAME,
  COMPOSITION_DOCUMENT_SCHEMA_NAME,
  CommandResult,
  SURFACE_DOCUMENT_SCHEMA_NAME,
  WIDGET_MANIFEST_SCHEMA_NAME,
  assetCatalogDocument,
  commandInvocationDocument,
  commandResultDocument,
  compositionDocumentDocument,
  surfaceDocumentDocument,
  widgetManifestCodec,
  widgetManifestDocument,
  type AssetCatalog,
  type CommandInvocation,
  type CompositionDocument,
  type SurfaceDocument,
  type WidgetManifest,
} from "../gen/index";
import { assetCatalogKey, compositionKey, providerOfSurfaceKey, resultKey, surfaceKey } from "../keys";
import { encodeStateValues, encodeWsFrame, decodeWsFrame, MAX_WS_FRAME_BYTES } from "../ws";
import { fieldTypeToCatalogMember, type FieldType, type TypedStateRef } from "./state";

const WS_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const MAX_WRITE_BUFFER_BYTES = 16 * 1024 * 1024;
const MAX_QUEUED_FRAMES = 256;
const MAX_CONTINUATION_FRAGMENTS = 1024;
const DEFAULT_PING_INTERVAL_MS = 30_000;
const DEFAULT_PONG_TIMEOUT_MS = 60_000;
const DEFAULT_FRAME_TIMEOUT_MS = 15_000;
const DEFAULT_HANDSHAKE_TIMEOUT_MS = 5_000;
const MAX_MEMBER_SLOT = 4096;
const MAX_IN_FLIGHT_PER_CLIENT = 16;
const SMALL_CHUNK_COALESCE_LIMIT = 64;
const RESERVED_REMOVE_STATE_SCHEMAS = new Set<string>([
  WIDGET_MANIFEST_SCHEMA_NAME,
  SURFACE_DOCUMENT_SCHEMA_NAME,
  COMPOSITION_DOCUMENT_SCHEMA_NAME,
  ASSET_CATALOG_SCHEMA_NAME,
  COMMAND_INVOCATION_SCHEMA_NAME,
  CommandResult.SCHEMA_NAME,
]);

export interface ServeWidgetBind {
  readonly host: string;
  readonly port: number;
}

export interface StateEntry<S extends object = Record<string, unknown>> {
  readonly ref: TypedStateRef<S>;
  readonly initial: S;
}

export interface ServeWidgetOptions {
  readonly providerId: string;
  readonly bind: ServeWidgetBind;
  readonly allowNonLoopback?: boolean;
  readonly maxClients?: number;
  readonly allowedOrigins?: readonly string[];
  readonly path?: string;
  readonly pingIntervalMs?: number;
  readonly pongTimeoutMs?: number;
  readonly frameTimeoutMs?: number;
  readonly handshakeTimeoutMs?: number;
  readonly surface?: SurfaceDocument;
  readonly surfaces?: readonly SurfaceDocument[];
  readonly compositions?: readonly CompositionDocument[];
  readonly assetCatalogs?: readonly AssetCatalog[];
  readonly manifest?: WidgetManifest;
  readonly states?: readonly StateEntry<any>[];
  readonly onCommand?: (invocation: CommandInvocation) => CommandResult | Promise<CommandResult>;
  readonly poll?: {
    readonly intervalMs: number;
    readonly tick: (emit: <S extends object>(ref: TypedStateRef<S>, value: S) => boolean) => void | Promise<void>;
  };
  readonly onPollError?: (error: unknown) => void;
}

export interface ServedWidget {
  readonly url: string;
  readonly port: number;
  emit<S extends object>(ref: TypedStateRef<S>, value: S): boolean;
  removeState(schema: string, recordKey: string): boolean;
  updateSurface(surface: SurfaceDocument): void;
  close(): Promise<void>;
}

interface StateRegistration {
  readonly schema: string;
  readonly key: string;
  readonly members: readonly CultCacheSchemaCatalogMember[];
  readonly encode: (value: object) => Uint8Array;
  payload: Uint8Array;
  frame: Uint8Array;
}

interface StateSchemaEntry {
  readonly members: readonly CultCacheSchemaCatalogMember[];
  readonly frame: Uint8Array;
}

function bytesEqual(a: Uint8Array, b: Uint8Array): boolean {
  if (a.byteLength !== b.byteLength) return false;
  for (let i = 0; i < a.byteLength; i++) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

function validateFieldValue(fieldPath: string, value: unknown, fieldType: FieldType): void {
  if (typeof fieldType === "string") {
    switch (fieldType) {
      case "f64":
        if (typeof value !== "number" || !Number.isFinite(value)) {
          throw new TypeError(`Field '${fieldPath}' expected a finite f64 number.`);
        }
        return;
      case "i64":
        if (
          !(
            (typeof value === "number" && Number.isSafeInteger(value)) ||
            (typeof value === "bigint" && value >= -0x8000000000000000n && value <= 0x7fffffffffffffffn)
          )
        ) {
          throw new TypeError(`Field '${fieldPath}' expected a safe integer or signed 64-bit bigint for i64.`);
        }
        return;
      case "bool":
        if (typeof value !== "boolean") {
          throw new TypeError(`Field '${fieldPath}' expected a boolean.`);
        }
        return;
      case "string":
        if (typeof value !== "string") {
          throw new TypeError(`Field '${fieldPath}' expected a string.`);
        }
        return;
      case "bytes":
        if (!(value instanceof Uint8Array)) {
          throw new TypeError(`Field '${fieldPath}' expected a Uint8Array for bytes.`);
        }
        return;
      case "object": {
        if (value === null || typeof value !== "object" || Array.isArray(value)) {
          throw new TypeError(`Field '${fieldPath}' expected a non-null plain object.`);
        }
        const proto = Object.getPrototypeOf(value);
        if (proto !== Object.prototype && proto !== null) {
          throw new TypeError(`Field '${fieldPath}' expected a plain object.`);
        }
        return;
      }
    }
  }
  if (fieldType && typeof fieldType === "object" && "list" in fieldType) {
    if (!Array.isArray(value)) {
      throw new TypeError(`Field '${fieldPath}' expected an array.`);
    }
    for (let i = 0; i < value.length; i++) {
      validateFieldValue(`${fieldPath}[${i}]`, value[i], fieldType.list);
    }
    return;
  }
  throw new TypeError(`Field '${fieldPath}' has invalid FieldType descriptor.`);
}

function validateAndEncodeRecord(
  schema: string,
  value: object,
  slotEntries: readonly (readonly [number, string, FieldType?])[],
  slotCount: number,
): Uint8Array {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    throw new Error(`State record for '${schema}' must be a non-null plain object.`);
  }
  const record = value as Record<string, unknown>;
  const declared = new Set(slotEntries.map(([, name]) => name));

  for (const key of Object.keys(record)) {
    if (!declared.has(key)) {
      throw new Error(`Unknown field '${key}' for state schema '${schema}'.`);
    }
  }
  for (const [, name, fieldType] of slotEntries) {
    if (!Object.prototype.hasOwnProperty.call(record, name)) {
      throw new Error(`Missing required field '${name}' for state schema '${schema}'.`);
    }
    if (fieldType !== undefined) {
      validateFieldValue(`${schema}.${name}`, record[name], fieldType);
    }
  }

  const slots = new Array<unknown>(slotCount).fill(null);
  for (const [slot, name] of slotEntries) {
    slots[slot] = record[name];
  }
  return encodeStateValues(slots);
}

function buildStateSchema<S extends object>(
  ref: TypedStateRef<S>,
): { members: readonly CultCacheSchemaCatalogMember[]; encode: (value: object) => Uint8Array } {
  if (ref.fields && ref.members) {
    throw new Error(`State schema '${ref.schema}' cannot declare both 'fields' and 'members'.`);
  }

  if (ref.codec) {
    const codec = ref.codec;
    return {
      members: ref.members ?? codec.members,
      encode: (value) => {
        const def = {
          type: ref.schema,
          schemaName: ref.schema,
          schemaVersion: ref.schema,
          schema: { parse: (v: unknown) => v as S },
          codec,
        };
        return documentPayloadBytes(encodeDocumentPayload(def, value));
      },
    };
  }

  if (ref.fields) {
    const entries = Object.entries(ref.fields) as [string, FieldType][];
    if (entries.length === 0) {
      throw new Error(`State schema '${ref.schema}' has empty 'fields' map.`);
    }
    const slotEntries: readonly (readonly [number, string, FieldType])[] = entries.map(
      ([name, ft], slot) => [slot, name, ft] as const,
    );
    const members: readonly CultCacheSchemaCatalogMember[] = entries.map(([name, ft], slot) =>
      fieldTypeToCatalogMember(slot, name, ft),
    );

    return {
      members,
      encode: (value) => validateAndEncodeRecord(ref.schema, value, slotEntries, entries.length),
    };
  }

  if (ref.members && ref.members.length > 0) {
    const seenSlots = new Set<number>();
    const seenNames = new Set<string>();
    let maxSlot = -1;
    const slotEntries: [number, string][] = [];

    for (const m of ref.members) {
      if (!Number.isInteger(m.slot) || m.slot < 0 || m.slot > MAX_MEMBER_SLOT) {
        throw new Error(
          `State schema '${ref.schema}' member '${m.memberName}' slot ${String(m.slot)} exceeds valid range 0..=${MAX_MEMBER_SLOT}.`,
        );
      }
      if (!m.memberName || m.memberName.trim().length === 0) {
        throw new Error(`State schema '${ref.schema}' slot ${m.slot} has an empty memberName.`);
      }
      if (seenSlots.has(m.slot)) {
        throw new Error(`State schema '${ref.schema}' declares duplicate slot ${m.slot}.`);
      }
      if (seenNames.has(m.memberName)) {
        throw new Error(`State schema '${ref.schema}' declares duplicate memberName '${m.memberName}'.`);
      }
      seenSlots.add(m.slot);
      seenNames.add(m.memberName);
      if (m.slot > maxSlot) maxSlot = m.slot;
      slotEntries.push([m.slot, m.memberName]);
    }

    const slotCount = maxSlot + 1;
    return {
      members: ref.members,
      encode: (value) => validateAndEncodeRecord(ref.schema, value, slotEntries, slotCount),
    };
  }

  throw new Error(
    `State schema '${ref.schema}' must declare explicit 'fields', 'members', or 'codec' (runtime sample inference is not supported).`,
  );
}

function buildServerWsFrame(opcode: number, payload: Uint8Array): Buffer {
  const len = payload.byteLength;
  let header: Buffer;
  if (len < 126) {
    header = Buffer.allocUnsafe(2);
    header[0] = 0x80 | opcode;
    header[1] = len;
  } else if (len < 65536) {
    header = Buffer.allocUnsafe(4);
    header[0] = 0x80 | opcode;
    header[1] = 126;
    header.writeUInt16BE(len, 2);
  } else {
    header = Buffer.allocUnsafe(10);
    header[0] = 0x80 | opcode;
    header[1] = 127;
    header.writeBigUInt64BE(BigInt(len), 2);
  }
  return Buffer.concat([header, Buffer.from(payload.buffer, payload.byteOffset, payload.byteLength)]);
}

const closingSockets = new WeakSet<Duplex>();
const pendingFramesBySocket = new WeakMap<Duplex, number>();

function closeSocketGracefully(
  socket: Duplex,
  code: number,
  reason: string,
  clients?: Set<Duplex>,
  onTimer?: (timer: ReturnType<typeof setTimeout>) => void,
): void {
  if (closingSockets.has(socket)) return;
  closingSockets.add(socket);
  clients?.delete(socket);
  try {
    if (!socket.destroyed && socket.writable) {
      socket.write(buildCloseFrame(code, reason));
    }
  } catch {
    // ignore write errors while closing socket
  }
  socket.once("finish", () => {
    if (!socket.destroyed) socket.destroy();
  });
  const timer = setTimeout(() => {
    if (!socket.destroyed) socket.destroy();
  }, 250);
  timer.unref();
  onTimer?.(timer);
  try {
    if (!socket.destroyed) socket.end();
  } catch {
    if (!socket.destroyed) socket.destroy();
  }
}

function writeTrackedWsFrame(
  socket: Duplex,
  opcode: number,
  bytes: Uint8Array,
  clients?: Set<Duplex>,
): boolean {
  if (closingSockets.has(socket) || socket.destroyed || !socket.writable) {
    clients?.delete(socket);
    return false;
  }
  const frame = buildServerWsFrame(opcode, bytes);
  const pendingFrames = pendingFramesBySocket.get(socket) ?? 0;
  if (
    frame.byteLength > MAX_WRITE_BUFFER_BYTES ||
    socket.writableLength + frame.byteLength > MAX_WRITE_BUFFER_BYTES ||
    pendingFrames >= MAX_QUEUED_FRAMES
  ) {
    closeSocketGracefully(socket, 1008, "Slow consumer", clients);
    return false;
  }
  let settled = false;
  const releaseFrame = (): void => {
    if (settled) return;
    settled = true;
    const cur = pendingFramesBySocket.get(socket) ?? 0;
    if (cur <= 1) pendingFramesBySocket.delete(socket);
    else pendingFramesBySocket.set(socket, cur - 1);
  };
  pendingFramesBySocket.set(socket, pendingFrames + 1);
  try {
    socket.write(frame, releaseFrame);
    return true;
  } catch {
    releaseFrame();
    clients?.delete(socket);
    closingSockets.add(socket);
    pendingFramesBySocket.delete(socket);
    if (!socket.destroyed) socket.destroy();
    return false;
  }
}

function sendBinaryWs(socket: Duplex, bytes: Uint8Array, clients?: Set<Duplex>): boolean {
  return writeTrackedWsFrame(socket, 0x02, bytes, clients);
}

function rejectHttpUpgrade(socket: Duplex, responseText: string): void {
  if (socket.destroyed) return;
  const timer = setTimeout(() => {
    if (!socket.destroyed) socket.destroy();
  }, 250);
  timer.unref?.();
  socket.once("close", () => clearTimeout(timer));
  try {
    socket.end(responseText);
  } catch {
    clearTimeout(timer);
    if (!socket.destroyed) socket.destroy();
  }
}

function isLoopbackHost(host: string): boolean {
  const normalized = host.startsWith("[") && host.endsWith("]") ? host.slice(1, -1) : host;
  if (normalized.toLowerCase() === "localhost") return true;
  const ipKind = net.isIP(normalized);
  if (ipKind === 4) return normalized === "127.0.0.1" || normalized.startsWith("127.");
  if (ipKind === 6) return normalized === "::1" || normalized.toLowerCase() === "0:0:0:0:0:0:0:1";
  return false;
}

function parseAuthority(
  authority: string,
  defaultPort: number,
): { host: string; port: number } | null {
  if (authority.length === 0 || /[\x00-\x20\x7f@\\,/?#]/.test(authority)) {
    return null;
  }

  let rawHost: string;
  if (authority.startsWith("[")) {
    const closeIdx = authority.indexOf("]");
    if (closeIdx <= 1) return null;
    const after = authority.slice(closeIdx + 1);
    if (after.length > 0) {
      if (!after.startsWith(":")) return null;
      const portStr = after.slice(1);
      if (!/^\d+$/.test(portStr) || Number(portStr) > 65535) return null;
    }
    rawHost = authority.slice(0, closeIdx + 1);
  } else {
    const colonIdx = authority.indexOf(":");
    if (colonIdx >= 0) {
      if (colonIdx === 0 || authority.indexOf(":", colonIdx + 1) >= 0) return null;
      const portStr = authority.slice(colonIdx + 1);
      if (!/^\d+$/.test(portStr) || Number(portStr) > 65535) return null;
      rawHost = authority.slice(0, colonIdx);
    } else {
      rawHost = authority;
    }
  }
  if (rawHost.length === 0) return null;

  let parsed: URL;
  try {
    parsed = new URL(`http://${authority}`);
  } catch {
    return null;
  }
  if (parsed.username !== "" || parsed.password !== "") return null;
  const hostLower = parsed.hostname.toLowerCase();
  if (rawHost.toLowerCase() !== hostLower) return null;
  if (hostLower.startsWith("[::ffff:")) return null;

  const port = parsed.port === "" ? defaultPort : Number(parsed.port);
  return { host: hostLower, port };
}

function hasExplicitPort(authority: string): boolean {
  if (authority.startsWith("[")) {
    const closeIdx = authority.indexOf("]");
    return closeIdx >= 0 && authority.slice(closeIdx + 1).startsWith(":");
  }
  return authority.includes(":");
}

function parseOriginAuthority(
  origin: string,
): { scheme: "http" | "https"; host: string; port: number } | null {
  if (origin.length === 0 || origin.toLowerCase() === "null") return null;
  if (/[\x00-\x20\x7f@\\,?#]/.test(origin)) return null;

  const lower = origin.toLowerCase();
  const isHttp = lower.startsWith("http://");
  const isHttps = lower.startsWith("https://");
  if (!isHttp && !isHttps) return null;

  const rest = origin.slice(isHttp ? 7 : 8);
  const auth = parseAuthority(rest, isHttp ? 80 : 443);
  if (auth === null) return null;
  return { scheme: isHttp ? "http" : "https", host: auth.host, port: auth.port };
}

function isBoundHost(
  reqHost: string,
  reqPort: number,
  boundHost: string,
  boundPort: number,
): boolean {
  if (reqPort !== boundPort) return false;
  const boundNorm = parseAuthority(
    boundHost.includes(":") && !boundHost.startsWith("[") ? `[${boundHost}]` : boundHost,
    boundPort,
  )?.host;
  const isUnspecified = boundHost === "0.0.0.0" || boundHost === "::" || boundHost === "[::]";
  if (isLoopbackHost(boundHost) || isUnspecified) {
    return (
      reqHost === "localhost" ||
      reqHost === "127.0.0.1" ||
      reqHost === "[::1]" ||
      (boundNorm !== undefined && reqHost === boundNorm)
    );
  }
  return boundNorm !== undefined && reqHost === boundNorm;
}

function matchesAllowedOriginHost(
  reqHost: string,
  reqPort: number,
  explicitPort: boolean,
  allowedOrigin: string,
): boolean {
  const auth = parseOriginAuthority(allowedOrigin);
  if (auth === null) return false;
  return (
    auth.host === reqHost &&
    (reqPort === auth.port || (auth.scheme === "https" && auth.port === 443 && !explicitPort))
  );
}

function isAllowedOrigin(
  origin: string | undefined,
  hostHeader: string | undefined,
  boundHost: string,
  boundPort: number,
  allowedOrigins?: readonly string[],
): boolean {
  if (typeof hostHeader !== "string") return false;
  const hostTrimmed = hostHeader.trim();
  const reqAuth = parseAuthority(hostTrimmed, 80);
  if (reqAuth === null) return false;

  const explicitPort = hasExplicitPort(hostTrimmed);
  const boundOk = isBoundHost(reqAuth.host, reqAuth.port, boundHost, boundPort);

  if (origin === undefined) {
    if (boundOk) return true;
    return (
      allowedOrigins !== undefined &&
      allowedOrigins.some((allowed) =>
        matchesAllowedOriginHost(reqAuth.host, reqAuth.port, explicitPort, allowed),
      )
    );
  }

  const originAuth = parseOriginAuthority(origin);
  if (originAuth === null) return false;

  if (allowedOrigins !== undefined) {
    for (const allowed of allowedOrigins) {
      const aAuth = parseOriginAuthority(allowed);
      if (
        aAuth !== null &&
        aAuth.scheme === originAuth.scheme &&
        aAuth.host === originAuth.host &&
        aAuth.port === originAuth.port &&
        (boundOk || matchesAllowedOriginHost(reqAuth.host, reqAuth.port, explicitPort, allowed))
      ) {
        return true;
      }
    }
  }

  return (
    boundOk &&
    originAuth.scheme === "http" &&
    originAuth.host === reqAuth.host &&
    originAuth.port === reqAuth.port
  );
}

function isValidWebSocketKey(wsKey: unknown): wsKey is string {
  if (typeof wsKey !== "string") return false;
  const trimmed = wsKey.trim();
  if (!/^[A-Za-z0-9+/]{22}==$/.test(trimmed)) return false;
  const decoded = Buffer.from(trimmed, "base64");
  return decoded.byteLength === 16 && decoded.toString("base64") === trimmed;
}

function buildCloseFrame(code: number, reason = ""): Buffer {
  const reasonBytes = Buffer.from(reason, "utf8").subarray(0, 123);
  const payload = Buffer.allocUnsafe(2 + reasonBytes.length);
  payload.writeUInt16BE(code, 0);
  reasonBytes.copy(payload, 2);
  return buildServerWsFrame(0x08, payload);
}

function validateWidgetManifest(providerId: string, manifest: WidgetManifest): void {
  if (manifest.manifestVersion !== 1) {
    throw new Error(`Unsupported widget manifest version ${manifest.manifestVersion}, expected 1.`);
  }
  if (!manifest.providerId || manifest.providerId.trim().length === 0 || manifest.providerId !== providerId) {
    throw new Error(
      `Widget manifest providerId '${manifest.providerId}' does not match provider '${providerId}'.`,
    );
  }
  if (!manifest.displayName || manifest.displayName.trim().length === 0) {
    throw new Error("Widget manifest displayName must be non-empty and non-whitespace.");
  }

  const seenIds = new Set<string>();
  const seenSurfaceKeys = new Set<string>();
  for (let i = 0; i < manifest.widgets.length; i++) {
    const widget = manifest.widgets[i];
    if (!widget.id || widget.id.trim().length === 0) {
      throw new Error(`Widget[${i}] id must be non-empty and non-whitespace.`);
    }
    if (seenIds.has(widget.id)) {
      throw new Error(`Duplicate widget id '${widget.id}'.`);
    }
    seenIds.add(widget.id);

    if (!widget.title || widget.title.trim().length === 0) {
      throw new Error(`Widget[${i}] ('${widget.id}') title must be non-empty and non-whitespace.`);
    }
    if (!widget.surfaceKey || widget.surfaceKey.trim().length === 0) {
      throw new Error(`Widget[${i}] ('${widget.id}') surfaceKey must be non-empty and non-whitespace.`);
    }
    if (seenSurfaceKeys.has(widget.surfaceKey)) {
      throw new Error(`Duplicate widget surfaceKey '${widget.surfaceKey}'.`);
    }
    seenSurfaceKeys.add(widget.surfaceKey);

    if (providerOfSurfaceKey(widget.surfaceKey) !== providerId) {
      throw new Error(
        `Widget '${widget.id}' surfaceKey '${widget.surfaceKey}' is not owned by provider '${providerId}'.`,
      );
    }
    if (
      !widget.span ||
      !Number.isInteger(widget.span.cols) ||
      !Number.isInteger(widget.span.rows) ||
      widget.span.cols < 1 ||
      widget.span.cols > 6 ||
      widget.span.rows < 1 ||
      widget.span.rows > 6
    ) {
      throw new Error(`Widget '${widget.id}' invalid span ${widget.span?.cols}x${widget.span?.rows}.`);
    }
  }

  const seenModalKeys = new Set<string>();
  for (let i = 0; i < manifest.allowedModalKeys.length; i++) {
    const key = manifest.allowedModalKeys[i];
    if (!key || key.trim().length === 0) {
      throw new Error(`allowedModalKeys[${i}] must be non-empty and non-whitespace.`);
    }
    if (seenModalKeys.has(key)) {
      throw new Error(`Duplicate allowed modal key '${key}'.`);
    }
    seenModalKeys.add(key);
    if (seenSurfaceKeys.has(key)) {
      throw new Error(`Surface key '${key}' cannot appear in both widgets and allowedModalKeys.`);
    }
    if (providerOfSurfaceKey(key) !== providerId) {
      throw new Error(`Allowed modal key '${key}' is not owned by provider '${providerId}'.`);
    }
  }
}

/**
 * Starts a Thing 3 WebSocket widget server using pure Node built-ins (`node:http` + `node:crypto`).
 * Sends `0x01` + `0x02` + `0x03` once on connect, byte-diffs `0x03` on `emit`, and routes `0x10` commands.
 */
export async function serveWidget(options: ServeWidgetOptions): Promise<ServedWidget> {
  if (!options.providerId || options.providerId.trim().length === 0) {
    throw new Error("providerId must be non-empty.");
  }
  if (!options.bind || !options.bind.host || options.bind.host.trim().length === 0) {
    throw new Error("bind.host must be explicitly provided.");
  }
  if (!options.allowNonLoopback && !isLoopbackHost(options.bind.host)) {
    throw new Error(
      `serveWidget refuses non-loopback host '${options.bind.host}' without allowNonLoopback: true.`,
    );
  }
  if (!Number.isInteger(options.bind.port) || options.bind.port < 0 || options.bind.port > 65535) {
    throw new Error("bind.port must be an integer in 0..=65535.");
  }
  const maxClients = options.maxClients ?? 64;
  if (!Number.isInteger(maxClients) || maxClients < 1) {
    throw new Error("maxClients must be a positive integer.");
  }
  const pingIntervalMs = options.pingIntervalMs ?? DEFAULT_PING_INTERVAL_MS;
  if (!Number.isFinite(pingIntervalMs) || pingIntervalMs <= 0) {
    throw new Error("pingIntervalMs must be a positive finite number.");
  }
  const pongTimeoutMs = options.pongTimeoutMs ?? DEFAULT_PONG_TIMEOUT_MS;
  if (!Number.isFinite(pongTimeoutMs) || pongTimeoutMs <= 0) {
    throw new Error("pongTimeoutMs must be a positive finite number.");
  }
  const frameTimeoutMs = options.frameTimeoutMs ?? DEFAULT_FRAME_TIMEOUT_MS;
  if (!Number.isFinite(frameTimeoutMs) || frameTimeoutMs <= 0) {
    throw new Error("frameTimeoutMs must be a positive finite number.");
  }
  const handshakeTimeoutMs = options.handshakeTimeoutMs ?? DEFAULT_HANDSHAKE_TIMEOUT_MS;
  if (!Number.isInteger(handshakeTimeoutMs) || handshakeTimeoutMs <= 0) {
    throw new Error("handshakeTimeoutMs must be a positive finite integer.");
  }

  const wsPath = options.path ?? "/ws";
  if (
    wsPath.length === 0 ||
    !wsPath.startsWith("/") ||
    wsPath.startsWith("//") ||
    wsPath.includes("?") ||
    wsPath.includes("#") ||
    /\s/.test(wsPath)
  ) {
    throw new Error(`path '${wsPath}' must start with '/' without '//', '?', '#', or whitespace.`);
  }
  const surfaces: SurfaceDocument[] = [
    ...(options.surface ? [options.surface] : []),
    ...(options.surfaces ?? []),
  ];
  const publishedSurfaceKeys = new Set<string>();
  for (const s of surfaces) {
    if (s.providerId !== options.providerId) {
      throw new Error(`Surface providerId '${s.providerId}' does not match '${options.providerId}'.`);
    }
    publishedSurfaceKeys.add(surfaceKey(s.providerId, s.label));
  }

  const startupStamp = new Date().toISOString();
  const surfaceFrames = new Map<string, Uint8Array>();
  const otherContractFrames: Uint8Array[] = [];
  for (const s of surfaces) {
    const key = surfaceKey(s.providerId, s.label);
    surfaceFrames.set(
      key,
      encodeWsFrame({
        kind: "AdmitContract",
        providerId: options.providerId,
        schemaName: SURFACE_DOCUMENT_SCHEMA_NAME,
        recordKey: key,
        storedAt: startupStamp,
        payload: documentPayloadBytes(encodeDocumentPayload(surfaceDocumentDocument, s)),
      }),
    );
  }
  for (const c of options.compositions ?? []) {
    if (c.publisher !== options.providerId) {
      throw new Error(`Composition publisher '${c.publisher}' does not match '${options.providerId}'.`);
    }
    otherContractFrames.push(
      encodeWsFrame({
        kind: "AdmitContract",
        providerId: options.providerId,
        schemaName: COMPOSITION_DOCUMENT_SCHEMA_NAME,
        recordKey: compositionKey(c.publisher, c.name, c.version),
        storedAt: startupStamp,
        payload: documentPayloadBytes(encodeDocumentPayload(compositionDocumentDocument, c)),
      }),
    );
  }
  for (const cat of options.assetCatalogs ?? []) {
    if (cat.providerId !== options.providerId) {
      throw new Error(`AssetCatalog providerId '${cat.providerId}' does not match '${options.providerId}'.`);
    }
    otherContractFrames.push(
      encodeWsFrame({
        kind: "AdmitContract",
        providerId: options.providerId,
        schemaName: ASSET_CATALOG_SCHEMA_NAME,
        recordKey: assetCatalogKey(cat.providerId, cat.catalogId),
        storedAt: startupStamp,
        payload: documentPayloadBytes(encodeDocumentPayload(assetCatalogDocument, cat)),
      }),
    );
  }

  if (options.manifest) {
    validateWidgetManifest(options.providerId, options.manifest);
    for (const widget of options.manifest.widgets) {
      if (!publishedSurfaceKeys.has(widget.surfaceKey)) {
        throw new Error(
          `Widget '${widget.id}' references unpublished surfaceKey '${widget.surfaceKey}'.`,
        );
      }
    }
  }

  const encodedManifestFrames = options.manifest
    ? {
        catalog: encodeWsFrame({
          kind: "SchemaCatalog",
          schemaName: WIDGET_MANIFEST_SCHEMA_NAME,
          members: widgetManifestCodec.members,
        }),
        state: encodeWsFrame({
          kind: "AdmitState",
          providerId: options.providerId,
          schemaName: WIDGET_MANIFEST_SCHEMA_NAME,
          recordKey: "thing:widgets",
          payload: documentPayloadBytes(encodeDocumentPayload(widgetManifestDocument, options.manifest)),
        }),
      }
    : null;

  let primarySurfaceFrame =
    surfaces.length > 0
      ? encodeWsFrame({
          kind: "MountSurface",
          providerId: options.providerId,
          surfaceKey: surfaceKey(surfaces[0].providerId, surfaces[0].label),
        })
      : null;

  const stateSchemas = new Map<string, StateSchemaEntry>();
  const states = new Map<string, StateRegistration>();

  const ensureStateEntry = <S extends object>(ref: TypedStateRef<S>, value: S): StateRegistration => {
    if (ref.schema === WIDGET_MANIFEST_SCHEMA_NAME) {
      throw new Error(
        `cannot publish ${WIDGET_MANIFEST_SCHEMA_NAME} via states/emit; pass it in ServeWidgetOptions.manifest`,
      );
    }
    if (ref.provider !== null && ref.provider !== options.providerId) {
      throw new Error(`StateRef provider '${ref.provider}' does not match '${options.providerId}'.`);
    }
    const compositeKey = `${ref.schema}\0${ref.key}`;
    let reg = states.get(compositeKey);
    if (!reg) {
      const built = buildStateSchema(ref);
      const payload = built.encode(value);
      const frame = encodeWsFrame({
        kind: "AdmitState",
        providerId: options.providerId,
        schemaName: ref.schema,
        recordKey: ref.key,
        payload,
      });
      if (!stateSchemas.has(ref.schema)) {
        const catFrame = encodeWsFrame({
          kind: "SchemaCatalog",
          schemaName: ref.schema,
          members: built.members,
        });
        stateSchemas.set(ref.schema, { members: built.members, frame: catFrame });
      }
      reg = {
        schema: ref.schema,
        key: ref.key,
        members: built.members,
        encode: built.encode,
        payload,
        frame,
      };
      states.set(compositeKey, reg);
    }
    return reg;
  };

  for (const entry of options.states ?? []) {
    ensureStateEntry(entry.ref, entry.initial);
  }

  const clients = new Set<Duplex>();
  const clientCleanups = new Set<() => void>();
  let actualPort = options.bind.port;

  const dispatchInvocation = async (
    socket: Duplex,
    invocation: CommandInvocation,
    isClosed: () => boolean,
  ): Promise<void> => {
    if (isClosed()) return;
    const ownsSurface =
      providerOfSurfaceKey(invocation.surfaceKey) === options.providerId &&
      publishedSurfaceKeys.has(invocation.surfaceKey);
    let result: CommandResult;
    if (!ownsSurface) {
      result = CommandResult.denied(invocation, 1, "surface not owned by provider", null);
    } else if (!options.onCommand) {
      result = CommandResult.denied(invocation, 1, "No command handler registered.", null);
    } else {
      try {
        result = await options.onCommand(invocation);
      } catch (err) {
        result = CommandResult.failed(invocation, 1, err instanceof Error ? err.message : String(err));
      }
    }
    if (isClosed()) return;
    const resultBytes = documentPayloadBytes(encodeDocumentPayload(commandResultDocument, result));
    const frame = encodeWsFrame({
      kind: "AdmitContract",
      providerId: options.providerId,
      schemaName: CommandResult.SCHEMA_NAME,
      recordKey: resultKey(result.invocationId, result.seq),
      storedAt: new Date().toISOString(),
      payload: resultBytes,
    });
    if (!isClosed()) {
      sendBinaryWs(socket, frame, clients);
    }
  };

  const attachClient = (socket: Duplex, head: Buffer, widgetMode: boolean): void => {
    let destroyTimer: ReturnType<typeof setTimeout> | undefined;
    let pingTimer: ReturnType<typeof setInterval> | undefined;
    let pongTimer: ReturnType<typeof setTimeout> | undefined;
    let frameTimer: ReturnType<typeof setTimeout> | undefined;
    let socketClosed = false;
    let inFlightCommands = 0;
    const isSocketClosed = (): boolean => socketClosed || closingSockets.has(socket);
    const clearFrameTimer = (): void => {
      if (frameTimer !== undefined) {
        clearTimeout(frameTimer);
        frameTimer = undefined;
      }
    };
    const cleanupClient = (): void => {
      clients.delete(socket);
      clientCleanups.delete(cleanupClient);
      pendingFramesBySocket.delete(socket);
      socket.off("data", handleChunk);
      if (pingTimer !== undefined) {
        clearInterval(pingTimer);
        pingTimer = undefined;
      }
      if (pongTimer !== undefined) {
        clearTimeout(pongTimer);
        pongTimer = undefined;
      }
      clearFrameTimer();
      if (destroyTimer !== undefined) {
        clearTimeout(destroyTimer);
        destroyTimer = undefined;
      }
    };
    clientCleanups.add(cleanupClient);

    socket.on("end", () => {
      socketClosed = true;
      cleanupClient();
      if (!socket.destroyed) socket.destroy();
    });
    socket.on("close", () => {
      socketClosed = true;
      cleanupClient();
    });
    socket.on("error", () => {
      socketClosed = true;
      cleanupClient();
    });

    clients.add(socket);
    try {
      if (encodedManifestFrames) {
        if (!sendBinaryWs(socket, encodedManifestFrames.catalog, clients)) {
          cleanupClient();
          return;
        }
      }
      for (const schemaEntry of stateSchemas.values()) {
        if (!sendBinaryWs(socket, schemaEntry.frame, clients)) {
          cleanupClient();
          return;
        }
      }
      for (const contractFrame of surfaceFrames.values()) {
        if (!sendBinaryWs(socket, contractFrame, clients)) {
          cleanupClient();
          return;
        }
      }
      for (const contractFrame of otherContractFrames) {
        if (!sendBinaryWs(socket, contractFrame, clients)) {
          cleanupClient();
          return;
        }
      }
      if (encodedManifestFrames) {
        if (!sendBinaryWs(socket, encodedManifestFrames.state, clients)) {
          cleanupClient();
          return;
        }
      }
      for (const reg of states.values()) {
        if (!sendBinaryWs(socket, reg.frame, clients)) {
          cleanupClient();
          return;
        }
      }
      if (!widgetMode && primarySurfaceFrame !== null) {
        if (!sendBinaryWs(socket, primarySurfaceFrame, clients)) {
          cleanupClient();
          return;
        }
      }
    } catch (err) {
      socketClosed = true;
      cleanupClient();
      if (!socket.destroyed) socket.destroy();
      throw err;
    }

    let pending: Buffer[] = head.length > 0 ? [Buffer.from(head)] : [];
    let headOffset = 0;
    let pendingLen = head.length;
    let fragOpcode: number | null = null;
    let fragChunks: Buffer[] = [];
    let fragBytes = 0;

    const failSocket = (code: number, reason: string): void => {
      if (isSocketClosed()) return;
      socketClosed = true;
      cleanupClient();
      closeSocketGracefully(socket, code, reason, clients, (timer) => {
        destroyTimer = timer;
      });
    };

    const peekByte = (idx: number): number => {
      let pos = headOffset + idx;
      for (let i = 0; i < pending.length; i++) {
        const chunk = pending[i];
        if (pos < chunk.length) return chunk[pos];
        pos -= chunk.length;
      }
      throw new Error("peekByte out of bounds");
    };

    const peekUInt16BE = (idx: number): number => (peekByte(idx) << 8) | peekByte(idx + 1);

    const peekUInt64BE = (idx: number): bigint => {
      let acc = 0n;
      for (let i = 0; i < 8; i++) {
        acc = (acc << 8n) | BigInt(peekByte(idx + i));
      }
      return acc;
    };

    const consumeBytes = (n: number): Buffer => {
      if (n === 0) return Buffer.alloc(0);
      const first = pending[0];
      if (headOffset + n <= first.length) {
        const slice = first.subarray(headOffset, headOffset + n);
        headOffset += n;
        pendingLen -= n;
        if (headOffset === first.length) {
          pending.shift();
          headOffset = 0;
        }
        return slice;
      }
      const out = Buffer.allocUnsafe(n);
      let written = 0;
      while (written < n) {
        const chunk = pending[0];
        const avail = chunk.length - headOffset;
        const take = Math.min(avail, n - written);
        chunk.copy(out, written, headOffset, headOffset + take);
        written += take;
        headOffset += take;
        if (headOffset === chunk.length) {
          pending.shift();
          headOffset = 0;
        }
      }
      pendingLen -= n;
      return out;
    };

    const handleChunk = (chunk: Buffer): void => {
      if (isSocketClosed()) return;
      if (chunk.length > 0) {
        pending.push(chunk);
        pendingLen += chunk.length;
        if (pending.length >= SMALL_CHUNK_COALESCE_LIMIT) {
          if (headOffset > 0) {
            pending[0] = pending[0].subarray(headOffset);
            headOffset = 0;
          }
          pending = [Buffer.concat(pending, pendingLen)];
        }
      }

      while (!isSocketClosed() && pendingLen >= 2) {
        const b0 = peekByte(0);
        const b1 = peekByte(1);
        const fin = (b0 & 0x80) !== 0;
        const rsv = b0 & 0x70;
        const opcode = b0 & 0x0f;
        const masked = (b1 & 0x80) !== 0;
        let len = b1 & 0x7f;
        let offset = 2;

        if (rsv !== 0) {
          failSocket(1002, "RFC 6455 violation: non-zero RSV bits");
          return;
        }
        if (!masked) {
          failSocket(1002, "RFC 6455 violation: client frame must be masked");
          return;
        }
        const isControl = (opcode & 0x08) !== 0;
        if (isControl && (!fin || len > 125)) {
          failSocket(1002, "RFC 6455 violation: invalid control frame");
          return;
        }
        if (len === 126) {
          if (pendingLen < 4) break;
          len = peekUInt16BE(2);
          offset = 4;
        } else if (len === 127) {
          if (pendingLen < 10) break;
          const bigLen = peekUInt64BE(2);
          if (bigLen > BigInt(MAX_WS_FRAME_BYTES)) {
            failSocket(1009, "WS frame too large");
            return;
          }
          len = Number(bigLen);
          offset = 10;
        }

        if (len > MAX_WS_FRAME_BYTES) {
          failSocket(1009, "WS frame too large");
          return;
        }
        if (pendingLen < offset + 4 + len) {
          break;
        }

        consumeBytes(offset);
        const mask = consumeBytes(4);
        const payload = Buffer.from(consumeBytes(len));
        for (let i = 0; i < payload.length; i++) {
          payload[i] ^= mask[i & 3];
        }

        if (isControl) {
          if (opcode === 0x08) {
            socketClosed = true;
            closingSockets.add(socket);
            cleanupClient();
            if (!socket.destroyed && socket.writable) {
              socket.write(buildServerWsFrame(0x08, new Uint8Array(0)));
            }
            socket.once("finish", () => {
              if (!socket.destroyed) socket.destroy();
            });
            destroyTimer = setTimeout(() => {
              if (!socket.destroyed) socket.destroy();
            }, 250);
            destroyTimer.unref();
            socket.end();
            return;
          }
          if (opcode === 0x09) {
            if (!socket.destroyed && socket.writable) {
              if (!writeTrackedWsFrame(socket, 0x0a, payload, clients)) {
                socketClosed = true;
                cleanupClient();
                return;
              }
            }
            continue;
          }
          if (opcode === 0x0a) {
            if (pongTimer !== undefined) {
              clearTimeout(pongTimer);
              pongTimer = undefined;
            }
            continue;
          }
          failSocket(1002, "RFC 6455 violation: unknown control opcode");
          return;
        }

        if (opcode !== 0x00) {
          if (opcode !== 0x01 && opcode !== 0x02) {
            failSocket(1002, "RFC 6455 violation: unknown data opcode");
            return;
          }
          if (fragOpcode !== null) {
            failSocket(1002, "RFC 6455 violation: new data frame during fragmentation");
            return;
          }
          fragOpcode = opcode;
          fragChunks = [payload];
          fragBytes = payload.length;
        } else {
          if (fragOpcode === null) {
            failSocket(1002, "RFC 6455 violation: unexpected continuation frame");
            return;
          }
          if (fragChunks.length >= MAX_CONTINUATION_FRAGMENTS) {
            failSocket(1009, "too many continuation fragments");
            return;
          }
          fragBytes += payload.length;
          if (fragBytes > MAX_WS_FRAME_BYTES) {
            failSocket(1009, "WS message too large");
            return;
          }
          fragChunks.push(payload);
        }

        if (fin && fragOpcode !== null) {
          const full = fragChunks.length === 1 ? fragChunks[0] : Buffer.concat(fragChunks);
          const msgOpcode = fragOpcode;
          fragOpcode = null;
          fragChunks = [];
          fragBytes = 0;
          clearFrameTimer();

          if (msgOpcode !== 0x02) {
            failSocket(1002, "Binary frames only");
            return;
          }
          let frame;
          try {
            frame = decodeWsFrame(new Uint8Array(full.buffer, full.byteOffset, full.byteLength));
          } catch {
            failSocket(1002, "Malformed Thing WS frame");
            return;
          }
          if (frame.kind !== "CommandInvocation") {
            failSocket(1002, "Unexpected client frame tag");
            return;
          }
          if (frame.providerId !== options.providerId) {
            failSocket(1002, "providerId mismatch");
            return;
          }
          let invocation: CommandInvocation;
          try {
            invocation = decodeDocumentPayload(
              commandInvocationDocument,
              documentPayloadFromBytes(frame.payload),
            );
          } catch {
            failSocket(1002, "Invalid CommandInvocation");
            return;
          }
          if (inFlightCommands >= MAX_IN_FLIGHT_PER_CLIENT) {
            failSocket(1008, "Too many in-flight commands");
            return;
          }
          inFlightCommands++;
          void dispatchInvocation(socket, invocation, isSocketClosed)
            .catch(() => {
              if (!isSocketClosed()) {
                failSocket(1011, "Internal provider error");
              }
            })
            .finally(() => {
              inFlightCommands--;
            });
        }
      }

      if (!isSocketClosed()) {
        if (pendingLen > 0 || fragOpcode !== null) {
          if (frameTimer === undefined) {
            frameTimer = setTimeout(() => {
              frameTimer = undefined;
              failSocket(1008, "frame timeout");
            }, frameTimeoutMs);
            frameTimer.unref?.();
          }
        } else {
          clearFrameTimer();
        }
      }
    };

    const emptyPayload = new Uint8Array(0);
    pingTimer = setInterval(() => {
      if (isSocketClosed() || socket.destroyed || !socket.writable) {
        cleanupClient();
        return;
      }
      if (!writeTrackedWsFrame(socket, 0x09, emptyPayload, clients)) {
        socketClosed = true;
        cleanupClient();
        return;
      }
      if (pongTimer === undefined) {
        pongTimer = setTimeout(() => {
          pongTimer = undefined;
          failSocket(1001, "Ping timeout");
        }, pongTimeoutMs);
        pongTimer.unref?.();
      }
    }, pingIntervalMs);
    pingTimer.unref?.();

    socket.on("data", handleChunk);
    if (pendingLen > 0) handleChunk(Buffer.alloc(0));
  };

  const checkingIntervalMs = Math.min(handshakeTimeoutMs, 5_000);
  const server = http.createServer(
    { connectionsCheckingInterval: checkingIntervalMs },
    (req, res) => {
      res.once("finish", () => clearPendingSocket(req.socket));
      if (req.headers.upgrade?.toLowerCase() === "websocket") {
        res.writeHead(400, { "Content-Type": "text/plain; charset=utf-8", Connection: "close" });
        res.end("Missing Connection: Upgrade header");
        return;
      }
      res.writeHead(426, { "Content-Type": "text/plain; charset=utf-8", Connection: "close" });
      res.end("WebSocket upgrade required");
    },
  );

  server.headersTimeout = handshakeTimeoutMs;
  server.requestTimeout = handshakeTimeoutMs * 2;
  server.keepAliveTimeout = checkingIntervalMs;
  const maxPendingHandshakes = Math.max(16, maxClients * 2);
  const pendingSockets = new Map<Duplex, ReturnType<typeof setTimeout>>();

  const clearPendingSocket = (socket: Duplex): void => {
    const timer = pendingSockets.get(socket);
    if (timer !== undefined) {
      clearTimeout(timer);
      pendingSockets.delete(socket);
    }
  };

  server.on("connection", (socket) => {
    if (pendingSockets.size >= maxPendingHandshakes) {
      socket.on("error", () => {});
      rejectHttpUpgrade(
        socket,
        "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
      );
      return;
    }
    const timer = setTimeout(() => {
      pendingSockets.delete(socket);
      if (!socket.destroyed) socket.destroy();
    }, handshakeTimeoutMs);
    timer.unref?.();
    pendingSockets.set(socket, timer);
    socket.once("close", () => clearPendingSocket(socket));
    socket.once("error", () => clearPendingSocket(socket));
  });

  server.on("upgrade", (req, socket, head) => {
    clearPendingSocket(socket);
    const onUpgradeError = (): void => {
      if (!socket.destroyed) socket.destroy();
    };
    socket.on("error", onUpgradeError);

    const reqUrl = req.url ?? "/";
    if (!reqUrl.startsWith("/") || reqUrl.startsWith("//")) {
      rejectHttpUpgrade(socket, "HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
      return;
    }
    let parsedUrl: URL;
    try {
      parsedUrl = new URL(reqUrl, "http://localhost");
    } catch {
      rejectHttpUpgrade(socket, "HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
      return;
    }
    const pathname = parsedUrl.pathname;
    const widgetMode = parsedUrl.searchParams.getAll("mode").at(-1) === "widgets";
    const upgradeHeader = req.headers.upgrade?.toLowerCase();
    const wsKey = req.headers["sec-websocket-key"];
    const connTokens = (typeof req.headers.connection === "string" ? req.headers.connection : "")
      .split(",")
      .map((t) => t.trim().toLowerCase());
    if (pathname !== wsPath) {
      rejectHttpUpgrade(socket, "HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n");
      return;
    }
    if (
      upgradeHeader !== "websocket" ||
      !connTokens.includes("upgrade") ||
      !isValidWebSocketKey(wsKey)
    ) {
      rejectHttpUpgrade(socket, "HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
      return;
    }
    if (req.headers["sec-websocket-version"] !== "13") {
      rejectHttpUpgrade(
        socket,
        "HTTP/1.1 426 Upgrade Required\r\nSec-WebSocket-Version: 13\r\nConnection: close\r\n\r\n",
      );
      return;
    }
    let originCount = 0;
    let hostCount = 0;
    for (let i = 0; i < req.rawHeaders.length; i += 2) {
      const hdr = req.rawHeaders[i].toLowerCase();
      if (hdr === "origin") originCount++;
      else if (hdr === "host") hostCount++;
    }
    const hostHeader = typeof req.headers.host === "string" ? req.headers.host : undefined;
    if (
      originCount > 1 ||
      hostCount !== 1 ||
      !isAllowedOrigin(
        req.headers.origin,
        hostHeader,
        options.bind.host,
        actualPort,
        options.allowedOrigins,
      )
    ) {
      rejectHttpUpgrade(socket, "HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n");
      return;
    }
    if (clients.size >= maxClients) {
      rejectHttpUpgrade(socket, "HTTP/1.1 503 Service Unavailable\r\nConnection: close\r\n\r\n");
      return;
    }

    const accept = crypto.createHash("sha1").update(`${wsKey.trim()}${WS_GUID}`).digest("base64");
    socket.write(
      `HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`,
    );
    socket.off("error", onUpgradeError);
    attachClient(socket, head, widgetMode);
  });

  await new Promise<void>((resolve, reject) => {
    server.once("error", reject);
    server.listen(options.bind.port, options.bind.host, () => {
      server.off("error", reject);
      resolve();
    });
  });

  const addr = server.address();
  actualPort = typeof addr === "object" && addr ? addr.port : options.bind.port;
  const hostForUrl = options.bind.host.includes(":") ? `[${options.bind.host}]` : options.bind.host;
  const url = `ws://${hostForUrl}:${actualPort}${wsPath}`;

  const emit = <S extends object>(ref: TypedStateRef<S>, value: S): boolean => {
    if (ref.schema === WIDGET_MANIFEST_SCHEMA_NAME) {
      throw new Error(
        `cannot publish ${WIDGET_MANIFEST_SCHEMA_NAME} via states/emit; pass it in ServeWidgetOptions.manifest`,
      );
    }
    if (ref.provider !== null && ref.provider !== options.providerId) {
      throw new Error(`StateRef provider '${ref.provider}' does not match '${options.providerId}'.`);
    }
    const compositeKey = `${ref.schema}\0${ref.key}`;
    const existing = states.get(compositeKey);
    if (!existing) {
      const built = buildStateSchema(ref);
      const nextBytes = built.encode(value);
      const frameBytes = encodeWsFrame({
        kind: "AdmitState",
        providerId: options.providerId,
        schemaName: ref.schema,
        recordKey: ref.key,
        payload: nextBytes,
      });
      const isNewSchema = !stateSchemas.has(ref.schema);
      const catBytes = isNewSchema
        ? encodeWsFrame({
            kind: "SchemaCatalog",
            schemaName: ref.schema,
            members: built.members,
          })
        : null;

      if (catBytes !== null) {
        stateSchemas.set(ref.schema, { members: built.members, frame: catBytes });
      }
      states.set(compositeKey, {
        schema: ref.schema,
        key: ref.key,
        members: built.members,
        encode: built.encode,
        payload: nextBytes,
        frame: frameBytes,
      });

      if (catBytes !== null) {
        for (const client of clients) sendBinaryWs(client, catBytes, clients);
      }
      for (const client of clients) sendBinaryWs(client, frameBytes, clients);
      return true;
    }

    const nextBytes = existing.encode(value);
    if (bytesEqual(existing.payload, nextBytes)) {
      return false;
    }
    const frameBytes = encodeWsFrame({
      kind: "AdmitState",
      providerId: options.providerId,
      schemaName: ref.schema,
      recordKey: ref.key,
      payload: nextBytes,
    });
    existing.payload = nextBytes;
    existing.frame = frameBytes;
    for (const client of clients) sendBinaryWs(client, frameBytes, clients);
    return true;
  };

  const removeState = (schema: string, recordKey: string): boolean => {
    if (!schema || schema.trim().length === 0) {
      throw new Error("schema must be non-empty.");
    }
    if (!recordKey || recordKey.trim().length === 0) {
      throw new Error("recordKey must be non-empty.");
    }
    if (RESERVED_REMOVE_STATE_SCHEMAS.has(schema)) {
      throw new Error(
        `cannot remove reserved schema '${schema}' via removeState; configure it via ServeWidgetOptions`,
      );
    }
    const compositeKey = `${schema}\0${recordKey}`;
    if (!states.delete(compositeKey)) {
      return false;
    }
    const frameBytes = encodeWsFrame({
      kind: "RemoveRecord",
      providerId: options.providerId,
      schemaName: schema,
      recordKey,
    });
    for (const client of clients) sendBinaryWs(client, frameBytes, clients);
    return true;
  };

  const updateSurface = (surface: SurfaceDocument): void => {
    if (surface.providerId !== options.providerId) {
      throw new Error(
        `Surface providerId '${surface.providerId}' does not match '${options.providerId}'.`,
      );
    }
    const key = surfaceKey(surface.providerId, surface.label);
    const frameBytes = encodeWsFrame({
      kind: "AdmitContract",
      providerId: options.providerId,
      schemaName: SURFACE_DOCUMENT_SCHEMA_NAME,
      recordKey: key,
      storedAt: new Date().toISOString(),
      payload: documentPayloadBytes(encodeDocumentPayload(surfaceDocumentDocument, surface)),
    });
    surfaceFrames.set(key, frameBytes);
    publishedSurfaceKeys.add(key);
    if (primarySurfaceFrame === null) {
      primarySurfaceFrame = encodeWsFrame({
        kind: "MountSurface",
        providerId: options.providerId,
        surfaceKey: key,
      });
    }
    for (const client of clients) sendBinaryWs(client, frameBytes, clients);
  };

  let pollTimer: NodeJS.Timeout | null = null;
  let polling = false;
  if (options.poll) {
    pollTimer = setInterval(() => {
      if (polling) return;
      polling = true;
      void (async () => {
        try {
          await options.poll!.tick(emit);
        } catch (err) {
          if (options.onPollError) {
            options.onPollError(err);
          } else {
            console.error("[thing-contract] serveWidget poll error:", err);
          }
        } finally {
          polling = false;
        }
      })();
    }, options.poll.intervalMs);
    pollTimer.unref?.();
  }

  let closed = false;
  const close = async (): Promise<void> => {
    if (closed) return;
    closed = true;
    if (pollTimer) clearInterval(pollTimer);
    const activeClients = Array.from(clients);
    for (const client of activeClients) {
      closingSockets.add(client);
      try {
        if (!client.destroyed && client.writable) {
          client.write(buildServerWsFrame(0x08, new Uint8Array(0)));
        }
        client.destroy();
      } catch {
        // ignore close errors
      }
    }
    clients.clear();
    for (const [sock, timer] of Array.from(pendingSockets)) {
      clearTimeout(timer);
      try {
        if (!sock.destroyed) sock.destroy();
      } catch {
        // ignore close errors
      }
    }
    pendingSockets.clear();
    for (const cleanup of Array.from(clientCleanups)) {
      cleanup();
    }
    server.closeAllConnections?.();
    await new Promise<void>((resolve) => server.close(() => resolve()));
  };

  return { url, port: actualPort, emit, removeState, updateSurface, close };
}
