import assert from "node:assert/strict";
import test from "node:test";

import {
  checkMsgpackDepth,
  decodeWsFrame,
  encodeWsFrame,
  MAX_FRAME_BYTES,
  TAG_ADMIT_CONTRACT,
  TAG_ADMIT_STATE,
  TAG_COMMAND_INVOCATION,
  TAG_MOUNT_SURFACE,
  TAG_REMOVE_RECORD,
  TAG_SCHEMA_CATALOG,
  ThingWsClient,
  type WebSocketLike,
  type WsConnectionStatus,
  type WsFrame,
} from "../src/ws.js";

test("encodeWsFrame / decodeWsFrame round-trips all 6 frame tags", () => {
  const frames: WsFrame[] = [
    {
      tag: TAG_SCHEMA_CATALOG,
      schemaName: "ygg.traffic.v1",
      membersMsgpack: new Uint8Array([
        0x91, 0x98, 0x00, 0xa4, 0x68, 0x69, 0x74, 0x73, 0xa5, 0x49, 0x6e, 0x74, 0x36, 0x34, 0xc2,
        0xc2, 0xc0, 0xc2, 0xc0,
      ]),
    },
    {
      tag: TAG_ADMIT_CONTRACT,
      providerId: "ygg.dash",
      schemaName: "gamecult.thing3.surface.v1",
      recordKey: "thing:surface:ygg.dash.main",
      storedAt: "2026-12-28T00:00:00Z",
      payload: new Uint8Array([0x91, 0x01]),
    },
    {
      tag: TAG_ADMIT_STATE,
      providerId: "ygg.dash",
      schemaName: "ygg.traffic.v1",
      recordKey: "state:main",
      payload: new Uint8Array([0x91, 0x2a]),
    },
    {
      tag: TAG_REMOVE_RECORD,
      providerId: "ygg.dash",
      schemaName: "ygg.traffic.v1",
      recordKey: "state:main",
    },
    {
      tag: TAG_MOUNT_SURFACE,
      providerId: "ygg.dash",
      surfaceKey: "thing:surface:ygg.dash.main",
    },
    {
      tag: TAG_COMMAND_INVOCATION,
      providerId: "ygg.dash",
      payload: new Uint8Array([0x92, 0xa2, 0x6f, 0x6b, 0x01]),
    },
  ];

  for (const frame of frames) {
    const encoded = encodeWsFrame(frame);
    const decoded = decodeWsFrame(encoded);
    assert.deepEqual(decoded, frame);
  }
});

