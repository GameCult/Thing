import assert from "node:assert/strict";
import test from "node:test";

import {
  cursorCss,
  mountThingWeb,
  readHostHintsAt,
  RENDER_IR_VERSION,
  setTheme,
  STYLE_FLAG_BOLD,
  STYLE_FLAG_ITALIC,
  STYLE_FLAG_UNDERLINE,
  type ThingWebLike,
  type WebFrameLike,
  type WebHostHintsLike,
} from "../src/index.js";
import {
  CURSOR_CROSSHAIR,
  CURSOR_DEFAULT,
  CURSOR_EW_RESIZE,
  CURSOR_GRAB,
  CURSOR_GRABBING,
  CURSOR_MOVE,
  CURSOR_NESW_RESIZE,
  CURSOR_NOT_ALLOWED,
  CURSOR_NS_RESIZE,
  CURSOR_NWSE_RESIZE,
  CURSOR_POINTER,
  CURSOR_TEXT,
} from "../src/wasm.js";

type Listener = (ev: unknown) => void;

class FakeDomElement {
  tabIndex = 0;
  spellcheck = false;
  value = "";
  selectionStart: number | null = 0;
  selectionEnd: number | null = 0;
  width = 0;
  height = 0;
  clientWidth = 320;
  clientHeight = 200;
  readonly style: Record<string, string> = {};
  readonly attrs = new Map<string, string>();
  readonly listeners = new Map<string, Set<Listener>>();
  readonly children: FakeDomElement[] = [];
  parent: FakeDomElement | null = null;
  removed = false;

  constructor(
    readonly tagName: string,
    readonly ownerDocument: FakeDomDocument,
  ) {}

  setAttribute(name: string, value: string): void {
    this.attrs.set(name, value);
  }

  addEventListener(type: string, fn: Listener): void {
    let set = this.listeners.get(type);
    if (!set) {
      set = new Set();
      this.listeners.set(type, set);
    }
    set.add(fn);
  }

  removeEventListener(type: string, fn: Listener): void {
    this.listeners.get(type)?.delete(fn);
  }

  dispatch(type: string, ev: Record<string, unknown> = {}, bubble = true): void {
    const event = { target: this, ...ev };
    // eslint-disable-next-line @typescript-eslint/no-this-alias
    let cur: FakeDomElement | null = this;
    while (cur) {
      for (const fn of [...(cur.listeners.get(type) ?? [])]) {
        fn(event);
      }
      if (!bubble) break;
      cur = cur.parent;
    }
  }

  appendChild(child: FakeDomElement): FakeDomElement {
    child.parent = this;
    this.children.push(child);
    return child;
  }

  remove(): void {
    this.removed = true;
    if (this.parent) {
      const idx = this.parent.children.indexOf(this);
      if (idx >= 0) this.parent.children.splice(idx, 1);
      this.parent = null;
    }
  }

  focus(_opts?: { preventScroll?: boolean }): void {
    this.ownerDocument.activeElement = this;
  }

  setSelectionRange(start: number, end: number): void {
    this.selectionStart = start;
    this.selectionEnd = end;
  }

  getBoundingClientRect(): { left: number; top: number } {
    return { left: 0, top: 0 };
  }

  readonly capturedPointerIds = new Set<number>();
  readonly setCaptureCalls: number[] = [];
  readonly releaseCaptureCalls: number[] = [];

  setPointerCapture(pointerId: number): void {
    this.setCaptureCalls.push(pointerId);
    this.capturedPointerIds.add(pointerId);
  }
  hasPointerCapture(pointerId: number): boolean {
    return this.capturedPointerIds.has(pointerId);
  }
  releasePointerCapture(pointerId: number): void {
    this.releaseCaptureCalls.push(pointerId);
    if (this.capturedPointerIds.delete(pointerId)) {
      this.dispatch("lostpointercapture", { pointerId }, false);
    }
  }

  getContext(kind: string): unknown {
    if (kind !== "2d") return null;
    return {
      fillStyle: "",
      strokeStyle: "",
      lineWidth: 1,
      lineCap: "butt",
      lineJoin: "miter",
      miterLimit: 10,
      globalAlpha: 1,
      shadowOffsetX: 0,
      shadowOffsetY: 0,
      shadowBlur: 0,
      shadowColor: "rgba(0, 0, 0, 0)",
      clearRect: () => {},
      fillRect: () => {},
      strokeRect: () => {},
      beginPath: () => {},
      closePath: () => {},
      moveTo: () => {},
      lineTo: () => {},
      quadraticCurveTo: () => {},
      bezierCurveTo: () => {},
      arcTo: () => {},
      arc: () => {},
      rect: () => {},
      fill: () => {},
      stroke: () => {},
      save: () => {},
      restore: () => {},
      clip: () => {},
      transform: () => {},
      setTransform: () => {},
      drawImage: () => {},
      createLinearGradient: () => ({ addColorStop: () => {} }),
      createRadialGradient: () => ({ addColorStop: () => {} }),
    };
  }
}

class FakeDomDocument {
  activeElement: FakeDomElement | null = null;
  defaultView!: FakeWindow;

  createElement(tag: string): FakeDomElement {
    return new FakeDomElement(tag.toUpperCase(), this);
  }
}

class FakeWindow {
  devicePixelRatio = 2;
  private nextRaf = 1;
  private nextTimer = 1;
  readonly rafs = new Map<number, () => void>();
  readonly cancelledRafs: number[] = [];
  readonly timers = new Map<number, () => void>();
  readonly clearedTimers: number[] = [];

  getComputedStyle(el: FakeDomElement): { position: string } {
    return { position: el.style.position || "static" };
  }

  requestAnimationFrame(cb: () => void): number {
    const id = this.nextRaf++;
    this.rafs.set(id, cb);
    return id;
  }

  cancelAnimationFrame(id: number): void {
    this.cancelledRafs.push(id);
    this.rafs.delete(id);
  }

  setTimeout(cb: () => void, _ms: number): number {
    const id = this.nextTimer++;
    this.timers.set(id, cb);
    return id;
  }

  clearTimeout(id: number): void {
    this.clearedTimers.push(id);
    this.timers.delete(id);
  }

  flushRaf(): void {
    const entries = [...this.rafs.entries()];
    this.rafs.clear();
    for (const [, cb] of entries) cb();
  }
}

