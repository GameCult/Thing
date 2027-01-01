export const MAX_FRAME_BYTES = 16 * 1024 * 1024;

export const TAG_SCHEMA_CATALOG = 0x01;
export const TAG_ADMIT_CONTRACT = 0x02;
export const TAG_ADMIT_STATE = 0x03;
export const TAG_REMOVE_RECORD = 0x04;
export const TAG_MOUNT_SURFACE = 0x05;
export const TAG_COMMAND_INVOCATION = 0x10;

export type WsFrame =
  | { tag: typeof TAG_SCHEMA_CATALOG; schemaName: string; membersMsgpack: Uint8Array }
  | {
      tag: typeof TAG_ADMIT_CONTRACT;
      providerId: string;
      schemaName: string;
      recordKey: string;
      storedAt: string;
      payload: Uint8Array;
    }
  | {
      tag: typeof TAG_ADMIT_STATE;
      providerId: string;
      schemaName: string;
      recordKey: string;
      payload: Uint8Array;
    }
  | { tag: typeof TAG_REMOVE_RECORD; providerId: string; schemaName: string; recordKey: string }
  | { tag: typeof TAG_MOUNT_SURFACE; providerId: string; surfaceKey: string }
  | { tag: typeof TAG_COMMAND_INVOCATION; providerId: string; payload: Uint8Array };

const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder("utf-8", { fatal: true });

class FrameWriter {
  private readonly chunks: Uint8Array[] = [];
  private total = 0;

  pushU8(v: number): void {
    const b = new Uint8Array(1);
    b[0] = v & 0xff;
    this.chunks.push(b);
    this.total += 1;
  }

  pushBytes(bytes: Uint8Array): void {
    const hdr = new Uint8Array(4);
    new DataView(hdr.buffer).setUint32(0, bytes.byteLength, false);
    this.chunks.push(hdr, bytes);
    this.total += 4 + bytes.byteLength;
  }

  pushStr(value: string): void {
    this.pushBytes(textEncoder.encode(value));
  }

  finish(): Uint8Array {
    if (this.total > MAX_FRAME_BYTES) {
      throw new RangeError(`WS frame size ${this.total} exceeds MAX_FRAME_BYTES (${MAX_FRAME_BYTES})`);
    }
    const out = new Uint8Array(this.total);
    let offset = 0;
    for (const chunk of this.chunks) {
      out.set(chunk, offset);
      offset += chunk.byteLength;
    }
    return out;
  }
}

class FrameReader {
  private readonly view: DataView;
  private offset = 0;

  constructor(private readonly bytes: Uint8Array) {
    this.view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  }

  readU8(): number {
    if (this.offset + 1 > this.bytes.byteLength) {
      throw new Error("unexpected EOF reading frame tag");
    }
    const v = this.bytes[this.offset];
    this.offset += 1;
    return v;
  }

  readBytes(): Uint8Array {
    if (this.offset + 4 > this.bytes.byteLength) {
      throw new Error("unexpected EOF reading field length");
    }
    const len = this.view.getUint32(this.offset, false);
    this.offset += 4;
    if (len > this.bytes.byteLength - this.offset) {
      throw new Error(`field length ${len} exceeds remaining bytes ${this.bytes.byteLength - this.offset}`);
    }
    const slice = this.bytes.subarray(this.offset, this.offset + len);
    this.offset += len;
    return slice;
  }

  readStr(): string {
    return textDecoder.decode(this.readBytes());
  }

  ensureEof(): void {
    if (this.offset !== this.bytes.byteLength) {
      throw new Error(`trailing bytes in WS frame: ${this.bytes.byteLength - this.offset}`);
    }
  }
}

