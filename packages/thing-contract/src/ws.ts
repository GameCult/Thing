import type { CultCacheSchemaCatalogMember } from "@gamecult/cultcache-ts";
import { checkPayloadDepth } from "@gamecult/cultcache-ts/document";

export const MAX_WS_FRAME_BYTES = 16 * 1024 * 1024;

export const TAG_SCHEMA_CATALOG = 0x01;
export const TAG_ADMIT_CONTRACT = 0x02;
export const TAG_ADMIT_STATE = 0x03;
export const TAG_REMOVE_RECORD = 0x04;
export const TAG_MOUNT_SURFACE = 0x05;
export const TAG_COMMAND_INVOCATION = 0x10;

export type WsFrame =
  | {
      readonly kind: "SchemaCatalog";
      readonly schemaName: string;
      readonly members: readonly CultCacheSchemaCatalogMember[];
    }
  | {
      readonly kind: "AdmitContract";
      readonly providerId: string;
      readonly schemaName: string;
      readonly recordKey: string;
      readonly storedAt: string;
      readonly payload: Uint8Array;
    }
  | {
      readonly kind: "AdmitState";
      readonly providerId: string;
      readonly schemaName: string;
      readonly recordKey: string;
      readonly payload: Uint8Array;
    }
  | {
      readonly kind: "RemoveRecord";
      readonly providerId: string;
      readonly schemaName: string;
      readonly recordKey: string;
    }
  | {
      readonly kind: "MountSurface";
      readonly providerId: string;
      readonly surfaceKey: string;
    }
  | {
      readonly kind: "CommandInvocation";
      readonly providerId: string;
      readonly payload: Uint8Array;
    };

const utf8Encoder = new TextEncoder();
const utf8Decoder = new TextDecoder("utf-8", { fatal: true });

function assertNoLoneSurrogates(value: string): void {
  for (let i = 0; i < value.length; i++) {
    const code = value.charCodeAt(i);
    if (code >= 0xd800 && code <= 0xdbff) {
      const next = i + 1 < value.length ? value.charCodeAt(i + 1) : 0;
      if (next < 0xdc00 || next > 0xdfff) {
        throw new Error("invalid UTF-8: unpaired high surrogate");
      }
      i++;
    } else if (code >= 0xdc00 && code <= 0xdfff) {
      throw new Error("invalid UTF-8: unpaired low surrogate");
    }
  }
}

function encodeStrictUtf8(value: string): Uint8Array {
  assertNoLoneSurrogates(value);
  return utf8Encoder.encode(value);
}

function pushLengthPrefixedBytes(parts: Uint8Array[], bytes: Uint8Array): number {
  const len = bytes.byteLength;
  const header = new Uint8Array(4);
  new DataView(header.buffer).setUint32(0, len, false);
  parts.push(header, bytes);
  return 4 + len;
}

function pushLengthPrefixedString(parts: Uint8Array[], value: string): number {
  return pushLengthPrefixedBytes(parts, encodeStrictUtf8(value));
}

function concatParts(parts: readonly Uint8Array[], totalLen: number): Uint8Array {
  if (totalLen > MAX_WS_FRAME_BYTES) {
    throw new Error(`WS frame size ${totalLen} exceeds ${MAX_WS_FRAME_BYTES}`);
  }
  const out = new Uint8Array(totalLen);
  let offset = 0;
  for (const part of parts) {
    out.set(part, offset);
    offset += part.byteLength;
  }
  return out;
}

function pushBeUint(out: number[], byteCount: number, value: number | bigint): void {
  const big = typeof value === "bigint" ? value : BigInt(value);
  for (let shift = BigInt((byteCount - 1) * 8); shift >= 0n; shift -= 8n) {
    out.push(Number((big >> shift) & 0xffn));
  }
}

function writeMsgPackLength(
  out: number[],
  len: number,
  fixBase: number,
  fixMax: number,
  codes: readonly [number, number, number],
): void {
  if (len <= fixMax) {
    out.push(fixBase | len);
  } else if (codes[0] !== 0 && len < 0x100) {
    out.push(codes[0], len);
  } else if (len < 0x10000) {
    out.push(codes[1]);
    pushBeUint(out, 2, len);
  } else {
    out.push(codes[2]);
    pushBeUint(out, 4, len);
  }
}

