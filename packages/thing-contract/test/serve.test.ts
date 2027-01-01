import test from "node:test";
import assert from "node:assert/strict";
import net from "node:net";
import { CommandResult, decodeWsFrame, type WsFrame } from "../src/index";
import { serveWidget, ui } from "../src/authoring/index";

test("serveWidget validates handshakeTimeoutMs and rejects manifest referencing unpublished surfaceKey", async () => {
  const published = ui.surface({
    providerId: "demo.h13a",
    label: "published",
    version: 1,
    title: "Published",
    root: ui.col([ui.text("ok")]),
  });
  const unpublished = ui.surface({
    providerId: "demo.h13a",
    label: "missing",
    version: 1,
    title: "Missing",
    root: ui.col([ui.text("missing")]),
  });

  for (const badTimeout of [0, -10, 12.5, Number.NaN, Number.POSITIVE_INFINITY]) {
    await assert.rejects(
      () =>
        serveWidget({
          providerId: "demo.h13a",
          bind: { host: "127.0.0.1", port: 0 },
          surface: published,
          handshakeTimeoutMs: badTimeout,
        }),
      /handshakeTimeoutMs/,
    );
  }

  await assert.rejects(
    () =>
      serveWidget({
        providerId: "demo.h13a",
        bind: { host: "127.0.0.1", port: 0 },
        surfaces: [published],
        manifest: ui.manifest({
          providerId: "demo.h13a",
          displayName: "H13a",
          cards: [
            { surface: published, span: [1, 1] },
            { surface: unpublished, span: [1, 1] },
          ],
        }),
      }),
    /unpublished surfaceKey 'thing:surface:demo\.h13a\.missing'/,
  );
});

test("serveWidget times out slowloris pre-upgrade TCP socket without blocking upgraded clients up to maxClients", async () => {
  const surface = ui.surface({
    providerId: "demo.slowloris",
    label: "card",
    version: 1,
    title: "Card",
    root: ui.col([ui.text("hello")]),
  });

  const server = await serveWidget({
    providerId: "demo.slowloris",
    bind: { host: "127.0.0.1", port: 0 },
    surface,
    maxClients: 1,
    handshakeTimeoutMs: 120,
    onCommand: (inv) => CommandResult.completed(inv, 1, 1, false, null),
  });

  try {
    // Open an idle/slowloris pre-upgrade TCP socket that drips partial headers and never completes upgrade.
    const slowSocket = net.connect(server.port, "127.0.0.1");
    const slowClosed = new Promise<number>((resolve) => {
      const started = Date.now();
      slowSocket.once("close", () => resolve(Date.now() - started));
    });
    slowSocket.on("error", () => {
      // ignore ECONNRESET when server destroys timed-out socket
    });
    slowSocket.once("connect", () => {
      slowSocket.write("GET /ws HTTP/1.1\r\nHost: 127.0.0.1\r\n");
    });

    // While the slowloris socket is still open in pre-upgrade state, an upgraded WS client
    // MUST still succeed immediately because pre-upgrade sockets do not consume maxClients.
    const ws = new WebSocket(server.url);
    ws.binaryType = "arraybuffer";
    const frames: WsFrame[] = [];
    ws.addEventListener("message", (ev) => {
      frames.push(decodeWsFrame(new Uint8Array(ev.data as ArrayBuffer)));
    });
    await new Promise<void>((resolve, reject) => {
      ws.addEventListener("open", () => resolve(), { once: true });
      ws.addEventListener("error", (err) => reject(err), { once: true });
    });
    await new Promise((r) => setTimeout(r, 40));
    assert.ok(frames.length >= 2, "upgraded WS client must receive initial frames");

    const elapsedMs = await slowClosed;
    assert.ok(
      elapsedMs < 1500,
      `expected slowloris socket to close near handshakeTimeoutMs=120ms, took ${elapsedMs}ms`,
    );

    ws.close();
  } finally {
    await server.close();
  }
});