test("wire::ws golden byte parity for all 6 frame tags (0x01..=0x05, 0x10)", () => {
  // Pinned identically to crates/thing-contract/src/wire/ws.rs::tests::golden_all_six_tags_bytes_are_pinned.
  const enc = new TextEncoder();

  const schemaCatBytes = new Uint8Array([
    0x01,
    0, 0, 0, 1, 0x73,
    0, 0, 0, 26,
    0x91, 0x98, 0x00,
    0xa4, ...enc.encode("hits"),
    0xac, ...enc.encode("System.Int64"),
    0xc2, 0xc2, 0xc0, 0xc2, 0xc0,
  ]);
  const schemaCatFrame: WsFrame = {
    tag: TAG_SCHEMA_CATALOG,
    schemaName: "s",
    membersMsgpack: schemaCatBytes.slice(10),
  };
  assert.deepEqual(encodeWsFrame(schemaCatFrame), schemaCatBytes);
  assert.deepEqual(decodeWsFrame(schemaCatBytes), schemaCatFrame);

  const admitContractBytes = new Uint8Array([
    0x02,
    0, 0, 0, 1, 0x70,
    0, 0, 0, 2, 0x73, 0x63,
    0, 0, 0, 1, 0x6b,
    0, 0, 0, 1, 0x74,
    0, 0, 0, 2, 0x91, 0x01,
  ]);
  const admitContractFrame: WsFrame = {
    tag: TAG_ADMIT_CONTRACT,
    providerId: "p",
    schemaName: "sc",
    recordKey: "k",
    storedAt: "t",
    payload: new Uint8Array([0x91, 0x01]),
  };
  assert.deepEqual(encodeWsFrame(admitContractFrame), admitContractBytes);
  assert.deepEqual(decodeWsFrame(admitContractBytes), admitContractFrame);

  const admitStateBytes = new Uint8Array([
    0x03,
    0, 0, 0, 1, 0x70,
    0, 0, 0, 2, 0x73, 0x63,
    0, 0, 0, 1, 0x6b,
    0, 0, 0, 2, 0x91, 0x2a,
  ]);
  const admitStateFrame: WsFrame = {
    tag: TAG_ADMIT_STATE,
    providerId: "p",
    schemaName: "sc",
    recordKey: "k",
    payload: new Uint8Array([0x91, 0x2a]),
  };
  assert.deepEqual(encodeWsFrame(admitStateFrame), admitStateBytes);
  assert.deepEqual(decodeWsFrame(admitStateBytes), admitStateFrame);

  const removeBytes = new Uint8Array([
    0x04,
    0, 0, 0, 1, 0x70,
    0, 0, 0, 2, 0x73, 0x63,
    0, 0, 0, 1, 0x6b,
  ]);
  const removeFrame: WsFrame = {
    tag: TAG_REMOVE_RECORD,
    providerId: "p",
    schemaName: "sc",
    recordKey: "k",
  };
  assert.deepEqual(encodeWsFrame(removeFrame), removeBytes);
  assert.deepEqual(decodeWsFrame(removeBytes), removeFrame);

  const mount = encodeWsFrame({
    tag: TAG_MOUNT_SURFACE,
    providerId: "ygg.dash",
    surfaceKey: "thing:surface:ygg.dash.main",
  });
  assert.deepEqual(
    mount,
    new Uint8Array([
      0x05,
      0, 0, 0, 8, ...enc.encode("ygg.dash"),
      0, 0, 0, 27, ...enc.encode("thing:surface:ygg.dash.main"),
    ]),
  );

  const inv = encodeWsFrame({
    tag: TAG_COMMAND_INVOCATION,
    providerId: "p1",
    payload: new Uint8Array([0x91, 0x07]),
  });
  assert.deepEqual(
    inv,
    new Uint8Array([0x10, 0, 0, 0, 2, 0x70, 0x31, 0, 0, 0, 2, 0x91, 0x07]),
  );
});

test("decodeWsFrame rejects empty, trailing bytes, oversized, truncated, invalid UTF-8, and unknown tags", () => {
  assert.throws(() => decodeWsFrame(new Uint8Array(0)), /empty/);
  assert.throws(() => decodeWsFrame(new Uint8Array([0x7f])), /unknown WS frame tag/);

  const valid = encodeWsFrame({
    tag: TAG_MOUNT_SURFACE,
    providerId: "p",
    surfaceKey: "thing:surface:p.s",
  });
  const withTrailing = new Uint8Array(valid.length + 1);
  withTrailing.set(valid, 0);
  withTrailing[valid.length] = 0x00;
  assert.throws(() => decodeWsFrame(withTrailing), /trailing bytes/);

  assert.throws(() => decodeWsFrame(valid.subarray(0, valid.length - 1)), /exceeds remaining bytes/);

  const badUtf8 = new Uint8Array([TAG_MOUNT_SURFACE, 0, 0, 0, 1, 0xff, 0, 0, 0, 1, 0x61]);
  assert.throws(() => decodeWsFrame(badUtf8));

  const oversized = new Uint8Array(MAX_FRAME_BYTES + 1);
  oversized[0] = TAG_MOUNT_SURFACE;
  assert.throws(() => decodeWsFrame(oversized), /MAX_FRAME_BYTES/);
});

class FakeWebSocket implements WebSocketLike {
  binaryType = "";
  readyState = 0;
  onopen: ((ev: unknown) => void) | null = null;
  onmessage: ((ev: { data: unknown }) => void) | null = null;
  onerror: ((ev: unknown) => void) | null = null;
  onclose: ((ev: unknown) => void) | null = null;
  readonly sent: Uint8Array[] = [];
  closed = false;

  send(data: Uint8Array): void {
    this.sent.push(data);
  }
  close(): void {
    this.closed = true;
    this.readyState = 3;
  }
  triggerOpen(): void {
    this.readyState = 1;
    this.onopen?.({});
  }
  triggerMessage(bytes: Uint8Array): void {
    this.onmessage?.({ data: bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) });
  }
  triggerClose(): void {
    this.readyState = 3;
    this.onclose?.({});
  }
}