function writeMsgPackInt(out: number[], value: number | bigint): void {
  const big = typeof value === "bigint" ? value : BigInt(value);
  if (big >= 0n) {
    if (big < 128n) out.push(Number(big));
    else if (big < 0x100n) out.push(0xcc, Number(big));
    else if (big < 0x10000n) { out.push(0xcd); pushBeUint(out, 2, big); }
    else if (big < 0x100000000n) { out.push(0xce); pushBeUint(out, 4, big); }
    else if (big < 0x10000000000000000n) { out.push(0xcf); pushBeUint(out, 8, big); }
    else throw new Error("integer exceeds 64-bit unsigned range");
  } else if (big >= -32n) {
    out.push(0x100 + Number(big));
  } else if (big >= -0x80n) {
    out.push(0xd0, Number(big & 0xffn));
  } else if (big >= -0x8000n) {
    out.push(0xd1);
    pushBeUint(out, 2, big & 0xffffn);
  } else if (big >= -0x80000000n) {
    out.push(0xd2);
    pushBeUint(out, 4, big & 0xffffffffn);
  } else if (big >= -0x8000000000000000n) {
    out.push(0xd3);
    pushBeUint(out, 8, big & 0xffffffffffffffffn);
  } else {
    throw new Error("integer exceeds 64-bit signed range");
  }
}

function writeMsgPackValue(out: number[], value: unknown): void {
  if (value === null || value === undefined) {
    out.push(0xc0);
  } else if (typeof value === "boolean") {
    out.push(value ? 0xc3 : 0xc2);
  } else if (typeof value === "bigint") {
    writeMsgPackInt(out, value);
  } else if (typeof value === "number") {
    if (Number.isSafeInteger(value) && !Object.is(value, -0)) {
      writeMsgPackInt(out, value);
    } else {
      out.push(0xcb);
      const buf = new ArrayBuffer(8);
      new DataView(buf).setFloat64(0, value, false);
      const view = new Uint8Array(buf);
      for (let i = 0; i < 8; i++) out.push(view[i]);
    }
  } else if (typeof value === "string") {
    const utf8 = encodeStrictUtf8(value);
    writeMsgPackLength(out, utf8.byteLength, 0xa0, 31, [0xd9, 0xda, 0xdb]);
    for (let i = 0; i < utf8.byteLength; i++) out.push(utf8[i]);
  } else if (value instanceof Uint8Array) {
    writeMsgPackLength(out, value.byteLength, 0, -1, [0xc4, 0xc5, 0xc6]);
    for (let i = 0; i < value.byteLength; i++) out.push(value[i]);
  } else if (Array.isArray(value)) {
    writeMsgPackLength(out, value.length, 0x90, 15, [0, 0xdc, 0xdd]);
    for (const item of value) writeMsgPackValue(out, item);
  } else if (typeof value === "object") {
    const entries = Object.entries(value as Record<string, unknown>);
    writeMsgPackLength(out, entries.length, 0x80, 15, [0, 0xde, 0xdf]);
    for (const [k, v] of entries) {
      writeMsgPackValue(out, k);
      writeMsgPackValue(out, v);
    }
  } else {
    throw new Error(`unsupported MessagePack value type: ${typeof value}`);
  }
}

/** Encodes a positional MessagePack state record array and validates nesting depth. */
export function encodeStateValues(values: readonly unknown[]): Uint8Array {
  const out: number[] = [];
  writeMsgPackValue(out, values);
  const bytes = Uint8Array.from(out);
  checkPayloadDepth(bytes, "state record payload");
  return bytes;
}

export function encodeSchemaCatalogMembers(members: readonly CultCacheSchemaCatalogMember[]): Uint8Array {
  const out: number[] = [];
  writeMsgPackLength(out, members.length, 0x90, 15, [0, 0xdc, 0xdd]);
  for (const m of members) {
    if (!Number.isInteger(m.slot) || m.slot < 0 || m.slot > 0x7fffffff) {
      throw new Error(`invalid schema catalog slot: ${m.slot}`);
    }
    out.push(0x98); // fixed 8-slot array
    writeMsgPackInt(out, m.slot);
    writeMsgPackValue(out, m.memberName);
    writeMsgPackValue(out, m.typeName);
    writeMsgPackValue(out, Boolean(m.isReference));
    writeMsgPackValue(out, Boolean(m.isMany));
    writeMsgPackValue(out, m.targetSchemaName ?? null);
    writeMsgPackValue(out, Boolean(m.isName));
    writeMsgPackValue(out, m.indexAlias ?? null);
  }
  return Uint8Array.from(out);
}