export function encodeWsFrame(frame: WsFrame): Uint8Array {
  const w = new FrameWriter();
  w.pushU8(frame.tag);
  switch (frame.tag) {
    case TAG_SCHEMA_CATALOG:
      w.pushStr(frame.schemaName);
      w.pushBytes(frame.membersMsgpack);
      break;
    case TAG_ADMIT_CONTRACT:
      w.pushStr(frame.providerId);
      w.pushStr(frame.schemaName);
      w.pushStr(frame.recordKey);
      w.pushStr(frame.storedAt);
      w.pushBytes(frame.payload);
      break;
    case TAG_ADMIT_STATE:
      w.pushStr(frame.providerId);
      w.pushStr(frame.schemaName);
      w.pushStr(frame.recordKey);
      w.pushBytes(frame.payload);
      break;
    case TAG_REMOVE_RECORD:
      w.pushStr(frame.providerId);
      w.pushStr(frame.schemaName);
      w.pushStr(frame.recordKey);
      break;
    case TAG_MOUNT_SURFACE:
      w.pushStr(frame.providerId);
      w.pushStr(frame.surfaceKey);
      break;
    case TAG_COMMAND_INVOCATION:
      w.pushStr(frame.providerId);
      w.pushBytes(frame.payload);
      break;
    default: {
      const neverTag: never = frame;
      throw new Error(`unknown WS frame tag: ${String(neverTag)}`);
    }
  }
  return w.finish();
}