test("ThingWsClient resets before snapshot on open/reconnect and disposes cleanly", async () => {
  const sockets: FakeWebSocket[] = [];
  const events: string[] = [];
  const statuses: WsConnectionStatus[] = [];

  const client = new ThingWsClient({
    url: "ws://127.0.0.1:9999/ws",
    createWebSocket: () => {
      const ws = new FakeWebSocket();
      sockets.push(ws);
      return ws;
    },
    onReset: () => events.push("reset"),
    onFrame: (b) => events.push(`frame:${b.length}`),
    onStatusChange: (s) => statuses.push(s),
    minBackoffMs: 5,
    maxBackoffMs: 10,
    random: () => 0,
  });

  client.connect();
  assert.equal(sockets.length, 1);
  assert.equal(sockets[0].binaryType, "arraybuffer");
  assert.equal(client.send(new Uint8Array([1])), false);

  sockets[0].triggerOpen();
  sockets[0].triggerMessage(new Uint8Array([0x05, 0, 0]));
  assert.equal(client.send(new Uint8Array([0x10, 0x01])), true);
  assert.equal(sockets[0].sent.length, 1);
  assert.deepEqual(events, ["reset", "frame:3"]);

  // Close triggers reconnect after backoff; reopen calls reset again before new snapshot frames.
  sockets[0].triggerClose();
  await new Promise((resolve) => setTimeout(resolve, 25));
  assert.equal(sockets.length, 2);
  sockets[1].triggerOpen();
  assert.deepEqual(events, ["reset", "frame:3", "reset"]);

  client.dispose();
  assert.equal(sockets[1].closed, true);
  assert.equal(client.send(new Uint8Array([0x10])), false);
  assert.equal(statuses[statuses.length - 1], "closed");
});

test("decodeWsFrame enforces 256-level MessagePack nesting depth on TAG_SCHEMA_CATALOG", () => {
  const makeNested = (depth: number): Uint8Array => {
    const buf = new Uint8Array(depth + 1);
    buf.fill(0x91, 0, depth);
    buf[depth] = 0x00;
    return encodeWsFrame({
      tag: TAG_SCHEMA_CATALOG,
      schemaName: "ygg.nested.v1",
      membersMsgpack: buf,
    });
  };

  // Depth 256 succeeds.
  const ok256 = decodeWsFrame(makeNested(256));
  assert.equal(ok256.tag, TAG_SCHEMA_CATALOG);

  // Depth 257 (array) and map nesting > 256 throw RangeError.
  assert.throws(() => decodeWsFrame(makeNested(257)), RangeError);

  const deepMap = new Uint8Array(257 * 2 + 1);
  for (let i = 0; i < 257; i++) {
    deepMap[i * 2] = 0x81; // fixmap(1)
    deepMap[i * 2 + 1] = 0xa0; // empty key ""
  }
  deepMap[257 * 2] = 0xc0; // nil
  assert.throws(
    () =>
      decodeWsFrame(
        encodeWsFrame({
          tag: TAG_SCHEMA_CATALOG,
          schemaName: "ygg.map.v1",
          membersMsgpack: deepMap,
        }),
      ),
    RangeError,
  );

  // Truncated / malformed MessagePack inside TAG_SCHEMA_CATALOG throws RangeError.
  assert.throws(
    () =>
      decodeWsFrame(
        encodeWsFrame({
          tag: TAG_SCHEMA_CATALOG,
          schemaName: "ygg.trunc.v1",
          membersMsgpack: new Uint8Array([0x91, 0x98, 0x00]),
        }),
      ),
    RangeError,
  );
  assert.throws(
    () =>
      decodeWsFrame(
        encodeWsFrame({
          tag: TAG_SCHEMA_CATALOG,
          schemaName: "ygg.bad.v1",
          membersMsgpack: new Uint8Array([0xc1]),
        }),
      ),
    RangeError,
  );

  // Invalid maxDepth (NaN, negative, non-integer) throws RangeError.
  assert.throws(() => checkMsgpackDepth(new Uint8Array([0x00]), Number.NaN), RangeError);
  assert.throws(() => checkMsgpackDepth(new Uint8Array([0x00]), -1), RangeError);
  assert.throws(() => checkMsgpackDepth(new Uint8Array([0x00]), 1.5), RangeError);
});