export function decodeSchemaCatalogMembers(bytes: Uint8Array): CultCacheSchemaCatalogMember[] {
  if (bytes.byteLength === 0) {
    throw new Error("malformed schema catalog: empty members payload");
  }
  checkPayloadDepth(bytes, "members payload");
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let pos = 0;

  const need = (n: number): number => {
    if (pos + n > bytes.byteLength) throw new Error("malformed schema catalog: unexpected EOF");
    const at = pos;
    pos += n;
    return at;
  };

  const readArrayHeader = (): number => {
    const head = bytes[need(1)];
    if (head >= 0x90 && head <= 0x9f) return head & 0x0f;
    if (head === 0xdc) return view.getUint16(need(2), false);
    if (head === 0xdd) return view.getUint32(need(4), false);
    throw new Error("malformed schema catalog: expected MessagePack array");
  };

  const readUInt = (): number => {
    const head = bytes[need(1)];
    if (head <= 0x7f) return head;
    if (head === 0xcc) return view.getUint8(need(1));
    if (head === 0xcd) return view.getUint16(need(2), false);
    if (head === 0xce) {
      const v = view.getUint32(need(4), false);
      if (v > 0x7fffffff) throw new Error("malformed schema catalog: slot exceeds Int32.MaxValue");
      return v;
    }
    throw new Error("malformed schema catalog: expected non-negative integer slot");
  };

  const readBool = (): boolean => {
    const head = bytes[need(1)];
    if (head === 0xc2) return false;
    if (head === 0xc3) return true;
    throw new Error("malformed schema catalog: expected boolean");
  };

  const readStringBytes = (len: number): string => {
    const start = need(len);
    return utf8Decoder.decode(bytes.subarray(start, start + len));
  };

  const readNullableString = (): string | null => {
    const head = bytes[need(1)];
    if (head === 0xc0) return null;
    if (head >= 0xa0 && head <= 0xbf) return readStringBytes(head & 0x1f);
    if (head === 0xd9) return readStringBytes(view.getUint8(need(1)));
    if (head === 0xda) return readStringBytes(view.getUint16(need(2), false));
    if (head === 0xdb) return readStringBytes(view.getUint32(need(4), false));
    throw new Error("malformed schema catalog: expected string or nil");
  };

  const readRequiredString = (field: string): string => {
    const s = readNullableString();
    if (s === null) throw new Error(`malformed schema catalog: required string '${field}' was nil`);
    return s;
  };

  const count = readArrayHeader();
  if (count > bytes.byteLength - pos) {
    throw new Error("malformed schema catalog: member count exceeds remaining bytes");
  }
  const out: CultCacheSchemaCatalogMember[] = [];
  for (let i = 0; i < count; i++) {
    const arity = readArrayHeader();
    if (arity !== 8) {
      throw new Error(`malformed schema catalog: expected 8 member fields, got ${arity}`);
    }
    const slot = readUInt();
    const memberName = readRequiredString("member_name");
    const typeName = readRequiredString("type_name");
    const isReference = readBool();
    const isMany = readBool();
    const targetSchemaName = readNullableString();
    const isName = readBool();
    const indexAlias = readNullableString();
    out.push({
      slot,
      memberName,
      typeName,
      isReference,
      isMany,
      targetSchemaName,
      isName,
      indexAlias,
    });
  }
  if (pos !== bytes.byteLength) {
    throw new Error(`malformed schema catalog: ${bytes.byteLength - pos} trailing bytes in members payload`);
  }
  return out;
}