class FakeWs {
  static instances: FakeWs[] = [];
  binaryType = "";
  readyState = 0;
  onopen: ((ev: unknown) => void) | null = null;
  onmessage: ((ev: { data: unknown }) => void) | null = null;
  onerror: ((ev: unknown) => void) | null = null;
  onclose: ((ev: unknown) => void) | null = null;
  closed = false;

  constructor(readonly url: string) {
    FakeWs.instances.push(this);
  }

  send(): void {}
  close(): void {
    this.closed = true;
    this.readyState = 3;
  }
  triggerOpen(): void {
    this.readyState = 1;
    this.onopen?.({});
  }
  triggerClose(): void {
    this.readyState = 3;
    this.onclose?.({});
  }
}

function emptyFrame(hasNextWake = false, nextWakeMs = 0): WebFrameLike {
  const emptyU32 = new Uint32Array(0);
  const emptyF32 = new Float32Array(0);
  return {
    version: () => RENDER_IR_VERSION,
    ops_len: () => 0,
    op_kinds: () => emptyU32,
    op_data: () => emptyU32,
    op_floats: () => emptyF32,
    glyph_ids: () => emptyU32,
    glyph_xy: () => emptyF32,
    points_xy: () => emptyF32,
    path_kinds: () => emptyU32,
    path_flags: () => emptyU32,
    path_floats: () => emptyF32,
    gradient_kinds: () => emptyU32,
    gradient_floats: () => emptyF32,
    gradient_spans: () => emptyU32,
    stop_offsets: () => emptyF32,
    stop_colors: () => emptyU32,
    shadow_floats: () => emptyF32,
    shadow_colors: () => emptyU32,
    axis_tags: () => emptyU32,
    axis_values: () => emptyF32,
    bytes: () => new Uint8Array(0),
    outbound_spans: () => emptyU32,
    effect_kinds: () => emptyU32,
    effect_spans: () => emptyU32,
    diag_codes: () => emptyU32,
    diag_spans: () => emptyU32,
    has_next_wake: () => hasNextWake,
    next_wake_ms: () => nextWakeMs,
    has_clipboard: () => false,
    clipboard_text: () => "",
    wants_pointer: () => false,
    wants_wheel: () => false,
    wants_pointer_handler: () => false,
    wants_keyboard: () => false,
    cursor_shape: () => 0,
    is_confirming: () => false,
    ime_active: () => false,
    ime_multiline: () => false,
    ime_caret_x: () => 0,
    ime_caret_y: () => 0,
    ime_caret_w: () => 0,
    ime_caret_h: () => 0,
    ime_node: () => "",
    ime_text: () => "",
    ime_selection_start: () => 0,
    ime_selection_end: () => 0,
    ime_has_composition: () => false,
    ime_composition_start: () => 0,
    ime_composition_end: () => 0,
  };
}

test("setTheme encodes NUL-separated names, font IDs, and style flags matching Rust ThingWeb::set_theme", () => {
  const calls: unknown[][] = [];
  const host = {
    set_theme: (...args: unknown[]) => calls.push(args),
  };

  setTheme(host, {});
  assert.deepEqual(calls[0], [
    -1,
    "",
    new Uint32Array(0),
    "",
    new Uint32Array(0),
    new Int32Array(0),
    new Float32Array(0),
    new Uint8Array(0),
  ]);

  calls.length = 0;
  setTheme(host, {
    scrollbar: 10,
    colors: [
      { name: "bg", rgba: 0x102030ff },
      { name: "accent", rgba: 0xff00ff80 },
    ],
    styles: [
      { name: "body", rgba: 0x112233ff, fontId: 2, size: 18, bold: true, italic: true, underline: true },
      { name: "mono", rgba: 0xffffffff, fontId: null, size: 14, bold: false, italic: true },
    ],
  });

  assert.equal(calls.length, 1);
  const [sb, cNames, cRgba, sNames, sRgba, sFonts, sSizes, sFlags] = calls[0];
  assert.equal(sb, 10);
  assert.equal(cNames, "bg\0accent");
  assert.deepEqual(cRgba, new Uint32Array([0x102030ff, 0xff00ff80]));
  assert.equal(sNames, "body\0mono");
  assert.deepEqual(sRgba, new Uint32Array([0x112233ff, 0xffffffff]));
  assert.deepEqual(sFonts, new Int32Array([2, -1]));
  assert.deepEqual(sSizes, new Float32Array([18, 14]));
  assert.deepEqual(
    sFlags,
    new Uint8Array([STYLE_FLAG_BOLD | STYLE_FLAG_ITALIC | STYLE_FLAG_UNDERLINE, STYLE_FLAG_ITALIC]),
  );

  assert.throws(() => setTheme(host, { scrollbar: Number.NaN }), /finite/);
  assert.throws(() => setTheme(host, { colors: [{ name: "bad\0name", rgba: 0 }] }), /NUL/);
  assert.throws(() => setTheme(host, { styles: [{ name: "bad\0s", rgba: 0, size: 12 }] }), /NUL/);
  assert.throws(() => setTheme(host, { styles: [{ name: "s", rgba: 0, size: 0 }] }), /positive/);
});

