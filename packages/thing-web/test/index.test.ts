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
  OP_IMAGE,
  TRANSFORM_HAS_ROTATION,
  TRANSFORM_HAS_SCALE,
  TRANSFORM_HAS_TRANSLATE,
  TRANSFORM_HAS_VISIBLE,
  TRANSFORM_HAS_Z_ORDER,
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
  readonly captureListeners = new Map<string, Set<Listener>>();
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

  addEventListener(type: string, fn: Listener, opts?: boolean | { capture?: boolean }): void {
    const capture = typeof opts === "boolean" ? opts : Boolean(opts?.capture);
    const map = capture ? this.captureListeners : this.listeners;
    let set = map.get(type);
    if (!set) {
      set = new Set();
      map.set(type, set);
    }
    set.add(fn);
  }

  removeEventListener(type: string, fn: Listener, opts?: boolean | { capture?: boolean }): void {
    const capture = typeof opts === "boolean" ? opts : Boolean(opts?.capture);
    const map = capture ? this.captureListeners : this.listeners;
    map.get(type)?.delete(fn);
  }

  dispatch(type: string, ev: Record<string, unknown> = {}, bubble = true): void {
    let stopped = false;
    const origStop = typeof ev.stopPropagation === "function" ? (ev.stopPropagation as () => void) : null;
    const event = {
      target: this,
      ...ev,
      stopPropagation: () => {
        stopped = true;
        origStop?.();
      },
    };
    const chain: FakeDomElement[] = [];
    // eslint-disable-next-line @typescript-eslint/no-this-alias
    let cur: FakeDomElement | null = this;
    while (cur) {
      chain.push(cur);
      if (!bubble) break;
      cur = cur.parent;
    }
    const win = bubble ? this.ownerDocument.defaultView : null;
    if (win) {
      for (const fn of [...(win.captureListeners.get(type) ?? [])]) {
        if (stopped) return;
        fn(event);
      }
    }
    for (let i = chain.length - 1; i >= 0; i--) {
      if (stopped) return;
      for (const fn of [...(chain[i].captureListeners.get(type) ?? [])]) {
        fn(event);
      }
    }
    for (const node of chain) {
      if (stopped) return;
      for (const fn of [...(node.listeners.get(type) ?? [])]) {
        fn(event);
      }
    }
    if (win && !stopped) {
      for (const fn of [...(win.listeners.get(type) ?? [])]) {
        if (stopped) return;
        fn(event);
      }
    }
  }

  appendChild(child: FakeDomElement): FakeDomElement {
    child.parent = this;
    this.children.push(child);
    return child;
  }

  contains(node: unknown): boolean {
    let cur = node as FakeDomElement | null | undefined;
    while (cur) {
      if (cur === this) return true;
      cur = cur.parent;
    }
    return false;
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

  blur(): void {
    if (this.ownerDocument.activeElement === this) {
      this.ownerDocument.activeElement = null;
      this.dispatch("focusout", { relatedTarget: null });
    }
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
  readonly listeners = new Map<string, Set<Listener>>();
  readonly captureListeners = new Map<string, Set<Listener>>();

  addEventListener(type: string, fn: Listener, opts?: boolean | { capture?: boolean }): void {
    const capture = typeof opts === "boolean" ? opts : Boolean(opts?.capture);
    const map = capture ? this.captureListeners : this.listeners;
    let set = map.get(type);
    if (!set) {
      set = new Set();
      map.set(type, set);
    }
    set.add(fn);
  }

  removeEventListener(type: string, fn: Listener, opts?: boolean | { capture?: boolean }): void {
    const capture = typeof opts === "boolean" ? opts : Boolean(opts?.capture);
    const map = capture ? this.captureListeners : this.listeners;
    map.get(type)?.delete(fn);
  }

  dispatch(type: string, ev: Record<string, unknown> = {}): void {
    let stopped = false;
    const origStop = typeof ev.stopPropagation === "function" ? (ev.stopPropagation as () => void) : null;
    const event = {
      ...ev,
      stopPropagation: () => {
        stopped = true;
        origStop?.();
      },
    };
    for (const fn of [...(this.captureListeners.get(type) ?? [])]) {
      if (stopped) return;
      fn(event);
    }
    for (const fn of [...(this.listeners.get(type) ?? [])]) {
      if (stopped) return;
      fn(event);
    }
  }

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
        cursor_shape: overSurface ? CURSOR_POINTER : CURSOR_DEFAULT,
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

test("passthrough mode routes unclaimed events to sibling WebGL canvas, manages eventTarget cursor, and cleans up", () => {
  const prevRO = globalThis.ResizeObserver;
  (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = class {
    observe(): void {}
    disconnect(): void {}
  };

  try {
    const win = new FakeWindow();
    const doc = new FakeDomDocument();
    doc.defaultView = win;

    const stage = doc.createElement("div");
    stage.style.cursor = "crosshair";
    const webglCanvas = doc.createElement("canvas");
    const overlayContainer = doc.createElement("div");
    stage.appendChild(webglCanvas);
    stage.appendChild(overlayContainer);

    const webglEvents: string[] = [];
    let lastWheelPrevented = false;
    let lastCtxPrevented = false;
    webglCanvas.addEventListener("pointerdown", () => webglEvents.push("down"));
    webglCanvas.addEventListener("pointermove", () => webglEvents.push("move"));
    webglCanvas.addEventListener("wheel", () => webglEvents.push("wheel"));
    webglCanvas.addEventListener("contextmenu", () => webglEvents.push("contextmenu"));

    const hostCalls: string[] = [];
    let overAt = (_x: number, _y: number) => false;
    let wheelAt = (_x: number, _y: number) => false;
    let cursorAt = (_x: number, _y: number) => CURSOR_DEFAULT;
    let frameOverSurface = false;
    let frameCursor = CURSOR_DEFAULT;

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
      push_pointer_down: (x, y) => hostCalls.push(`down:${x},${y}`),
      push_pointer_move: (x, y) => hostCalls.push(`move:${x},${y}`),
      push_pointer_up: (x, y) => hostCalls.push(`up:${x},${y}`),
      push_pointer_cancel: () => hostCalls.push("cancel"),
      push_cursor_left: () => hostCalls.push("left"),
      push_wheel: (x, y) => hostCalls.push(`wheel:${x},${y}`),
      push_focus: () => {},
      confirm: () => {},
      confirming: () => undefined,
      resume: () => {},
      host_hints_at: (x, y): WebHostHintsLike => ({
        wants_pointer: overAt(x, y),
        wants_wheel: wheelAt(x, y),
        wants_pointer_handler: false,
        over_surface: overAt(x, y),
        wants_keyboard: false,
        cursor_shape: cursorAt(x, y),
      }),
      frame: () => ({
        ...emptyFrame(),
        over_surface: () => frameOverSurface,
        cursor_shape: () => frameCursor,
      }),
    };

    const mounted = mountThingWeb({
      container: overlayContainer as unknown as HTMLElement,
      host,
      passthrough: true,
      eventTarget: stage as unknown as EventTarget,
    });

    assert.equal(mounted.canvas.style.pointerEvents, "none", "canvas must stay pointer-events: none");
    const ta = overlayContainer.children.find((c) => c.tagName === "TEXTAREA");
    assert.ok(ta, "ImeBridge textarea should exist");
    assert.equal(ta.style.pointerEvents, "none", "ImeBridge textarea must stay pointer-events: none");

    // 1. Click/wheel/contextmenu over transparent space pass straight to WebGL sibling canvas.
    overAt = () => false;
    wheelAt = () => false;
    webglCanvas.dispatch("pointerdown", { clientX: 10, clientY: 10, button: 0, pointerId: 1 });
    webglCanvas.dispatch("wheel", {
      clientX: 10,
      clientY: 10,
      deltaX: 0,
      deltaY: 12,
      deltaMode: 0,
      preventDefault: () => {
        lastWheelPrevented = true;
      },
    });
    webglCanvas.dispatch("contextmenu", {
      clientX: 10,
      clientY: 10,
      preventDefault: () => {
        lastCtxPrevented = true;
      },
    });
    assert.deepEqual(webglEvents, ["down", "wheel", "contextmenu"]);
    assert.equal(lastWheelPrevented, false);
    assert.equal(lastCtxPrevented, false);
    assert.equal(hostCalls.length, 0);
    assert.equal(stage.style.cursor, "crosshair");

    // 2. Hover onto Thing panel updates eventTarget cursor; leaving panel restores prior cursor.
    overAt = (x) => x >= 100;
    cursorAt = () => CURSOR_POINTER;
    frameOverSurface = true;
    frameCursor = CURSOR_POINTER;
    stage.dispatch("pointermove", { clientX: 120, clientY: 20, buttons: 0 });
    assert.equal(stage.style.cursor, "pointer");
    win.flushRaf();
    assert.equal(stage.style.cursor, "pointer");

    frameOverSurface = false;
    frameCursor = CURSOR_DEFAULT;
    stage.dispatch("pointermove", { clientX: 20, clientY: 20, buttons: 0 });
    assert.equal(stage.style.cursor, "crosshair", "prior target cursor must restore on !overSurface");

    // 3. Re-enter surface, then pointerleave restores prior cursor.
    stage.dispatch("pointermove", { clientX: 120, clientY: 20, buttons: 0 });
    assert.equal(stage.style.cursor, "pointer");
    stage.dispatch("pointerleave", {}, false);
    assert.equal(stage.style.cursor, "crosshair", "prior target cursor must restore on pointerleave");
    assert.ok(hostCalls.includes("left"));

    // 4. Claimed pointerdown + wheel + contextmenu stopPropagation; drag release on window clears activePointerId.
    webglEvents.length = 0;
    hostCalls.length = 0;
    wheelAt = (x) => x >= 100;
    webglCanvas.dispatch("pointerdown", { clientX: 120, clientY: 20, button: 0, pointerId: 7 });
    webglCanvas.dispatch("wheel", {
      clientX: 120,
      clientY: 20,
      deltaX: 0,
      deltaY: 10,
      deltaMode: 0,
      preventDefault: () => {
        lastWheelPrevented = true;
      },
    });
    webglCanvas.dispatch("contextmenu", {
      clientX: 120,
      clientY: 20,
      preventDefault: () => {
        lastCtxPrevented = true;
      },
    });
    assert.deepEqual(webglEvents, [], "claimed events must not reach sibling WebGL canvas");
    assert.equal(lastWheelPrevented, true);
    assert.equal(lastCtxPrevented, true);

    // Drag outside into WebGL space: capture-phase pointermove stops sibling WebGL moves,
    // pointerleave does not flicker cursor mid-drag, and pointerup on window clears activePointerId.
    overAt = () => false;
    webglCanvas.dispatch("pointermove", { clientX: 50, clientY: 20, buttons: 1 });
    assert.deepEqual(webglEvents, [], "active Thing drag must block sibling WebGL pointermove via capture");
    stage.dispatch("pointerleave", {}, false);
    assert.equal(stage.style.cursor, "pointer", "cursor must not flicker on pointerleave mid-drag");
    win.dispatch("pointerup", { clientX: 5, clientY: 5, button: 0, pointerId: 7 });
    assert.ok(hostCalls.includes("up:5,5"));
    assert.equal(stage.style.cursor, "crosshair");
    webglCanvas.dispatch("pointermove", { clientX: 15, clientY: 15, buttons: 0 });
    assert.deepEqual(webglEvents, ["move"], "after drag release, WebGL pointermove flows again");

    // 5. Re-enter surface and dispose -> cursor restores and all capture/window listeners detach.
    overAt = () => true;
    stage.dispatch("pointermove", { clientX: 120, clientY: 20, buttons: 0 });
    assert.equal(stage.style.cursor, "pointer");
    mounted.dispose();
    assert.equal(stage.style.cursor, "crosshair", "dispose() must restore prior target cursor");
    assert.equal(stage.captureListeners.get("pointerdown")?.size ?? 0, 0);
    assert.equal(stage.captureListeners.get("pointermove")?.size ?? 0, 0);
    assert.equal(stage.captureListeners.get("wheel")?.size ?? 0, 0);
    assert.equal(stage.captureListeners.get("contextmenu")?.size ?? 0, 0);
    assert.equal(win.captureListeners.get("pointerup")?.size ?? 0, 0);
    assert.equal(win.captureListeners.get("pointercancel")?.size ?? 0, 0);
    assert.equal(win.listeners.get("pointerup")?.size ?? 0, 0);
    assert.equal(win.listeners.get("pointercancel")?.size ?? 0, 0);
  } finally {
    (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = prevRO;
  }
});

test("H9b passthrough input routing: click-to-3D blurs & clears focus, button pointerup stopped, off-surface ItemDrag lets pointermove & pointerup reach 3D, and boundary wheel lets 3D zoom", () => {
  const prevRO = globalThis.ResizeObserver;
  (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = class {
    observe(): void {}
    disconnect(): void {}
  };

  try {
    const win = new FakeWindow();
    const doc = new FakeDomDocument();
    doc.defaultView = win;

    const stage = doc.createElement("div");
    stage.style.cursor = "crosshair";
    const webglCanvas = doc.createElement("canvas");
    const overlayContainer = doc.createElement("div");
    stage.appendChild(webglCanvas);
    stage.appendChild(overlayContainer);

    const webglEvents: Array<{ type: string; x?: number; y?: number; key?: string }> = [];
    let keyPrevented = false;
    let wheelPrevented = false;
    webglCanvas.addEventListener("pointerdown", (ev) => {
      const e = ev as { clientX?: number; clientY?: number };
      webglEvents.push({ type: "pointerdown", x: e.clientX, y: e.clientY });
    });
    webglCanvas.addEventListener("pointermove", (ev) => {
      const e = ev as { clientX?: number; clientY?: number };
      webglEvents.push({ type: "pointermove", x: e.clientX, y: e.clientY });
    });
    webglCanvas.addEventListener("pointerup", (ev) => {
      const e = ev as { clientX?: number; clientY?: number };
      webglEvents.push({ type: "pointerup", x: e.clientX, y: e.clientY });
    });
    webglCanvas.addEventListener("pointercancel", () => {
      webglEvents.push({ type: "pointercancel" });
    });
    webglCanvas.addEventListener("wheel", () => {
      webglEvents.push({ type: "wheel" });
    });

    let clearFocusCalls = 0;
    let overSurface = true;
    let dragging = false;
    let dragOverSurface = false;
    let wantsKeyboard = true;
    let wheelScrollY = 0;
    const maxScrollY = 100;
    const hostMoves: Array<[number, number]> = [];
    const hostUps: Array<[number, number]> = [];

    const host: ThingWebLike = {
      font_upem: () => 1000,
      glyph_outline: () => undefined,
      register_font: () => 0,
      set_theme: () => {},
      apply_ws_frame: () => false,
      reset_store: () => {},
      show_surface_key: () => {},
      clear_surface: () => {},
      clear_focus: () => {
        clearFocusCalls += 1;
        wantsKeyboard = false;
      },
      wants_wheel_delta: (x, _y, _dx, dy) => {
        if (x < 100) return false;
        return (dy < 0 && wheelScrollY > 0.5) || (dy > 0 && wheelScrollY + 0.5 < maxScrollY);
      },
      push_key: () => {},
      push_text: () => {},
      push_compose: () => {},
      push_pointer_down: () => {},
      push_pointer_move: (x, y) => hostMoves.push([x, y]),
      push_pointer_up: (x, y) => hostUps.push([x, y]),
      push_pointer_cancel: () => {},
      push_cursor_left: () => {},
      push_wheel: (_x, _y, _dx, dy) => {
        wheelScrollY = Math.max(0, Math.min(maxScrollY, wheelScrollY + dy));
      },
      push_focus: () => {},
      confirm: () => {},
      confirming: () => undefined,
      resume: () => {},
      host_hints_at: (): WebHostHintsLike => ({
        wants_pointer: overSurface || dragging,
        wants_wheel: overSurface,
        wants_pointer_handler: false,
        over_surface: overSurface,
        wants_keyboard: wantsKeyboard,
        cursor_shape: overSurface ? CURSOR_POINTER : CURSOR_DEFAULT,
        dragging,
        drag_over_surface: dragOverSurface,
      }),
      frame: () => ({
        ...emptyFrame(),
        over_surface: () => overSurface,
        wants_keyboard: () => wantsKeyboard,
        dragging: () => dragging,
        drag_over_surface: () => dragOverSurface,
      }),
    };

    const mounted = mountThingWeb({
      container: overlayContainer as unknown as HTMLElement,
      host,
      passthrough: true,
      eventTarget: stage as unknown as EventTarget,
    });
    const uiCanvas = mounted.canvas as unknown as FakeDomElement;
    let canvasBlurCalls = 0;
    const origBlur = uiCanvas.blur.bind(uiCanvas);
    uiCanvas.blur = () => {
      canvasBlurCalls += 1;
      origBlur();
    };

    // Sub-bug (b): Button click (pointerdown on UI -> pointerup on webglCanvas/window) MUST stop pointerup from 3D!
    webglCanvas.dispatch("pointerdown", { clientX: 120, clientY: 20, button: 0, pointerId: 1 });
    win.flushRaf(); // now hasHostFocus & wantsKeyboard=true
    assert.equal(doc.activeElement, uiCanvas);
    webglCanvas.dispatch("pointerup", { clientX: 120, clientY: 20, button: 0, pointerId: 1 });
    assert.equal(webglEvents.length, 0, "button pointerup must NOT leak to 3D webglCanvas");

    // Sub-bug (a): Clicking back into 3D scene (!claim) MUST blur canvas, restore cursor, call host.clear_focus(), and release WASD immediately!
    overSurface = false;
    webglCanvas.dispatch("pointerdown", { clientX: 20, clientY: 20, button: 0, pointerId: 2 });
    assert.equal(canvasBlurCalls, 1, "click-to-3D must blur UI canvas");
    assert.equal(clearFocusCalls, 1, "click-to-3D must call host.clear_focus()");
    assert.equal(stage.style.cursor, "crosshair", "click-to-3D must restore passthrough cursor");
    assert.equal(doc.activeElement, null, "UI canvas must no longer hold activeElement");
    assert.equal(webglEvents.length, 1);
    assert.equal(webglEvents[0].type, "pointerdown");

    keyPrevented = false;
    uiCanvas.dispatch("keydown", {
      key: "w",
      isComposing: false,
      keyCode: 87,
      repeat: false,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
      preventDefault: () => {
        keyPrevented = true;
      },
    });
    assert.equal(keyPrevented, false, "WASD must NOT be prevented after clicking back into 3D");

    // Sub-bug (c): Off-surface ItemDrag (dragging && !dragOverSurface) lets pointermove AND pointerup reach 3D!
    webglEvents.length = 0;
    hostMoves.length = 0;
    hostUps.length = 0;
    overSurface = true;
    webglCanvas.dispatch("pointerdown", { clientX: 120, clientY: 20, button: 0, pointerId: 3 });
    dragging = true;
    dragOverSurface = true;
    // While drag is still over UI surface, pointermove is stopped from 3D.
    webglCanvas.dispatch("pointermove", { clientX: 125, clientY: 25, buttons: 1 });
    assert.equal(webglEvents.length, 0, "on-surface ItemDrag move must stay blocked from 3D");

    // Drag moves off-surface onto 3D scene: BOTH Thing and 3D receive live coordinates!
    overSurface = false;
    dragOverSurface = false;
    webglCanvas.dispatch("pointermove", { clientX: 40, clientY: 50, buttons: 1 });
    assert.deepEqual(hostMoves.at(-1), [40, 50]);
    assert.deepEqual(webglEvents, [{ type: "pointermove", x: 40, y: 50 }]);

    // Drop off-surface over 3D: BOTH Thing and 3D receive pointerup!
    webglCanvas.dispatch("pointerup", { clientX: 40, clientY: 50, button: 0, pointerId: 3 });
    assert.deepEqual(hostUps, [[40, 50]]);
    assert.deepEqual(webglEvents, [
      { type: "pointermove", x: 40, y: 50 },
      { type: "pointerup", x: 40, y: 50 },
    ]);
    dragging = false;

    // pointercancel aligns with pointerup: stopped on claimed UI press, propagated on off-surface ItemDrag.
    webglEvents.length = 0;
    overSurface = true;
    webglCanvas.dispatch("pointerdown", { clientX: 120, clientY: 20, button: 0, pointerId: 4 });
    webglCanvas.dispatch("pointercancel", { clientX: 120, clientY: 20, pointerId: 4 });
    assert.deepEqual(webglEvents, [], "claimed UI pointercancel must not reach 3D");

    webglCanvas.dispatch("pointerdown", { clientX: 120, clientY: 20, button: 0, pointerId: 5 });
    dragging = true;
    overSurface = false;
    dragOverSurface = false;
    webglCanvas.dispatch("pointercancel", { clientX: 30, clientY: 30, pointerId: 5 });
    assert.deepEqual(webglEvents, [{ type: "pointercancel" }], "off-surface ItemDrag pointercancel propagates to 3D");
    dragging = false;

    // Sub-bug (d): Scroll-boundary wheel passes through to 3D camera zoom!
    webglEvents.length = 0;
    overSurface = true;
    wheelScrollY = 0;
    // At top (scrollY == 0), scrolling UP (dy = -20) must pass to 3D without preventDefault or stopPropagation.
    wheelPrevented = false;
    webglCanvas.dispatch("wheel", {
      clientX: 120,
      clientY: 20,
      deltaX: 0,
      deltaY: -20,
      deltaMode: 0,
      preventDefault: () => {
        wheelPrevented = true;
      },
    });
    assert.equal(wheelPrevented, false);
    assert.deepEqual(webglEvents, [{ type: "wheel" }], "top-boundary scroll-up must pass to 3D zoom");

    // Scrolling DOWN (dy = +50) from top has room -> consumed by Thing, blocked from 3D.
    webglEvents.length = 0;
    wheelPrevented = false;
    webglCanvas.dispatch("wheel", {
      clientX: 120,
      clientY: 20,
      deltaX: 0,
      deltaY: 50,
      deltaMode: 0,
      preventDefault: () => {
        wheelPrevented = true;
      },
    });
    assert.equal(wheelPrevented, true);
    assert.deepEqual(webglEvents, [], "mid-scroll wheel must stay in Thing");
    assert.equal(wheelScrollY, 50);

    // Advance to bottom (scrollY == 100), then scrolling DOWN (dy = +20) passes to 3D!
    wheelScrollY = 100;
    wheelPrevented = false;
    webglCanvas.dispatch("wheel", {
      clientX: 120,
      clientY: 20,
      deltaX: 0,
      deltaY: 20,
      deltaMode: 0,
      preventDefault: () => {
        wheelPrevented = true;
      },
    });
    assert.equal(wheelPrevented, false);
    assert.deepEqual(webglEvents, [{ type: "wheel" }], "bottom-boundary scroll-down must pass to 3D zoom");

    mounted.dispose();
  } finally {
    (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = prevRO;
  }
});

test("renderTick reads frame.bytes() once and MountedThingWeb exposes scrollTo/transforms/clearImageCache", () => {
  const prevRO = globalThis.ResizeObserver;
  const prevImage = (globalThis as unknown as { Image?: unknown }).Image;
  (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = class {
    observe(): void {}
    disconnect(): void {}
  };
  (globalThis as unknown as { Image: unknown }).Image = class {
    src = "";
    onload: ((ev: unknown) => void) | null = null;
    onerror: ((ev: unknown) => void) | null = null;
  };

  try {
    const win = new FakeWindow();
    const doc = new FakeDomDocument();
    doc.defaultView = win;
    const container = doc.createElement("div");

    const enc = new TextEncoder();
    const payloadBytes = enc.encode("/img/a.pngdiag_surface");
    let bytesReads = 0;
    const calls: unknown[][] = [];

    const host: ThingWebLike = {
      font_upem: () => 1000,
      glyph_outline: () => undefined,
      register_font: () => 0,
      set_theme: () => {},
      apply_ws_frame: () => false,
      reset_store: () => {},
      show_surface_key: () => {},
      clear_surface: () => {},
      scroll_to: (s, n, x, y) => {
        calls.push(["scroll_to", s, n, x, y]);
        return true;
      },
      set_node_transforms: (s, ids, flags, txTy, rot, scaleXy, z, vis) => {
        calls.push(["set_node_transforms", s, ids, flags, txTy, rot, scaleXy, z, vis]);
      },
      clear_node_transforms: (s, ids) => {
        calls.push(["clear_node_transforms", s ?? null, ids ?? null]);
      },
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
        ops_len: () => 1,
        op_kinds: () => new Uint32Array([OP_IMAGE]),
        op_data: () => new Uint32Array([0, 0, 0xffffffff, 0, 10, 0, 0, 0]),
        op_floats: () => new Float32Array([0, 0, 16, 16, 0, 0, 0, 0, 0]),
        bytes: () => {
          bytesReads += 1;
          return payloadBytes;
        },
        outbound_spans: () => new Uint32Array([0, 4]),
        effect_kinds: () => new Uint32Array([0]),
        effect_spans: () => new Uint32Array([0, 10, 0, 0]),
        diag_codes: () => new Uint32Array([15]),
        diag_spans: () => new Uint32Array([0, 10, 12, 0, 0, 10, 4]),
      }),
    };

    const diags: unknown[] = [];
    const effects: unknown[] = [];
    const outbounds: unknown[] = [];
    const mounted = mountThingWeb({
      container: container as unknown as HTMLElement,
      host,
      onDiagnostic: (d) => diags.push(d),
      onEffect: (e) => effects.push(e),
      onOutboundFallback: (b) => outbounds.push(b),
    });

    win.flushRaf();
    assert.equal(bytesReads, 1, "renderTick must call frame.bytes() exactly once per frame");
    assert.equal(outbounds.length, 1);
    assert.equal(effects.length, 1);
    assert.equal(diags.length, 1);

    assert.equal(mounted.scrollTo("hud/main", "log", 0, 120), true);
    mounted.setNodeTransforms("hud/main", [
      { nodeId: "hp-1", translate: [12, 34], rotationRad: 0.5, scaleX: 1.5, scaleY: 2.0, zOrder: 5, visible: true },
      { nodeId: "hp-2", visible: false, scaleX: -1 },
    ]);
    mounted.clearNodeTransforms("hud/main", ["hp-2"]);
    mounted.clearImageCache("/img/a.png");

    assert.deepEqual(calls[0], ["scroll_to", "hud/main", "log", 0, 120]);
    assert.equal(calls[1][0], "set_node_transforms");
    assert.equal(calls[1][1], "hud/main");
    assert.equal(calls[1][2], "hp-1\0hp-2");
    assert.deepEqual(
      calls[1][3],
      new Uint32Array([
        TRANSFORM_HAS_TRANSLATE |
          TRANSFORM_HAS_ROTATION |
          TRANSFORM_HAS_SCALE |
          TRANSFORM_HAS_Z_ORDER |
          TRANSFORM_HAS_VISIBLE,
        TRANSFORM_HAS_VISIBLE | TRANSFORM_HAS_SCALE,
      ]),
    );
    assert.deepEqual(calls[1][4], new Float32Array([12, 34, 0, 0]));
    assert.deepEqual(calls[1][5], new Float32Array([0.5, 0]));
    assert.deepEqual(calls[1][6], new Float32Array([1.5, 2.0, -1.0, 1.0]));
    assert.deepEqual(calls[1][7], new Float64Array([5, 0]));
    assert.deepEqual(calls[1][8], new Uint8Array([1, 0]));
    assert.deepEqual(calls[2], ["clear_node_transforms", "hud/main", "hp-2"]);

    mounted.dispose();
  } finally {
    (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = prevRO;
    (globalThis as unknown as { Image?: unknown }).Image = prevImage;
  }
});

test("H10b passthrough sets and restores container pointerEvents when container !== passthroughTarget, and preserves it when equal", () => {
  const prevRO = globalThis.ResizeObserver;
  (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = class {
    observe(): void {}
    disconnect(): void {}
  };

  try {
    const win = new FakeWindow();
    const doc = new FakeDomDocument();
    doc.defaultView = win;

    const stage = doc.createElement("div");
    const overlayContainer = doc.createElement("div");
    overlayContainer.style.pointerEvents = "auto";
    stage.appendChild(overlayContainer);

    const makeStubHost = (): ThingWebLike => ({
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
      frame: () => emptyFrame(),
    });

    // Case 1: container !== passthroughTarget -> sets container.style.pointerEvents = "none" and restores in dispose().
    const mountedDiff = mountThingWeb({
      container: overlayContainer as unknown as HTMLElement,
      host: makeStubHost(),
      passthrough: true,
      eventTarget: stage as unknown as EventTarget,
    });
    assert.equal(overlayContainer.style.pointerEvents, "none");
    mountedDiff.dispose();
    assert.equal(overlayContainer.style.pointerEvents, "auto");

    // Case 2: container === passthroughTarget -> leaves container.style.pointerEvents untouched.
    const selfContainer = doc.createElement("div");
    selfContainer.style.pointerEvents = "auto";
    const mountedSame = mountThingWeb({
      container: selfContainer as unknown as HTMLElement,
      host: makeStubHost(),
      passthrough: true,
      eventTarget: selfContainer as unknown as EventTarget,
    });
    assert.equal(selfContainer.style.pointerEvents, "auto");
    mountedSame.dispose();
    assert.equal(selfContainer.style.pointerEvents, "auto");
  } finally {
    (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = prevRO;
  }
});

test("H10b synchronous wantsKeyboard after pointerdown prevents default before rAF with zero double-entry", () => {
  const prevRO = globalThis.ResizeObserver;
  (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = class {
    observe(): void {}
    disconnect(): void {}
  };

  try {
    for (const passthrough of [false, true]) {
      const win = new FakeWindow();
      const doc = new FakeDomDocument();
      doc.defaultView = win;

      const stage = doc.createElement("div");
      const container = doc.createElement("div");
      stage.appendChild(container);

      let wantsKb = false;
      const pushedKeys: Array<[number, number]> = [];
      const pushedTexts: string[] = [];

      const host: ThingWebLike = {
        font_upem: () => 1000,
        glyph_outline: () => undefined,
        register_font: () => 0,
        set_theme: () => {},
        apply_ws_frame: () => false,
        reset_store: () => {},
        show_surface_key: () => {},
        clear_surface: () => {},
        push_key: (kind, code) => {
          pushedKeys.push([kind, code]);
          if (kind === 5) {
            // KEY_ESCAPE blurs focused TextInput
            wantsKb = false;
          }
        },
        push_text: (t) => pushedTexts.push(t),
        push_compose: () => {},
        push_pointer_down: () => {
          // Clicking TextInput sets wants_keyboard synchronously on the pending state.
          wantsKb = true;
        },
        push_pointer_move: () => {},
        push_pointer_up: () => {},
        push_pointer_cancel: () => {},
        push_cursor_left: () => {},
        push_wheel: () => {},
        push_focus: () => {},
        confirm: () => {},
        confirming: () => undefined,
        resume: () => {},
        host_hints_at: (): WebHostHintsLike => ({
          wants_pointer: true,
          wants_wheel: false,
          wants_pointer_handler: false,
          over_surface: true,
          wants_keyboard: wantsKb,
          cursor_shape: CURSOR_TEXT,
          dragging: false,
          drag_over_surface: false,
        }),
        frame: () => ({
          ...emptyFrame(),
          over_surface: () => true,
          wants_keyboard: () => wantsKb,
        }),
      };

      const mounted = mountThingWeb({
        container: container as unknown as HTMLElement,
        host,
        passthrough,
        eventTarget: stage as unknown as EventTarget,
      });
      const uiCanvas = mounted.canvas as unknown as FakeDomElement;
      const ta = container.children.find((c) => c.tagName === "TEXTAREA")!;

      // Flush initial mount frame so lastWantsKeyboard starts false.
      win.flushRaf();
      assert.equal(wantsKb, false);

      // Click TextInput (DO NOT flush rAF yet!).
      if (passthrough) {
        stage.dispatch("pointerdown", { clientX: 50, clientY: 12, button: 0, pointerId: 1 });
      } else {
        uiCanvas.dispatch("pointerdown", { clientX: 50, clientY: 12, button: 0, pointerId: 1 });
      }

      // Immediately dispatch keydown BEFORE rAF fires: must call preventDefault() and push_text once!
      let prevented = false;
      uiCanvas.dispatch("keydown", {
        key: "w",
        isComposing: false,
        keyCode: 87,
        repeat: false,
        shiftKey: false,
        ctrlKey: false,
        altKey: false,
        metaKey: false,
        preventDefault: () => {
          prevented = true;
        },
      });
      assert.equal(
        prevented,
        true,
        `passthrough=${passthrough}: keydown right after TextInput click before rAF must call preventDefault()`,
      );
      assert.deepEqual(pushedTexts, ["w"]);
      assert.equal(pushedKeys.length, 1);

      // Even if textarea had an input event while active=false before rAF, no double-entry occurs.
      ta.dispatch("input", { data: "w", isComposing: false });
      assert.deepEqual(pushedTexts, ["w"]);

      // Pressing Escape synchronously updates lastWantsKeyboard to false before rAF so next 'w' does not preventDefault.
      let escPrevented = false;
      uiCanvas.dispatch("keydown", {
        key: "Escape",
        isComposing: false,
        keyCode: 27,
        repeat: false,
        shiftKey: false,
        ctrlKey: false,
        altKey: false,
        metaKey: false,
        preventDefault: () => {
          escPrevented = true;
        },
      });
      assert.equal(escPrevented, true);

      let postEscPrevented = false;
      uiCanvas.dispatch("keydown", {
        key: "w",
        isComposing: false,
        keyCode: 87,
        repeat: false,
        shiftKey: false,
        ctrlKey: false,
        altKey: false,
        metaKey: false,
        preventDefault: () => {
          postEscPrevented = true;
        },
      });
      assert.equal(
        postEscPrevented,
        false,
        `passthrough=${passthrough}: keydown after Escape before rAF must release preventDefault()`,
      );

      // In non-passthrough mode, clicking off-surface (!claim) on empty space must also refresh
      // lastWantsKeyboard synchronously to false before rAF.
      if (!passthrough) {
        uiCanvas.dispatch("pointerdown", { clientX: 50, clientY: 12, button: 0, pointerId: 2 });
        let overSurface = true;
        const origHintsAt = host.host_hints_at!;
        const origDown = host.push_pointer_down.bind(host);
        host.push_pointer_down = (x, y, b, m) => {
          origDown(x, y, b, m);
          if (x > 200) {
            wantsKb = false;
          }
        };
        host.host_hints_at = (x, y) => ({
          ...origHintsAt(x, y),
          wants_pointer: overSurface,
          over_surface: overSurface,
        });
        overSurface = false;
        uiCanvas.dispatch("pointerdown", { clientX: 250, clientY: 12, button: 0, pointerId: 3 });
        let offPrevented = false;
        uiCanvas.dispatch("keydown", {
          key: "w",
          isComposing: false,
          keyCode: 87,
          repeat: false,
          shiftKey: false,
          ctrlKey: false,
          altKey: false,
          metaKey: false,
          preventDefault: () => {
            offPrevented = true;
          },
        });
        assert.equal(
          offPrevented,
          false,
          "non-passthrough !claim pointerdown must refresh lastWantsKeyboard to false before rAF",
        );
      }

      mounted.dispose();
    }
  } finally {
    (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = prevRO;
  }
});

test("H11b passthrough compatibility mouse/click suppression isolates Thing button clicks while delivering empty 3D clicks to WebGL", () => {
  const prevRO = globalThis.ResizeObserver;
  (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = class {
    observe(): void {}
    disconnect(): void {}
  };

  try {
    const win = new FakeWindow();
    const doc = new FakeDomDocument();
    doc.defaultView = win;

    const stage = doc.createElement("div");
    const webglCanvas = doc.createElement("canvas");
    const overlayContainer = doc.createElement("div");
    stage.appendChild(webglCanvas);
    stage.appendChild(overlayContainer);

    const webglEvents: string[] = [];
    for (const type of ["pointerdown", "mousedown", "pointerup", "mouseup", "click"]) {
      webglCanvas.addEventListener(type, () => {
        webglEvents.push(type);
      });
    }

    let overSurface = true;
    let dragging = false;
    let dragOverSurface = false;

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
      host_hints_at: (x): WebHostHintsLike => ({
        wants_pointer: x >= 100 || dragging,
        wants_wheel: false,
        wants_pointer_handler: false,
        over_surface: overSurface && x >= 100,
        wants_keyboard: false,
        cursor_shape: overSurface && x >= 100 ? CURSOR_POINTER : CURSOR_DEFAULT,
        dragging,
        drag_over_surface: dragOverSurface,
      }),
      frame: () => ({
        ...emptyFrame(),
        over_surface: () => overSurface,
      }),
    };

    const mounted = mountThingWeb({
      container: overlayContainer as unknown as HTMLElement,
      host,
      passthrough: true,
      eventTarget: stage as unknown as EventTarget,
    });

    // 1. Clicking a Thing button (x >= 100) suppresses pointerdown, mousedown, pointerup, mouseup, AND click from WebGL.
    webglEvents.length = 0;
    webglCanvas.dispatch("pointerdown", { clientX: 120, clientY: 20, button: 0, pointerId: 1 });
    webglCanvas.dispatch("mousedown", { clientX: 120, clientY: 20, button: 0 });
    webglCanvas.dispatch("pointerup", { clientX: 120, clientY: 20, button: 0, pointerId: 1 });
    webglCanvas.dispatch("mouseup", { clientX: 120, clientY: 20, button: 0 });
    webglCanvas.dispatch("click", { clientX: 120, clientY: 20, button: 0 });
    assert.deepEqual(webglEvents, [], "button click must stop mousedown, mouseup, and click from reaching WebGL");

    // 2. Clicking empty 3D space (x < 100, !claim) delivers full pointerdown/mousedown/pointerup/mouseup/click to WebGL.
    overSurface = false;
    webglEvents.length = 0;
    webglCanvas.dispatch("pointerdown", { clientX: 20, clientY: 20, button: 0, pointerId: 2 });
    webglCanvas.dispatch("mousedown", { clientX: 20, clientY: 20, button: 0 });
    webglCanvas.dispatch("pointerup", { clientX: 20, clientY: 20, button: 0, pointerId: 2 });
    webglCanvas.dispatch("mouseup", { clientX: 20, clientY: 20, button: 0 });
    webglCanvas.dispatch("click", { clientX: 20, clientY: 20, button: 0 });
    assert.deepEqual(
      webglEvents,
      ["pointerdown", "mousedown", "pointerup", "mouseup", "click"],
      "empty 3D click must deliver full mouse and click events to WebGL",
    );

    // 3. Pointer-less synthetic mousedown over Thing surface is stopped; empty space synthetic mousedown passes.
    overSurface = true;
    webglEvents.length = 0;
    webglCanvas.dispatch("mousedown", { clientX: 120, clientY: 20, button: 0 });
    assert.deepEqual(webglEvents, [], "pointer-less synthetic mousedown over surface must be stopped");
    webglCanvas.dispatch("mousedown", { clientX: 20, clientY: 20, button: 0 });
    assert.deepEqual(webglEvents, ["mousedown"]);

    // 4. Stale suppressNextClick from a claimed press without click is cleared by a new !claim pointerdown.
    webglEvents.length = 0;
    webglCanvas.dispatch("pointerdown", { clientX: 120, clientY: 20, button: 0, pointerId: 3 });
    webglCanvas.dispatch("pointerup", { clientX: 120, clientY: 20, button: 0, pointerId: 3 });
    webglCanvas.dispatch("mouseup", { clientX: 120, clientY: 20, button: 0 });
    // Now click empty 3D space without a prior click event having fired on the UI press:
    overSurface = false;
    webglCanvas.dispatch("pointerdown", { clientX: 20, clientY: 20, button: 0, pointerId: 4 });
    webglCanvas.dispatch("mousedown", { clientX: 20, clientY: 20, button: 0 });
    webglCanvas.dispatch("pointerup", { clientX: 20, clientY: 20, button: 0, pointerId: 4 });
    webglCanvas.dispatch("mouseup", { clientX: 20, clientY: 20, button: 0 });
    webglCanvas.dispatch("click", { clientX: 20, clientY: 20, button: 0 });
    assert.deepEqual(webglEvents, ["pointerdown", "mousedown", "pointerup", "mouseup", "click"]);

    // 5. Off-surface ItemDrag drop lets mouseup AND click reach WebGL alongside pointerup.
    overSurface = true;
    webglEvents.length = 0;
    webglCanvas.dispatch("pointerdown", { clientX: 120, clientY: 20, button: 0, pointerId: 5 });
    webglCanvas.dispatch("mousedown", { clientX: 120, clientY: 20, button: 0 });
    dragging = true;
    overSurface = false;
    dragOverSurface = false;
    webglCanvas.dispatch("pointerup", { clientX: 30, clientY: 30, button: 0, pointerId: 5 });
    webglCanvas.dispatch("mouseup", { clientX: 30, clientY: 30, button: 0 });
    webglCanvas.dispatch("click", { clientX: 30, clientY: 30, button: 0 });
    assert.deepEqual(webglEvents, ["pointerup", "mouseup", "click"]);
    dragging = false;

    // 6. Outside-target release (mouseup and click dispatched on win) clears suppressNextCompatMouse and suppressNextClick cleanly.
    overSurface = true;
    webglEvents.length = 0;
    let winMouseUpReachedBubble = false;
    let winClickReachedBubble = false;
    const onWinMouseUp = () => {
      winMouseUpReachedBubble = true;
    };
    const onWinClick = () => {
      winClickReachedBubble = true;
    };
    win.addEventListener("mouseup", onWinMouseUp);
    win.addEventListener("click", onWinClick);
    webglCanvas.dispatch("pointerdown", { clientX: 120, clientY: 20, button: 0, pointerId: 6 });
    win.dispatch("pointerup", { clientX: 5, clientY: 5, button: 0, pointerId: 6 });
    win.dispatch("mouseup", { clientX: 5, clientY: 5, button: 0 });
    win.dispatch("click", { clientX: 5, clientY: 5, button: 0 });
    assert.equal(winMouseUpReachedBubble, false, "outside-target mouseup must be suppressed by win capture");
    assert.equal(winClickReachedBubble, false, "outside-target click must be suppressed by win capture");
    win.removeEventListener("mouseup", onWinMouseUp);
    win.removeEventListener("click", onWinClick);
    // Subsequent empty 3D click must not see stale suppressNextCompatMouse or suppressNextClick.
    overSurface = false;
    webglCanvas.dispatch("pointerdown", { clientX: 20, clientY: 20, button: 0, pointerId: 7 });
    webglCanvas.dispatch("mousedown", { clientX: 20, clientY: 20, button: 0 });
    webglCanvas.dispatch("pointerup", { clientX: 20, clientY: 20, button: 0, pointerId: 7 });
    webglCanvas.dispatch("mouseup", { clientX: 20, clientY: 20, button: 0 });
    webglCanvas.dispatch("click", { clientX: 20, clientY: 20, button: 0 });
    assert.deepEqual(webglEvents, ["pointerdown", "mousedown", "pointerup", "mouseup", "click"]);

    // 7. Prevented middle-click (button === 1) does NOT set suppressNextCompatMouse or suppressNextClick.
    overSurface = true;
    webglEvents.length = 0;
    let midPrevented = false;
    webglCanvas.dispatch("pointerdown", {
      clientX: 120,
      clientY: 20,
      button: 1,
      pointerId: 8,
      preventDefault: () => {
        midPrevented = true;
      },
    });
    assert.equal(midPrevented, true);
    win.dispatch("pointerup", { clientX: 120, clientY: 20, button: 1, pointerId: 8 });
    // If a synthetic mouseup/click follows on empty 3D space, middle-click must not have armed suppression.
    overSurface = false;
    webglCanvas.dispatch("mouseup", { clientX: 20, clientY: 20, button: 0 });
    webglCanvas.dispatch("click", { clientX: 20, clientY: 20, button: 0 });
    assert.deepEqual(webglEvents, ["mouseup", "click"]);

    // 8. Chorded !claim right-click while activePointer !== null keeps held left-click suppression intact.
    overSurface = true;
    webglEvents.length = 0;
    webglCanvas.dispatch("pointerdown", { clientX: 120, clientY: 20, button: 0, pointerId: 9 });
    // Chorded secondary click on empty 3D space while pointer 9 is still held on Thing:
    overSurface = false;
    webglCanvas.dispatch("pointerdown", { clientX: 20, clientY: 20, button: 2, pointerId: 10 });
    assert.deepEqual(webglEvents, ["pointerdown"], "chorded !claim pointerdown passes to WebGL");
    // Releasing held pointer 9 on Thing must still suppress its mouseup and click:
    webglCanvas.dispatch("pointerup", { clientX: 120, clientY: 20, button: 0, pointerId: 9 });
    webglCanvas.dispatch("mouseup", { clientX: 120, clientY: 20, button: 0 });
    webglCanvas.dispatch("click", { clientX: 120, clientY: 20, button: 0 });
    assert.deepEqual(webglEvents, ["pointerdown"], "held button mouseup/click must remain suppressed after chorded !claim");

    // 9. Right-click on Thing does NOT arm suppressNextClick for an unrelated sibling toolbar button.
    const siblingToolbarBtn = doc.createElement("button");
    let toolbarClicks = 0;
    siblingToolbarBtn.addEventListener("click", () => {
      toolbarClicks++;
    });
    overSurface = true;
    webglCanvas.dispatch("pointerdown", { clientX: 120, clientY: 20, button: 2, pointerId: 11 });
    win.dispatch("pointerup", { clientX: 120, clientY: 20, button: 2, pointerId: 11 });
    win.dispatch("mouseup", { clientX: 120, clientY: 20, button: 2 });
    siblingToolbarBtn.dispatch("click", { clientX: 300, clientY: 10, button: 0 });
    assert.equal(toolbarClicks, 1, "right-click on Thing must not swallow sibling toolbar click");

    // 10. Off-stage drag release without emitting click does NOT swallow the next sibling toolbar button click.
    overSurface = true;
    webglCanvas.dispatch("pointerdown", { clientX: 120, clientY: 20, button: 0, pointerId: 12 });
    win.dispatch("pointerup", { clientX: 5, clientY: 5, button: 0, pointerId: 12 });
    win.dispatch("mouseup", { clientX: 5, clientY: 5, button: 0 });
    // No click emitted for the off-stage release; next click hits siblingToolbarBtn outside stage:
    siblingToolbarBtn.dispatch("click", { clientX: 300, clientY: 10, button: 0 });
    assert.equal(toolbarClicks, 2, "off-stage drag release without click must not swallow sibling toolbar click");

    // 11. Off-surface ItemDrag drop with a rAF frame stepping between pointerup and mouseup still delivers pointerup + mouseup + click to WebGL.
    overSurface = true;
    webglEvents.length = 0;
    webglCanvas.dispatch("pointerdown", { clientX: 120, clientY: 20, button: 0, pointerId: 13 });
    webglCanvas.dispatch("mousedown", { clientX: 120, clientY: 20, button: 0 });
    dragging = true;
    overSurface = false;
    dragOverSurface = false;
    webglCanvas.dispatch("pointerup", { clientX: 30, clientY: 30, button: 0, pointerId: 13 });
    // Simulate rAF running before browser fires compatibility mouseup/click (clearing dragging hint):
    dragging = false;
    win.flushRaf();
    webglCanvas.dispatch("mouseup", { clientX: 30, clientY: 30, button: 0 });
    webglCanvas.dispatch("click", { clientX: 30, clientY: 30, button: 0 });
    assert.deepEqual(
      webglEvents,
      ["pointerup", "mouseup", "click"],
      "off-surface ItemDrag drop with frame step before mouseup must still deliver pointerup, mouseup, and click",
    );

    // 12. dispose() removes mousedown (on stage), mouseup (on win), and click (on win) capture listeners symmetrically.
    mounted.dispose();
    assert.equal(stage.captureListeners.get("mousedown")?.size ?? 0, 0);
    assert.equal(win.captureListeners.get("mouseup")?.size ?? 0, 0);
    assert.equal(win.captureListeners.get("click")?.size ?? 0, 0);
  } finally {
    (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = prevRO;
  }
});

test("H11b disconnected WS button click calls fail_disconnected_invocation and unlocks :disabled on the next frame", () => {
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

    const invocationBytes = new Uint8Array([0x10, 0, 0, 0, 1, 0x70, 0, 0, 0, 1, 0x90]);
    let pendingOutbound = false;
    let buttonDisabled = false;
    const failedCalls: Array<{ bytes: Uint8Array; reason: string }> = [];

    const host: ThingWebLike = {
      font_upem: () => 1000,
      glyph_outline: () => undefined,
      register_font: () => 0,
      set_theme: () => {},
      apply_ws_frame: () => false,
      fail_disconnected_invocation: (bytes, reason) => {
        failedCalls.push({ bytes, reason });
        // Simulates Core unlocking :disabled once CommandResult::failed is admitted.
        buttonDisabled = false;
        return true;
      },
      reset_store: () => {},
      show_surface_key: () => {},
      clear_surface: () => {},
      push_key: () => {},
      push_text: () => {},
      push_compose: () => {},
      push_pointer_down: () => {},
      push_pointer_move: () => {},
      push_pointer_up: () => {
        if (!buttonDisabled) {
          pendingOutbound = true;
          buttonDisabled = true;
        }
      },
      push_pointer_cancel: () => {},
      push_cursor_left: () => {},
      push_wheel: () => {},
      push_focus: () => {},
      confirm: () => {},
      confirming: () => undefined,
      resume: () => {},
      frame: () => {
        const emit = pendingOutbound;
        pendingOutbound = false;
        return {
          ...emptyFrame(),
          bytes: () => (emit ? invocationBytes : new Uint8Array(0)),
          outbound_spans: () => (emit ? new Uint32Array([0, invocationBytes.length]) : new Uint32Array(0)),
        };
      },
    };

    const mounted = mountThingWeb({
      container: container as unknown as HTMLElement,
      host,
      wsUrl: "ws://127.0.0.1:9999/ws",
    });

    // Socket is still connecting (readyState === 0, disconnected). Flush initial frame.
    win.flushRaf();
    assert.equal(buttonDisabled, false);

    // Click button while WS is disconnected.
    const uiCanvas = mounted.canvas as unknown as FakeDomElement;
    uiCanvas.dispatch("pointerdown", { clientX: 10, clientY: 10, button: 0, pointerId: 1 });
    uiCanvas.dispatch("pointerup", { clientX: 10, clientY: 10, button: 0, pointerId: 1 });

    // Frame 1 emits outbound invocation; ws.send returns false -> fail_disconnected_invocation + scheduleFrame().
    win.flushRaf();
    assert.equal(failedCalls.length, 1);
    assert.deepEqual(failedCalls[0].bytes, invocationBytes);
    assert.equal(failedCalls[0].reason, "disconnected");
    assert.equal(win.rafs.size, 1, "disconnect failure must schedule the next frame immediately");

    // Very next frame runs and :disabled is unlocked.
    win.flushRaf();
    assert.equal(buttonDisabled, false, ":disabled must unlock on the very next frame");

    mounted.dispose();
  } finally {
    (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = prevRO;
    (globalThis as unknown as { WebSocket: unknown }).WebSocket = prevWS;
  }
});
