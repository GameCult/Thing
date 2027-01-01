import test from "node:test";
import assert from "node:assert/strict";
import net from "node:net";
import crypto from "node:crypto";
import {
  decodeDocumentPayload,
  documentPayloadBytes,
  documentPayloadFromBytes,
  encodeDocumentPayload,
} from "@gamecult/cultcache-ts";
import {
  ASSET_CATALOG_SCHEMA_NAME,
  COMMAND_INVOCATION_SCHEMA_NAME,
  COMPOSITION_DOCUMENT_SCHEMA_NAME,
  DRAG_EVENT_SCHEMA,
  EMPTY_PAYLOAD_SCHEMA,
  MAX_WS_FRAME_BYTES,
  SURFACE_DOCUMENT_SCHEMA_NAME,
  WIDGET_MANIFEST_SCHEMA_NAME,
  CommandResult,
  commandInvocationDocument,
  commandResultDocument,
  decodeDragEvent,
  decodeWsFrame,
  encodeDragEvent,
  encodeSchemaCatalogMembers,
  encodeStateValues,
  encodeWsFrame,
  surfaceDocumentDocument,
  type CommandInvocation,
  type DragEventPayload,
  type WsFrame,
} from "../src/index";
import {
  asColor,
  bind,
  eqNum,
  eqStr,
  formatAffix,
  formatDuration,
  formatNumber,
  formatTimestamp,
  fr,
  gt,
  gte,
  hex,
  itemBind,
  linearGrad,
  lt,
  lte,
  mapRange,
  neqNum,
  neqStr,
  pct,
  px,
  radialGrad,
  rgba,
  serveWidget,
  thresholdColor,
  ui,
} from "../src/authoring/index";

interface HostTelemetry {
  readonly CpuPct: number;
  readonly BarHex: string;
  readonly StatusLabel: string;
  readonly ArcEnd: number;
  readonly TopPx: number;
}

const HOST_FIELDS = {
  CpuPct: "f64",
  BarHex: "string",
  StatusLabel: "string",
  ArcEnd: "f64",
  TopPx: "f64",
} as const;

function createFrameQueue(ws: WebSocket): () => Promise<WsFrame> {
  const queue: WsFrame[] = [];
  const waiters: ((frame: WsFrame) => void)[] = [];

  ws.binaryType = "arraybuffer";
  ws.addEventListener("message", (ev) => {
    const bytes = new Uint8Array(ev.data as ArrayBuffer);
    const frame = decodeWsFrame(bytes);
    const waiter = waiters.shift();
    if (waiter) waiter(frame);
    else queue.push(frame);
  });

  return () => {
    const ready = queue.shift();
    if (ready) return Promise.resolve(ready);
    return new Promise<WsFrame>((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error("Timed out waiting for WS frame")), 5000);
      waiters.push((frame) => {
        clearTimeout(timer);
        resolve(frame);
      });
    });
  };
}

test("slim TS authoring builds and round-trips live Thing 3 surface and WsFrame codecs", () => {
  const host = ui.state<HostTelemetry>("ygg.host.v1", "host:main", { provider: "ygg.dash" });

  const surface = ui.surface({
    providerId: "ygg.dash",
    label: "web",
    version: 1,
    title: "Web Service",
    commands: [{ id: "restart", confirm: "Restart service?" }],
    shortcuts: [{ key: "r", command: "restart", modifiers: { ctrl: true } }],
    root: ui.col({ padding: 12, gap: 8 }, [
      ui.text(bind(host, "StatusLabel"), { styleToken: "thing.heading", tooltip: "Live status", cursor: "pointer" }),
      ui.box({
        width: pct(bind(host, "CpuPct")),
        height: 10,
        bg: bind(host, "BarHex"),
        inset: { top: px(bind(host, "TopPx")), left: pct(5) },
        hitMode: "dropTarget",
        hover: { bg: hex("#1e293b"), cursor: "grabbing" },
        active: { opacity: 0.75, cursor: "pointer" },
        dragOver: { border: { width: 2, fill: hex("#38bdf8") }, cursor: "move" },
      }),
      ui.path({
        width: 120,
        height: 120,
        fill: hex("#0f172a"),
        stroke: { width: 3, paint: hex("#38bdf8"), cap: "round", join: "miter", miterLimit: 4 },
        ops: [ui.arc(60, 60, 42, -Math.PI / 2, bind(host, "ArcEnd"), 6)],
      }),
    ]),
  });

  const payload = encodeDocumentPayload(surfaceDocumentDocument, surface);
  const roundTripped = decodeDocumentPayload(surfaceDocumentDocument, payload);
  assert.deepEqual(roundTripped, surface);

  const defaultSurface = ui.surface({
    providerId: "ygg.dash",
    label: "defaults",
    version: 1,
    title: "Defaults",
    root: ui.col([ui.text("Details"), ui.button("Ok", "close")]),
  });
  assert.equal(defaultSurface.root.kind, "Box");
  if (defaultSurface.root.kind === "Box") {
    const t = defaultSurface.root.children[0];
    const b = defaultSurface.root.children[1];
    assert.equal(t.kind, "Text");
    if (t.kind === "Text") assert.equal(t.styleToken, "body");
    assert.equal(b.kind, "Button");
    if (b.kind === "Button" && b.content[0].kind === "Text") {
      assert.equal(b.content[0].styleToken, "body");
    }
  }

  const manifest = ui.manifest({
    providerId: "ygg.dash",
    displayName: "Yggdrasil",
    cards: [{ surface, span: [2, 2] }],
    modals: ["thing:surface:ygg.dash.inspector"],
  });
  assert.equal(manifest.widgets[0].surfaceKey, "thing:surface:ygg.dash.web");

  // WsFrame round-trip across all 6 tags
  const frames: WsFrame[] = [
    {
      kind: "SchemaCatalog",
      schemaName: "ygg.host.v1",
      members: [
        {
          slot: 0,
          memberName: "CpuPct",
          typeName: "System.Double",
          isReference: false,
          isMany: false,
          targetSchemaName: null,
          isName: false,
          indexAlias: null,
        },
      ],
    },
    {
      kind: "AdmitContract",
      providerId: "ygg.dash",
      schemaName: "gamecult.thing3.surface",
      recordKey: "thing:surface:ygg.dash.web",
      storedAt: "2026-12-31T19:30:00Z",
      payload: documentPayloadBytes(payload),
    },
    {
      kind: "AdmitState",
      providerId: "ygg.dash",
      schemaName: "ygg.host.v1",
      recordKey: "host:main",
      payload: Uint8Array.of(0x91, 0x2a),
    },
    { kind: "RemoveRecord", providerId: "ygg.dash", schemaName: "ygg.host.v1", recordKey: "host:main" },
    { kind: "MountSurface", providerId: "ygg.dash", surfaceKey: "thing:surface:ygg.dash.web" },
    { kind: "CommandInvocation", providerId: "ygg.dash", payload: Uint8Array.of(0x91, 0x01) },
  ];
  for (const frame of frames) {
    assert.deepEqual(decodeWsFrame(encodeWsFrame(frame)), frame);
  }
});

test("cross-runtime authoring parity: TS surface matches C# encoded bytes identically", () => {
  const host = ui.state<HostTelemetry>("ygg.host.v1", "host:main", { provider: "ygg.dash" });

  const surface = ui.surface({
    providerId: "ygg.dash",
    label: "parity",
    version: 1,
    title: "Parity Card",
    commands: ["ping"],
    shortcuts: [{ key: "p", command: "ping", modifiers: { ctrl: true } }],
    root: ui.col({ padding: 12, gap: 8 }, [
      ui.text(bind(host, "StatusLabel"), {
        styleToken: "thing.heading",
        tooltip: "Service status",
        cursor: "pointer",
      }),
      ui.box({
        width: pct(bind(host, "CpuPct")),
        height: 12,
        bg: hex("#38bdf8"),
        inset: { top: 4, left: pct(5) },
        hitMode: "dropTarget",
        hover: { bg: hex("#1e293b"), cursor: "grabbing" },
        active: { opacity: 0.75 },
        dragOver: { border: { width: 2, fill: hex("#38bdf8") } },
      }),
      ui.path({
        width: 120,
        height: 120,
        fill: hex("#0f172a"),
        stroke: { width: 3, paint: hex("#38bdf8"), cap: "round", join: "miter", miterLimit: 4 },
        ops: [ui.arc(60, 60, 42, -1.5, bind(host, "ArcEnd"), 6)],
      }),
    ]),
  });

  const actualHex = Buffer.from(documentPayloadBytes(encodeDocumentPayload(surfaceDocumentDocument, surface))).toString("hex");
  const expectedCSharpHex =
    "98a87967672e64617368a670617269747901ab50617269747920436172649200989da26e30920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0dc001a92009092019092009092920091920091cb4020000000000000920091920091cb402000000000000094920091920091cb4028000000000000920091920091cb4028000000000000920091920091cb4028000000000000920091920091cb402800000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920390920390929203909203909292039092039092009094c0c0c0c0920090920490920090920090920190cb0000000000000000cb3ff00000000000009203909090920090920390920390010194c0c094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c09200909392019b9da26e31920091c3920091cb3ff0000000000000c0920091ae5365727669636520737461747573920090920190c0c0c0c0c0c0920194920093a87967672e64617368ab7967672e686f73742e7631a9686f73743a6d61696e9191920091ab5374617475734c6162656cc0c0ad7468696e672e68656164696e67c3c0c29090c0c0c09200989da26e32920091c3920091cb3ff0000000000000c0c092029092009097999200919201941e293bccffc0c0c0c0c0c0c092069099c0c0c0c0cb3fe8000000000000c0c0c0c0c0c099c09292009192019438ccbdccf8ccffcb4000000000000000c0c0c0c0c0c0c0c0c0c0c0c0c0c0dc001a92009092019092009092920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920191920194920093a87967672e64617368ab7967672e686f73742e7631a9686f73743a6d61696e9191920091a6437075506374c0c0920091920091cb4028000000000000929203909203909292039092039092009094920091920091cb4010000000000000c0c0920191920091cb4014000000000000920090920490920090920090920190cb0000000000000000cb3ff0000000000000920390909092009092039092039001019492009192019438ccbdccf8ccffc094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c092009090c0c0c0920e9c9da26e33920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0cb405e000000000000cb405e00000000000091920996cb404e000000000000cb404e000000000000cb4045000000000000cbbff8000000000000920194920093a87967672e64617368ab7967672e686f73742e7631a9686f73743a6d61696e9191920091a6417263456e64c0c0920091cb4018000000000000c09200919201940f172accff94cb4008000000000000920290920090cb401000000000000092009192019438ccbdccf8ccffc0c0c0c0c0c0c09194a470696e67b867616d6563756c742e7468696e67332e656d7074792e763190c09194921091a17094c2c3c2c2a470696e67c2c0";
  assert.equal(actualHex, expectedCSharpHex);
});

test("cross-language authoring defaults and deterministic pre-order IDs match Rust and C#", () => {
  const surface = ui.surface({
    providerId: "ygg.dash",
    label: "defaults",
    version: 1,
    title: "Defaults",
    commands: ["dismiss"],
    root: ui.col([
      ui.box([ui.grid([ui.text("hello")])]),
      ui.overlay({ anchor: { kind: "Viewport" }, dismiss: "dismiss", children: [ui.text("modal")] }),
    ]),
  });

  assert.equal(surface.root.kind, "Box");
  if (surface.root.kind === "Box") {
    assert.equal(surface.root.common.id, "n0");
    const box = surface.root.children[0];
    assert.equal(box.kind, "Box");
    if (box.kind === "Box") {
      assert.equal(box.common.id, "n1");
      assert.equal(box.style.display.kind, "Flex");
      assert.equal(box.style.direction.kind, "Column");
      assert.equal(box.style.alignContent.kind, "Auto");
      assert.equal(box.style.gridColumnSpan, 1);
      assert.equal(box.style.gridRowSpan, 1);

      const grid = box.children[0];
      assert.equal(grid.kind, "Box");
      if (grid.kind === "Box") {
        assert.equal(grid.common.id, "n2");
        assert.equal(grid.style.display.kind, "Grid");
        assert.equal(grid.style.direction.kind, "Row");
        assert.equal(grid.style.alignContent.kind, "Auto");
        assert.equal(grid.style.gridColumnSpan, 1);
        assert.equal(grid.style.gridRowSpan, 1);

        const text = grid.children[0];
        assert.equal(text.kind, "Text");
        if (text.kind === "Text") {
          assert.equal(text.common.id, "n3");
          assert.equal(text.wrap, true);
        }
      }
    }

    const overlay = surface.root.children[1];
    assert.equal(overlay.kind, "Overlay");
    if (overlay.kind === "Overlay") {
      assert.equal(overlay.common.id, "n4");
      assert.equal(overlay.modal, true);
      if (overlay.children[0].kind === "Text") {
        assert.equal(overlay.children[0].common.id, "n5");
      }
    }
  }
});

test("serveWidget loopback WebSocket serves once, byte-diffs emit, and routes 0x10 commands", async () => {
  const host = ui.state<HostTelemetry>("ygg.host.v1", "host:main", {
    provider: "ygg.dash",
    fields: HOST_FIELDS,
  });
  const surface = ui.surface({
    providerId: "ygg.dash",
    label: "host",
    version: 1,
    title: "Host Monitor",
    commands: ["restart"],
    root: ui.col([
      ui.text(bind(host, "StatusLabel")),
      ui.button("Restart", "restart"),
    ]),
  });
  const manifest = ui.manifest({
    providerId: "ygg.dash",
    displayName: "Yggdrasil",
    cards: [{ surface, span: [2, 1] }],
  });

  const server = await serveWidget({
    providerId: "ygg.dash",
    bind: { host: "127.0.0.1", port: 0 },
    surface,
    manifest,
    states: [
      {
        ref: host,
        initial: { CpuPct: 25, BarHex: "#38bdf8", StatusLabel: "ok", ArcEnd: 0.5, TopPx: 0 },
      },
    ],
    onCommand: (inv) => CommandResult.completed(inv, 1, surface.version, true, null),
  });

  assert.ok(server.port > 0);
  const ws = new WebSocket(server.url);
  const nextFrame = createFrameQueue(ws);

  try {
    await new Promise<void>((resolve, reject) => {
      ws.addEventListener("open", () => resolve(), { once: true });
      ws.addEventListener("error", (e) => reject(e), { once: true });
    });

    // Initial burst: 2x SchemaCatalog + 1x AdmitContract + 2x AdmitState + 1x MountSurface = 6 frames
    const initial: WsFrame[] = [];
    for (let i = 0; i < 6; i++) {
      initial.push(await nextFrame());
    }
    assert.equal(initial.filter((f) => f.kind === "SchemaCatalog").length, 2);
    assert.equal(initial.filter((f) => f.kind === "AdmitContract").length, 1);
    assert.equal(initial.filter((f) => f.kind === "AdmitState").length, 2);
    assert.deepEqual(initial[5], {
      kind: "MountSurface",
      providerId: "ygg.dash",
      surfaceKey: "thing:surface:ygg.dash.host",
    });

    // Update -> emits ONLY 0x03 AdmitState (0x02 == 0)
    const changed = server.emit(host, {
      CpuPct: 42.5,
      BarHex: "#38bdf8",
      StatusLabel: "busy",
      ArcEnd: 1.2,
      TopPx: 4,
    });
    assert.equal(changed, true);

    const tickFrame = await nextFrame();
    assert.equal(tickFrame.kind, "AdmitState");
    if (tickFrame.kind === "AdmitState") {
      assert.equal(tickFrame.schemaName, "ygg.host.v1");
      assert.equal(tickFrame.recordKey, "host:main");
    }

    // Identical emit -> returns false & emits 0 frames (verified by sentinel update arriving next!)
    const unchanged = server.emit(host, {
      CpuPct: 42.5,
      BarHex: "#38bdf8",
      StatusLabel: "busy",
      ArcEnd: 1.2,
      TopPx: 4,
    });
    assert.equal(unchanged, false);

    const sentinelChanged = server.emit(host, {
      CpuPct: 99,
      BarHex: "#f43f5e",
      StatusLabel: "hot",
      ArcEnd: 3.0,
      TopPx: 8,
    });
    assert.equal(sentinelChanged, true);

    const sentinelFrame = await nextFrame();
    assert.equal(sentinelFrame.kind, "AdmitState");

    // Client sends 0x10 CommandInvocation -> receives 0x02 CommandResult
    const inv: CommandInvocation = {
      invocationId: "inv-ts-1",
      surfaceKey: "thing:surface:ygg.dash.host",
      surfaceVersion: 1,
      command: "restart",
      payload: { schema: EMPTY_PAYLOAD_SCHEMA, bytes: Uint8Array.of(0x90) },
      captured: [],
      client: "ts-test-client",
      issuedAt: "2026-12-31T19:30:00Z",
      delegation: null,
      source: "btn",
      items: [],
      arg: null,
    };
    const invBytes = documentPayloadBytes(encodeDocumentPayload(commandInvocationDocument, inv));
    ws.send(encodeWsFrame({ kind: "CommandInvocation", providerId: "ygg.dash", payload: invBytes }));

    const reply = await nextFrame();
    assert.equal(reply.kind, "AdmitContract");
    if (reply.kind === "AdmitContract") {
      assert.equal(reply.schemaName, CommandResult.SCHEMA_NAME);
      assert.equal(reply.recordKey, "thing:result:inv-ts-1.1");
      const decodedResult = decodeDocumentPayload(commandResultDocument, documentPayloadFromBytes(reply.payload));
      assert.equal(decodedResult.invocationId, "inv-ts-1");
      assert.equal(decodedResult.outcome.kind, "Completed");
    }
  } finally {
    ws.close();
    await server.close();
  }
});