test("mountThingWeb resyncs focus on WS reconnect, passes embed keydowns through, idles at zero wakes, and disposes cleanly", () => {
  const prevRO = globalThis.ResizeObserver;
  const prevWS = globalThis.WebSocket;
  let roDisconnected = false;

  class FakeRO {
    observe(): void {}
    disconnect(): void {
      roDisconnected = true;
    }
  }

  FakeWs.instances = [];
  (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = FakeRO;
  (globalThis as unknown as { WebSocket: unknown }).WebSocket = FakeWs;

  try {
    const win = new FakeWindow();
    const doc = new FakeDomDocument();
    doc.defaultView = win;
    const container = doc.createElement("div");

    const ops: Array<{ op: string; args: unknown[] }> = [];
    const takeOps = (): Array<{ op: string; args: unknown[] }> => ops.splice(0, ops.length);
    let nextWake = false;
    const host: ThingWebLike = {
      font_upem: () => 1000,
      glyph_outline: () => undefined,
      register_font: () => 0,
      set_theme: () => {},
      apply_ws_frame: () => false,
      reset_store: () => ops.push({ op: "reset_store", args: [] }),
      show_surface_key: () => {},
      clear_surface: () => {},
      push_key: (k, c, m, r) => ops.push({ op: "push_key", args: [k, c, m, r] }),
      push_text: (t) => ops.push({ op: "push_text", args: [t] }),
      push_compose: () => {},
      push_pointer_down: () => {},
      push_pointer_move: () => {},
      push_pointer_up: () => {},
      push_pointer_cancel: () => {},
      push_cursor_left: () => {},
      push_wheel: () => {},
      push_focus: (f) => ops.push({ op: "push_focus", args: [f] }),
      confirm: () => {},
      confirming: () => undefined,
      resume: () => {},
      frame: () => emptyFrame(nextWake, Date.now() + 500),
    };

    const mounted = mountThingWeb({
      container: container as unknown as HTMLElement,
      host,
      wsUrl: "ws://127.0.0.1:9999/ws",
    });
    const canvas = mounted.canvas as unknown as FakeDomElement;
    const ta = container.children.find((c) => c.tagName === "TEXTAREA")!;
    assert.ok(ta);

    // Initial scheduled rAF paints one frame and leaves 0 rAFs and 0 timers when idle.
    assert.equal(win.rafs.size, 1);
    win.flushRaf();
    assert.equal(win.rafs.size, 0, "idle surface schedules 0 rAFs");
    assert.equal(win.timers.size, 0, "idle surface schedules 0 timers");

    // Focus canvas -> hasHostFocus becomes true.
    canvas.dispatch("focusin");
    assert.deepEqual(takeOps(), [{ op: "push_focus", args: [true] }]);

    // Initial open + reconnect both reset_store and re-push focus(true) when DOM has focus.
    FakeWs.instances[0].triggerOpen();
    assert.deepEqual(takeOps(), [
      { op: "reset_store", args: [] },
      { op: "push_focus", args: [true] },
    ]);

    // Embed child DOM element receives keydown without being intercepted or preventDefault()'d.
    const embedChild = doc.createElement("input");
    container.appendChild(embedChild);
    let embedPrevented = false;
    embedChild.dispatch("keydown", {
      key: "a",
      isComposing: false,
      keyCode: 65,
      repeat: false,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
      preventDefault: () => {
        embedPrevented = true;
      },
    });
    assert.equal(embedPrevented, false);
    assert.deepEqual(takeOps(), []);

    // Keydown directly on canvas or textarea IS forwarded to Thing, without preventDefault when wants_keyboard() is false.
    let canvasPrevented = false;
    canvas.dispatch("keydown", {
      key: "a",
      isComposing: false,
      keyCode: 65,
      repeat: false,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
      preventDefault: () => {
        canvasPrevented = true;
      },
    });
    assert.equal(canvasPrevented, false);
    const canvasOps = takeOps();
    assert.equal(canvasOps.filter((o) => o.op === "push_key").length, 1);
    assert.equal(canvasOps.filter((o) => o.op === "push_text").length, 1);

    // Next frame with has_next_wake() schedules a wake timer; dispose cancels rAF + timer + RO + WS.
    nextWake = true;
    win.flushRaf();
    assert.equal(win.timers.size, 1);
    mounted.markDirty();
    assert.equal(win.rafs.size, 1);

    mounted.dispose();
    assert.equal(win.rafs.size, 0);
    assert.equal(win.cancelledRafs.length, 1);
    assert.equal(win.timers.size, 0);
    assert.equal(win.clearedTimers.length, 1);
    assert.equal(roDisconnected, true);
    assert.equal(FakeWs.instances[0].closed, true);
    assert.equal(canvas.removed, true);
    assert.equal(ta.removed, true);

    // markDirty after dispose is a no-op.
    mounted.markDirty();
    assert.equal(win.rafs.size, 0);
  } finally {
    (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = prevRO;
    (globalThis as unknown as { WebSocket: unknown }).WebSocket = prevWS;
  }
});

test("mountThingWeb pointer capture tracks button/pointerId, handles synchronous lostpointercapture, suppresses middle mousedown autoscroll, and cleans up all listeners on dispose", () => {
  const prevRO = globalThis.ResizeObserver;

  class FakeRO {
    observe(): void {}
    disconnect(): void {}
  }

  (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = FakeRO;

  try {
    const win = new FakeWindow();
    const doc = new FakeDomDocument();
    doc.defaultView = win;
    const container = doc.createElement("div");

    const ops: Array<{ op: string; args: unknown[] }> = [];
    const takeOps = (): Array<{ op: string; args: unknown[] }> => ops.splice(0, ops.length);
    const host: ThingWebLike = {
      font_upem: () => 1000,
      glyph_outline: () => undefined,
      register_font: () => 0,
      set_theme: () => {},
      apply_ws_frame: () => false,
      reset_store: () => {},
      show_surface_key: () => {},
      clear_surface: () => {},
      push_key: () => {},
      push_text: () => {},
      push_compose: () => {},
      push_pointer_down: (x, y, b, m) => ops.push({ op: "down", args: [x, y, b, m] }),
      push_pointer_move: (x, y, btns, m) => ops.push({ op: "move", args: [x, y, btns, m] }),
      push_pointer_up: (x, y, b, m) => ops.push({ op: "up", args: [x, y, b, m] }),
      push_pointer_cancel: () => ops.push({ op: "cancel", args: [] }),
      push_cursor_left: () => ops.push({ op: "cursor_left", args: [] }),
      push_wheel: () => {},
      push_focus: () => {},
      confirm: () => {},
      confirming: () => undefined,
      resume: () => {},
      frame: () => emptyFrame(),
    };

    const mounted = mountThingWeb({
      container: container as unknown as HTMLElement,
      host,
    });
    const canvas = mounted.canvas as unknown as FakeDomElement;
    win.flushRaf();

    const ptrEv = (pointerId: number, button: number, clientX = 10, clientY = 20) => ({
      pointerId,
      button,
      clientX,
      clientY,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });

    // 1. Normal click: releasePointerCapture fires lostpointercapture synchronously,
    //    yet NO spurious push_pointer_cancel() may be emitted.
    canvas.dispatch("pointerdown", ptrEv(1, 0, 10, 20), false);
    assert.deepEqual(canvas.setCaptureCalls, [1]);
    assert.equal(canvas.hasPointerCapture(1), true);
    canvas.dispatch("pointerup", ptrEv(1, 0, 10, 20), false);
    assert.deepEqual(canvas.releaseCaptureCalls, [1]);
    assert.equal(canvas.hasPointerCapture(1), false);
    assert.deepEqual(
      takeOps().map((o) => o.op),
      ["down", "up"],
      "normal pointerup with synchronous lostpointercapture must NOT emit cancel",
    );

    // 2. Unrelated-button down & up while Middle (button=1) is captured does NOT re-acquire
    //    or drop capture; only matching Middle release drops capture.
    canvas.setCaptureCalls.length = 0;
    canvas.releaseCaptureCalls.length = 0;
    canvas.dispatch("pointerdown", ptrEv(2, 1, 30, 40), false);
    assert.deepEqual(canvas.setCaptureCalls, [2]);
    assert.equal(canvas.hasPointerCapture(2), true);

    canvas.dispatch("pointerdown", ptrEv(2, 0, 35, 45), false);
    assert.deepEqual(canvas.setCaptureCalls, [2], "second button down must not re-call setPointerCapture");
    canvas.dispatch("pointerup", ptrEv(2, 0, 35, 45), false);
    assert.deepEqual(canvas.releaseCaptureCalls, [], "unrelated button up must NOT release capture");
    assert.equal(canvas.hasPointerCapture(2), true);

    // Matching Middle release drops capture cleanly with no cancel.
    canvas.dispatch("pointerup", ptrEv(2, 1, 40, 50), false);
    assert.deepEqual(canvas.releaseCaptureCalls, [2]);
    assert.equal(canvas.hasPointerCapture(2), false);
    assert.equal(
      takeOps().filter((o) => o.op === "cancel").length,
      0,
      "matching Middle release must not emit cancel",
    );

    // 3. Unexpected lostpointercapture while held emits push_pointer_cancel() ONCE;
    //    unrelated pointerId is ignored, and follow-up pointercancel does NOT double-cancel.
    canvas.dispatch("pointerdown", ptrEv(3, 1, 50, 60), false);
    takeOps();
    canvas.dispatch("lostpointercapture", { pointerId: 999 }, false);
    assert.deepEqual(takeOps(), [], "unrelated pointerId lostpointercapture must be ignored");

    canvas.dispatch("lostpointercapture", { pointerId: 3 }, false);
    assert.deepEqual(
      takeOps().map((o) => o.op),
      ["cancel"],
      "lostpointercapture while held must emit push_pointer_cancel once",
    );
    canvas.dispatch("pointercancel", { pointerId: 3 }, false);
    assert.deepEqual(takeOps(), [], "subsequent pointercancel after lostpointercapture must not double-cancel");

    // 4. mousedown button === 1 calls preventDefault() (suppressing middle-click autoscroll),
    //    while button === 0 does NOT call preventDefault().
    let middlePrevented = false;
    canvas.dispatch(
      "mousedown",
      {
        button: 1,
        preventDefault: () => {
          middlePrevented = true;
        },
      },
      false,
    );
    assert.equal(middlePrevented, true, "mousedown button===1 must call preventDefault()");

    let primaryPrevented = false;
    canvas.dispatch(
      "mousedown",
      {
        button: 0,
        preventDefault: () => {
          primaryPrevented = true;
        },
      },
      false,
    );
    assert.equal(primaryPrevented, false, "mousedown button===0 must NOT call preventDefault()");

    // 5. dispose() removes ALL canvas listeners including lostpointercapture and mousedown.
    mounted.dispose();
    for (const [eventType, set] of canvas.listeners.entries()) {
      assert.equal(set.size, 0, `expected canvas listener ${eventType} to be removed on dispose()`);
    }
    let afterDisposePrevented = false;
    canvas.dispatch(
      "mousedown",
      {
        button: 1,
        preventDefault: () => {
          afterDisposePrevented = true;
        },
      },
      false,
    );
    assert.equal(afterDisposePrevented, false);
    canvas.dispatch("lostpointercapture", { pointerId: 3 }, false);
    assert.deepEqual(takeOps(), []);
  } finally {
    (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = prevRO;
  }
});

test("mountThingWeb does not strand capturedPointer when setPointerCapture throws and clears capture on WS reconnect onReset", () => {
  const prevRO = globalThis.ResizeObserver;
  const prevWS = globalThis.WebSocket;

  class FakeRO {
    observe(): void {}
    disconnect(): void {}
  }

  FakeWs.instances = [];
  (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = FakeRO;
  (globalThis as unknown as { WebSocket: unknown }).WebSocket = FakeWs;

  try {
    const win = new FakeWindow();
    const doc = new FakeDomDocument();
    doc.defaultView = win;
    const container = doc.createElement("div");

    const ops: Array<{ op: string; args: unknown[] }> = [];
    const takeOps = (): Array<{ op: string; args: unknown[] }> => ops.splice(0, ops.length);
    const host: ThingWebLike = {
      font_upem: () => 1000,
      glyph_outline: () => undefined,
      register_font: () => 0,
      set_theme: () => {},
      apply_ws_frame: () => false,
      reset_store: () => ops.push({ op: "reset_store", args: [] }),
      show_surface_key: () => {},
      clear_surface: () => {},
      push_key: () => {},
      push_text: () => {},
      push_compose: () => {},
      push_pointer_down: (x, y, b, m) => ops.push({ op: "down", args: [x, y, b, m] }),
      push_pointer_move: (x, y, btns, m) => ops.push({ op: "move", args: [x, y, btns, m] }),
      push_pointer_up: (x, y, b, m) => ops.push({ op: "up", args: [x, y, b, m] }),
      push_pointer_cancel: () => ops.push({ op: "cancel", args: [] }),
      push_cursor_left: () => ops.push({ op: "cursor_left", args: [] }),
      push_wheel: () => {},
      push_focus: () => {},
      confirm: () => {},
      confirming: () => undefined,
      resume: () => {},
      frame: () => emptyFrame(),
    };

    const mounted = mountThingWeb({
      container: container as unknown as HTMLElement,
      host,
      wsUrl: "ws://127.0.0.1:9999/ws",
    });
    const canvas = mounted.canvas as unknown as FakeDomElement;
    win.flushRaf();
    FakeWs.instances[0].triggerOpen();
    takeOps();

    const ptrEv = (pointerId: number, button: number, clientX = 10, clientY = 20) => ({
      pointerId,
      button,
      clientX,
      clientY,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });

    // 1. Throwing setPointerCapture on a synthetic pointerdown must NOT strand capturedPointer.
    const origSetCapture = canvas.setPointerCapture.bind(canvas);
    let throwNext = true;
    canvas.setPointerCapture = (pointerId: number): void => {
      if (throwNext) {
        throwNext = false;
        throw new Error("InvalidPointerId");
      }
      origSetCapture(pointerId);
    };

    canvas.dispatch("pointerdown", ptrEv(99, 0, 10, 20), false);
    assert.deepEqual(canvas.setCaptureCalls, []);
    assert.equal(canvas.hasPointerCapture(99), false);

    // Subsequent real pointerdown (different pointerId/button, no intervening pointerup)
    // must still acquire capture cleanly!
    canvas.dispatch("pointerdown", ptrEv(7, 1, 25, 35), false);
    assert.deepEqual(canvas.setCaptureCalls, [7]);
    assert.equal(canvas.hasPointerCapture(7), true);
    takeOps();

    // 2. WS reconnect onReset while pointerId=7 is captured releases capture cleanly without
    //    emitting a spurious push_pointer_cancel() and clears capturedPointer for future downs.
    FakeWs.instances[0].triggerOpen();
    assert.deepEqual(canvas.releaseCaptureCalls, [7]);
    assert.equal(canvas.hasPointerCapture(7), false);
    assert.deepEqual(
      takeOps().map((o) => o.op),
      ["reset_store"],
      "onReset releasePointerCapture must not emit spurious cancel before reset_store",
    );

    // After onReset, a new pointerdown acquires capture cleanly.
    canvas.dispatch("pointerdown", ptrEv(8, 0, 30, 40), false);
    assert.deepEqual(canvas.setCaptureCalls, [7, 8]);
    assert.equal(canvas.hasPointerCapture(8), true);

    mounted.dispose();
  } finally {
    (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = prevRO;
    (globalThis as unknown as { WebSocket: unknown }).WebSocket = prevWS;
  }
});

test("cursorCss maps all 12 CursorIcon shapes and mountThingWeb forwards pointermove buttons + pointerleave", () => {
  const expected: Array<[number, string]> = [
    [CURSOR_DEFAULT, "default"],
    [CURSOR_POINTER, "pointer"],
    [CURSOR_TEXT, "text"],
    [CURSOR_EW_RESIZE, "ew-resize"],
    [CURSOR_NS_RESIZE, "ns-resize"],
    [CURSOR_GRAB, "grab"],
    [CURSOR_GRABBING, "grabbing"],
    [CURSOR_MOVE, "move"],
    [CURSOR_NOT_ALLOWED, "not-allowed"],
    [CURSOR_CROSSHAIR, "crosshair"],
    [CURSOR_NESW_RESIZE, "nesw-resize"],
    [CURSOR_NWSE_RESIZE, "nwse-resize"],
  ];
  for (const [shape, css] of expected) {
    assert.equal(cursorCss(shape), css, `cursor shape ${shape} must map to ${css}`);
  }

  const prevRO = (globalThis as unknown as { ResizeObserver?: unknown }).ResizeObserver;
  const prevWS = (globalThis as unknown as { WebSocket?: unknown }).WebSocket;
  class NoopWs {
    binaryType = "";
    readyState = 0;
    onopen: ((ev: unknown) => void) | null = null;
    onmessage: ((ev: { data: unknown }) => void) | null = null;
    onerror: ((ev: unknown) => void) | null = null;
    onclose: ((ev: unknown) => void) | null = null;
    send(): void {}
    close(): void { this.readyState = 3; }
  }
  (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = class {
    observe(): void {}
    disconnect(): void {}
  };
  (globalThis as unknown as { WebSocket: unknown }).WebSocket = NoopWs;

  try {
    const win = new FakeWindow();
    const doc = new FakeDomDocument();
    doc.defaultView = win;
    const container = doc.createElement("div");

    let currentCursor = CURSOR_GRAB;
    const ops: Array<{ op: string; args: unknown[] }> = [];
    const host: ThingWebLike = {
      font_upem: () => 1000,
      glyph_outline: () => undefined,
      register_font: () => 0,
      set_theme: () => {},
      apply_ws_frame: () => false,
      reset_store: () => {},
      show_surface_key: () => {},
      clear_surface: () => {},
      push_key: () => {},
      push_text: () => {},
      push_compose: () => {},
      push_pointer_down: () => {},
      push_pointer_move: (x, y, btns, m) => ops.push({ op: "move", args: [x, y, btns, m] }),
      push_pointer_up: () => {},
      push_pointer_cancel: () => {},
      push_cursor_left: () => ops.push({ op: "cursor_left", args: [] }),
      push_wheel: () => {},
      push_focus: () => {},
      confirm: () => {},
      confirming: () => undefined,
      resume: () => {},
      frame: () => ({
        ...emptyFrame(),
        cursor_shape: () => currentCursor,
      }),
    };

    const mounted = mountThingWeb({
      container: container as unknown as HTMLElement,
      host,
      wsUrl: "ws://127.0.0.1:9999/ws",
    });
    const canvas = mounted.canvas as unknown as FakeDomElement;
    win.flushRaf();
    assert.equal(canvas.style.cursor, "grab");

    currentCursor = CURSOR_NESW_RESIZE;
    canvas.dispatch("pointermove", {
      pointerId: 1,
      clientX: 42,
      clientY: 24,
      buttons: 5,
      shiftKey: true,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    }, false);
    assert.equal(win.rafs.size, 1);
    win.flushRaf();
    assert.equal(canvas.style.cursor, "nesw-resize");

    canvas.dispatch("pointerleave", { pointerId: 1 }, false);
    assert.equal(win.rafs.size, 1);
    win.flushRaf();

    assert.deepEqual(ops, [
      { op: "move", args: [42, 24, 5, 1] },
      { op: "cursor_left", args: [] },
    ]);

    mounted.dispose();
    assert.equal(canvas.listeners.get("pointerleave")?.size ?? 0, 0);
  } finally {
    (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = prevRO;
    (globalThis as unknown as { WebSocket: unknown }).WebSocket = prevWS;
  }
});

test("readHostHintsAt and WebFrameLike report dragging, drag_over_surface, and active_drag_payload", () => {
  let dragState: { dragging: boolean; dragOverSurface: boolean; overSurface: boolean; payload: string } = {
    dragging: false,
    dragOverSurface: false,
    overSurface: true,
    payload: "",
  };
  let freed = 0;

  const host: ThingWebLike = {
    font_upem: () => 1000,
    glyph_outline: () => undefined,
    register_font: () => 0,
    set_theme: () => {},
    apply_ws_frame: () => false,
    reset_store: () => {},
    show_surface_key: () => {},
    clear_surface: () => {},
    push_key: () => {},
    push_text: () => {},
    push_compose: () => {},
    push_pointer_down: () => {},
    push_pointer_move: () => {},
    push_pointer_up: () => {},
    push_pointer_cancel: () => {},
    push_cursor_left: () => {},
    push_wheel: () => {},
    push_focus: () => {},
    host_hints_at: (): WebHostHintsLike => ({
      wants_pointer: dragState.dragging || dragState.overSurface,
      wants_wheel: false,
      wants_pointer_handler: dragState.dragging,
      over_surface: dragState.overSurface,
      wants_keyboard: false,
      cursor_shape: dragState.dragging ? CURSOR_GRABBING : CURSOR_DEFAULT,
      dragging: dragState.dragging,
      drag_over_surface: dragState.dragOverSurface,
      free: () => {
        freed += 1;
      },
    }),
    active_drag_payload: () => dragState.payload,
    confirm: () => {},
    confirming: () => undefined,
    resume: () => {},
    frame: () => ({
      ...emptyFrame(),
      over_surface: () => dragState.overSurface,
      dragging: () => dragState.dragging,
      drag_over_surface: () => dragState.dragOverSurface,
      active_drag_payload: () => dragState.payload,
    }),
  };

  assert.equal(readHostHintsAt({}, 0, 0), null);

  const idle = readHostHintsAt(host, 20, 20);
  assert.deepEqual(idle, {
    wantsPointer: true,
    wantsWheel: false,
    wantsPointerHandler: false,
    overSurface: true,
    wantsKeyboard: false,
    cursorShape: CURSOR_DEFAULT,
    dragging: false,
    dragOverSurface: false,
  });
  assert.equal(freed, 1);

  // Live drag off-surface: dragging=true, dragOverSurface=false
  dragState = { dragging: true, dragOverSurface: false, overSurface: false, payload: "item:sword" };
  const offSurface = readHostHintsAt(host, 360, 150);
  assert.equal(offSurface?.dragging, true);
  assert.equal(offSurface?.dragOverSurface, false);
  assert.equal(offSurface?.overSurface, false);
  assert.equal(host.active_drag_payload?.(), "item:sword");
  assert.equal(freed, 2);

  // Live drag over DropTarget: dragging=true, dragOverSurface=true
  dragState = { dragging: true, dragOverSurface: true, overSurface: true, payload: "item:sword" };
  const overTarget = readHostHintsAt(host, 140, 40);
  assert.equal(overTarget?.dragging, true);
  assert.equal(overTarget?.dragOverSurface, true);
  assert.equal(overTarget?.overSurface, true);
  assert.equal(freed, 3);

  const frame = host.frame(1000, 400, 200, 1);
  assert.equal(frame.dragging?.(), true);
  assert.equal(frame.drag_over_surface?.(), true);
  assert.equal(frame.active_drag_payload?.(), "item:sword");
});

test("mountThingWeb skips setPointerCapture and wheel preventDefault when host_hints_at says background/WebGL owns event", () => {
  const prevRO = (globalThis as unknown as { ResizeObserver?: unknown }).ResizeObserver;
  (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = class {
    observe(): void {}
    disconnect(): void {}
  };

  try {
    const win = new FakeWindow();
    const doc = new FakeDomDocument();
    doc.defaultView = win;
    const container = doc.createElement("div");

    let hintsState = {
      wants_pointer: false,
      wants_wheel: false,
      wants_pointer_handler: false,
      over_surface: false,
      wants_keyboard: false,
      cursor_shape: CURSOR_DEFAULT,
    };

    const wheelCalls: Array<[number, number, number, number]> = [];
    const downCalls: Array<[number, number, number]> = [];
    const host: ThingWebLike = {
      font_upem: () => 1000,
      glyph_outline: () => undefined,
      register_font: () => 0,
      set_theme: () => {},
      apply_ws_frame: () => false,
      reset_store: () => {},
      show_surface_key: () => {},
      clear_surface: () => {},
      push_key: () => {},
      push_text: () => {},
      push_compose: () => {},
      push_pointer_down: (x, y, b) => downCalls.push([x, y, b]),
      push_pointer_move: () => {},
      push_pointer_up: () => {},
      push_pointer_cancel: () => {},
      push_cursor_left: () => {},
      push_wheel: (x, y, dx, dy) => wheelCalls.push([x, y, dx, dy]),
      push_focus: () => {},
      host_hints_at: (): WebHostHintsLike => ({ ...hintsState }),
      confirm: () => {},
      confirming: () => undefined,
      resume: () => {},
      frame: () => emptyFrame(),
    };

    const mounted = mountThingWeb({
      container: container as unknown as HTMLElement,
      host,
    });
    const canvas = mounted.canvas as unknown as FakeDomElement;
    win.flushRaf();

    // 1. Over empty WebGL background: pointerdown must NOT capture pointer or steal focus,
    //    and wheel must NOT call preventDefault(), push_wheel, or schedule a rAF.
    canvas.dispatch(
      "pointerdown",
      { pointerId: 11, button: 0, clientX: 5, clientY: 5, shiftKey: false, ctrlKey: false, altKey: false, metaKey: false },
      false,
    );
    assert.deepEqual(canvas.setCaptureCalls, []);
    assert.notEqual(doc.activeElement, canvas);
    assert.deepEqual(downCalls, [[5, 5, 0]]);
    win.flushRaf();
    assert.equal(win.rafs.size, 0);

    let bgWheelPrevented = false;
    canvas.dispatch(
      "wheel",
      {
        clientX: 5,
        clientY: 5,
        deltaX: 0,
        deltaY: 120,
        deltaMode: 0,
        shiftKey: false,
        ctrlKey: false,
        altKey: false,
        metaKey: false,
        preventDefault: () => {
          bgWheelPrevented = true;
        },
      },
      false,
    );
    assert.equal(bgWheelPrevented, false);
    assert.deepEqual(wheelCalls, [], "wantsWheel === false must NOT push_wheel to host");
    assert.equal(win.rafs.size, 0, "wantsWheel === false must NOT schedule wasted rAF");

    // Non-finite coords in readHostHintsAt return idle default hints without calling host_hints_at.
    const nanHints = readHostHintsAt(host, Number.NaN, Number.POSITIVE_INFINITY);
    assert.deepEqual(nanHints, {
      wantsPointer: false,
      wantsWheel: false,
      wantsPointerHandler: false,
      overSurface: false,
      wantsKeyboard: false,
      cursorShape: CURSOR_DEFAULT,
      dragging: false,
      dragOverSurface: false,
    });

    // 2. Over interactive Thing UI / scrollable container: pointerdown captures + focuses,
    //    and wheel calls push_wheel + preventDefault().
    hintsState = {
      wants_pointer: true,
      wants_wheel: true,
      wants_pointer_handler: false,
      over_surface: true,
      wants_keyboard: false,
      cursor_shape: CURSOR_POINTER,
    };
    canvas.dispatch(
      "pointerdown",
      { pointerId: 12, button: 0, clientX: 40, clientY: 30, shiftKey: false, ctrlKey: false, altKey: false, metaKey: false },
      false,
    );
    assert.deepEqual(canvas.setCaptureCalls, [12]);
    assert.equal(doc.activeElement, canvas);

    let uiWheelPrevented = false;
    canvas.dispatch(
      "wheel",
      {
        clientX: 40,
        clientY: 30,
        deltaX: 0,
        deltaY: -60,
        deltaMode: 0,
        shiftKey: false,
        ctrlKey: false,
        altKey: false,
        metaKey: false,
        preventDefault: () => {
          uiWheelPrevented = true;
        },
      },
      false,
    );
    assert.equal(uiWheelPrevented, true);
    assert.deepEqual(wheelCalls, [[40, 30, 0, -60]]);

    mounted.dispose();
  } finally {
    (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = prevRO;
  }
});

test("mountThingWeb skips keydown preventDefault when wants_keyboard is false and skips contextmenu preventDefault off-surface", () => {
  const prevRO = (globalThis as unknown as { ResizeObserver?: unknown }).ResizeObserver;
  (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = class {
    observe(): void {}
    disconnect(): void {}
  };

  try {
    const win = new FakeWindow();
    const doc = new FakeDomDocument();
    doc.defaultView = win;
    const container = doc.createElement("div");

    let wantsKb = false;
    let overSurface = false;
    const host: ThingWebLike = {
      font_upem: () => 1000,
      glyph_outline: () => undefined,
      register_font: () => 0,
      set_theme: () => {},
      apply_ws_frame: () => false,
      reset_store: () => {},
      show_surface_key: () => {},
      clear_surface: () => {},
      push_key: () => {},
      push_text: () => {},
      push_compose: () => {},
      push_pointer_down: () => {},
      push_pointer_move: () => {},
      push_pointer_up: () => {},
      push_pointer_cancel: () => {},
      push_cursor_left: () => {},
      push_wheel: () => {},
      push_focus: () => {},
      host_hints_at: (): WebHostHintsLike => ({
        wants_pointer: overSurface,
        wants_wheel: false,
        wants_pointer_handler: false,
        over_surface: overSurface,
        wants_keyboard: wantsKb,
        cursor_shape: CURSOR_DEFAULT,
      }),
      confirm: () => {},
      confirming: () => undefined,
      resume: () => {},
      frame: () => ({
        ...emptyFrame(),
        wants_keyboard: () => wantsKb,
      }),
    };

    const mounted = mountThingWeb({
      container: container as unknown as HTMLElement,
      host,
    });
    const canvas = mounted.canvas as unknown as FakeDomElement;
    win.flushRaf();

    // 1. Keydown with frame.wants_keyboard() === false skips preventDefault (WASD/Space reaches WebGL).
    let keyPreventedOff = false;
    canvas.dispatch("keydown", {
      key: "w",
      isComposing: false,
      keyCode: 87,
      repeat: false,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
      preventDefault: () => {
        keyPreventedOff = true;
      },
    });
    assert.equal(keyPreventedOff, false, "keydown must NOT call preventDefault when wants_keyboard() is false");

    // Once frame.wants_keyboard() flips to true (e.g. TextInput focused), keydown calls preventDefault.
    wantsKb = true;
    win.flushRaf();
    let keyPreventedOn = false;
    canvas.dispatch("keydown", {
      key: "w",
      isComposing: false,
      keyCode: 87,
      repeat: false,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
      preventDefault: () => {
        keyPreventedOn = true;
      },
    });
    assert.equal(keyPreventedOn, true, "keydown MUST call preventDefault when wants_keyboard() is true");

    // 2. Contextmenu over transparent background (overSurface === false) skips preventDefault.
    let ctxPreventedOff = false;
    canvas.dispatch(
      "contextmenu",
      {
        clientX: 10,
        clientY: 10,
        preventDefault: () => {
          ctxPreventedOff = true;
        },
      },
      false,
    );
    assert.equal(ctxPreventedOff, false, "contextmenu off-surface must NOT call preventDefault");

    // Over Thing surface (overSurface === true) calls preventDefault.
    overSurface = true;
    let ctxPreventedOn = false;
    canvas.dispatch(
      "contextmenu",
      {
        clientX: 40,
        clientY: 40,
        preventDefault: () => {
          ctxPreventedOn = true;
        },
      },
      false,
    );
    assert.equal(ctxPreventedOn, true, "contextmenu overSurface must call preventDefault");

    mounted.dispose();
  } finally {
    (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = prevRO;
  }
});

test("mountThingWeb ws.onReset clears lastWantsKeyboard immediately before next frame", () => {
  const prevRO = globalThis.ResizeObserver;
  const prevWS = globalThis.WebSocket;
  FakeWs.instances = [];
  (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = class {
    observe(): void {}
    disconnect(): void {}
  };
  (globalThis as unknown as { WebSocket: unknown }).WebSocket = FakeWs;

  try {
    const win = new FakeWindow();
    const doc = new FakeDomDocument();
    doc.defaultView = win;
    const container = doc.createElement("div");

    let wantsKb = true;
    const host: ThingWebLike = {
      font_upem: () => 1000,
      glyph_outline: () => undefined,
      register_font: () => 0,
      set_theme: () => {},
      apply_ws_frame: () => false,
      reset_store: () => {},
      show_surface_key: () => {},
      clear_surface: () => {},
      push_key: () => {},
      push_text: () => {},
      push_compose: () => {},
      push_pointer_down: () => {},
      push_pointer_move: () => {},
      push_pointer_up: () => {},
      push_pointer_cancel: () => {},
      push_cursor_left: () => {},
      push_wheel: () => {},
      push_focus: () => {},
      confirm: () => {},
      confirming: () => undefined,
      resume: () => {},
      frame: () => ({
        ...emptyFrame(),
        wants_keyboard: () => wantsKb,
      }),
    };

    const mounted = mountThingWeb({
      container: container as unknown as HTMLElement,
      host,
      wsUrl: "ws://127.0.0.1:9999/ws",
    });
    const canvas = mounted.canvas as unknown as FakeDomElement;
    win.flushRaf();

    // Verify wants_keyboard() === true prevents default before reconnect.
    let preventedBefore = false;
    canvas.dispatch("keydown", {
      key: "w",
      isComposing: false,
      keyCode: 87,
      repeat: false,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
      preventDefault: () => {
        preventedBefore = true;
      },
    });
    assert.equal(preventedBefore, true);

    // WS reconnect triggers onReset: lastWantsKeyboard resets immediately even before flushRaf!
    wantsKb = false;
    FakeWs.instances[0].triggerOpen();
    let preventedAfterReset = false;
    canvas.dispatch("keydown", {
      key: "w",
      isComposing: false,
      keyCode: 87,
      repeat: false,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
      preventDefault: () => {
        preventedAfterReset = true;
      },
    });
    assert.equal(preventedAfterReset, false, "ws.onReset must clear lastWantsKeyboard before next frame");

    mounted.dispose();
  } finally {
    (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = prevRO;
    (globalThis as unknown as { WebSocket: unknown }).WebSocket = prevWS;
  }
});

test("mountThingWeb surfaceKey calls show_surface_key on mount and inside ws.onReset after reset_store", () => {
  const prevRO = globalThis.ResizeObserver;
  const prevWS = globalThis.WebSocket;
  FakeWs.instances = [];
  (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = class {
    observe(): void {}
    disconnect(): void {}
  };
  (globalThis as unknown as { WebSocket: unknown }).WebSocket = FakeWs;

  try {
    const win = new FakeWindow();
    const doc = new FakeDomDocument();
    doc.defaultView = win;
    const container = doc.createElement("div");

    const ops: string[] = [];
    const host: ThingWebLike = {
      font_upem: () => 1000,
      glyph_outline: () => undefined,
      register_font: () => 0,
      set_font_fallback: (_fontIds: Uint32Array, _inheritAxes: boolean) => {},
      set_theme: () => {},
      apply_ws_frame: () => false,
      reset_store: () => {
        ops.push("reset_store");
      },
      show_surface_key: (key: string) => {
        ops.push(`show:${key}`);
      },
      clear_surface: () => {},
      push_key: () => {},
      push_text: () => {},
      push_compose: () => {},
      push_pointer_down: () => {},
      push_pointer_move: () => {},
      push_pointer_up: () => {},
      push_pointer_cancel: () => {},
      push_cursor_left: () => {},
      push_wheel: () => {},
      push_focus: () => {},
      confirm: () => {},
      confirming: () => undefined,
      resume: () => {},
      frame: () => emptyFrame(),
    };

    const mounted = mountThingWeb({
      container: container as unknown as HTMLElement,
      host,
      wsUrl: "ws://127.0.0.1:9999/ws",
      surfaceKey: "hud/main",
    });

    assert.deepEqual(ops, ["show:hud/main"], "surfaceKey must auto-show on mount");

    ops.length = 0;
    FakeWs.instances[0].triggerOpen();
    assert.deepEqual(
      ops,
      ["reset_store", "show:hud/main"],
      "ws.onReset must call show_surface_key(surfaceKey) after reset_store()",
    );

    mounted.dispose();
  } finally {
    (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = prevRO;
    (globalThis as unknown as { WebSocket: unknown }).WebSocket = prevWS;
  }
});

test("mountThingWeb cleans up canvas, textarea, and listeners when show_surface_key throws on mount", () => {
  const prevRO = globalThis.ResizeObserver;
  let disconnected = false;
  (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = class {
    observe(): void {}
    disconnect(): void {
      disconnected = true;
    }
  };

  try {
    const win = new FakeWindow();
    const doc = new FakeDomDocument();
    doc.defaultView = win;
    const container = doc.createElement("div");

    const host: ThingWebLike = {
      font_upem: () => 1000,
      glyph_outline: () => undefined,
      register_font: () => 0,
      set_theme: () => {},
      apply_ws_frame: () => false,
      reset_store: () => {},
      show_surface_key: (key: string) => {
        throw new Error(`invalid surface key ${key}`);
      },
      clear_surface: () => {},
      push_key: () => {},
      push_text: () => {},
      push_compose: () => {},
      push_pointer_down: () => {},
      push_pointer_move: () => {},
      push_pointer_up: () => {},
      push_pointer_cancel: () => {},
      push_cursor_left: () => {},
      push_wheel: () => {},
      push_focus: () => {},
      confirm: () => {},
      confirming: () => undefined,
      resume: () => {},
      frame: () => emptyFrame(),
    };

    assert.throws(
      () =>
        mountThingWeb({
          container: container as unknown as HTMLElement,
          host,
          surfaceKey: "bad-key",
        }),
      /invalid surface key bad-key/,
    );
    assert.equal(container.children.length, 0, "mounted canvas and IME textarea must be removed on throw");
    assert.equal(disconnected, true, "ResizeObserver must disconnect on throw");
    assert.equal(container.listeners.get("keydown")?.size ?? 0, 0, "container keydown listener must be removed");
    assert.equal(container.listeners.get("focusin")?.size ?? 0, 0, "container focusin listener must be removed");
    assert.equal(container.listeners.get("focusout")?.size ?? 0, 0, "container focusout listener must be removed");
  } finally {
    (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = prevRO;
  }
});