/** Encodes a Thing 3 binary WebSocket frame matching Rust/C# byte-for-byte. */
export function encodeWsFrame(frame: WsFrame): Uint8Array {
  const parts: Uint8Array[] = [];
  let total = 1;
  switch (frame.kind) {
    case "SchemaCatalog": {
      parts.push(Uint8Array.of(TAG_SCHEMA_CATALOG));
      total += pushLengthPrefixedString(parts, frame.schemaName);
      total += pushLengthPrefixedBytes(parts, encodeSchemaCatalogMembers(frame.members));
      break;
    }
    case "AdmitContract": {
      parts.push(Uint8Array.of(TAG_ADMIT_CONTRACT));
      total += pushLengthPrefixedString(parts, frame.providerId);
      total += pushLengthPrefixedString(parts, frame.schemaName);
      total += pushLengthPrefixedString(parts, frame.recordKey);
      total += pushLengthPrefixedString(parts, frame.storedAt);
      total += pushLengthPrefixedBytes(parts, frame.payload);
      break;
    }
    case "AdmitState": {
      parts.push(Uint8Array.of(TAG_ADMIT_STATE));
      total += pushLengthPrefixedString(parts, frame.providerId);
      total += pushLengthPrefixedString(parts, frame.schemaName);
      total += pushLengthPrefixedString(parts, frame.recordKey);
      total += pushLengthPrefixedBytes(parts, frame.payload);
      break;
    }
    case "RemoveRecord": {
      parts.push(Uint8Array.of(TAG_REMOVE_RECORD));
      total += pushLengthPrefixedString(parts, frame.providerId);
      total += pushLengthPrefixedString(parts, frame.schemaName);
      total += pushLengthPrefixedString(parts, frame.recordKey);
      break;
    }
    case "MountSurface": {
      parts.push(Uint8Array.of(TAG_MOUNT_SURFACE));
      total += pushLengthPrefixedString(parts, frame.providerId);
      total += pushLengthPrefixedString(parts, frame.surfaceKey);
      break;
    }
    case "CommandInvocation": {
      parts.push(Uint8Array.of(TAG_COMMAND_INVOCATION));
      total += pushLengthPrefixedString(parts, frame.providerId);
      total += pushLengthPrefixedBytes(parts, frame.payload);
      break;
    }
  }
  return concatParts(parts, total);
}

/** Decodes a Thing 3 binary WebSocket frame, rejecting empty, oversized, truncated, malformed, or trailing inputs. */
export function decodeWsFrame(bytes: Uint8Array): WsFrame {
  if (bytes.byteLength === 0) throw new Error("empty WS frame");
  if (bytes.byteLength > MAX_WS_FRAME_BYTES) {
    throw new Error(`WS frame size ${bytes.byteLength} exceeds ${MAX_WS_FRAME_BYTES}`);
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let pos = 1;

  const readBytes = (): Uint8Array => {
    if (bytes.byteLength - pos < 4) throw new Error("unexpected EOF in WS frame");
    const len = view.getUint32(pos, false);
    pos += 4;
    if (len > bytes.byteLength - pos) throw new Error("unexpected EOF in WS frame");
    const slice = bytes.slice(pos, pos + len);
    pos += len;
    return slice;
  };

  const readString = (): string => {
    const slice = readBytes();
    if (slice.byteLength === 0) return "";
    return utf8Decoder.decode(slice);
  };

  const tag = bytes[0];
  let frame: WsFrame;
  switch (tag) {
    case TAG_SCHEMA_CATALOG:
      frame = {
        kind: "SchemaCatalog",
        schemaName: readString(),
        members: decodeSchemaCatalogMembers(readBytes()),
      };
      break;
    case TAG_ADMIT_CONTRACT:
      frame = {
        kind: "AdmitContract",
        providerId: readString(),
        schemaName: readString(),
        recordKey: readString(),
        storedAt: readString(),
        payload: readBytes(),
      };
      break;
    case TAG_ADMIT_STATE:
      frame = {
        kind: "AdmitState",
        providerId: readString(),
        schemaName: readString(),
        recordKey: readString(),
        payload: readBytes(),
      };
      break;
    case TAG_REMOVE_RECORD:
      frame = {
        kind: "RemoveRecord",
        providerId: readString(),
        schemaName: readString(),
        recordKey: readString(),
      };
      break;
    case TAG_MOUNT_SURFACE:
      frame = {
        kind: "MountSurface",
        providerId: readString(),
        surfaceKey: readString(),
      };
      break;
    case TAG_COMMAND_INVOCATION:
      frame = {
        kind: "CommandInvocation",
        providerId: readString(),
        payload: readBytes(),
      };
      break;
    default:
      throw new Error(`unknown WS frame tag 0x${tag.toString(16).padStart(2, "0")}`);
  }

  if (pos !== bytes.byteLength) {
    throw new Error(`${bytes.byteLength - pos} trailing bytes in WS frame`);
  }
  return frame;
}