export function checkMsgpackDepth(bytes: Uint8Array, maxDepth = 256): void {
  if (!Number.isInteger(maxDepth) || maxDepth < 0) {
    throw new RangeError(`invalid maxDepth: ${maxDepth}`);
  }
  if (bytes.byteLength === 0) {
    throw new RangeError("empty MessagePack payload");
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let pos = 0;

  const need = (n: number): number => {
    if (n > bytes.byteLength - pos) {
      throw new RangeError("unexpected EOF in MessagePack payload");
    }
    const at = pos;
    pos += n;
    return at;
  };

  const skip = (n: number): void => {
    if (n > bytes.byteLength - pos) {
      throw new RangeError("unexpected EOF in MessagePack payload");
    }
    pos += n;
  };

  const stack: number[] = [];

  for (;;) {
    const tag = bytes[need(1)];
    let containerItems: number | null = null;

    if (tag <= 0x7f || tag >= 0xe0) {
      // positive / negative fixint
    } else if (tag >= 0x80 && tag <= 0x8f) {
      containerItems = (tag & 0x0f) * 2;
    } else if (tag >= 0x90 && tag <= 0x9f) {
      containerItems = tag & 0x0f;
    } else if (tag >= 0xa0 && tag <= 0xbf) {
      skip(tag & 0x1f);
    } else {
      switch (tag) {
        case 0xc0:
        case 0xc2:
        case 0xc3:
          break;
        case 0xc1:
          throw new RangeError("invalid MessagePack format byte 0xc1");
        case 0xc4:
        case 0xd9:
          skip(bytes[need(1)]);
          break;
        case 0xc5:
        case 0xda:
          skip(view.getUint16(need(2), false));
          break;
        case 0xc6:
        case 0xdb:
          skip(view.getUint32(need(4), false));
          break;
        case 0xc7: {
          const len = bytes[need(1)];
          skip(1 + len);
          break;
        }
        case 0xc8: {
          const len = view.getUint16(need(2), false);
          skip(1 + len);
          break;
        }
        case 0xc9: {
          const len = view.getUint32(need(4), false);
          skip(1 + len);
          break;
        }
        case 0xca:
        case 0xce:
        case 0xd2:
          skip(4);
          break;
        case 0xcb:
        case 0xcf:
        case 0xd3:
          skip(8);
          break;
        case 0xcc:
        case 0xd0:
          skip(1);
          break;
        case 0xcd:
        case 0xd1:
        case 0xd4:
          skip(2);
          break;
        case 0xd5:
          skip(3);
          break;
        case 0xd6:
          skip(5);
          break;
        case 0xd7:
          skip(9);
          break;
        case 0xd8:
          skip(17);
          break;
        case 0xdc:
          containerItems = view.getUint16(need(2), false);
          break;
        case 0xdd:
          containerItems = view.getUint32(need(4), false);
          break;
        case 0xde:
          containerItems = view.getUint16(need(2), false) * 2;
          break;
        case 0xdf:
          containerItems = view.getUint32(need(4), false) * 2;
          break;
        default:
          throw new RangeError(`invalid MessagePack format byte 0x${tag.toString(16)}`);
      }
    }

    if (containerItems !== null) {
      const depth = stack.length + 1;
      if (depth > maxDepth) {
        throw new RangeError(`MessagePack nesting depth ${depth} exceeds max ${maxDepth}`);
      }
      if (containerItems > 0) {
        stack.push(containerItems);
        continue;
      }
    }

    while (stack.length > 0) {
      const remaining = stack[stack.length - 1] - 1;
      if (remaining === 0) {
        stack.pop();
      } else {
        stack[stack.length - 1] = remaining;
        break;
      }
    }
    if (stack.length === 0) {
      break;
    }
  }

  if (pos !== bytes.byteLength) {
    throw new RangeError(`trailing bytes in MessagePack payload: ${bytes.byteLength - pos}`);
  }
}

export function decodeWsFrame(bytes: Uint8Array): WsFrame {
  if (bytes.byteLength === 0) {
    throw new Error("empty WS frame");
  }
  if (bytes.byteLength > MAX_FRAME_BYTES) {
    throw new RangeError(`WS frame size ${bytes.byteLength} exceeds MAX_FRAME_BYTES (${MAX_FRAME_BYTES})`);
  }
  const r = new FrameReader(bytes);
  const tag = r.readU8();
  let frame: WsFrame;
  switch (tag) {
    case TAG_SCHEMA_CATALOG: {
      const schemaName = r.readStr();
      const membersMsgpack = r.readBytes().slice();
      checkMsgpackDepth(membersMsgpack);
      frame = {
        tag: TAG_SCHEMA_CATALOG,
        schemaName,
        membersMsgpack,
      };
      break;
    }
    case TAG_ADMIT_CONTRACT:
      frame = {
        tag: TAG_ADMIT_CONTRACT,
        providerId: r.readStr(),
        schemaName: r.readStr(),
        recordKey: r.readStr(),
        storedAt: r.readStr(),
        payload: r.readBytes().slice(),
      };
      break;
    case TAG_ADMIT_STATE:
      frame = {
        tag: TAG_ADMIT_STATE,
        providerId: r.readStr(),
        schemaName: r.readStr(),
        recordKey: r.readStr(),
        payload: r.readBytes().slice(),
      };
      break;
    case TAG_REMOVE_RECORD:
      frame = {
        tag: TAG_REMOVE_RECORD,
        providerId: r.readStr(),
        schemaName: r.readStr(),
        recordKey: r.readStr(),
      };
      break;
    case TAG_MOUNT_SURFACE:
      frame = {
        tag: TAG_MOUNT_SURFACE,
        providerId: r.readStr(),
        surfaceKey: r.readStr(),
      };
      break;
    case TAG_COMMAND_INVOCATION:
      frame = {
        tag: TAG_COMMAND_INVOCATION,
        providerId: r.readStr(),
        payload: r.readBytes().slice(),
      };
      break;
    default:
      throw new Error(`unknown WS frame tag: 0x${tag.toString(16).padStart(2, "0")}`);
  }
  r.ensureEof();
  return frame;
}

export type WsConnectionStatus = "connecting" | "open" | "reconnecting" | "closed";

export interface WebSocketLike {
  binaryType: string;
  readonly readyState: number;
  onopen: ((ev: unknown) => void) | null;
  onmessage: ((ev: { data: unknown }) => void) | null;
  onerror: ((ev: unknown) => void) | null;
  onclose: ((ev: unknown) => void) | null;
  send(data: Uint8Array): void;
  close(): void;
}

export interface ThingWsClientOptions {
  url: string;
  onReset: () => void;
  onFrame: (bytes: Uint8Array) => void;
  onStatusChange?: (status: WsConnectionStatus) => void;
  createWebSocket?: (url: string) => WebSocketLike;
  minBackoffMs?: number;
  maxBackoffMs?: number;
  random?: () => number;
}

const WS_OPEN = 1;

export class ThingWsClient {
  private readonly url: string;
  private readonly onReset: () => void;
  private readonly onFrame: (bytes: Uint8Array) => void;
  private readonly onStatusChange?: (status: WsConnectionStatus) => void;
  private readonly createWebSocket: (url: string) => WebSocketLike;
  private readonly minBackoffMs: number;
  private readonly maxBackoffMs: number;
  private readonly random: () => number;

  private ws: WebSocketLike | null = null;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private attempt = 0;
  private disposed = false;

  constructor(options: ThingWsClientOptions) {
    this.url = options.url;
    this.onReset = options.onReset;
    this.onFrame = options.onFrame;
    this.onStatusChange = options.onStatusChange;
    this.createWebSocket = options.createWebSocket ?? ((u) => new WebSocket(u) as unknown as WebSocketLike);
    this.minBackoffMs = options.minBackoffMs ?? 250;
    this.maxBackoffMs = options.maxBackoffMs ?? 10_000;
    this.random = options.random ?? Math.random;
  }

  connect(): void {
    if (this.disposed) return;
    this.clearReconnectTimer();
    this.detachSocket();
    this.onStatusChange?.(this.attempt === 0 ? "connecting" : "reconnecting");

    const ws = this.createWebSocket(this.url);
    ws.binaryType = "arraybuffer";
    ws.onopen = () => {
      if (this.disposed || this.ws !== ws) return;
      this.attempt = 0;
      this.onReset();
      this.onStatusChange?.("open");
    };
    ws.onmessage = (ev) => {
      if (this.disposed || this.ws !== ws) return;
      if (ev.data instanceof ArrayBuffer) {
        this.onFrame(new Uint8Array(ev.data));
      } else if (ArrayBuffer.isView(ev.data)) {
        this.onFrame(new Uint8Array(ev.data.buffer, ev.data.byteOffset, ev.data.byteLength));
      }
    };
    ws.onerror = () => {
      // Close event handles reconnect backoff cleanly.
    };
    ws.onclose = () => {
      if (this.ws !== ws) return;
      this.detachSocket();
      if (this.disposed) {
        this.onStatusChange?.("closed");
        return;
      }
      this.scheduleReconnect();
    };
    this.ws = ws;
  }

  send(frameBytes: Uint8Array): boolean {
    if (this.disposed || !this.ws || this.ws.readyState !== WS_OPEN) {
      return false;
    }
    this.ws.send(frameBytes);
    return true;
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.clearReconnectTimer();
    this.detachSocket();
    this.onStatusChange?.("closed");
  }

  private detachSocket(): void {
    if (!this.ws) return;
    const old = this.ws;
    this.ws = null;
    old.onopen = null;
    old.onmessage = null;
    old.onerror = null;
    old.onclose = null;
    try {
      old.close();
    } catch {
      // Ignore close errors during teardown.
    }
  }

  private clearReconnectTimer(): void {
    if (this.reconnectTimer !== null) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
  }

  private scheduleReconnect(): void {
    const exp = Math.min(this.maxBackoffMs, this.minBackoffMs * Math.pow(2, this.attempt));
    const jitter = 0.5 + 0.5 * this.random();
    const delayMs = Math.max(0, Math.round(exp * jitter));
    this.attempt += 1;
    this.onStatusChange?.("reconnecting");
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = null;
      this.connect();
    }, delayMs);
  }
}
