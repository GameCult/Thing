import test from "node:test";
import assert from "node:assert/strict";
import {
  decodeDocumentPayload,
  documentPayloadBytes,
  documentPayloadFromBytes,
  encodeDocumentPayload,
} from "@gamecult/cultcache-ts";
import {
  EMPTY_PAYLOAD_SCHEMA,
  CommandResult,
  commandInvocationDocument,
  commandResultDocument,
  decodeWsFrame,
  encodeWsFrame,
  surfaceDocumentDocument,
  type CommandInvocation,
  type WsFrame,
} from "../src/index";
import {
  bind,
  hex,
  pct,
  serveWidget,
  ui,
} from "../src/authoring/index";

interface HostTelemetry {
  readonly CpuPct: number;
  readonly BarHex: string;
  readonly StatusLabel: string;
  readonly ArcEnd: number;
  readonly TopPx: number;
}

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
        inset: { top: bind(host, "TopPx"), left: pct(5) },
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
    "97a87967672e64617368a670617269747901ab506172697479204361726492009798a26e33920091c3920091cb3ff0000000000000c0c0920090920090c0dc001a92009092019092009092920091920091cb4020000000000000920091920091cb402000000000000094920091920091cb4028000000000000920091920091cb4028000000000000920091920091cb4028000000000000920091920091cb402800000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920390920390929203909203909292039092039092009094c0c0c0c0920090920490920090920190920190cb0000000000000000cb3ff00000000000009203909090920090920390920390010194c0c094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c09200909392019998a26e30920091c3920091cb3ff0000000000000c0920091ae5365727669636520737461747573920090920190c0920193920093a87967672e64617368ab7967672e686f73742e7631a9686f73743a6d61696e9191920091ab5374617475734c6162656cc0ad7468696e672e68656164696e67c2c0c29090c092009798a26e31920091c3920091cb3ff0000000000000c0c092029092009095999200919201941e293bccffc0c0c0c0c0c0c092069099c0c0c0c0cb3fe8000000000000c0c0c0c0c0c099c09292009192019438ccbdccf8ccffcb4000000000000000c0c0c0c0c0c0c0dc001a92029092019092009092920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920191920193920093a87967672e64617368ab7967672e686f73742e7631a9686f73743a6d61696e9191920091a6437075506374c0920091920091cb4028000000000000929203909203909292039092039092009094920091920091cb4010000000000000c0c0920191920091cb4014000000000000920090920490920090920190920190cb0000000000000000cb3ff0000000000000920390909092009092039092039001019492009192019438ccbdccf8ccffc094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c092009090c0c0920e9b98a26e32920091c3920091cb3ff0000000000000c0c0920090920090c0cb405e000000000000cb405e00000000000091920996cb404e000000000000cb404e000000000000cb4045000000000000cbbff8000000000000920193920093a87967672e64617368ab7967672e686f73742e7631a9686f73743a6d61696e9191920091a6417263456e64c0920091cb4018000000000000c09200919201940f172accff94cb4008000000000000920290920090cb401000000000000092009192019438ccbdccf8ccffc0c0c0c0c09194a470696e67b867616d6563756c742e7468696e67332e656d7074792e763190c09194921091a17094c2c3c2c2a470696e67c2";
  assert.equal(actualHex, expectedCSharpHex);
});

test("serveWidget loopback WebSocket serves once, byte-diffs emit, and routes 0x10 commands", async () => {
  const host = ui.state<HostTelemetry>("ygg.host.v1", "host:main", { provider: "ygg.dash" });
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

    // Initial burst: 2x SchemaCatalog + 1x AdmitContract + 2x AdmitState = 5 frames
    const initial: WsFrame[] = [];
    for (let i = 0; i < 5; i++) {
      initial.push(await nextFrame());
    }
    assert.equal(initial.filter((f) => f.kind === "SchemaCatalog").length, 2);
    assert.equal(initial.filter((f) => f.kind === "AdmitContract").length, 1);
    assert.equal(initial.filter((f) => f.kind === "AdmitState").length, 2);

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
