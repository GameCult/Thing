import crypto from "node:crypto";
import http from "node:http";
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
import { assetCatalogKey, compositionKey, resultKey, surfaceKey } from "../keys";
import { encodeStateValues, encodeWsFrame, decodeWsFrame, MAX_WS_FRAME_BYTES } from "../ws";
import type { TypedStateRef } from "./state";

const WS_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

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
  readonly path?: string;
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
}

export interface ServedWidget {
  readonly url: string;
  readonly port: number;
  emit<S extends object>(ref: TypedStateRef<S>, value: S): boolean;
  removeState(schema: string, recordKey: string): void;
  close(): Promise<void>;
}

interface StateRegistration {
  readonly schema: string;
  readonly key: string;
  readonly members: readonly CultCacheSchemaCatalogMember[];
  readonly encode: (value: object) => Uint8Array;
  payload: Uint8Array;
}

function bytesEqual(a: Uint8Array, b: Uint8Array): boolean {
  if (a.byteLength !== b.byteLength) return false;
  for (let i = 0; i < a.byteLength; i++) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

function inferTypeName(value: unknown): string {
  if (typeof value === "string") return "System.String";
  if (typeof value === "boolean") return "System.Boolean";
  if (typeof value === "number") return Number.isInteger(value) ? "System.Int64" : "System.Double";
  if (value instanceof Uint8Array) return "System.Byte[]";
  return "System.Object";
}

function buildStateSchema<S extends object>(
  ref: TypedStateRef<S>,
  sample?: S,
): { members: readonly CultCacheSchemaCatalogMember[]; encode: (value: object) => Uint8Array } {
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

  const fieldOrder = ref.fields
    ? [...ref.fields]
    : ref.members
      ? [...ref.members].sort((a, b) => a.slot - b.slot).map((m) => m.memberName)
      : sample
        ? Object.keys(sample)
        : [];
  if (fieldOrder.length === 0) {
    throw new Error(`State schema '${ref.schema}' has no declared fields or initial sample properties.`);
  }

  const members: readonly CultCacheSchemaCatalogMember[] =
    ref.members ??
    fieldOrder.map((name, slot) => ({
      slot,
      memberName: name,
      typeName: sample ? inferTypeName((sample as Record<string, unknown>)[name]) : "System.Object",
      isReference: false,
      isMany: false,
      targetSchemaName: null,
      isName: false,
      indexAlias: null,
    }));

  return {
    members,
    encode: (value) => {
      const record = value as Record<string, unknown>;
      return encodeStateValues(fieldOrder.map((name) => record[name]));
    },
  };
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

function sendBinaryWs(socket: Duplex, bytes: Uint8Array): void {
  if (socket.destroyed || !socket.writable) return;
  socket.write(buildServerWsFrame(0x02, bytes));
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
  if (!Number.isInteger(options.bind.port) || options.bind.port < 0 || options.bind.port > 65535) {
    throw new Error("bind.port must be an integer in 0..=65535.");
  }

  const wsPath = options.path ?? "/";
  const surfaces: SurfaceDocument[] = [
    ...(options.surface ? [options.surface] : []),
    ...(options.surfaces ?? []),
  ];
  for (const s of surfaces) {
    if (s.providerId !== options.providerId) {
      throw new Error(`Surface providerId '${s.providerId}' does not match '${options.providerId}'.`);
    }
  }

  const encodedContracts: { schemaName: string; recordKey: string; payload: Uint8Array }[] = [];
  for (const s of surfaces) {
    encodedContracts.push({
      schemaName: SURFACE_DOCUMENT_SCHEMA_NAME,
      recordKey: surfaceKey(s.providerId, s.label),
      payload: documentPayloadBytes(encodeDocumentPayload(surfaceDocumentDocument, s)),
    });
  }
  for (const c of options.compositions ?? []) {
    encodedContracts.push({
      schemaName: COMPOSITION_DOCUMENT_SCHEMA_NAME,
      recordKey: compositionKey(c.publisher, c.name, c.version),
      payload: documentPayloadBytes(encodeDocumentPayload(compositionDocumentDocument, c)),
    });
  }
  for (const cat of options.assetCatalogs ?? []) {
    encodedContracts.push({
      schemaName: ASSET_CATALOG_SCHEMA_NAME,
      recordKey: assetCatalogKey(cat.providerId, cat.catalogId),
      payload: documentPayloadBytes(encodeDocumentPayload(assetCatalogDocument, cat)),
    });
  }

  const encodedManifest = options.manifest
    ? documentPayloadBytes(encodeDocumentPayload(widgetManifestDocument, options.manifest))
    : null;

  const stateSchemas = new Map<string, readonly CultCacheSchemaCatalogMember[]>();
  const states = new Map<string, StateRegistration>();

  const ensureStateEntry = <S extends object>(ref: TypedStateRef<S>, value: S): StateRegistration => {
    const compositeKey = `${ref.schema}\0${ref.key}`;
    let reg = states.get(compositeKey);
    if (!reg) {
      const built = buildStateSchema(ref, value);
      stateSchemas.set(ref.schema, built.members);
      reg = {
        schema: ref.schema,
        key: ref.key,
        members: built.members,
        encode: built.encode,
        payload: built.encode(value),
      };
      states.set(compositeKey, reg);
    }
    return reg;
  };

  for (const entry of options.states ?? []) {
    ensureStateEntry(entry.ref, entry.initial);
  }

  const clients = new Set<Duplex>();

  const dispatchInvocation = async (socket: Duplex, payloadBytes: Uint8Array): Promise<void> => {
    const invocation = decodeDocumentPayload(commandInvocationDocument, documentPayloadFromBytes(payloadBytes));
    let result: CommandResult;
    if (!options.onCommand) {
      result = CommandResult.denied(invocation, 1, "No command handler registered.", null);
    } else {
      try {
        result = await options.onCommand(invocation);
      } catch (err) {
        result = CommandResult.failed(invocation, 1, err instanceof Error ? err.message : String(err));
      }
    }
    const resultBytes = documentPayloadBytes(encodeDocumentPayload(commandResultDocument, result));
    const frame = encodeWsFrame({
      kind: "AdmitContract",
      providerId: options.providerId,
      schemaName: CommandResult.SCHEMA_NAME,
      recordKey: resultKey(result.invocationId, result.seq),
      storedAt: new Date().toISOString(),
      payload: resultBytes,
    });
    sendBinaryWs(socket, frame);
  };

  const attachClient = (socket: Duplex, head: Buffer): void => {
    clients.add(socket);
    const now = new Date().toISOString();

    if (encodedManifest) {
      sendBinaryWs(
        socket,
        encodeWsFrame({
          kind: "SchemaCatalog",
          schemaName: WIDGET_MANIFEST_SCHEMA_NAME,
          members: widgetManifestCodec.members,
        }),
      );
    }
    for (const [schemaName, members] of stateSchemas) {
      sendBinaryWs(socket, encodeWsFrame({ kind: "SchemaCatalog", schemaName, members }));
    }
    for (const c of encodedContracts) {
      sendBinaryWs(
        socket,
        encodeWsFrame({
          kind: "AdmitContract",
          providerId: options.providerId,
          schemaName: c.schemaName,
          recordKey: c.recordKey,
          storedAt: now,
          payload: c.payload,
        }),
      );
    }
    if (encodedManifest) {
      sendBinaryWs(
        socket,
        encodeWsFrame({
          kind: "AdmitState",
          providerId: options.providerId,
          schemaName: WIDGET_MANIFEST_SCHEMA_NAME,
          recordKey: "thing:widgets",
          payload: encodedManifest,
        }),
      );
    }
    for (const reg of states.values()) {
      sendBinaryWs(
        socket,
        encodeWsFrame({
          kind: "AdmitState",
          providerId: options.providerId,
          schemaName: reg.schema,
          recordKey: reg.key,
          payload: reg.payload,
        }),
      );
    }

    let buf: Buffer = head.length > 0 ? Buffer.from(head) : Buffer.alloc(0);
    let fragOpcode: number | null = null;
    let fragChunks: Buffer[] = [];
    let fragBytes = 0;

    const handleChunk = (chunk: Buffer): void => {
      if (chunk.length > 0) {
        buf = buf.length === 0 ? chunk : Buffer.concat([buf, chunk]);
      }

      while (buf.length >= 2) {
        const b0 = buf[0];
        const b1 = buf[1];
        const fin = (b0 & 0x80) !== 0;
        const opcode = b0 & 0x0f;
        const masked = (b1 & 0x80) !== 0;
        let len = b1 & 0x7f;
        let offset = 2;

        if (!masked) {
          socket.destroy(new Error("RFC 6455 violation: client frame must be masked"));
          return;
        }
        if (len === 126) {
          if (buf.length < 4) return;
          len = buf.readUInt16BE(2);
          offset = 4;
        } else if (len === 127) {
          if (buf.length < 10) return;
          const bigLen = buf.readBigUInt64BE(2);
          if (bigLen > BigInt(MAX_WS_FRAME_BYTES)) {
            socket.destroy(new Error(`WS frame exceeds ${MAX_WS_FRAME_BYTES} bytes`));
            return;
          }
          len = Number(bigLen);
          offset = 10;
        }

        if (len > MAX_WS_FRAME_BYTES || buf.length < offset + 4 + len) {
          if (len > MAX_WS_FRAME_BYTES) {
            socket.destroy(new Error(`WS frame exceeds ${MAX_WS_FRAME_BYTES} bytes`));
          }
          return;
        }

        const mask = buf.subarray(offset, offset + 4);
        const payload = Buffer.from(buf.subarray(offset + 4, offset + 4 + len));
        for (let i = 0; i < payload.length; i++) {
          payload[i] ^= mask[i & 3];
        }
        buf = buf.subarray(offset + 4 + len);

        if (opcode === 0x08) {
          if (!socket.destroyed && socket.writable) {
            socket.write(buildServerWsFrame(0x08, new Uint8Array(0)));
          }
          socket.end();
          return;
        }
        if (opcode === 0x09) {
          if (!socket.destroyed && socket.writable) {
            socket.write(buildServerWsFrame(0x0a, payload));
          }
          continue;
        }
        if (opcode === 0x0a) continue;

        if (opcode !== 0x00) {
          fragOpcode = opcode;
          fragChunks = [payload];
          fragBytes = payload.length;
        } else {
          if (fragOpcode === null) {
            socket.destroy(new Error("unexpected continuation frame"));
            return;
          }
          fragBytes += payload.length;
          if (fragBytes > MAX_WS_FRAME_BYTES) {
            socket.destroy(new Error(`WS message exceeds ${MAX_WS_FRAME_BYTES} bytes`));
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

          if (msgOpcode === 0x02) {
            const frame = decodeWsFrame(new Uint8Array(full.buffer, full.byteOffset, full.byteLength));
            if (frame.kind === "CommandInvocation") {
              void dispatchInvocation(socket, frame.payload).catch((err) => socket.destroy(err as Error));
            }
          }
        }
      }
    };

    socket.on("data", handleChunk);
    socket.on("close", () => clients.delete(socket));
    socket.on("error", () => clients.delete(socket));
    if (buf.length > 0) handleChunk(Buffer.alloc(0));
  };

  const server = http.createServer((_req, res) => {
    res.writeHead(426, { "Content-Type": "text/plain" });
    res.end("WebSocket upgrade required");
  });

  server.on("upgrade", (req, socket, head) => {
    const reqUrl = req.url ?? "/";
    const upgradeHeader = req.headers.upgrade?.toLowerCase();
    const wsKey = req.headers["sec-websocket-key"];
    if (upgradeHeader !== "websocket" || typeof wsKey !== "string" || !reqUrl.startsWith(wsPath)) {
      socket.write("HTTP/1.1 400 Bad Request\r\n\r\n");
      socket.destroy();
      return;
    }

    const accept = crypto.createHash("sha1").update(`${wsKey}${WS_GUID}`).digest("base64");
    socket.write(
      `HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`,
    );
    attachClient(socket, head);
  });

  await new Promise<void>((resolve, reject) => {
    server.once("error", reject);
    server.listen(options.bind.port, options.bind.host, () => {
      server.off("error", reject);
      resolve();
    });
  });

  const addr = server.address();
  const actualPort = typeof addr === "object" && addr ? addr.port : options.bind.port;
  const hostForUrl = options.bind.host.includes(":") ? `[${options.bind.host}]` : options.bind.host;
  const url = `ws://${hostForUrl}:${actualPort}${wsPath}`;

  const emit = <S extends object>(ref: TypedStateRef<S>, value: S): boolean => {
    if (ref.provider !== null && ref.provider !== options.providerId) {
      throw new Error(`StateRef provider '${ref.provider}' does not match '${options.providerId}'.`);
    }
    const compositeKey = `${ref.schema}\0${ref.key}`;
    const existing = states.get(compositeKey);
    let nextBytes: Uint8Array;
    if (!existing) {
      const reg = ensureStateEntry(ref, value);
      nextBytes = reg.payload;
      const catBytes = encodeWsFrame({
        kind: "SchemaCatalog",
        schemaName: reg.schema,
        members: reg.members,
      });
      for (const client of clients) sendBinaryWs(client, catBytes);
    } else {
      nextBytes = existing.encode(value);
      if (bytesEqual(existing.payload, nextBytes)) {
        return false;
      }
      existing.payload = nextBytes;
    }

    const frameBytes = encodeWsFrame({
      kind: "AdmitState",
      providerId: options.providerId,
      schemaName: ref.schema,
      recordKey: ref.key,
      payload: nextBytes,
    });
    for (const client of clients) sendBinaryWs(client, frameBytes);
    return true;
  };

  const removeState = (schema: string, recordKey: string): void => {
    states.delete(`${schema}\0${recordKey}`);
    const frameBytes = encodeWsFrame({
      kind: "RemoveRecord",
      providerId: options.providerId,
      schemaName: schema,
      recordKey,
    });
    for (const client of clients) sendBinaryWs(client, frameBytes);
  };

  let pollTimer: NodeJS.Timeout | null = null;
  if (options.poll) {
    pollTimer = setInterval(() => {
      void options.poll!.tick(emit);
    }, options.poll.intervalMs);
    pollTimer.unref?.();
  }

  let closed = false;
  const close = async (): Promise<void> => {
    if (closed) return;
    closed = true;
    if (pollTimer) clearInterval(pollTimer);
    for (const client of clients) {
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
    await new Promise<void>((resolve) => server.close(() => resolve()));
  };

  return { url, port: actualPort, emit, removeState, close };
}