function buildMaskedClientWsFrame(firstByte: number, payload: Uint8Array): Buffer {
  const mask = crypto.randomBytes(4);
  const len = payload.byteLength;
  let header: Buffer;
  if (len < 126) {
    header = Buffer.allocUnsafe(2);
    header[0] = firstByte;
    header[1] = 0x80 | len;
  } else {
    header = Buffer.allocUnsafe(4);
    header[0] = firstByte;
    header[1] = 0x80 | 126;
    header.writeUInt16BE(len, 2);
  }
  const masked = Buffer.from(payload);
  for (let i = 0; i < masked.length; i++) masked[i] ^= mask[i & 3];
  return Buffer.concat([header, mask, masked]);
}

async function rawWsConnectExpectCloseCode(
  port: number,
  path: string,
  frames: readonly Buffer[],
): Promise<number> {
  return await new Promise<number>((resolve, reject) => {
    const socket = net.connect(port, "127.0.0.1");
    let upgraded = false;
    let rx = Buffer.alloc(0);
    const timer = setTimeout(() => {
      socket.destroy();
      reject(new Error("Timed out waiting for raw WS close frame"));
    }, 4000);

    socket.on("connect", () => {
      const key = crypto.randomBytes(16).toString("base64");
      socket.write(
        `GET ${path} HTTP/1.1\r\nHost: 127.0.0.1:${port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
      );
    });

    socket.on("data", (chunk: Buffer) => {
      rx = Buffer.concat([rx, chunk]);
      if (!upgraded) {
        const hdrEnd = rx.indexOf("\r\n\r\n");
        if (hdrEnd < 0) return;
        upgraded = true;
        rx = rx.subarray(hdrEnd + 4);
        for (const f of frames) socket.write(f);
      }
      while (rx.length >= 2) {
        const op = rx[0] & 0x0f;
        let len = rx[1] & 0x7f;
        let off = 2;
        if (len === 126) {
          if (rx.length < 4) return;
          len = rx.readUInt16BE(2);
          off = 4;
        } else if (len === 127) {
          if (rx.length < 10) return;
          len = Number(rx.readBigUInt64BE(2));
          off = 10;
        }
        if (rx.length < off + len) return;
        const payload = rx.subarray(off, off + len);
        rx = rx.subarray(off + len);
        if (op === 0x08) {
          clearTimeout(timer);
          socket.destroy();
          resolve(payload.length >= 2 ? payload.readUInt16BE(0) : 1005);
          return;
        }
      }
    });

    socket.on("error", (err) => {
      clearTimeout(timer);
      reject(err);
    });
  });
}

test("serveWidget resilience: loopback guard, exact path, malformed frames, RFC 6455, poll rejection, schema dedup", async () => {
  const host1 = ui.state<HostTelemetry>("ygg.host.v1", "host:main", {
    provider: "ygg.dash",
    fields: HOST_FIELDS,
  });
  const host2 = ui.state<HostTelemetry>("ygg.host.v1", "host:secondary", {
    provider: "ygg.dash",
    fields: HOST_FIELDS,
  });
  const surface = ui.surface({
    providerId: "ygg.dash",
    label: "host",
    version: 1,
    title: "Host",
    commands: ["ping"],
    root: ui.col([ui.text(bind(host1, "StatusLabel"))]),
  });

  // 1. Non-loopback host rejected by default
  await assert.rejects(
    () => serveWidget({ providerId: "ygg.dash", bind: { host: "0.0.0.0", port: 0 }, surface }),
    /non-loopback/,
  );
  await assert.rejects(
    () => serveWidget({ providerId: "ygg.dash", bind: { host: "example.com", port: 0 }, surface }),
    /non-loopback/,
  );

  // 2. encodeSchemaCatalogMembers rejects out-of-range slots
  for (const badSlot of [-1, 0x80000000, 1.5]) {
    assert.throws(() =>
      encodeSchemaCatalogMembers([
        {
          slot: badSlot,
          memberName: "x",
          typeName: "System.Int32",
          isReference: false,
          isMany: false,
          targetSchemaName: null,
          isName: false,
          indexAlias: null,
        },
      ]),
    );
  }

  // 3. Poll error does not crash process + exact /ws path rejects /ws-evil + bad client frames isolated
  const pollErrors: unknown[] = [];
  const server = await serveWidget({
    providerId: "ygg.dash",
    bind: { host: "127.0.0.1", port: 0 },
    path: "/ws",
    surface,
    states: [
      { ref: host1, initial: { CpuPct: 10, BarHex: "#38bdf8", StatusLabel: "ok", ArcEnd: 0, TopPx: 0 } },
    ],
    onCommand: (inv) => CommandResult.completed(inv, 1, surface.version, true, null),
    poll: {
      intervalMs: 15,
      tick: async () => {
        throw new Error("poll-boom");
      },
    },
    onPollError: (err) => pollErrors.push(err),
  });

  try {
    // Reject /ws-evil (404 Not Found) and protocol-relative //ws (400 Bad Request)
    await new Promise<void>((resolve, reject) => {
      const evilWs = new WebSocket(`ws://127.0.0.1:${server.port}/ws-evil`);
      evilWs.addEventListener("error", () => resolve(), { once: true });
      evilWs.addEventListener("open", () => {
        evilWs.close();
        reject(new Error("/ws-evil should not have upgraded"));
      }, { once: true });
    });
    const wrongPathResp = await rawHttpUpgradeResponse(
      server.port,
      `GET /ws-evil HTTP/1.1\r\nHost: 127.0.0.1:${server.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${crypto.randomBytes(16).toString("base64")}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
    );
    assert.match(wrongPathResp, /^HTTP\/1\.1 404 Not Found/);
    const rawRelStatus = await new Promise<string>((resolve, reject) => {
      const s = net.connect(server.port, "127.0.0.1");
      const key = crypto.randomBytes(16).toString("base64");
      s.on("connect", () => {
        s.write(
          `GET //ws HTTP/1.1\r\nHost: 127.0.0.1:${server.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
        );
      });
      s.once("data", (d) => {
        s.destroy();
        resolve(d.toString("utf8").split("\r\n")[0]);
      });
      s.on("error", reject);
    });
    assert.match(rawRelStatus, /400 Bad Request/);

    // Verify chunk-split frame assembly (1 byte per TCP write) without Buffer.concat per chunk
    const splitInv = documentPayloadBytes(
      encodeDocumentPayload(commandInvocationDocument, {
        invocationId: "inv-split",
        surfaceKey: "thing:surface:ygg.dash.host",
        surfaceVersion: 1,
        command: "ping",
        payload: { schema: EMPTY_PAYLOAD_SCHEMA, bytes: Uint8Array.of(0x90) },
        captured: [],
        client: "c",
        issuedAt: "2026-12-31T19:30:00Z",
        delegation: null,
        source: "btn",
        items: [],
        arg: null,
      }),
    );
    const splitRawFrame = buildMaskedClientWsFrame(
      0x82,
      encodeWsFrame({ kind: "CommandInvocation", providerId: "ygg.dash", payload: splitInv }),
    );
    const splitReplyOk = await new Promise<boolean>((resolve, reject) => {
      const s = net.connect(server.port, "127.0.0.1");
      let upgraded = false;
      let rx = Buffer.alloc(0);
      const timer = setTimeout(() => { s.destroy(); reject(new Error("Timed out on split frame")); }, 4000);
      s.on("connect", () => {
        const key = crypto.randomBytes(16).toString("base64");
        s.write(
          `GET /ws HTTP/1.1\r\nHost: 127.0.0.1:${server.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
        );
      });
      s.on("data", (d) => {
        rx = Buffer.concat([rx, d]);
        if (!upgraded) {
          const end = rx.indexOf("\r\n\r\n");
          if (end < 0) return;
          upgraded = true;
          rx = rx.subarray(end + 4);
          for (let i = 0; i < splitRawFrame.length; i++) {
            s.write(splitRawFrame.subarray(i, i + 1));
          }
        }
        while (rx.length >= 2) {
          const op = rx[0] & 0x0f;
          let len = rx[1] & 0x7f;
          let off = 2;
          if (len === 126) { if (rx.length < 4) return; len = rx.readUInt16BE(2); off = 4; }
          else if (len === 127) { if (rx.length < 10) return; len = Number(rx.readBigUInt64BE(2)); off = 10; }
          if (rx.length < off + len) return;
          const body = rx.subarray(off, off + len);
          rx = rx.subarray(off + len);
          if (op === 0x02) {
            const decoded = decodeWsFrame(new Uint8Array(body.buffer, body.byteOffset, body.byteLength));
            if (decoded.kind === "AdmitContract" && decoded.recordKey === "thing:result:inv-split.1") {
              clearTimeout(timer);
              s.destroy();
              resolve(true);
              return;
            }
          }
        }
      });
      s.on("error", (err) => { clearTimeout(timer); reject(err); });
    });
    assert.equal(splitReplyOk, true);

    // Good client stays healthy while bad clients trigger protocol failures
    const goodWs = new WebSocket(server.url);
    const nextGood = createFrameQueue(goodWs);
    await new Promise<void>((resolve, reject) => {
      goodWs.addEventListener("open", () => resolve(), { once: true });
      goodWs.addEventListener("error", (e) => reject(e), { once: true });
    });
    for (let i = 0; i < 4; i++) await nextGood(); // 1x SchemaCatalog + 1x AdmitContract + 1x AdmitState + 1x MountSurface

    // Malformed [0xff] ThingWsFrame
    const badWs = new WebSocket(server.url);
    await new Promise<void>((resolve, reject) => {
      badWs.addEventListener("open", () => resolve(), { once: true });
      badWs.addEventListener("error", (e) => reject(e), { once: true });
    });
    const badClosed = new Promise<number>((resolve) => {
      badWs.addEventListener("close", (ev) => resolve(ev.code), { once: true });
    });
    badWs.send(Uint8Array.of(0xff));
    assert.equal(await badClosed, 1002);

    // RFC 6455 strictness probes: RSV1 != 0, fragmented control, >125 control, new data mid-frag
    assert.equal(
      await rawWsConnectExpectCloseCode(server.port, "/ws", [buildMaskedClientWsFrame(0xc2, Uint8Array.of(0x01))]),
      1002,
    );
    assert.equal(
      await rawWsConnectExpectCloseCode(server.port, "/ws", [buildMaskedClientWsFrame(0x09, Uint8Array.of(0x01))]),
      1002,
    );
    assert.equal(
      await rawWsConnectExpectCloseCode(server.port, "/ws", [buildMaskedClientWsFrame(0x89, new Uint8Array(126))]),
      1002,
    );
    assert.equal(
      await rawWsConnectExpectCloseCode(server.port, "/ws", [
        buildMaskedClientWsFrame(0x02, Uint8Array.of(0x01)),
        buildMaskedClientWsFrame(0x82, Uint8Array.of(0x02)),
      ]),
      1002,
    );

    // Second key under same schema emits ONLY 0x03 (NOT duplicate 0x01!)
    assert.equal(
      server.emit(host2, { CpuPct: 55, BarHex: "#38bdf8", StatusLabel: "two", ArcEnd: 1, TopPx: 0 }),
      true,
    );
    const secondKeyFrame = await nextGood();
    assert.equal(secondKeyFrame.kind, "AdmitState");
    if (secondKeyFrame.kind === "AdmitState") {
      assert.equal(secondKeyFrame.recordKey, "host:secondary");
    }

    // Mismatched providerId, non-0x10 binary frame, and text frame each close with 1002
    const mkInv = (id: string, surfaceKey = "thing:surface:ygg.dash.host"): Uint8Array =>
      documentPayloadBytes(
        encodeDocumentPayload(commandInvocationDocument, {
          invocationId: id,
          surfaceKey,
          surfaceVersion: 1,
          command: "ping",
          payload: { schema: EMPTY_PAYLOAD_SCHEMA, bytes: Uint8Array.of(0x90) },
          captured: [],
          client: "c",
          issuedAt: "2026-12-31T19:30:00Z",
          delegation: null,
          source: "btn",
          items: [],
          arg: null,
        }),
      );

    assert.equal(
      await rawWsConnectExpectCloseCode(server.port, "/ws", [
        buildMaskedClientWsFrame(
          0x82,
          encodeWsFrame({ kind: "CommandInvocation", providerId: "evil.other", payload: mkInv("inv-evil") }),
        ),
      ]),
      1002,
    );
    assert.equal(
      await rawWsConnectExpectCloseCode(server.port, "/ws", [
        buildMaskedClientWsFrame(
          0x82,
          encodeWsFrame({ kind: "MountSurface", providerId: "ygg.dash", surfaceKey: "thing:surface:ygg.dash.host" }),
        ),
      ]),
      1002,
    );
    assert.equal(
      await rawWsConnectExpectCloseCode(server.port, "/ws", [
        buildMaskedClientWsFrame(0x81, Buffer.from("hello text frame", "utf8")),
      ]),
      1002,
    );

    // Foreign or unpublished surface_key on 0x10 is denied with CommandResult.Denied
    goodWs.send(
      encodeWsFrame({
        kind: "CommandInvocation",
        providerId: "ygg.dash",
        payload: mkInv("inv-foreign-surface", "thing:surface:other.host"),
      }),
    );
    const foreignReply = await nextGood();
    assert.equal(foreignReply.kind, "AdmitContract");
    if (foreignReply.kind === "AdmitContract") {
      const res = decodeDocumentPayload(commandResultDocument, documentPayloadFromBytes(foreignReply.payload));
      assert.equal(res.invocationId, "inv-foreign-surface");
      assert.equal(res.outcome.kind, "Denied");
    }

    goodWs.send(
      encodeWsFrame({
        kind: "CommandInvocation",
        providerId: "ygg.dash",
        payload: mkInv("inv-unpublished-surface", "thing:surface:ygg.dash.unpublished"),
      }),
    );
    const unpubReply = await nextGood();
    assert.equal(unpubReply.kind, "AdmitContract");
    if (unpubReply.kind === "AdmitContract") {
      const res = decodeDocumentPayload(commandResultDocument, documentPayloadFromBytes(unpubReply.payload));
      assert.equal(res.invocationId, "inv-unpublished-surface");
      assert.equal(res.outcome.kind, "Denied");
    }

    goodWs.send(encodeWsFrame({ kind: "CommandInvocation", providerId: "ygg.dash", payload: mkInv("inv-good") }));

    const reply = await nextGood();
    assert.equal(reply.kind, "AdmitContract");
    if (reply.kind === "AdmitContract") {
      const res = decodeDocumentPayload(commandResultDocument, documentPayloadFromBytes(reply.payload));
      assert.equal(res.invocationId, "inv-good");
      assert.equal(res.outcome.kind, "Completed");
    }

    // Wait briefly to ensure rejected poll.tick fired cleanly without crashing
    await new Promise((r) => setTimeout(r, 40));
    assert.ok(pollErrors.length >= 1);
    goodWs.close();
  } finally {
    await server.close();
  }
});

function rawHttpUpgradeStatus(port: number, headers: string): Promise<string> {
  return new Promise<string>((resolve, reject) => {
    const s = net.connect(port, "127.0.0.1");
    const key = crypto.randomBytes(16).toString("base64");
    s.on("connect", () => {
      s.write(
        `GET /ws HTTP/1.1\r\nHost: 127.0.0.1:${port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n${headers}\r\n`,
      );
    });
    s.once("data", (d) => {
      s.destroy();
      resolve(d.toString("utf8").split("\r\n")[0]);
    });
    s.on("error", reject);
  });
}

test("serveWidget hardens maxClients (503), Origin CSWSH (403), and default poll error logging", async () => {
  const surface = ui.surface({
    providerId: "ygg.dash",
    label: "hardened",
    version: 1,
    title: "Hardened",
    root: ui.col([ui.text("ok")]),
  });

  const loggedErrors: unknown[] = [];
  const origConsoleError = console.error;
  console.error = (...args: unknown[]) => {
    loggedErrors.push(args);
  };

  const server = await serveWidget({
    providerId: "ygg.dash",
    bind: { host: "127.0.0.1", port: 0 },
    maxClients: 2,
    surface,
    poll: {
      intervalMs: 15,
      tick: () => {
        throw new Error("unhandled-poll-err");
      },
    },
  });

  const customOriginServer = await serveWidget({
    providerId: "ygg.dash",
    bind: { host: "127.0.0.1", port: 0 },
    allowedOrigins: ["https://trusted.example", "http://localhost:5173"],
    surface,
  });

  const capServer = await serveWidget({
    providerId: "ygg.dash",
    bind: { host: "127.0.0.1", port: 0 },
    maxClients: 2,
    surface,
  });

  let ws1: WebSocket | null = null;
  let ws2: WebSocket | null = null;
  try {
    // 1. CSWSH Origin checks on default server (absent + exact same-Host allowed; cross-port loopback rejected)
    assert.match(await rawHttpUpgradeStatus(server.port, "Origin: https://evil.example\r\n"), /403 Forbidden/);
    assert.match(await rawHttpUpgradeStatus(server.port, "Origin: null\r\n"), /403 Forbidden/);
    assert.match(await rawHttpUpgradeStatus(server.port, "Origin: http://localhost:5173\r\n"), /403 Forbidden/);
    assert.match(await rawHttpUpgradeStatus(server.port, "Origin: http://localhost:9999\r\n"), /403 Forbidden/);
    assert.match(await rawHttpUpgradeStatus(server.port, "Origin: http://127.0.0.1:9999\r\n"), /403 Forbidden/);
    assert.match(await rawHttpUpgradeStatus(server.port, "Origin: http://[::1]:5173\r\n"), /403 Forbidden/);
    assert.match(await rawHttpUpgradeStatus(server.port, `Origin: https://127.0.0.1:${server.port}\r\n`), /403 Forbidden/);
    assert.match(await rawHttpUpgradeStatus(server.port, `Origin: http://127.0.0.1:${server.port}\r\n`), /101 Switching Protocols/);
    assert.match(await rawHttpUpgradeStatus(server.port, ""), /101 Switching Protocols/);

    // 2. allowedOrigins checks (same-Host + exact allowedOrigins allowed; non-allowed cross-port loopback rejected)
    assert.match(await rawHttpUpgradeStatus(customOriginServer.port, `Origin: http://127.0.0.1:${customOriginServer.port}\r\n`), /101 Switching Protocols/);
    assert.match(await rawHttpUpgradeStatus(customOriginServer.port, "Origin: http://localhost:5173\r\n"), /101 Switching Protocols/);
    assert.match(await rawHttpUpgradeStatus(customOriginServer.port, "Origin: http://localhost:9999\r\n"), /403 Forbidden/);
    assert.match(await rawHttpUpgradeStatus(customOriginServer.port, "Origin: https://evil.example\r\n"), /403 Forbidden/);
    assert.match(await rawHttpUpgradeStatus(customOriginServer.port, "Origin: https://trusted.example\r\n"), /101 Switching Protocols/);

    // 3. maxClients cap (2) -> 3rd client rejected with 503 Service Unavailable
    ws1 = new WebSocket(capServer.url);
    ws2 = new WebSocket(capServer.url);
    const open1 = ws1;
    const open2 = ws2;
    await Promise.all([
      new Promise<void>((res, rej) => {
        open1.addEventListener("open", () => res(), { once: true });
        open1.addEventListener("error", rej, { once: true });
      }),
      new Promise<void>((res, rej) => {
        open2.addEventListener("open", () => res(), { once: true });
        open2.addEventListener("error", rej, { once: true });
      }),
    ]);
    assert.match(await rawHttpUpgradeStatus(capServer.port, ""), /503 Service Unavailable/);

    // 4. Default poll error logging when onPollError is omitted
    await new Promise((r) => setTimeout(r, 40));
    assert.ok(loggedErrors.length >= 1);
  } finally {
    console.error = origConsoleError;
    ws1?.close();
    ws2?.close();
    await server.close();
    await customOriginServer.close();
    await capServer.close();
  }
});

function rawUpgradeThenClose(port: number, mode: "fin" | "destroy"): Promise<string> {
  return new Promise<string>((resolve, reject) => {
    const s = net.connect(port, "127.0.0.1");
    const key = crypto.randomBytes(16).toString("base64");
    let buf = Buffer.alloc(0);
    let settled = false;
    const timer = setTimeout(() => {
      if (!settled) {
        settled = true;
        s.destroy();
        reject(new Error(`Timed out waiting for upgrade in ${mode} test`));
      }
    }, 4000);
    s.on("connect", () => {
      s.write(
        `GET /ws HTTP/1.1\r\nHost: 127.0.0.1:${port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
      );
    });
    s.on("data", (d) => {
      buf = Buffer.concat([buf, d]);
      const headerEnd = buf.indexOf("\r\n\r\n");
      if (headerEnd < 0 || settled) return;
      settled = true;
      clearTimeout(timer);
      const status = buf.subarray(0, headerEnd).toString("utf8").split("\r\n")[0];
      if (mode === "fin") {
        // Pure TCP half-close (FIN without RST); Node allowHalfOpen=true emits "end" only.
        s.end();
      } else {
        s.destroy();
      }
      resolve(status);
    });
    s.on("error", (err) => {
      if (!settled) {
        settled = true;
        clearTimeout(timer);
        reject(err);
      }
    });
  });
}

test("serveWidget maxClients recovers slots on TCP FIN, abrupt destroy, and WS 0x08 close", async () => {
  const surface = ui.surface({
    providerId: "ygg.dash",
    label: "slotrec",
    version: 1,
    title: "Slot Recovery",
    root: ui.col([ui.text("ok")]),
  });
  const server = await serveWidget({
    providerId: "ygg.dash",
    bind: { host: "127.0.0.1", port: 0 },
    maxClients: 2,
    surface,
  });

  try {
    // 1. Two pure TCP FIN clients (allowHalfOpen trap) must release both slots immediately.
    assert.match(await rawUpgradeThenClose(server.port, "fin"), /101 Switching Protocols/);
    assert.match(await rawUpgradeThenClose(server.port, "fin"), /101 Switching Protocols/);
    await new Promise((r) => setTimeout(r, 40));
    assert.match(await rawHttpUpgradeStatus(server.port, ""), /101 Switching Protocols/);

    // 2. Two abrupt destroy() clients must also recover both slots.
    assert.match(await rawUpgradeThenClose(server.port, "destroy"), /101 Switching Protocols/);
    assert.match(await rawUpgradeThenClose(server.port, "destroy"), /101 Switching Protocols/);
    await new Promise((r) => setTimeout(r, 40));
    assert.match(await rawHttpUpgradeStatus(server.port, ""), /101 Switching Protocols/);

    // 3. Two clean WS 0x08 close clients must recover both slots promptly.
    for (let i = 0; i < 2; i++) {
      const ws = new WebSocket(server.url);
      await new Promise<void>((res, rej) => {
        ws.addEventListener("open", () => res(), { once: true });
        ws.addEventListener("error", rej, { once: true });
      });
      await new Promise<void>((res) => {
        ws.addEventListener("close", () => res(), { once: true });
        ws.close();
      });
    }
    await new Promise((r) => setTimeout(r, 40));
    assert.match(await rawHttpUpgradeStatus(server.port, ""), /101 Switching Protocols/);
  } finally {
    await server.close();
  }
});

interface HudTelemetry {
  readonly ScreenX: number;
  readonly ScreenY: number;
  readonly SortDepth: number;
  readonly SearchQuery: string;
  readonly MasterVolume: number;
  readonly ItemId: string;
}

test("H2b-bridge authoring (translate, zOrder, drag, dragging, onChange, onScrub), DragEventPayload, and 3-language parity", () => {
  const hud = ui.state<HudTelemetry>("aetheria.hud.v1", "hud:main", { provider: "aetheria.hud" });

  const surface = ui.surface({
    providerId: "aetheria.hud",
    label: "h2b_parity",
    version: 1,
    title: "H2b Parity",
    commands: [
      "search.submit",
      "search.change",
      "vol.commit",
      "vol.scrub",
      { id: "inv.drag_start", payloadSchema: DRAG_EVENT_SCHEMA },
      { id: "inv.drop", payloadSchema: DRAG_EVENT_SCHEMA },
      { id: "inv.drag_cancel", payloadSchema: DRAG_EVENT_SCHEMA },
    ],
    root: ui.col([
      ui.box({
        position: "Absolute",
        translate: [bind(hud, "ScreenX"), bind(hud, "ScreenY")],
        zOrder: bind(hud, "SortDepth"),
        hitMode: "ignore",
        bg: hex("#0f172a"),
      }),
      ui.textInput({
        initial: bind(hud, "SearchQuery"),
        submit: "search.submit",
        placeholder: "Search...",
        onChange: "search.change",
      }),
      ui.slider({
        min: 0.0,
        max: 1.0,
        step: 0.01,
        value: bind(hud, "MasterVolume"),
        commit: "vol.commit",
        onScrub: "vol.scrub",
      }),
      ui.box({
        hitMode: "dropTarget",
        dragging: { opacity: 0.4 },
        dragOver: { border: { width: 2, fill: hex("#38bdf8") } },
        drag: {
          payload: bind(hud, "ItemId"),
          hideOffSurface: true,
          thresholdPx: 4.0,
          ghostOpacity: 0.6,
          onDragStart: "inv.drag_start",
          onDrop: "inv.drop",
          onCancel: "inv.drag_cancel",
        },
      }),
    ]),
  });

  const actualHex = Buffer.from(documentPayloadBytes(encodeDocumentPayload(surfaceDocumentDocument, surface))).toString("hex");
  const expectedH2bParityHex =
    "98ac61657468657269612e687564aa6832625f70617269747901aa483262205061726974799200989da26e30920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0dc001a92009092019092009092920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920390920390929203909203909292039092039092009094c0c0c0c0920090920490920090920090920190cb0000000000000000cb3ff00000000000009203909090920090920390920390010194c0c094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c0920090949200989da26e31920091c3920091cb3ff0000000000000c0c0920190920090c092920194920093ac61657468657269612e687564af61657468657269612e6875642e7631a86875643a6d61696e9191920091a753637265656e58c0c0920194920093ac61657468657269612e687564af61657468657269612e6875642e7631a86875643a6d61696e9191920091a753637265656e59c0c0920194920093ac61657468657269612e687564af61657468657269612e6875642e7631a86875643a6d61696e9191920091a9536f72744465707468c0c0c0c0c0dc001a92009092019092009092920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920390920390929203909203909292039092039092019094c0c0c0c0920090920490920090920090920190cb0000000000000000cb3ff000000000000092039090909200909203909203900101949200919201940f172accffc094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c092009090c0c0c092069a9da26e32920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0c2920090920091a95365617263682e2e2e920194920093ac61657468657269612e687564af61657468657269612e6875642e7631a86875643a6d61696e9191920091ab5365617263685175657279c0c0920091ad7365617263682e7375626d6974920091ad7365617263682e6368616e6765c0c0c09205989da26e33920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0cb0000000000000000cb3ff0000000000000cb3f847ae147ae147b920194920093ac61657468657269612e687564af61657468657269612e6875642e7631a86875643a6d61696e9191920091ac4d6173746572566f6c756d65c0c0920091aa766f6c2e636f6d6d6974920091a9766f6c2e7363727562c09200989da26e34920091c3920091cb3ff0000000000000c0c092029092009097c0c0c0c099c09292009192019438ccbdccf8ccffcb4000000000000000c0c0c0c0c0c0c099c0c0c0c0cb3fd999999999999ac0c0c0c0c0c0c097920194920093ac61657468657269612e687564af61657468657269612e6875642e7631a86875643a6d61696e9191920091a64974656d4964c0c0c3cb4010000000000000920091a8696e762e64726f70cb3fe3333333333333920091ae696e762e647261675f7374617274920091af696e762e647261675f63616e63656cc0c0dc001a92009092019092009092920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920390920390929203909203909292039092039092009094c0c0c0c0920090920490920090920090920190cb0000000000000000cb3ff00000000000009203909090920090920390920390010194c0c094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c092009090c0c0c0c0c0c09794ad7365617263682e7375626d6974b867616d6563756c742e7468696e67332e656d7074792e763190c094ad7365617263682e6368616e6765b867616d6563756c742e7468696e67332e656d7074792e763190c094aa766f6c2e636f6d6d6974b867616d6563756c742e7468696e67332e656d7074792e763190c094a9766f6c2e7363727562b867616d6563756c742e7468696e67332e656d7074792e763190c094ae696e762e647261675f7374617274bd67616d6563756c742e7468696e67332e647261675f6576656e742e763190c094a8696e762e64726f70bd67616d6563756c742e7468696e67332e647261675f6576656e742e763190c094af696e762e647261675f63616e63656cbd67616d6563756c742e7468696e67332e647261675f6576656e742e763190c090c0";
  assert.equal(actualHex, expectedH2bParityHex);

  const pathDrag = ui.path({
    width: 24,
    height: 24,
    translate: ui.translate(1, 2),
    zOrder: 3,
    dragging: { opacity: 0.5 },
    drag: ui.drag({ payload: "badge", onDrop: "drop" }),
    ops: [ui.circle(12, 12, 10)],
  });
  assert.equal(pathDrag.kind, "Path");
  if (pathDrag.kind === "Path") {
    assert.ok(pathDrag.common.translate);
    assert.ok(pathDrag.common.zOrder);
    assert.ok(pathDrag.common.drag);
    assert.ok(pathDrag.common.states?.dragging);
  }

  const dragEv: DragEventPayload = {
    phase: { kind: "Drop" },
    payload: "item:sword",
    surfaceX: 140,
    surfaceY: 40,
    overSurface: true,
    target: {
      node: "drop_slot",
      items: ["slot_0"],
      x: 100,
      y: 0,
      localX: 40,
      localY: 40,
      width: 100,
      height: 80,
    },
    modifiers: { shift: true, ctrl: false, alt: false, meta: false },
  };
  const encoded = encodeDragEvent(dragEv);
  assert.equal(encoded.schema, DRAG_EVENT_SCHEMA);
  assert.deepEqual(decodeDragEvent(encoded), dragEv);
  assert.throws(() => decodeDragEvent({ schema: "wrong", bytes: encoded.bytes }));
  assert.throws(() => decodeDragEvent({ schema: DRAG_EVENT_SCHEMA, bytes: new Uint8Array(0) }));
});

test("H2c tooltipNode authoring on box/image/button/path resolves auto IDs and round-trips", () => {
  const host = ui.state<HostTelemetry>("ygg.host.v1", "host:main", { provider: "ygg.dash" });
  const surface = ui.surface({
    providerId: "ygg.dash",
    label: "h2c_tips",
    version: 1,
    title: "H2c Tooltips",
    commands: ["equip"],
    root: ui.col([
      ui.box({ tooltipNode: ui.col([ui.text("Box tip"), ui.text(bind(host, "StatusLabel"))]) }),
      ui.image({ catalog: "icons", asset: "sword", alt: "Sword", tooltipNode: ui.text("Image tip") }),
      ui.button("Equip", "equip", { tooltipNode: ui.box([ui.text("Button tip")]) }),
      ui.path({ width: 24, height: 24, ops: [ui.circle(12, 12, 8)], tooltipNode: ui.text("Path tip") }),
    ]),
  });

  assert.equal(surface.root.kind, "Box");
  if (surface.root.kind === "Box") {
    assert.equal(surface.root.common.id, "n0");
    const bx = surface.root.children[0];
    assert.equal(bx.kind, "Box");
    if (bx.kind === "Box") {
      assert.equal(bx.common.id, "n1");
      assert.equal(bx.tooltipNode?.kind, "Box");
      if (bx.tooltipNode?.kind === "Box") {
        assert.equal(bx.tooltipNode.common.id, "n2");
        assert.equal(bx.tooltipNode.children[0].kind, "Text");
        if (bx.tooltipNode.children[0].kind === "Text") {
          assert.equal(bx.tooltipNode.children[0].common.id, "n3");
        }
      }
    }
    const im = surface.root.children[1];
    assert.equal(im.kind, "Image");
    if (im.kind === "Image") assert.equal(im.tooltipNode?.kind, "Text");
    const bt = surface.root.children[2];
    assert.equal(bt.kind, "Button");
    if (bt.kind === "Button") assert.equal(bt.tooltipNode?.kind, "Box");
    const pa = surface.root.children[3];
    assert.equal(pa.kind, "Path");
    if (pa.kind === "Path") assert.equal(pa.tooltipNode?.kind, "Text");
  }

  const encoded = encodeDocumentPayload(surfaceDocumentDocument, surface);
  const decoded = decodeDocumentPayload(surfaceDocumentDocument, encoded);
  assert.deepEqual(decoded, surface);
});

test("H3a gradientUnits and upgraded plot authoring round-trip cleanly", () => {
  interface PlotTelemetry {
    readonly Samples: readonly number[];
    readonly ExtraSamples: readonly number[];
  }
  const host = ui.state<PlotTelemetry>("ygg.plot.v1", "plot:main", { provider: "ygg.dash" });
  const surface = ui.surface({
    providerId: "ygg.dash",
    label: "h3a_parity",
    version: 1,
    title: "H3a Parity",
    root: ui.col({
      bg: linearGrad(0, 0, 1, 1, [[0, "#0f172a"], [1, "#1e293b"]]),
      border: {
        width: 1,
        fill: radialGrad(0.5, 0.5, 0.5, [[0, "#38bdf8"], [1, "#0ea5e9"]], { units: "userSpace" }),
      },
    }, [
      ui.plot({
        series: bind(host, "Samples"),
        mark: "Area",
        width: pct(100),
        height: 48,
        strokePaint: hex("#38bdf8"),
        fillPaint: linearGrad(0, 0, 0, 1, [[0, rgba(56, 189, 248, 140)], [1, rgba(56, 189, 248, 10)]]),
        strokeWidth: 2,
        glow: { offsetX: 0, offsetY: 0, blurPx: 5, color: rgba(56, 189, 248, 145) },
        guides: rgba(125, 211, 252, 28),
        peakMarker: true,
        extraSeries: [
          {
            series: bind(host, "ExtraSamples"),
            mark: "Line",
            strokePaint: hex("#fbbf24"),
            strokeWidth: 1.5,
          },
        ],
      }),
    ]),
  });

  assert.equal(surface.root.kind, "Box");
  if (surface.root.kind === "Box") {
    assert.equal(surface.root.paint.background?.kind, "Gradient");
    if (surface.root.paint.background?.kind === "Gradient") {
      assert.equal(surface.root.paint.background.gradientKind.units, null);
    }
    assert.equal(surface.root.paint.border?.fill.kind, "Gradient");
    if (surface.root.paint.border?.fill.kind === "Gradient") {
      assert.deepEqual(surface.root.paint.border.fill.gradientKind.units, { kind: "UserSpace" });
    }
    const plt = surface.root.children[0];
    assert.equal(plt.kind, "Plot");
    if (plt.kind === "Plot") {
      assert.ok(plt.strokePaint);
      assert.ok(plt.fillPaint);
      assert.ok(plt.strokeWidth);
      assert.ok(plt.glow);
      assert.ok(plt.guideColor);
      assert.equal(plt.peakMarker, true);
      assert.equal(plt.extraSeries?.length, 1);
    }
  }

  const encoded = encodeDocumentPayload(surfaceDocumentDocument, surface);
  const decoded = decodeDocumentPayload(surfaceDocumentDocument, encoded);
  assert.deepEqual(decoded, surface);
});

test("H3b styleClass, :selected, and TextNode.ellipsis round-trip cleanly", () => {
  const host = ui.state<HostTelemetry>("ygg.host.v1", "host:main", { provider: "ygg.dash" });
  const surface = ui.surface({
    providerId: "ygg.dash",
    label: "h3b_parity",
    version: 1,
    title: "H3b Parity",
    commands: ["select_tab"],
    styles: {
      "tab-btn": {
        base: { cursor: "pointer", bg: hex("#0f172a"), radius: 6 },
        hover: { bg: hex("#1f3b5c"), border: { width: 1, fill: hex("#7dd3fc99") } },
        selected: { bg: rgba(56, 189, 248, 36), border: { width: 1, fill: rgba(125, 211, 252, 190) } },
        active: { bg: hex("#0f2540") },
      },
    },
    root: ui.col([
      ui.button(
        [ui.text(bind(host, "StatusLabel"), { wrap: false, ellipsis: true })],
        "select_tab",
        {
          styleClass: "tab-btn",
          selected: true,
          selectedStyle: { opacity: 0.9 },
        },
      ),
    ]),
  });

  assert.equal(surface.styles?.length, 1);
  assert.equal(surface.root.kind, "Box");
  if (surface.root.kind === "Box") {
    const btn = surface.root.children[0];
    assert.equal(btn.kind, "Button");
    if (btn.kind === "Button") {
      assert.equal(btn.common.styleClass, "tab-btn");
      assert.deepEqual(btn.common.selected, { kind: "Const", value: true });
      assert.ok(btn.common.states?.selected);
      const lbl = btn.content[0];
      assert.equal(lbl.kind, "Text");
      if (lbl.kind === "Text") {
        assert.equal(lbl.ellipsis, true);
      }
    }
  }

  const encoded = encodeDocumentPayload(surfaceDocumentDocument, surface);
  const decoded = decodeDocumentPayload(surfaceDocumentDocument, encoded);
  assert.deepEqual(decoded, surface);
});

interface ParityMetrics {
  readonly Name: string;
  readonly CpuPct: number;
  readonly Samples: readonly number[];
  readonly Mode: string;
  readonly AlertCount: number;
}

test("H3d TypedBind<T> compile-time negative assertions and ValueTransform helpers", () => {
  const metrics = ui.state<ParityMetrics>("demo.metrics.v1", "metrics:main", {
    provider: "demo.dash",
    fields: {
      Name: "string",
      CpuPct: "f64",
      Samples: { list: "f64" },
      Mode: "string",
      AlertCount: "i64",
    },
  });

  // Compile-time @ts-expect-error assertions: verified by tsc -p tsconfig.test.json
  if (false as boolean) {
    // @ts-expect-error TypedBind<number> cannot be passed to ui.text without format
    ui.text(bind(metrics, "CpuPct"));
    // @ts-expect-error TypedBind<string> cannot be passed to px()
    px(bind(metrics, "Name"));
    // @ts-expect-error Bare TypedBind<number> cannot be passed to BoxInput.width without px/pct/fr
    ui.box({ width: bind(metrics, "CpuPct") });
    // @ts-expect-error TypedBind<string> cannot be passed to NodeCommonInput.visible
    ui.box({ visible: bind(metrics, "Name") });
    // @ts-expect-error TypedBind<number> cannot be passed to SeriesInput
    ui.plot({ series: bind(metrics, "CpuPct") });
    // @ts-expect-error TypedBind<number> cannot be passed to Button arg
    ui.button("Go", "cmd", { arg: bind(metrics, "CpuPct") });
    // @ts-expect-error TypedBind<number> cannot be passed to TextInput initial
    ui.textInput({ initial: bind(metrics, "CpuPct"), submit: "cmd" });
    // @ts-expect-error TypedBind<number> cannot be passed to BoxInput bg without thresholdColor
    ui.box({ bg: bind(metrics, "CpuPct") });
  }

  // Positive type-checked transforms, formats, px/pct/fr, itemBind, and mutual exclusion checks
  const pctDim = pct(bind(metrics, "CpuPct"));
  const frDim = fr(bind(metrics, "AlertCount"));
  assert.equal(pctDim.kind, "Percent");
  assert.equal(frDim.kind, "Fr");

  const dur = formatDuration(bind(metrics, "AlertCount"));
  const ts = formatTimestamp(bind(metrics, "AlertCount"));
  const aff = formatAffix(bind(metrics, "Name"), "[", "]");
  const col = asColor(bind(metrics, "Name"));
  const itemStr = itemBind<string>("label");
  assert.equal(dur.format?.kind, "Duration");
  assert.equal(ts.format?.kind, "Timestamp");
  assert.equal(aff.format?.kind, "Affix");
  assert.equal(col.source.kind, "Record");
  assert.equal(itemStr.source.kind, "Item");

  assert.throws(() => mapRange(formatNumber(bind(metrics, "CpuPct"), 1) as never, 0, 1, 0, 10));
  assert.throws(() => formatNumber(mapRange(bind(metrics, "CpuPct"), 0, 100, 0, 1), 1));
  assert.throws(() => gt(mapRange(bind(metrics, "CpuPct"), 0, 100, 0, 1), 0.5));
  assert.throws(() => thresholdColor(bind(metrics, "CpuPct"), { kind: "Token", name: "accent" }, []));
  assert.throws(() => mapRange(bind(metrics, "CpuPct"), 50, 50, 0, 1), RangeError);
  assert.throws(() => asColor(formatAffix(bind(metrics, "Name"), "[", "]")));
  assert.throws(() => asColor(eqStr(bind(metrics, "Mode"), "live") as never));

  assert.equal(gte(bind(metrics, "CpuPct"), 50).transform?.kind, "CompareBool");
  assert.equal(lt(bind(metrics, "CpuPct"), 50).transform?.kind, "CompareBool");
  assert.equal(eqNum(bind(metrics, "AlertCount"), 0).transform?.kind, "CompareBool");
  assert.equal(neqNum(bind(metrics, "AlertCount"), 0).transform?.kind, "CompareBool");
  assert.equal(eqStr(bind(metrics, "Mode"), "live").transform?.kind, "StringEq");
  assert.equal(neqStr(bind(metrics, "Mode"), "live").transform?.kind, "StringEq");
});

test("H3d explicit FieldType catalog emission in serveWidget (no sample-sniffing)", async () => {
  interface TypedRecord {
    readonly Label: string;
    readonly Count: number;
    readonly Ratio: number;
    readonly Enabled: boolean;
    readonly Blob: Uint8Array;
    readonly Series: readonly number[];
    readonly Tags: readonly string[];
  }

  const stateRef = ui.state<TypedRecord>("demo.typed.v1", "typed:1", {
    provider: "demo.typed",
    fields: {
      Label: "string",
      Count: "i64",
      Ratio: "f64",
      Enabled: "bool",
      Blob: "bytes",
      Series: { list: "f64" },
      Tags: { list: "string" },
    },
  });

  const unannotated = ui.state<{ A: number }>("demo.unannotated.v1", "u:1", { provider: "demo.typed" });
  const emptyFields = ui.state<Record<string, unknown>>("demo.empty.v1", "e:1", {
    provider: "demo.typed",
    fields: {},
  });
  const bothFieldsAndMembers = ui.state<{ A: number }>("demo.both.v1", "b:1", {
    provider: "demo.typed",
    fields: { A: "i64" },
    members: [
      {
        slot: 0,
        memberName: "A",
        typeName: "System.Int64",
        isReference: false,
        isMany: false,
        targetSchemaName: null,
        isName: false,
        indexAlias: null,
      },
    ],
  });
  const goodRef = ui.state<{ Good: number; Name: string }>("demo.good.v1", "g:1", {
    provider: "demo.typed",
    fields: { Good: "i64", Name: "string" },
  });
  const duplicateSlotRef = ui.state<{ A: number; B: number }>("demo.dupslot.v1", "ds:1", {
    provider: "demo.typed",
    members: [
      { slot: 0, memberName: "A", typeName: "System.Int64" },
      { slot: 0, memberName: "B", typeName: "System.Int64" },
    ],
  });

  const surface = ui.surface({
    providerId: "demo.typed",
    label: "typed",
    version: 1,
    title: "Typed",
    root: ui.col([ui.text(bind(stateRef, "Label"))]),
  });

  await assert.rejects(
    () =>
      serveWidget({
        providerId: "demo.typed",
        bind: { host: "127.0.0.1", port: 0 },
        surface,
        states: [{ ref: unannotated, initial: { A: 0 } }],
      }),
    /must declare explicit 'fields', 'members', or 'codec'/,
  );

  await assert.rejects(
    () =>
      serveWidget({
        providerId: "demo.typed",
        bind: { host: "127.0.0.1", port: 0 },
        surface,
        states: [{ ref: emptyFields, initial: {} }],
      }),
    /empty 'fields'/,
  );

  await assert.rejects(
    () =>
      serveWidget({
        providerId: "demo.typed",
        bind: { host: "127.0.0.1", port: 0 },
        surface,
        states: [{ ref: bothFieldsAndMembers, initial: { A: 1 } }],
      }),
    /cannot declare both 'fields' and 'members'/,
  );

  await assert.rejects(
    () =>
      serveWidget({
        providerId: "demo.typed",
        bind: { host: "127.0.0.1", port: 0 },
        surface,
        states: [{ ref: goodRef, initial: { Good: 42, Typo: "oops" } as never }],
      }),
    /Unknown field 'Typo'/,
  );

  await assert.rejects(
    () =>
      serveWidget({
        providerId: "demo.typed",
        bind: { host: "127.0.0.1", port: 0 },
        surface,
        states: [{ ref: goodRef, initial: { Good: 42 } as never }],
      }),
    /Missing required field 'Name'/,
  );

  await assert.rejects(
    () =>
      serveWidget({
        providerId: "demo.typed",
        bind: { host: "127.0.0.1", port: 0 },
        surface,
        states: [{ ref: duplicateSlotRef, initial: { A: 1, B: 2 } }],
      }),
    /duplicate slot 0/,
  );

  const sparseRef = ui.state<{ First: number; Third: string }>("demo.sparse.v1", "sparse:1", {
    provider: "demo.typed",
    members: [
      { slot: 0, memberName: "First", typeName: "System.Int64" },
      { slot: 2, memberName: "Third", typeName: "System.String" },
    ],
  });

  const server = await serveWidget({
    providerId: "demo.typed",
    bind: { host: "127.0.0.1", port: 0 },
    surface,
    states: [
      {
        ref: stateRef,
        initial: {
          Label: "ok",
          Count: 0,
          Ratio: 0, // integer 0 at runtime must still emit System.Double via explicit FieldType!
          Enabled: true,
          Blob: Uint8Array.of(1, 2),
          Series: [1.5, 2.5],
          Tags: ["a", "b"],
        },
      },
      {
        ref: sparseRef,
        initial: { First: 42, Third: "two" },
      },
    ],
  });

  const ws = new WebSocket(server.url);
  const nextFrame = createFrameQueue(ws);
  try {
    await new Promise<void>((resolve, reject) => {
      ws.addEventListener("open", () => resolve(), { once: true });
      ws.addEventListener("error", (e) => reject(e), { once: true });
    });

    // 2x SchemaCatalog + 1x AdmitContract + 2x AdmitState = 5 initial frames
    const cat = await nextFrame();
    assert.equal(cat.kind, "SchemaCatalog");
    if (cat.kind === "SchemaCatalog") {
      assert.equal(cat.schemaName, "demo.typed.v1");
      assert.deepEqual(
        cat.members.map((m) => ({
          slot: m.slot,
          memberName: m.memberName,
          typeName: m.typeName,
          isMany: m.isMany,
        })),
        [
          { slot: 0, memberName: "Label", typeName: "System.String", isMany: false },
          { slot: 1, memberName: "Count", typeName: "System.Int64", isMany: false },
          { slot: 2, memberName: "Ratio", typeName: "System.Double", isMany: false },
          { slot: 3, memberName: "Enabled", typeName: "System.Boolean", isMany: false },
          { slot: 4, memberName: "Blob", typeName: "System.Byte[]", isMany: false },
          { slot: 5, memberName: "Series", typeName: "System.Double", isMany: true },
          { slot: 6, memberName: "Tags", typeName: "System.String", isMany: true },
        ],
      );
    }
    await nextFrame(); // sparseRef SchemaCatalog
    await nextFrame(); // SurfaceDocument AdmitContract
    await nextFrame(); // stateRef AdmitState
    const sparseState = await nextFrame();
    assert.equal(sparseState.kind, "AdmitState");
    if (sparseState.kind === "AdmitState") {
      assert.equal(sparseState.schemaName, "demo.sparse.v1");
      assert.deepEqual(sparseState.payload, encodeStateValues([42, null, "two"]));
    }
    const mountFrame = await nextFrame();
    assert.equal(mountFrame.kind, "MountSurface");

    assert.throws(
      () => server.emit(sparseRef, { First: 1, Typo: "bad" } as never),
      /Unknown field 'Typo'/,
    );
  } finally {
    ws.close();
    await server.close();
  }
});

test("H3d cross-language parity: TS surface with ValueTransform, Button.arg, StyleClass, :selected, and PlotNode matches C# bytes", () => {
  const metrics = ui.state<ParityMetrics>("demo.metrics.v1", "metrics:main", {
    provider: "demo.dash",
    fields: {
      Name: "string",
      CpuPct: "f64",
      Samples: { list: "f64" },
      Mode: "string",
      AlertCount: "i64",
    },
  });

  const surface = ui.surface({
    providerId: "demo.dash",
    label: "h3d_parity",
    version: 1,
    title: "H3d Parity",
    commands: ["set_mode"],
    styles: {
      pill: {
        base: { cursor: "pointer", bg: hex("#0f172a"), radius: 6.0 },
        hover: { bg: hex("#1f3b5c") },
        selected: { border: { width: 1.0, fill: hex("#38bdf8") } },
      },
    },
    root: ui.col(
      {
        padding: 12.0,
        gap: 8.0,
        width: px(mapRange(bind(metrics, "CpuPct"), 0.0, 100.0, 120.0, 360.0)),
      },
      [
        ui.text(bind(metrics, "Name"), { wrap: false, ellipsis: true }),
        ui.text(formatNumber(bind(metrics, "CpuPct"), 1, false, "%")),
        ui.text(formatNumber(bind(metrics, "AlertCount"), 0), {
          visible: gt(bind(metrics, "AlertCount"), 0),
        }),
        ui.plot({
          series: bind(metrics, "Samples"),
          mark: "Area",
          width: pct(100.0),
          height: px(40.0),
          strokePaint: thresholdColor(bind(metrics, "CpuPct"), "#38bdf8", [
            [80.0, "#fbbf24"],
            [95.0, "#fb7185"],
          ]),
          fillPaint: linearGrad(0.0, 0.0, 0.0, 1.0, [
            [0.0, "#38bdf88c"],
            [1.0, "#38bdf80a"],
          ]),
          strokeWidth: 2.0,
          glow: { offsetX: 0.0, offsetY: 0.0, blurPx: 5.0, color: rgba(56, 189, 248, 145) },
          guides: rgba(125, 211, 252, 28),
          peakMarker: true,
          extraSeries: [
            ui.plotSeries({
              series: bind(metrics, "Samples"),
              mark: "Line",
              strokePaint: hex("#fbbf24"),
              strokeWidth: 1.5,
            }),
          ],
        }),
        ui.button("Live", "set_mode", {
          arg: "live",
          selected: eqStr(bind(metrics, "Mode"), "live"),
          styleClass: "pill",
        }),
        ui.button("Muted", "set_mode", {
          arg: "muted",
          selected: neqStr(bind(metrics, "Mode"), "live"),
          visible: lte(bind(metrics, "CpuPct"), 99.0),
          styleClass: "pill",
        }),
      ],
    ),
  });

  const actualHex = Buffer.from(documentPayloadBytes(encodeDocumentPayload(surfaceDocumentDocument, surface))).toString("hex");
  const expectedCSharpHex =
    "98a964656d6f2e64617368aa6833645f70617269747901aa483364205061726974799200989da26e30920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0dc001a92009092019092009092920091920091cb4020000000000000920091920091cb402000000000000094920091920091cb4028000000000000920091920091cb4028000000000000920091920091cb4028000000000000920091920091cb402800000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920091920194920093a964656d6f2e64617368af64656d6f2e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a6437075506374c0920095cb0000000000000000cb4059000000000000cb405e000000000000cb4076800000000000c3920390929203909203909292039092039092009094c0c0c0c0920090920490920090920090920190cb0000000000000000cb3ff00000000000009203909090920090920390920390010194c0c094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c09200909692019b9da26e31920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920194920093a964656d6f2e64617368af64656d6f2e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a44e616d65c0c0a4626f6479c2c0c29090c0c3c092019b9da26e32920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920194920093a964656d6f2e64617368af64656d6f2e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a643707550637492009301c2a125c0a4626f6479c3c0c29090c0c0c092019b9da26e33920194920093a964656d6f2e64617368af64656d6f2e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091aa416c657274436f756e74c0920292920090cb0000000000000000920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920194920093a964656d6f2e64617368af64656d6f2e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091aa416c657274436f756e7492009300c2c0c0a4626f6479c3c0c29090c0c0c0920adc00129da26e34920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c094920093a964656d6f2e64617368af64656d6f2e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a753616d706c6573c0c0920290c0c0c0c0920191920091cb4059000000000000920091920091cb4044000000000000c0c0920091920294920093a964656d6f2e64617368af64656d6f2e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a6437075506374c09201929438ccbdccf8ccff9292cb405400000000000094ccfbccbf24ccff92cb4057c0000000000094ccfb71cc85ccff920192920095cb0000000000000000cb0000000000000000cb0000000000000000cb3ff0000000000000c09292cb000000000000000092019438ccbdccf8cc8c92cb3ff000000000000092019438ccbdccf80a920091cb400000000000000094920091cb0000000000000000920091cb0000000000000000920091cb401400000000000092019438ccbdccf8cc919201947dccd3ccfc1cc3919594920093a964656d6f2e64617368af64656d6f2e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a753616d706c6573c0c0920090920091920194ccfbccbf24ccffc0920091cb3ff80000000000009203979da26e35920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0920194920093a964656d6f2e64617368af64656d6f2e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a44d6f6465c0920392a46c697665c2a470696c6c9192019b9da26e36920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920091a44c697665a4626f6479c3c0c29090c0c0c0920091a87365745f6d6f6465920091c3c0c0920091a46c6976659203979da26e37920194920093a964656d6f2e64617368af64656d6f2e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a6437075506374c0920292920390cb4058c00000000000920091cb3ff0000000000000c0c0920090920090c0c0c0c0920194920093a964656d6f2e64617368af64656d6f2e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a44d6f6465c0920392a46c697665c3a470696c6c9192019b9da26e38920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920091a54d75746564a4626f6479c3c0c29090c0c0c0920091a87365745f6d6f6465920091c3c0c0920091a56d75746564c0c0c09194a87365745f6d6f6465b867616d6563756c742e7468696e67332e656d7074792e763190c0909193a470696c6c999200919201940f172accffc094cb4018000000000000cb4018000000000000cb4018000000000000cb4018000000000000c0c0c0c0c092019097999200919201941f3b5cccffc0c0c0c0c0c0c0c0c0c0c0c0c099c09292009192019438ccbdccf8ccffcb3ff0000000000000c0c0c0c0c0c0c0";
  assert.equal(actualHex, expectedCSharpHex);
});

function rawHttpUpgradeResponse(port: number, rawRequest: string): Promise<string> {
  return new Promise<string>((resolve, reject) => {
    const s = net.connect(port, "127.0.0.1");
    s.on("connect", () => {
      s.write(rawRequest);
    });
    s.once("data", (d) => {
      s.destroy();
      resolve(d.toString("utf8"));
    });
    s.on("error", reject);
  });
}

test("serveWidget H5b: RFC 6455 upgrade headers, runtime FieldType validation, and write backpressure cap", async () => {
  interface StrictState {
    readonly Ratio: number;
    readonly Count: number;
    readonly Enabled: boolean;
    readonly Label: string;
    readonly Blob: Uint8Array;
    readonly Meta: { readonly ok: boolean };
    readonly Items: readonly number[];
  }

  const strictRef = ui.state<StrictState>("demo.strict.v1", "strict:1", {
    provider: "demo.h5b",
    fields: {
      Ratio: "f64",
      Count: "i64",
      Enabled: "bool",
      Label: "string",
      Blob: "bytes",
      Meta: "object",
      Items: { list: "f64" },
    },
  });

  const surface = ui.surface({
    providerId: "demo.h5b",
    label: "h5b",
    version: 1,
    title: "H5b",
    root: ui.col([ui.text(bind(strictRef, "Label"))]),
  });

  const validInitial: StrictState = {
    Ratio: 0.5,
    Count: 7,
    Enabled: true,
    Label: "ok",
    Blob: Uint8Array.of(1, 2, 3),
    Meta: { ok: true },
    Items: [1.0, 2.5],
  };

  // Runtime FieldType rejection on initial state
  await assert.rejects(
    () =>
      serveWidget({
        providerId: "demo.h5b",
        bind: { host: "127.0.0.1", port: 0 },
        surface,
        states: [{ ref: strictRef, initial: { ...validInitial, Ratio: "bad" as never } }],
      }),
    (err: unknown) => err instanceof TypeError && /demo\.strict\.v1\.Ratio/.test(err.message),
  );
  await assert.rejects(
    () =>
      serveWidget({
        providerId: "demo.h5b",
        bind: { host: "127.0.0.1", port: 0 },
        surface,
        states: [{ ref: strictRef, initial: { ...validInitial, Ratio: Number.NaN } }],
      }),
    (err: unknown) => err instanceof TypeError && /demo\.strict\.v1\.Ratio/.test(err.message),
  );
  await assert.rejects(
    () =>
      serveWidget({
        providerId: "demo.h5b",
        bind: { host: "127.0.0.1", port: 0 },
        surface,
        states: [{ ref: strictRef, initial: { ...validInitial, Count: 1.5 } }],
      }),
    (err: unknown) => err instanceof TypeError && /demo\.strict\.v1\.Count/.test(err.message),
  );
  await assert.rejects(
    () =>
      serveWidget({
        providerId: "demo.h5b",
        bind: { host: "127.0.0.1", port: 0 },
        surface,
        states: [{ ref: strictRef, initial: { ...validInitial, Items: [1.0, "oops" as never] } }],
      }),
    (err: unknown) => err instanceof TypeError && /demo\.strict\.v1\.Items\[1\]/.test(err.message),
  );

  const server = await serveWidget({
    providerId: "demo.h5b",
    bind: { host: "127.0.0.1", port: 0 },
    surface,
    states: [{ ref: strictRef, initial: validInitial }],
  });

  try {
    // 1. Runtime FieldType rejection on emit() (including signed i64 bounds & plain-object checks)
    assert.equal(server.emit(strictRef, { ...validInitial, Count: 9223372036854775807n as unknown as number }), true);
    assert.equal(server.emit(strictRef, { ...validInitial, Count: -9223372036854775808n as unknown as number }), true);
    assert.equal(server.emit(strictRef, { ...validInitial, Meta: Object.assign(Object.create(null), { ok: true }) }), true);
    assert.throws(
      () => server.emit(strictRef, { ...validInitial, Count: 9223372036854775808n as unknown as number }),
      (err: unknown) => err instanceof TypeError && /demo\.strict\.v1\.Count/.test(err.message),
    );
    assert.throws(
      () => server.emit(strictRef, { ...validInitial, Count: -9223372036854775809n as unknown as number }),
      (err: unknown) => err instanceof TypeError && /demo\.strict\.v1\.Count/.test(err.message),
    );
    assert.throws(
      () => server.emit(strictRef, { ...validInitial, Enabled: "yes" as never }),
      (err: unknown) => err instanceof TypeError && /demo\.strict\.v1\.Enabled/.test(err.message),
    );
    assert.throws(
      () => server.emit(strictRef, { ...validInitial, Blob: [1, 2] as never }),
      (err: unknown) => err instanceof TypeError && /demo\.strict\.v1\.Blob/.test(err.message),
    );
    for (const nonPlain of [["not-obj"], new Uint8Array(1), new Date(), new Map()]) {
      assert.throws(
        () => server.emit(strictRef, { ...validInitial, Meta: nonPlain as never }),
        (err: unknown) => err instanceof TypeError && /demo\.strict\.v1\.Meta/.test(err.message),
      );
    }

    // 2. RFC 6455 upgrade headers: missing/wrong Sec-WebSocket-Version -> 426 + Sec-WebSocket-Version: 13
    const key = crypto.randomBytes(16).toString("base64");
    const missingVer = await rawHttpUpgradeResponse(
      server.port,
      `GET /ws HTTP/1.1\r\nHost: 127.0.0.1:${server.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\n\r\n`,
    );
    assert.match(missingVer, /^HTTP\/1\.1 426 Upgrade Required/);
    assert.match(missingVer, /Sec-WebSocket-Version: 13/i);

    const wrongVer = await rawHttpUpgradeResponse(
      server.port,
      `GET /ws HTTP/1.1\r\nHost: 127.0.0.1:${server.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 8\r\n\r\n`,
    );
    assert.match(wrongVer, /^HTTP\/1\.1 426 Upgrade Required/);
    assert.match(wrongVer, /Sec-WebSocket-Version: 13/i);

    // Missing Connection: Upgrade -> 400 Bad Request; keep-alive, Upgrade -> 101
    const missingConn = await rawHttpUpgradeResponse(
      server.port,
      `GET /ws HTTP/1.1\r\nHost: 127.0.0.1:${server.port}\r\nUpgrade: websocket\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
    );
    assert.match(missingConn, /^HTTP\/1\.1 400 Bad Request/);

    const multiConn = await rawHttpUpgradeResponse(
      server.port,
      `GET /ws HTTP/1.1\r\nHost: 127.0.0.1:${server.port}\r\nUpgrade: websocket\r\nConnection: keep-alive, Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
    );
    assert.match(multiConn, /^HTTP\/1\.1 101 Switching Protocols/);

    // Duplicate Origin & userinfo Origin -> 403 Forbidden
    const dupOrigin = await rawHttpUpgradeResponse(
      server.port,
      `GET /ws HTTP/1.1\r\nHost: 127.0.0.1:${server.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\nOrigin: http://localhost:3000\r\nOrigin: http://localhost:3000\r\n\r\n`,
    );
    assert.match(dupOrigin, /^HTTP\/1\.1 403 Forbidden/);

    // Strict RFC 6455 Origin checks: reject path/query/fragment/backslash/control/octal/decimal aliases
    for (const badOrigin of [
      "http://user@localhost:3000",
      "http://localhost:3000/path",
      "http://localhost:3000?q=1",
      "http://localhost:3000#frag",
      "http://localhost:3000\\evil",
      "http://loc\talhost:3000",
      "http://0177.0.0.1:3000",
      "http://2130706433:3000",
    ]) {
      const resp = await rawHttpUpgradeResponse(
        server.port,
        `GET /ws HTTP/1.1\r\nHost: 127.0.0.1:${server.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\nOrigin: ${badOrigin}\r\n\r\n`,
      );
      assert.match(resp, /^HTTP\/1\.1 403 Forbidden/, `expected 403 for Origin: ${badOrigin}`);
    }

    // 3. Backpressure guard: single > 4 MiB frame on idle reader succeeds; queued > 16 MiB
    //    (writableLength + bytes.length > MAX_WRITE_BUFFER_BYTES) drops client & frees slot.
    const bpServer = await serveWidget({
      providerId: "demo.h5b",
      bind: { host: "127.0.0.1", port: 0 },
      maxClients: 1,
      surface,
      states: [{ ref: strictRef, initial: validInitial }],
    });
    try {
      const ws = new WebSocket(bpServer.url);
      const nextBp = createFrameQueue(ws);
      await new Promise<void>((resolve, reject) => {
        ws.addEventListener("open", () => resolve(), { once: true });
        ws.addEventListener("error", reject, { once: true });
      });
      for (let i = 0; i < 4; i++) await nextBp();

      // Single 5 MiB frame (> 4 MiB, < 16 MiB) on idle reader succeeds cleanly
      bpServer.emit(strictRef, { ...validInitial, Blob: new Uint8Array(5 * 1024 * 1024) });
      const okFrame = await nextBp();
      assert.equal(okFrame.kind, "AdmitState");

      // While client is connected (maxClients: 1), another client gets 503
      const capped = await rawHttpUpgradeResponse(
        bpServer.port,
        `GET /ws HTTP/1.1\r\nHost: 127.0.0.1:${bpServer.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
      );
      assert.match(capped, /^HTTP\/1\.1 503 Service Unavailable/);

      // Synchronous 3.5 MiB burst fills the OS kernel loopback window & trips 16 MiB MAX_WRITE_BUFFER_BYTES -> drops socket & frees slot.
      const closed = new Promise<void>((resolve) => {
        ws.addEventListener("close", () => resolve(), { once: true });
        ws.addEventListener("error", () => resolve(), { once: true });
      });
      const burstBlob = new Uint8Array(3584 * 1024);
      for (let i = 1; i <= 16; i++) {
        burstBlob[0] = i;
        bpServer.emit(strictRef, { ...validInitial, Blob: burstBlob });
      }
      await Promise.race([
        closed,
        new Promise<never>((_, rej) =>
          setTimeout(() => rej(new Error("Timed out waiting for backpressure close")), 3000),
        ),
      ]);

      // Slot is freed immediately after cleanup
      const recovered = await rawHttpUpgradeResponse(
        bpServer.port,
        `GET /ws HTTP/1.1\r\nHost: 127.0.0.1:${bpServer.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
      );
      assert.match(recovered, /^HTTP\/1\.1 101 Switching Protocols/);
    } finally {
      await bpServer.close();
    }
  } finally {
    await server.close();
  }
});

test("serveWidget H6a: atomic emit cache, startup pre-encode, 1011 provider error, empty surfaces deny, member slot cap", async () => {
  interface BlobState {
    readonly Data: Uint8Array;
  }

  // 1. members slot > 4096 rejected cleanly
  const oversizedSlotRef = ui.state<{ A: number }>("demo.slotcap.v1", "slot:1", {
    provider: "demo.h6a",
    members: [{ slot: 4097, memberName: "A", typeName: "System.Int64" }],
  });
  const baseSurface = ui.surface({
    providerId: "demo.h6a",
    label: "main",
    version: 1,
    title: "H6a",
    commands: ["act"],
    root: ui.col([ui.text("ok")]),
  });

  await assert.rejects(
    () =>
      serveWidget({
        providerId: "demo.h6a",
        bind: { host: "127.0.0.1", port: 0 },
        surface: baseSurface,
        states: [{ ref: oversizedSlotRef, initial: { A: 1 } }],
      }),
    /exceeds valid range 0\.\.=4096/,
  );

  // 2. Startup pre-encode rejects oversized initial state before listening
  const blobRef = ui.state<BlobState>("demo.blob.v1", "blob:1", {
    provider: "demo.h6a",
    fields: { Data: "bytes" },
  });
  const newBlobRef = ui.state<BlobState>("demo.newblob.v1", "blob:new", {
    provider: "demo.h6a",
    fields: { Data: "bytes" },
  });
  await assert.rejects(
    () =>
      serveWidget({
        providerId: "demo.h6a",
        bind: { host: "127.0.0.1", port: 0 },
        surface: baseSurface,
        states: [{ ref: blobRef, initial: { Data: new Uint8Array(MAX_WS_FRAME_BYTES) } }],
      }),
    /exceeds/,
  );

  // 3. Oversized emit does NOT poison cache (existing key & brand-new key/schema)
  const initialBlob = Uint8Array.of(1, 2, 3);
  const atomicServer = await serveWidget({
    providerId: "demo.h6a",
    bind: { host: "127.0.0.1", port: 0 },
    surface: baseSurface,
    states: [{ ref: blobRef, initial: { Data: initialBlob } }],
  });
  try {
    assert.throws(
      () => atomicServer.emit(blobRef, { Data: new Uint8Array(MAX_WS_FRAME_BYTES) }),
      /exceeds/,
    );
    // Cache for existing key was not poisoned: re-emitting initialBlob still returns false
    assert.equal(atomicServer.emit(blobRef, { Data: initialBlob }), false);

    // Oversized emit on brand-new schema/key does not poison stateSchemas or states
    assert.throws(
      () => atomicServer.emit(newBlobRef, { Data: new Uint8Array(MAX_WS_FRAME_BYTES) }),
      /exceeds/,
    );

    const ws = new WebSocket(atomicServer.url);
    const next = createFrameQueue(ws);
    await new Promise<void>((res, rej) => {
      ws.addEventListener("open", () => res(), { once: true });
      ws.addEventListener("error", rej, { once: true });
    });
    // Only 4 initial frames: blobRef SchemaCatalog, baseSurface AdmitContract, blobRef AdmitState, MountSurface (no newBlobRef leaked!)
    const f1 = await next();
    const f2 = await next();
    const f3 = await next();
    const f4 = await next();
    assert.equal(f1.kind, "SchemaCatalog");
    assert.equal(f2.kind, "AdmitContract");
    assert.equal(f3.kind, "AdmitState");
    assert.equal(f4.kind, "MountSurface");

    // Subsequent valid emit on newBlobRef emits SchemaCatalog + AdmitState
    assert.equal(atomicServer.emit(newBlobRef, { Data: Uint8Array.of(9, 8) }), true);
    const cat = await next();
    const st = await next();
    assert.equal(cat.kind, "SchemaCatalog");
    if (cat.kind === "SchemaCatalog") assert.equal(cat.schemaName, "demo.newblob.v1");
    assert.equal(st.kind, "AdmitState");
    if (st.kind === "AdmitState") assert.equal(st.recordKey, "blob:new");
    ws.close();
  } finally {
    await atomicServer.close();
  }

  // 4. Empty surfaces denies all invocations without invoking onCommand
  let emptyCalls = 0;
  const emptyServer = await serveWidget({
    providerId: "demo.h6a",
    bind: { host: "127.0.0.1", port: 0 },
    surfaces: [],
    onCommand: (inv) => {
      emptyCalls++;
      return CommandResult.completed(inv, 1, 1, false, null);
    },
  });
  try {
    const ws = new WebSocket(emptyServer.url);
    const next = createFrameQueue(ws);
    await new Promise<void>((res, rej) => {
      ws.addEventListener("open", () => res(), { once: true });
      ws.addEventListener("error", rej, { once: true });
    });
    const invBytes = documentPayloadBytes(
      encodeDocumentPayload(commandInvocationDocument, {
        invocationId: "inv-empty-1",
        surfaceKey: "thing:surface:demo.h6a.any",
        surfaceVersion: 1,
        command: "act",
        payload: { schema: EMPTY_PAYLOAD_SCHEMA, bytes: Uint8Array.of(0x90) },
        captured: [],
        client: "c",
        issuedAt: "2026-12-31T19:30:00Z",
        delegation: null,
        source: "btn",
        items: [],
        arg: null,
      }),
    );
    ws.send(encodeWsFrame({ kind: "CommandInvocation", providerId: "demo.h6a", payload: invBytes }));
    const reply = await next();
    assert.equal(reply.kind, "AdmitContract");
    if (reply.kind === "AdmitContract") {
      const res = decodeDocumentPayload(commandResultDocument, documentPayloadFromBytes(reply.payload));
      assert.equal(res.invocationId, "inv-empty-1");
      assert.equal(res.outcome.kind, "Denied");
    }
    assert.equal(emptyCalls, 0);
    ws.close();
  } finally {
    await emptyServer.close();
  }

  // 5. Provider encode/internal failure closes with 1011 (NOT 1002), while invalid CommandInvocation closes with 1002
  const errServer = await serveWidget({
    providerId: "demo.h6a",
    bind: { host: "127.0.0.1", port: 0 },
    surface: baseSurface,
    onCommand: () => {
      // Returning an invalid CommandResult causes encodeDocumentPayload(commandResultDocument, ...) to throw
      return { broken: true } as unknown as CommandResult;
    },
  });
  try {
    const validInvBytes = documentPayloadBytes(
      encodeDocumentPayload(commandInvocationDocument, {
        invocationId: "inv-1011",
        surfaceKey: "thing:surface:demo.h6a.main",
        surfaceVersion: 1,
        command: "act",
        payload: { schema: EMPTY_PAYLOAD_SCHEMA, bytes: Uint8Array.of(0x90) },
        captured: [],
        client: "c",
        issuedAt: "2026-12-31T19:30:00Z",
        delegation: null,
        source: "btn",
        items: [],
        arg: null,
      }),
    );
    assert.equal(
      await rawWsConnectExpectCloseCode(errServer.port, "/ws", [
        buildMaskedClientWsFrame(
          0x82,
          encodeWsFrame({ kind: "CommandInvocation", providerId: "demo.h6a", payload: validInvBytes }),
        ),
      ]),
      1011,
    );
    assert.equal(
      await rawWsConnectExpectCloseCode(errServer.port, "/ws", [
        buildMaskedClientWsFrame(
          0x82,
          encodeWsFrame({ kind: "CommandInvocation", providerId: "demo.h6a", payload: Uint8Array.of(0xc0) }),
        ),
      ]),
      1002,
    );
  } finally {
    await errServer.close();
  }

  // 6. MAX_IN_FLIGHT_PER_CLIENT = 16: 16 concurrent commands succeed & recover; 17th closes with 1008
  let gateResolve!: () => void;
  let gate = new Promise<void>((res) => {
    gateResolve = res;
  });
  const resetGate = (): void => {
    gate = new Promise<void>((res) => {
      gateResolve = res;
    });
  };

  const concServer = await serveWidget({
    providerId: "demo.h6a",
    bind: { host: "127.0.0.1", port: 0 },
    surface: baseSurface,
    onCommand: async (inv) => {
      await gate;
      return CommandResult.completed(inv, 1, 1, false, null);
    },
  });
  try {
    const mkInvFrame = (id: string): Uint8Array =>
      encodeWsFrame({
        kind: "CommandInvocation",
        providerId: "demo.h6a",
        payload: documentPayloadBytes(
          encodeDocumentPayload(commandInvocationDocument, {
            invocationId: id,
            surfaceKey: "thing:surface:demo.h6a.main",
            surfaceVersion: 1,
            command: "act",
            payload: { schema: EMPTY_PAYLOAD_SCHEMA, bytes: Uint8Array.of(0x90) },
            captured: [],
            client: "c",
            issuedAt: "2026-12-31T19:30:00Z",
            delegation: null,
            source: "btn",
            items: [],
            arg: null,
          }),
        ),
      });

    // 16 concurrent commands succeed, decrementing inFlightCommands cleanly so 16 more succeed
    const ws = new WebSocket(concServer.url);
    const next = createFrameQueue(ws);
    await new Promise<void>((res, rej) => {
      ws.addEventListener("open", () => res(), { once: true });
      ws.addEventListener("error", rej, { once: true });
    });
    await next(); // initial AdmitContract
    await next(); // initial MountSurface

    for (let wave = 0; wave < 2; wave++) {
      for (let i = 0; i < 16; i++) {
        ws.send(mkInvFrame(`inv-w${wave}-${i}`));
      }
      await new Promise((r) => setTimeout(r, 20));
      gateResolve();
      resetGate();
      for (let i = 0; i < 16; i++) {
        const reply = await next();
        assert.equal(reply.kind, "AdmitContract");
      }
    }
    ws.close();

    // 17th concurrent in-flight command triggers 1008 ("Too many in-flight commands")
    const floodFrames = Array.from({ length: 17 }, (_, i) =>
      buildMaskedClientWsFrame(0x82, mkInvFrame(`inv-flood-${i}`)),
    );
    const floodCode = await rawWsConnectExpectCloseCode(concServer.port, "/ws", floodFrames);
    gateResolve();
    assert.equal(floodCode, 1008);
  } finally {
    gateResolve();
    await concServer.close();
  }
});

test("serveWidget H7a: ?mode=widgets omits MountSurface, rejects WidgetManifest state, and handles 0x08 close during in-flight command", async () => {
  const manifestRef = ui.state<{ Title: string }>(WIDGET_MANIFEST_SCHEMA_NAME, "thing:widgets", {
    provider: "demo.h7a",
    fields: { Title: "string" },
  });
  const surface = ui.surface({
    providerId: "demo.h7a",
    label: "main",
    version: 1,
    title: "H7a",
    commands: ["slow"],
    root: ui.col([ui.text("ok")]),
  });
  const manifest = ui.manifest({
    providerId: "demo.h7a",
    displayName: "H7a",
    cards: [{ surface, span: [1, 1] }],
  });

  // 1. Reject WIDGET_MANIFEST_SCHEMA in options.states
  await assert.rejects(
    () =>
      serveWidget({
        providerId: "demo.h7a",
        bind: { host: "127.0.0.1", port: 0 },
        surface,
        states: [{ ref: manifestRef, initial: { Title: "bad" } }],
      }),
    new RegExp(WIDGET_MANIFEST_SCHEMA_NAME),
  );

  // 2. ?mode=widgets vs standard mode + 0x08 Close during in-flight command race
  const server = await serveWidget({
    providerId: "demo.h7a",
    bind: { host: "127.0.0.1", port: 0 },
    path: "/ws",
    surface,
    manifest,
  });

  try {
    assert.throws(
      () => server.emit(manifestRef, { Title: "bad" }),
      new RegExp(WIDGET_MANIFEST_SCHEMA_NAME),
    );

    // /ws?mode=widgets omits 0x05 MountSurface (only 3 frames: SchemaCatalog, AdmitContract, AdmitState)
    const widWs = new WebSocket(`${server.url}?mode=widgets`);
    const nextWid = createFrameQueue(widWs);
    await new Promise<void>((res, rej) => {
      widWs.addEventListener("open", () => res(), { once: true });
      widWs.addEventListener("error", rej, { once: true });
    });
    const widFrames: WsFrame[] = [await nextWid(), await nextWid(), await nextWid()];
    assert.equal(widFrames.some((f) => f.kind === "MountSurface"), false);
    await assert.rejects(
      () =>
        Promise.race([
          nextWid(),
          new Promise<never>((_, rej) => setTimeout(() => rej(new Error("no-mount")), 80)),
        ]),
      /no-mount/,
    );
    widWs.close();

    // Standard /ws client sends 0x10, then sends 0x08 Close before onCommand resolves.
    // Server must NOT throw into failSocket(1011); close code must be clean (1005 empty 0x08 echo).
    const invBytes = documentPayloadBytes(
      encodeDocumentPayload(commandInvocationDocument, {
        invocationId: "inv-close-race",
        surfaceKey: "thing:surface:demo.h7a.main",
        surfaceVersion: 1,
        command: "slow",
        payload: { schema: EMPTY_PAYLOAD_SCHEMA, bytes: Uint8Array.of(0x90) },
        captured: [],
        client: "c",
        issuedAt: "2026-12-31T19:30:00Z",
        delegation: null,
        source: "btn",
        items: [],
        arg: null,
      }),
    );
    const invRaw = buildMaskedClientWsFrame(
      0x82,
      encodeWsFrame({ kind: "CommandInvocation", providerId: "demo.h7a", payload: invBytes }),
    );
    const closeRaw = buildMaskedClientWsFrame(0x88, new Uint8Array(0));

    // Sequenced raw socket: upgrade -> send 0x10 -> await onCommand entered -> send 0x08 -> resolve onCommand -> verify close code !== 1011!
    let seqEnteredResolve!: () => void;
    const seqEntered = new Promise<void>((res) => {
      seqEnteredResolve = res;
    });
    let seqGateResolve!: () => void;
    const seqGate = new Promise<void>((res) => {
      seqGateResolve = res;
    });
    const seqServer = await serveWidget({
      providerId: "demo.h7a",
      bind: { host: "127.0.0.1", port: 0 },
      path: "/ws",
      surface,
      onCommand: async (inv) => {
        seqEnteredResolve();
        await seqGate;
        return CommandResult.completed(inv, 1, 1, false, null);
      },
    });
    try {
      const closeCode = await new Promise<number>((resolve, reject) => {
        const s = net.connect(seqServer.port, "127.0.0.1");
        let upgraded = false;
        let rx = Buffer.alloc(0);
        const timer = setTimeout(() => {
          s.destroy();
          reject(new Error("Timed out waiting for close race"));
        }, 4000);
        s.on("connect", () => {
          const key = crypto.randomBytes(16).toString("base64");
          s.write(
            `GET /ws HTTP/1.1\r\nHost: 127.0.0.1:${seqServer.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
          );
        });
        s.on("data", (chunk: Buffer) => {
          rx = Buffer.concat([rx, chunk]);
          if (!upgraded) {
            const hdrEnd = rx.indexOf("\r\n\r\n");
            if (hdrEnd < 0) return;
            upgraded = true;
            rx = rx.subarray(hdrEnd + 4);
            s.write(invRaw);
            void seqEntered.then(() => {
              s.write(closeRaw);
              setTimeout(() => seqGateResolve(), 20);
            });
          }
          while (rx.length >= 2) {
            const op = rx[0] & 0x0f;
            let len = rx[1] & 0x7f;
            let off = 2;
            if (len === 126) {
              if (rx.length < 4) return;
              len = rx.readUInt16BE(2);
              off = 4;
            } else if (len === 127) {
              if (rx.length < 10) return;
              len = Number(rx.readBigUInt64BE(2));
              off = 10;
            }
            if (rx.length < off + len) return;
            const payload = rx.subarray(off, off + len);
            rx = rx.subarray(off + len);
            if (op === 0x08) {
              clearTimeout(timer);
              s.destroy();
              resolve(payload.length >= 2 ? payload.readUInt16BE(0) : 1005);
              return;
            }
          }
        });
        s.on("error", (err) => {
          clearTimeout(timer);
          reject(err);
        });
      });
      assert.notEqual(closeCode, 1011, "0x08 Close during in-flight command must not trigger 1011");
      assert.equal(closeCode, 1005);
    } finally {
      seqGateResolve();
      await seqServer.close();
    }
  } finally {
    await server.close();
  }
});

test("serveWidget H8a: causal AdmitState before CommandResult, initial state provider validation, removeState manifest guard, and RFC 6455 key validation", async () => {
  const foreignRef = ui.state<{ Label: string }>("demo.h8a.v1", "k1", {
    provider: "other.provider",
    fields: { Label: "string" },
  });
  const localRef = ui.state<{ Label: string }>("demo.h8a.v1", "k1", {
    provider: "demo.h8a",
    fields: { Label: "string" },
  });
  const surface = ui.surface({
    providerId: "demo.h8a",
    label: "main",
    version: 1,
    title: "H8a",
    commands: ["commit"],
    root: ui.col([ui.text(bind(localRef, "Label"))]),
  });

  // 1. options.states rejects StateRef owned by a different providerId
  await assert.rejects(
    () =>
      serveWidget({
        providerId: "demo.h8a",
        bind: { host: "127.0.0.1", port: 0 },
        surface,
        states: [{ ref: foreignRef, initial: { Label: "bad" } }],
      }),
    /other\.provider/,
  );

  // 2. Causal ordering: emit() inside onCommand arrives BEFORE CommandResult on WebSocket
  const causalServer = await serveWidget({
    providerId: "demo.h8a",
    bind: { host: "127.0.0.1", port: 0 },
    path: "/ws",
    surface,
    states: [{ ref: localRef, initial: { Label: "initial" } }],
    onCommand: async (inv) => {
      causalServer.emit(localRef, { Label: "committed" });
      return CommandResult.completed(inv, 1, 1, true, null);
    },
  });

  try {
    // removeState rejects WIDGET_MANIFEST_SCHEMA_NAME
    assert.throws(
      () => causalServer.removeState(WIDGET_MANIFEST_SCHEMA_NAME, "thing:widgets"),
      new RegExp(WIDGET_MANIFEST_SCHEMA_NAME),
    );

    // Invalid Sec-WebSocket-Key values rejected with 400 Bad Request
    for (const badKey of ["short", "not-base64-key-12345678==", "dGhlIHNhbXBsZSBub25jYQ="]) {
      const badKeyResp = await rawHttpUpgradeResponse(
        causalServer.port,
        `GET /ws HTTP/1.1\r\nHost: 127.0.0.1:${causalServer.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${badKey}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
      );
      assert.match(badKeyResp, /^HTTP\/1\.1 400 Bad Request/);
    }

    const ws = new WebSocket(causalServer.url);
    const nextFrame = createFrameQueue(ws);
    await new Promise<void>((res, rej) => {
      ws.addEventListener("open", () => res(), { once: true });
      ws.addEventListener("error", rej, { once: true });
    });
    // Initial burst: SchemaCatalog + AdmitContract + AdmitState + MountSurface = 4 frames
    for (let i = 0; i < 4; i++) {
      await nextFrame();
    }

    const invBytes = documentPayloadBytes(
      encodeDocumentPayload(commandInvocationDocument, {
        invocationId: "inv-causal-ts",
        surfaceKey: "thing:surface:demo.h8a.main",
        surfaceVersion: 1,
        command: "commit",
        payload: { schema: EMPTY_PAYLOAD_SCHEMA, bytes: Uint8Array.of(0x90) },
        captured: [],
        client: "c",
        issuedAt: "2026-12-31T19:30:00Z",
        delegation: null,
        source: "btn",
        items: [],
        arg: null,
      }),
    );
    ws.send(encodeWsFrame({ kind: "CommandInvocation", providerId: "demo.h8a", payload: invBytes }));

    const first = await nextFrame();
    assert.equal(first.kind, "AdmitState", "0x03 AdmitState emitted in onCommand must arrive before CommandResult");
    if (first.kind === "AdmitState") {
      assert.equal(first.recordKey, "k1");
    }

    const second = await nextFrame();
    assert.equal(second.kind, "AdmitContract", "CommandResult must arrive after AdmitState");
    if (second.kind === "AdmitContract") {
      assert.equal(second.schemaName, CommandResult.SCHEMA_NAME);
    }

    ws.close();
  } finally {
    await causalServer.close();
  }
});

test("H8d richText spans cross-language parity matches Rust and C#", () => {
  const host = ui.state<HostTelemetry>("ygg.host.v1", "host:main", {
    provider: "ygg.dash",
    fields: HOST_FIELDS,
  });
  const surface = ui.surface({
    providerId: "ygg.dash",
    label: "h8d_parity",
    version: 1,
    title: "H8d Parity",
    root: ui.col([
      ui.richText(
        [
          ui.textSpan("HP: ", { styleToken: "body.muted", bold: false, italic: false, underline: false }),
          ui.textSpan("100", { color: rgba(255, 165, 0, 255), bold: true, underline: true }),
          ui.textSpan(" / ", { italic: true }),
          ui.textSpan(bind(host, "StatusLabel"), { styleToken: "body.accent", color: bind(host, "BarHex") }),
        ],
        { wrap: true, maxLines: 3, ellipsis: true },
      ),
    ]),
  });

  const encoded = encodeDocumentPayload(surfaceDocumentDocument, surface);
  const decoded = decodeDocumentPayload(surfaceDocumentDocument, encoded);
  assert.deepEqual(decoded, surface);

  const actualHex = Buffer.from(documentPayloadBytes(encoded)).toString("hex");
  const expectedH8dParityHex =
    "98a87967672e64617368aa6838645f70617269747901aa483864205061726974799200989da26e30920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0dc001a92009092019092009092920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920390920390929203909203909292039092039092009094c0c0c0c0920090920490920090920090920190cb0000000000000000cb3ff00000000000009203909090920090920390920390010194c0c094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c09200909192019b9da26e31920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920091a0a4626f6479c303c29090c0c39496920091a448503a20aa626f64792e6d75746564c0c2c2c296920091a3313030c0920194ccffcca500ccffc3c0c396920091a3202f20c0c0c0c3c096920194920093a87967672e64617368ab7967672e686f73742e7631a9686f73743a6d61696e9191920091ab5374617475734c6162656cc0c0ab626f64792e616363656e74920294920093a87967672e64617368ab7967672e686f73742e7631a9686f73743a6d61696e9191920091a6426172486578c0c0c0c0c0c0c0c09090c0";
  assert.equal(actualHex, expectedH8dParityHex);
});

function rawHttpUpgradeFullResponse(port: number, rawRequest: string): Promise<string> {
  return new Promise<string>((resolve, reject) => {
    const s = net.connect(port, "127.0.0.1");
    const chunks: Buffer[] = [];
    s.on("connect", () => {
      s.write(rawRequest);
    });
    s.on("data", (d) => chunks.push(d));
    s.on("end", () => resolve(Buffer.concat(chunks).toString("utf8")));
    s.on("error", reject);
  });
}

test("serveWidget H9a: default /ws path, clean HTTP rejection flush, MAX_QUEUED_FRAMES=256, ping/pong keepalive, and DNS rebinding Host validation", async () => {
  const tickRef = ui.state<{ Tick: number }>("demo.h9a.v1", "tick:1", {
    provider: "demo.h9a",
    fields: { Tick: "i64" },
  });
  const surface = ui.surface({
    providerId: "demo.h9a",
    label: "main",
    version: 1,
    title: "H9a",
    root: ui.col([ui.text("ok")]),
  });

  // 1. Default wsPath is /ws; invalid path rejected; clean HTTP 404/403 status delivery completes before EOF;
  //    DNS rebinding and https->http downgrade / :8443 implicit :80 bypass rejected with 403.
  for (const badPath of ["", "ws", "//ws", "/ws?x=1", "/ws#frag", "/ws bad"]) {
    await assert.rejects(() =>
      serveWidget({
        providerId: "demo.h9a",
        bind: { host: "127.0.0.1", port: 0 },
        path: badPath,
        surface,
      }),
    );
  }

  const server = await serveWidget({
    providerId: "demo.h9a",
    bind: { host: "127.0.0.1", port: 0 },
    maxClients: 2,
    allowedOrigins: ["https://trusted.example", "https://port8443.example:8443"],
    surface,
    states: [{ ref: tickRef, initial: { Tick: 0 } }],
  });

  try {
    assert.ok(server.url.endsWith("/ws"), `expected /ws suffix, got ${server.url}`);
    const key = crypto.randomBytes(16).toString("base64");

    const root404 = await rawHttpUpgradeFullResponse(
      server.port,
      `GET / HTTP/1.1\r\nHost: 127.0.0.1:${server.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
    );
    assert.equal(root404, "HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n");

    const rebind403 = await rawHttpUpgradeFullResponse(
      server.port,
      `GET /ws HTTP/1.1\r\nHost: evil.com:${server.port}\r\nOrigin: http://evil.com:${server.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
    );
    assert.equal(rebind403, "HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n");

    const rebindNoOrigin403 = await rawHttpUpgradeFullResponse(
      server.port,
      `GET /ws HTTP/1.1\r\nHost: evil.com:${server.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
    );
    assert.equal(rebindNoOrigin403, "HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n");

    // Prevent https:// -> http:// downgrade and implicit :80 bypass on :8443 allowed origins
    assert.match(
      await rawHttpUpgradeFullResponse(
        server.port,
        `GET /ws HTTP/1.1\r\nHost: trusted.example\r\nOrigin: http://trusted.example\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
      ),
      /^HTTP\/1\.1 403 Forbidden/,
    );
    assert.match(
      await rawHttpUpgradeFullResponse(
        server.port,
        `GET /ws HTTP/1.1\r\nHost: trusted.example:${server.port}\r\nOrigin: http://trusted.example:${server.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
      ),
      /^HTTP\/1\.1 403 Forbidden/,
    );
    assert.match(
      await rawHttpUpgradeFullResponse(
        server.port,
        `GET /ws HTTP/1.1\r\nHost: port8443.example\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
      ),
      /^HTTP\/1\.1 403 Forbidden/,
    );
    assert.match(
      await rawHttpUpgradeFullResponse(
        server.port,
        `GET /ws HTTP/1.1\r\nHost: port8443.example\r\nOrigin: http://port8443.example\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
      ),
      /^HTTP\/1\.1 403 Forbidden/,
    );
    assert.match(
      await rawHttpUpgradeResponse(
        server.port,
        `GET /ws HTTP/1.1\r\nHost: port8443.example:8443\r\nOrigin: https://port8443.example:8443\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
      ),
      /^HTTP\/1\.1 101 Switching Protocols/,
    );

    assert.match(
      await rawHttpUpgradeResponse(
        server.port,
        `GET /ws HTTP/1.1\r\nHost: localhost:${server.port}\r\nOrigin: http://localhost:${server.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
      ),
      /^HTTP\/1\.1 101 Switching Protocols/,
    );
    assert.match(
      await rawHttpUpgradeResponse(
        server.port,
        `GET /ws HTTP/1.1\r\nHost: [::1]:${server.port}\r\nOrigin: http://[::1]:${server.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
      ),
      /^HTTP\/1\.1 101 Switching Protocols/,
    );
    assert.match(
      await rawHttpUpgradeResponse(
        server.port,
        `GET /ws HTTP/1.1\r\nHost: trusted.example\r\nOrigin: https://trusted.example\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
      ),
      /^HTTP\/1\.1 101 Switching Protocols/,
    );

    // 1b. server.close() with an active OPEN WebSocket resolves promptly and closes the client socket!
    const idleWs = new WebSocket(server.url);
    const idleClosed = new Promise<void>((resolve) => {
      idleWs.addEventListener("close", () => resolve(), { once: true });
    });
    await new Promise<void>((res, rej) => {
      idleWs.addEventListener("open", () => res(), { once: true });
      idleWs.addEventListener("error", rej, { once: true });
    });
    await Promise.race([
      server.close(),
      new Promise<never>((_, rej) =>
        setTimeout(() => rej(new Error("server.close() hung with active open client")), 1500),
      ),
    ]);
    await Promise.race([
      idleClosed,
      new Promise<never>((_, rej) =>
        setTimeout(() => rej(new Error("active client socket did not close on server.close()")), 1500),
      ),
    ]);

    // 2. MAX_QUEUED_FRAMES = 256 trips 1008 Slow consumer and frees maxClients slot.
    const queueServer = await serveWidget({
      providerId: "demo.h9a",
      bind: { host: "127.0.0.1", port: 0 },
      maxClients: 1,
      surface,
      states: [{ ref: tickRef, initial: { Tick: 0 } }],
    });
    try {
      const slowWs = new WebSocket(queueServer.url);
      const closeCodePromise = new Promise<number>((resolve) => {
        slowWs.addEventListener("close", (ev) => resolve(ev.code), { once: true });
      });
      await new Promise<void>((res, rej) => {
        slowWs.addEventListener("open", () => res(), { once: true });
        slowWs.addEventListener("error", rej, { once: true });
      });

      for (let i = 1; i <= 260; i++) {
        queueServer.emit(tickRef, { Tick: i });
      }
      const closeCode = await closeCodePromise;
      assert.equal(closeCode, 1008);

      const recovered = await rawHttpUpgradeResponse(
        queueServer.port,
        `GET /ws HTTP/1.1\r\nHost: 127.0.0.1:${queueServer.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
      );
      assert.match(recovered, /^HTTP\/1\.1 101 Switching Protocols/);
    } finally {
      await queueServer.close();
    }
  } finally {
    await server.close();
  }

  // 3. Ping/pong keepalive evicts silent/half-open peer and frees maxClients slot, while live WS stays open.
  const keepaliveServer = await serveWidget({
    providerId: "demo.h9a",
    bind: { host: "127.0.0.1", port: 0 },
    maxClients: 1,
    pingIntervalMs: 40,
    pongTimeoutMs: 120,
    surface,
    states: [{ ref: tickRef, initial: { Tick: 0 } }],
  });
  try {
    // Silent raw TCP peer ignores server 0x09 Pings -> evicted & frees maxClients=1 slot
    const silentResult = await new Promise<{ sawPing: boolean; closed: boolean }>((resolve, reject) => {
      const s = net.connect(keepaliveServer.port, "127.0.0.1");
      const key = crypto.randomBytes(16).toString("base64");
      let upgraded = false;
      let sawPing = false;
      let rx = Buffer.alloc(0);
      const timer = setTimeout(() => {
        s.destroy();
        reject(new Error("Timed out waiting for keepalive eviction"));
      }, 3000);
      s.on("connect", () => {
        s.write(
          `GET /ws HTTP/1.1\r\nHost: 127.0.0.1:${keepaliveServer.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
        );
      });
      s.on("data", (d) => {
        rx = Buffer.concat([rx, d]);
        if (!upgraded) {
          const end = rx.indexOf("\r\n\r\n");
          if (end < 0) return;
          upgraded = true;
          rx = rx.subarray(end + 4);
        }
        while (rx.length >= 2) {
          const op = rx[0] & 0x0f;
          let len = rx[1] & 0x7f;
          let off = 2;
          if (len === 126) {
            if (rx.length < 4) return;
            len = rx.readUInt16BE(2);
            off = 4;
          } else if (len === 127) {
            if (rx.length < 10) return;
            len = Number(rx.readBigUInt64BE(2));
            off = 10;
          }
          if (rx.length < off + len) return;
          rx = rx.subarray(off + len);
          if (op === 0x09) sawPing = true;
        }
      });
      s.on("close", () => {
        clearTimeout(timer);
        resolve({ sawPing, closed: true });
      });
      s.on("error", (err) => {
        clearTimeout(timer);
        reject(err);
      });
    });
    assert.equal(silentResult.sawPing, true);
    assert.equal(silentResult.closed, true);

    // Live WebSocket auto-pongs and occupies the freed slot past pongTimeoutMs
    const liveWs = new WebSocket(keepaliveServer.url);
    const nextLive = createFrameQueue(liveWs);
    await new Promise<void>((res, rej) => {
      liveWs.addEventListener("open", () => res(), { once: true });
      liveWs.addEventListener("error", rej, { once: true });
    });
    for (let i = 0; i < 4; i++) await nextLive();
    await new Promise((r) => setTimeout(r, 250));
    assert.equal(liveWs.readyState, WebSocket.OPEN);
    keepaliveServer.emit(tickRef, { Tick: 99 });
    const liveFrame = await nextLive();
    assert.equal(liveFrame.kind, "AdmitState");
    liveWs.close();
  } finally {
    await keepaliveServer.close();
  }
});

test("serveWidget H10a: continuation-fragment cap, partial-frame assembly timeout, and updateSurface", async () => {
  const surface1 = ui.surface({
    providerId: "demo.h10a",
    label: "main",
    version: 1,
    title: "H10a V1",
    commands: ["act"],
    root: ui.col([ui.text("v1")]),
  });

  // Invalid frameTimeoutMs rejected
  for (const badTimeout of [0, -10, Number.NaN, Number.POSITIVE_INFINITY]) {
    await assert.rejects(() =>
      serveWidget({
        providerId: "demo.h10a",
        bind: { host: "127.0.0.1", port: 0 },
        frameTimeoutMs: badTimeout,
        surface: surface1,
      }),
    );
  }

  const server = await serveWidget({
    providerId: "demo.h10a",
    bind: { host: "127.0.0.1", port: 0 },
    maxClients: 1,
    frameTimeoutMs: 100,
    surface: surface1,
    onCommand: (inv) => CommandResult.completed(inv, 1, 2, false, null),
  });

  try {
    const key = crypto.randomBytes(16).toString("base64");

    // 1. Sending >1024 1-byte continuation frames is rejected (1009) and frees the maxClients=1 slot.
    const fragFrames: Buffer[] = [buildMaskedClientWsFrame(0x02, Uint8Array.of(0x10))];
    for (let i = 0; i < 1025; i++) {
      fragFrames.push(buildMaskedClientWsFrame(0x00, Uint8Array.of(0x01)));
    }
    const fragCloseCode = await rawWsConnectExpectCloseCode(server.port, "/ws", fragFrames);
    assert.equal(fragCloseCode, 1009);

    // Slot is freed immediately (next upgrade returns 101, not 503).
    // 2. Sending a partial frame header/payload and stalling past frameTimeoutMs=100ms closes cleanly (1008)
    //    and frees the maxClients=1 slot.
    const partialCloseCode = await new Promise<number>((resolve, reject) => {
      const s = net.connect(server.port, "127.0.0.1");
      let upgraded = false;
      let rx = Buffer.alloc(0);
      const timer = setTimeout(() => {
        s.destroy();
        reject(new Error("Timed out waiting for partial-frame timeout close"));
      }, 3000);
      s.on("connect", () => {
        const k = crypto.randomBytes(16).toString("base64");
        s.write(
          `GET /ws HTTP/1.1\r\nHost: 127.0.0.1:${server.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${k}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
        );
      });
      s.on("data", (d) => {
        rx = Buffer.concat([rx, d]);
        if (!upgraded) {
          const end = rx.indexOf("\r\n\r\n");
          if (end < 0) return;
          upgraded = true;
          rx = rx.subarray(end + 4);
          // Send masked binary frame header claiming 16 bytes, but only deliver 2 bytes of payload.
          const partial = Buffer.concat([
            Buffer.from([0x82, 0x80 | 16]),
            crypto.randomBytes(4),
            Buffer.from([0xaa, 0xbb]),
          ]);
          s.write(partial);
        }
        while (rx.length >= 2) {
          const op = rx[0] & 0x0f;
          let len = rx[1] & 0x7f;
          let off = 2;
          if (len === 126) {
            if (rx.length < 4) return;
            len = rx.readUInt16BE(2);
            off = 4;
          } else if (len === 127) {
            if (rx.length < 10) return;
            len = Number(rx.readBigUInt64BE(2));
            off = 10;
          }
          if (rx.length < off + len) return;
          const payload = rx.subarray(off, off + len);
          rx = rx.subarray(off + len);
          if (op === 0x08) {
            clearTimeout(timer);
            s.destroy();
            resolve(payload.length >= 2 ? payload.readUInt16BE(0) : 1005);
            return;
          }
        }
      });
      s.on("error", (err) => {
        clearTimeout(timer);
        reject(err);
      });
    });
    assert.equal(partialCloseCode, 1008);

    // Wait briefly for socket cleanup and verify slot is freed by connecting a live WebSocket!
    let liveWs: WebSocket | null = null;
    for (let attempt = 0; attempt < 20; attempt++) {
      try {
        const candidate = new WebSocket(server.url);
        await new Promise<void>((res, rej) => {
          candidate.addEventListener("open", () => res(), { once: true });
          candidate.addEventListener("error", rej, { once: true });
        });
        liveWs = candidate;
        break;
      } catch {
        await new Promise((r) => setTimeout(r, 20));
      }
    }
    assert.ok(liveWs, "partial-frame timeout must free maxClients slot");
    const nextLive = createFrameQueue(liveWs);
    // Initial burst: 1x AdmitContract(surface1) + 1x MountSurface = 2 frames
    const init0 = await nextLive();
    const init1 = await nextLive();
    assert.equal(init0.kind, "AdmitContract");
    assert.equal(init1.kind, "MountSurface");

    // Verify completed frames clear the timer and survive well past frameTimeoutMs (100ms)
    await new Promise((r) => setTimeout(r, 150));
    assert.equal(liveWs.readyState, WebSocket.OPEN);

    // 3. updateSurface rejects mismatched providerId without mutating, then broadcasts 0x02 live
    //    AND serves the updated surface on subsequent connect!
    const foreignSurface = ui.surface({
      providerId: "other.provider",
      label: "main",
      version: 2,
      title: "Wrong",
      root: ui.col([ui.text("bad")]),
    });
    assert.throws(() => server.updateSurface(foreignSurface));

    const surface2 = ui.surface({
      providerId: "demo.h10a",
      label: "main",
      version: 2,
      title: "H10a V2",
      commands: ["act"],
      root: ui.col([ui.text("v2-updated")]),
    });
    server.updateSurface(surface2);

    const liveUpdate = await nextLive();
    assert.equal(liveUpdate.kind, "AdmitContract");
    if (liveUpdate.kind === "AdmitContract") {
      assert.equal(liveUpdate.recordKey, "thing:surface:demo.h10a.main");
      const decoded = decodeDocumentPayload(surfaceDocumentDocument, documentPayloadFromBytes(liveUpdate.payload));
      assert.equal(decoded.version, 2);
      assert.equal(decoded.title, "H10a V2");
    }

    liveWs.close();
    await new Promise((r) => setTimeout(r, 30));

    // Subsequent client receives surface2 (version 2) in its initial snapshot!
    const secondWs = new WebSocket(server.url);
    const nextSecond = createFrameQueue(secondWs);
    await new Promise<void>((res, rej) => {
      secondWs.addEventListener("open", () => res(), { once: true });
      secondWs.addEventListener("error", rej, { once: true });
    });
    const snapSurface = await nextSecond();
    assert.equal(snapSurface.kind, "AdmitContract");
    if (snapSurface.kind === "AdmitContract") {
      const decoded = decodeDocumentPayload(surfaceDocumentDocument, documentPayloadFromBytes(snapSurface.payload));
      assert.equal(decoded.version, 2);
      assert.equal(decoded.title, "H10a V2");
    }
    const snapMount = await nextSecond();
    assert.equal(snapMount.kind, "MountSurface");
    secondWs.close();

    // Ensure key variable used cleanly (no lint/TS unused warnings)
    assert.ok(key.length > 0);
  } finally {
    await server.close();
  }
});

test("serveWidget H11a: removeState contract guards/presence check, manifest startup validation, and small-chunk coalescing", async () => {
  const metricRef = ui.state<{ Label: string }>("demo.h11a.v1", "k1", {
    provider: "demo.h11a",
    fields: { Label: "string" },
  });
  const surfaceA = ui.surface({
    providerId: "demo.h11a",
    label: "carda",
    version: 1,
    title: "Card A",
    commands: ["act"],
    root: ui.col([ui.text(bind(metricRef, "Label"))]),
  });
  const surfaceB = ui.surface({
    providerId: "demo.h11a",
    label: "cardb",
    version: 1,
    title: "Card B",
    root: ui.col([ui.text("B")]),
  });

  // 1. Startup manifest validation rejects duplicate widget IDs, duplicate surface keys,
  //    widget/modal key overlap, non-positive sizes, and empty id/title/surfaceKey.
  await assert.rejects(() =>
    serveWidget({
      providerId: "demo.h11a",
      bind: { host: "127.0.0.1", port: 0 },
      surfaces: [surfaceA, surfaceB],
      manifest: ui.manifest({
        providerId: "demo.h11a",
        displayName: "H11a",
        cards: [
          { surface: surfaceA, span: [1, 1], id: "dup" },
          { surface: surfaceB, span: [1, 1], id: "dup" },
        ],
      }),
    }),
    /Duplicate widget id/,
  );

  await assert.rejects(() =>
    serveWidget({
      providerId: "demo.h11a",
      bind: { host: "127.0.0.1", port: 0 },
      surfaces: [surfaceA],
      manifest: ui.manifest({
        providerId: "demo.h11a",
        displayName: "H11a",
        cards: [
          { surface: surfaceA, span: [1, 1], id: "c1" },
          { surface: surfaceA, span: [1, 1], id: "c2" },
        ],
      }),
    }),
    /Duplicate widget surfaceKey/,
  );

  await assert.rejects(() =>
    serveWidget({
      providerId: "demo.h11a",
      bind: { host: "127.0.0.1", port: 0 },
      surfaces: [surfaceA],
      manifest: ui.manifest({
        providerId: "demo.h11a",
        displayName: "H11a",
        cards: [{ surface: surfaceA, span: [1, 1], id: "c1" }],
        modals: [surfaceA],
      }),
    }),
    /both widgets and allowedModalKeys/,
  );

  for (const badSpan of [
    { cols: 0, rows: 1 },
    { cols: 1, rows: 0 },
    { cols: -1, rows: 2 },
  ]) {
    await assert.rejects(() =>
      serveWidget({
        providerId: "demo.h11a",
        bind: { host: "127.0.0.1", port: 0 },
        surface: surfaceA,
        manifest: {
          manifestVersion: 1,
          providerId: "demo.h11a",
          displayName: "H11a",
          widgets: [
            {
              id: "c1",
              title: "Card A",
              surfaceKey: "thing:surface:demo.h11a.carda",
              span: badSpan,
              order: 0,
            },
          ],
          allowedModalKeys: [],
        },
      }),
    );
  }

  for (const badWidget of [
    { id: " ", title: "Card A", surfaceKey: "thing:surface:demo.h11a.carda" },
    { id: "c1", title: " ", surfaceKey: "thing:surface:demo.h11a.carda" },
    { id: "c1", title: "Card A", surfaceKey: "" },
  ]) {
    await assert.rejects(() =>
      serveWidget({
        providerId: "demo.h11a",
        bind: { host: "127.0.0.1", port: 0 },
        surface: surfaceA,
        manifest: {
          manifestVersion: 1,
          providerId: "demo.h11a",
          displayName: "H11a",
          widgets: [{ ...badWidget, span: { cols: 1, rows: 1 }, order: 0 }],
          allowedModalKeys: [],
        },
      }),
    );
  }

  // 2. removeState rejects all 5 contract schemas + WidgetManifest, and returns false without
  //    broadcasting when absent, true + 0x04 when present.
  const server = await serveWidget({
    providerId: "demo.h11a",
    bind: { host: "127.0.0.1", port: 0 },
    surface: surfaceA,
    manifest: ui.manifest({
      providerId: "demo.h11a",
      displayName: "H11a",
      cards: [{ surface: surfaceA, span: [1, 1] }],
    }),
    states: [{ ref: metricRef, initial: { Label: "alive" } }],
    onCommand: (inv) => CommandResult.completed(inv, 1, 1, false, null),
  });

  try {
    for (const reserved of [
      WIDGET_MANIFEST_SCHEMA_NAME,
      SURFACE_DOCUMENT_SCHEMA_NAME,
      COMPOSITION_DOCUMENT_SCHEMA_NAME,
      ASSET_CATALOG_SCHEMA_NAME,
      COMMAND_INVOCATION_SCHEMA_NAME,
      CommandResult.SCHEMA_NAME,
    ]) {
      assert.throws(() => server.removeState(reserved, "any:key"), /reserved schema/);
    }

    const ws = new WebSocket(server.url);
    const received: WsFrame[] = [];
    ws.binaryType = "arraybuffer";
    ws.addEventListener("message", (ev) => {
      received.push(decodeWsFrame(new Uint8Array(ev.data as ArrayBuffer)));
    });
    await new Promise<void>((res, rej) => {
      ws.addEventListener("open", () => res(), { once: true });
      ws.addEventListener("error", rej, { once: true });
    });
    await new Promise((r) => setTimeout(r, 40));
    const initialCount = received.length;

    assert.equal(server.removeState("demo.h11a.v1", "missing"), false);
    await new Promise((r) => setTimeout(r, 30));
    assert.equal(received.length, initialCount, "absent removeState must not broadcast 0x04");

    assert.equal(server.removeState("demo.h11a.v1", "k1"), true);
    await new Promise((r) => setTimeout(r, 40));
    assert.equal(received.length, initialCount + 1);
    const rem = received[initialCount];
    assert.equal(rem.kind, "RemoveRecord");
    if (rem.kind === "RemoveRecord") {
      assert.equal(rem.recordKey, "k1");
    }

    assert.equal(server.removeState("demo.h11a.v1", "k1"), false);
    await new Promise((r) => setTimeout(r, 30));
    assert.equal(received.length, initialCount + 1);
    ws.close();

    // 3. Small-chunk coalescing: send a >200-byte CommandInvocation frame in 1-byte chunks
    //    over a raw TCP socket and verify the server decodes it cleanly and replies.
    const invBytes = documentPayloadBytes(
      encodeDocumentPayload(commandInvocationDocument, {
        invocationId: "inv-chunked-h11a-" + "x".repeat(120),
        surfaceKey: "thing:surface:demo.h11a.carda",
        surfaceVersion: 1,
        command: "act",
        payload: { schema: EMPTY_PAYLOAD_SCHEMA, bytes: Uint8Array.of(0x90) },
        captured: [],
        client: "c",
        issuedAt: "2026-12-31T19:30:00Z",
        delegation: null,
        source: "btn",
        items: [],
        arg: null,
      }),
    );
    const wirePayload = encodeWsFrame({
      kind: "CommandInvocation",
      providerId: "demo.h11a",
      payload: invBytes,
    });
    const maskedWireFrame = buildMaskedClientWsFrame(0x82, wirePayload);
    assert.ok(maskedWireFrame.byteLength >= 200, "expected >=200 bytes for 200x 1-byte chunk test");

    const replyFrame = await new Promise<WsFrame>((resolve, reject) => {
      const sock = net.connect(server.port, "127.0.0.1");
      sock.setNoDelay(true);
      const wsKey = crypto.randomBytes(16).toString("base64");
      let upgraded = false;
      let rx = Buffer.alloc(0);
      const timer = setTimeout(() => {
        sock.destroy();
        reject(new Error("Timed out waiting for CommandResult over 1-byte chunks"));
      }, 5000);

      sock.on("connect", () => {
        sock.write(
          `GET /ws HTTP/1.1\r\nHost: 127.0.0.1:${server.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${wsKey}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
        );
      });

      sock.on("data", (d) => {
        rx = Buffer.concat([rx, d]);
        if (!upgraded) {
          const end = rx.indexOf("\r\n\r\n");
          if (end < 0) return;
          upgraded = true;
          rx = rx.subarray(end + 4);
          void (async () => {
            for (let i = 0; i < maskedWireFrame.length; i++) {
              if (sock.destroyed) return;
              sock.write(maskedWireFrame.subarray(i, i + 1));
              await new Promise<void>((r) => setImmediate(r));
            }
          })();
        }
        while (rx.length >= 2) {
          const op = rx[0] & 0x0f;
          let len = rx[1] & 0x7f;
          let off = 2;
          if (len === 126) {
            if (rx.length < 4) return;
            len = rx.readUInt16BE(2);
            off = 4;
          } else if (len === 127) {
            if (rx.length < 10) return;
            len = Number(rx.readBigUInt64BE(2));
            off = 10;
          }
          if (rx.length < off + len) return;
          const frameBytes = rx.subarray(off, off + len);
          rx = rx.subarray(off + len);
          if (op === 0x02) {
            const decoded = decodeWsFrame(new Uint8Array(frameBytes.buffer, frameBytes.byteOffset, frameBytes.byteLength));
            if (decoded.kind === "AdmitContract" && decoded.schemaName === CommandResult.SCHEMA_NAME) {
              clearTimeout(timer);
              sock.destroy();
              resolve(decoded);
              return;
            }
          }
        }
      });

      sock.on("error", (err) => {
        clearTimeout(timer);
        reject(err);
      });
    });

    assert.equal(replyFrame.kind, "AdmitContract");
    if (replyFrame.kind === "AdmitContract") {
      const res = decodeDocumentPayload(commandResultDocument, documentPayloadFromBytes(replyFrame.payload));
      assert.equal(res.invocationId, "inv-chunked-h11a-" + "x".repeat(120));
      assert.equal(res.outcome.kind, "Completed");
    }
  } finally {
    await server.close();
  }
});
