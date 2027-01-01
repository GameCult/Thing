import assert from "node:assert/strict";
import test from "node:test";

import {
  ImeBridge,
  KEY_CHAR,
  KEY_TAB,
  MOD_ALT,
  MOD_CTRL,
  MOD_SHIFT,
  RENDER_IR_VERSION,
  type ThingWebLike,
  type WebFrameLike,
} from "../src/index.js";

type Listener = (ev: unknown) => void;

class FakeElement {
  tabIndex = 0;
  spellcheck = false;
  value = "";
  selectionStart: number | null = 0;
  selectionEnd: number | null = 0;
  readonly style: Record<string, string> = {};
  readonly attrs = new Map<string, string>();
  readonly listeners = new Map<string, Set<Listener>>();
  readonly children: FakeElement[] = [];
  parent: FakeElement | null = null;
  removed = false;

  constructor(
    readonly tagName: string,
    readonly ownerDocument: FakeDocument,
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

  dispatch(type: string, ev: Record<string, unknown> = {}): void {
    const event = { target: this, ...ev };
    for (const fn of [...(this.listeners.get(type) ?? [])]) {
      fn(event);
    }
  }

  appendChild(child: FakeElement): FakeElement {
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
}

class FakeDocument {
  activeElement: FakeElement | null = null;

  createElement(tag: string): FakeElement {
    return new FakeElement(tag.toUpperCase(), this);
  }
}

interface HostCall {
  op: string;
  args: unknown[];
}

function makeFakeHost(): { host: ThingWebLike; calls: HostCall[] } {
  const calls: HostCall[] = [];
  const host: ThingWebLike = {
    font_upem: () => 1000,
    glyph_outline: () => undefined,
    register_font: () => 0,
    set_theme: () => {},
    apply_ws_frame: () => false,
    reset_store: () => calls.push({ op: "reset_store", args: [] }),
    show_surface_key: () => {},
    clear_surface: () => {},
    push_key: (k, c, m, r) => calls.push({ op: "push_key", args: [k, c, m, r] }),
    push_text: (t) => calls.push({ op: "push_text", args: [t] }),
    push_compose: (t, hc, s, e) => calls.push({ op: "push_compose", args: [t, hc, s, e] }),
    push_pointer_down: () => {},
    push_pointer_move: () => {},
    push_pointer_up: () => {},
    push_pointer_cancel: () => {},
    push_cursor_left: () => {},
    push_wheel: () => {},
    push_focus: (f) => calls.push({ op: "push_focus", args: [f] }),
    confirm: () => {},
    confirming: () => undefined,
    resume: () => {},
    frame: () => makeImeFrame({ active: false }),
  };
  return { host, calls };
}

function makeImeFrame(opts: {
  active: boolean;
  node?: string;
  text?: string;
  selStart?: number;
  selEnd?: number;
}): WebFrameLike {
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
    has_next_wake: () => false,
    next_wake_ms: () => 0,
    has_clipboard: () => false,
    clipboard_text: () => "",
    wants_pointer: () => false,
    wants_keyboard: () => false,
    cursor_shape: () => 0,
    is_confirming: () => false,
    ime_active: () => opts.active,
    ime_multiline: () => false,
    ime_caret_x: () => 10,
    ime_caret_y: () => 20,
    ime_caret_w: () => 2,
    ime_caret_h: () => 16,
    ime_node: () => opts.node ?? "",
    ime_text: () => opts.text ?? "",
    ime_selection_start: () => opts.selStart ?? 0,
    ime_selection_end: () => opts.selEnd ?? 0,
    ime_has_composition: () => false,
    ime_composition_start: () => 0,
    ime_composition_end: () => 0,
  };
}

function setupBridge() {
  const doc = new FakeDocument();
  const container = doc.createElement("div");
  const fallback = doc.createElement("canvas");
  container.appendChild(fallback);
  const { host, calls } = makeFakeHost();
  let dirtyCount = 0;
  const ime = new ImeBridge({
    container: container as unknown as HTMLElement,
    focusFallback: fallback as unknown as HTMLElement,
    host,
    onDirty: () => {
      dirtyCount += 1;
    },
  });
  const ta = ime.textarea as unknown as FakeElement;
  return { doc, container, fallback, ime, ta, calls, getDirtyCount: () => dirtyCount };
}

test("ImeBridge resets mid-compose state on ime_node switch and resyncs textarea", () => {
  const { ime, ta, calls } = setupBridge();

  ime.sync(
    makeImeFrame({ active: true, node: "in1", text: "OLD_VALUE", selStart: 9, selEnd: 9 }),
    true,
  );
  assert.equal(ta.value, "OLD_VALUE");
  assert.equal(ta.selectionStart, 9);

  // Start composition on in1, then switch to in2 mid-composition.
  ta.dispatch("compositionstart", { data: "k" });
  assert.ok(calls.some((c) => c.op === "push_compose" && c.args[0] === "k"));

  calls.length = 0;
  ime.sync(
    makeImeFrame({ active: true, node: "in2", text: "FRESH_IN2", selStart: 2, selEnd: 5 }),
    true,
  );
  assert.equal(ta.value, "FRESH_IN2");
  assert.equal(ta.selectionStart, 2);
  assert.equal(ta.selectionEnd, 5);

  // Subsequent non-IME input on in2 must NOT be swallowed by stale justEndedComposition or isComposing.
  ta.dispatch("input", { data: "x", isComposing: false });
  assert.deepEqual(calls, [{ op: "push_text", args: ["x"] }]);

  ime.dispose();
  assert.equal(ta.removed, true);
});

test("ImeBridge clears mid-compose state when ime_active becomes false", () => {
  const { ime, ta, calls, fallback, doc } = setupBridge();

  ime.sync(makeImeFrame({ active: true, node: "in1", text: "abc", selStart: 3, selEnd: 3 }), true);
  assert.equal(doc.activeElement, ta);
  ta.dispatch("compositionstart", { data: "あ" });
  calls.length = 0;

  ime.sync(makeImeFrame({ active: false }), true);
  assert.deepEqual(calls, [{ op: "push_compose", args: ["", false, 0, 0] }]);
  assert.equal(ta.value, "");
  assert.equal(doc.activeElement, fallback);

  ime.dispose();
});

test("ImeBridge distinguishes empty composition cancel from non-empty commit", () => {
  const { ime, ta, calls } = setupBridge();
  ime.sync(makeImeFrame({ active: true, node: "in1", text: "", selStart: 0, selEnd: 0 }), true);

  // Empty cancel must NOT swallow the next non-keydown input event.
  ta.dispatch("compositionstart", { data: "k" });
  calls.length = 0;
  ta.dispatch("compositionend", { data: "" });
  assert.deepEqual(calls, [{ op: "push_compose", args: ["", false, 0, 0] }]);

  calls.length = 0;
  ta.dispatch("input", { data: "z", isComposing: false });
  assert.deepEqual(calls, [{ op: "push_text", args: ["z"] }]);

  // Non-empty commit pushes text once, suppresses the browser's trailing duplicate input,
  // and resumes forwarding subsequent input events.
  ta.dispatch("compositionstart", { data: "k" });
  calls.length = 0;
  ta.dispatch("compositionend", { data: "漢" });
  assert.deepEqual(calls, [
    { op: "push_compose", args: ["", false, 0, 0] },
    { op: "push_text", args: ["漢"] },
  ]);

  calls.length = 0;
  ta.dispatch("input", { data: "漢", isComposing: false });
  assert.deepEqual(calls, [], "trailing duplicate input after commit is suppressed once");

  ta.dispatch("input", { data: "a", isComposing: false });
  assert.deepEqual(calls, [{ op: "push_text", args: ["a"] }]);

  ime.dispose();
});

test("ImeBridge handleKeyDown forwards AltGr printable characters and keeps Ctrl/Meta chords non-printable", () => {
  const { ime, calls } = setupBridge();

  const cases: Array<{
    key: string;
    ctrlKey: boolean;
    altKey: boolean;
    metaKey: boolean;
    altGraph?: boolean;
    expectText: boolean;
  }> = [
    { key: "@", ctrlKey: true, altKey: true, metaKey: false, expectText: true },
    { key: "€", ctrlKey: false, altKey: false, metaKey: false, altGraph: true, expectText: true },
    { key: "{", ctrlKey: true, altKey: true, metaKey: false, expectText: true },
    { key: "}", ctrlKey: true, altKey: true, metaKey: false, expectText: true },
    { key: "\\", ctrlKey: true, altKey: true, metaKey: false, expectText: true },
    { key: "a", ctrlKey: true, altKey: false, metaKey: false, expectText: false },
    { key: "c", ctrlKey: false, altKey: false, metaKey: true, expectText: false },
    { key: "x", ctrlKey: true, altKey: true, metaKey: true, expectText: false },
  ];

  for (const tc of cases) {
    calls.length = 0;
    let prevented = false;
    ime.handleKeyDown({
      key: tc.key,
      keyCode: 0,
      isComposing: false,
      repeat: false,
      shiftKey: false,
      ctrlKey: tc.ctrlKey,
      altKey: tc.altKey,
      metaKey: tc.metaKey,
      getModifierState: (name: string) => name === "AltGraph" && Boolean(tc.altGraph),
      preventDefault: () => {
        prevented = true;
      },
    } as unknown as KeyboardEvent);

    assert.equal(prevented, true);
    const expectedMods = (tc.ctrlKey ? MOD_CTRL : 0) | (tc.altKey ? MOD_ALT : 0) | (tc.metaKey ? 8 : 0);
    assert.equal(calls[0].op, "push_key");
    assert.deepEqual(calls[0].args, [KEY_CHAR, tc.key.codePointAt(0), expectedMods, false]);
    if (tc.expectText) {
      assert.deepEqual(calls[1], { op: "push_text", args: [tc.key] });
    } else {
      assert.equal(calls.length, 1);
    }
  }

  ime.dispose();
});

test("ImeBridge handleKeyDown only calls preventDefault when wantsKeyboard returns true", () => {
  const doc = new FakeDocument();
  const container = doc.createElement("div");
  const fallback = doc.createElement("canvas");
  container.appendChild(fallback);
  const { host, calls } = makeFakeHost();
  let wantsKb = false;
  const ime = new ImeBridge({
    container: container as unknown as HTMLElement,
    focusFallback: fallback as unknown as HTMLElement,
    host,
    onDirty: () => {},
    wantsKeyboard: () => wantsKb,
  });

  const makeKeyEv = (key: string, onPrevent: () => void) =>
    ({
      key,
      keyCode: 0,
      isComposing: false,
      repeat: false,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
      preventDefault: onPrevent,
    }) as unknown as KeyboardEvent;

  let preventedFalse = false;
  ime.handleKeyDown(
    makeKeyEv("w", () => {
      preventedFalse = true;
    }),
  );
  assert.equal(preventedFalse, false, "keydown must NOT call preventDefault when wantsKeyboard() is false");
  assert.equal(calls.filter((c) => c.op === "push_key").length, 1);

  wantsKb = true;
  let preventedTrue = false;
  ime.handleKeyDown(
    makeKeyEv("w", () => {
      preventedTrue = true;
    }),
  );
  assert.equal(preventedTrue, true, "keydown MUST call preventDefault when wantsKeyboard() is true");

  ime.dispose();
});

test("ImeBridge handleKeyDown calls preventDefault on Tab and Shift+Tab even when wantsKeyboard is false, while Space and w skip preventDefault", () => {
  const doc = new FakeDocument();
  const container = doc.createElement("div");
  const fallback = doc.createElement("canvas");
  container.appendChild(fallback);
  const { host, calls } = makeFakeHost();
  const ime = new ImeBridge({
    container: container as unknown as HTMLElement,
    focusFallback: fallback as unknown as HTMLElement,
    host,
    onDirty: () => {},
    wantsKeyboard: () => false,
  });

  const sendKey = (key: string, shiftKey = false, ctrlKey = false, altKey = false, metaKey = false) => {
    let prevented = false;
    ime.handleKeyDown({
      key,
      keyCode: 0,
      isComposing: false,
      repeat: false,
      shiftKey,
      ctrlKey,
      altKey,
      metaKey,
      preventDefault: () => {
        prevented = true;
      },
    } as unknown as KeyboardEvent);
    return prevented;
  };

  assert.equal(sendKey("w"), false, "w must skip preventDefault when wantsKeyboard() is false");
  assert.equal(sendKey(" "), false, "Space must skip preventDefault when wantsKeyboard() is false");

  calls.length = 0;
  assert.equal(sendKey("Tab", false), true, "Tab must call preventDefault even when wantsKeyboard() is false");
  assert.deepEqual(calls, [{ op: "push_key", args: [KEY_TAB, 0, 0, false] }]);

  calls.length = 0;
  assert.equal(sendKey("Tab", true), true, "Shift+Tab must call preventDefault even when wantsKeyboard() is false");
  assert.deepEqual(calls, [{ op: "push_key", args: [KEY_TAB, 0, MOD_SHIFT, false] }]);

  // Ctrl+Tab / Alt+Tab remain browser/OS shortcuts when wantsKeyboard() is false.
  assert.equal(sendKey("Tab", false, true, false, false), false, "Ctrl+Tab skips preventDefault when wantsKeyboard() is false");
  assert.equal(sendKey("Tab", false, false, true, false), false, "Alt+Tab skips preventDefault when wantsKeyboard() is false");

  ime.dispose();
});

test("ImeBridge handleKeyDown calls stopPropagation on wantsKeyboard and Tab/Shift+Tab, and skips it on WASD when wantsKeyboard is false", () => {
  const doc = new FakeDocument();
  const container = doc.createElement("div");
  const fallback = doc.createElement("canvas");
  container.appendChild(fallback);
  const { host } = makeFakeHost();
  let wantsKb = false;
  const ime = new ImeBridge({
    container: container as unknown as HTMLElement,
    focusFallback: fallback as unknown as HTMLElement,
    host,
    onDirty: () => {},
    wantsKeyboard: () => wantsKb,
  });

  const send = (
    key: string,
    opts: { shiftKey?: boolean; ctrlKey?: boolean; altKey?: boolean; metaKey?: boolean } = {},
  ) => {
    let prevented = false;
    let stopped = false;
    ime.handleKeyDown({
      key,
      keyCode: 0,
      isComposing: false,
      repeat: false,
      shiftKey: Boolean(opts.shiftKey),
      ctrlKey: Boolean(opts.ctrlKey),
      altKey: Boolean(opts.altKey),
      metaKey: Boolean(opts.metaKey),
      preventDefault: () => {
        prevented = true;
      },
      stopPropagation: () => {
        stopped = true;
      },
    } as unknown as KeyboardEvent);
    return { prevented, stopped };
  };

  for (const key of ["w", "a", "s", "d"]) {
    assert.deepEqual(
      send(key),
      { prevented: false, stopped: false },
      `WASD key '${key}' must not preventDefault or stopPropagation when wantsKeyboard() is false`,
    );
  }

  assert.deepEqual(send("Tab"), { prevented: true, stopped: true });
  assert.deepEqual(send("Tab", { shiftKey: true }), { prevented: true, stopped: true });

  for (const [label, opts] of [
    ["Ctrl+Tab", { ctrlKey: true }],
    ["Alt+Tab", { altKey: true }],
    ["Meta+Tab", { metaKey: true }],
  ] as const) {
    assert.deepEqual(
      send("Tab", opts),
      { prevented: false, stopped: false },
      `${label} must skip preventDefault and stopPropagation when wantsKeyboard() is false`,
    );
  }

  wantsKb = true;
  for (const key of ["w", "a", "s", "d"]) {
    assert.deepEqual(
      send(key),
      { prevented: true, stopped: true },
      `focused TextInput must preventDefault and stopPropagation for '${key}' when wantsKeyboard() is true`,
    );
  }
  for (const [label, opts] of [
    ["Ctrl+Tab", { ctrlKey: true }],
    ["Alt+Tab", { altKey: true }],
    ["Meta+Tab", { metaKey: true }],
  ] as const) {
    assert.deepEqual(
      send("Tab", opts),
      { prevented: false, stopped: false },
      `${label} must STILL skip preventDefault and stopPropagation even when wantsKeyboard() is true`,
    );
  }

  ime.dispose();
});
