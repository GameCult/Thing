import {
  KEY_BACKSPACE,
  KEY_CHAR,
  KEY_DELETE,
  KEY_DOWN,
  KEY_END,
  KEY_ENTER,
  KEY_ESCAPE,
  KEY_F,
  KEY_HOME,
  KEY_INSERT,
  KEY_LEFT,
  KEY_PAGE_DOWN,
  KEY_PAGE_UP,
  KEY_RIGHT,
  KEY_TAB,
  KEY_UP,
  MOD_ALT,
  MOD_CTRL,
  MOD_META,
  MOD_SHIFT,
  type ThingWebLike,
  type WebFrameLike,
} from "./wasm.js";

export interface ImeBridgeOptions {
  container: HTMLElement;
  focusFallback: HTMLElement;
  host: ThingWebLike;
  onDirty: () => void;
  wantsKeyboard?: () => boolean;
  passthrough?: boolean;
}

export function encodeModifiers(ev: {
  shiftKey: boolean;
  ctrlKey: boolean;
  altKey: boolean;
  metaKey: boolean;
}): number {
  let bits = 0;
  if (ev.shiftKey) bits |= MOD_SHIFT;
  if (ev.ctrlKey) bits |= MOD_CTRL;
  if (ev.altKey) bits |= MOD_ALT;
  if (ev.metaKey) bits |= MOD_META;
  return bits;
}

export function mapDomKey(key: string): { kind: number; code: number; printable?: string } | null {
  switch (key) {
    case "Enter":
      return { kind: KEY_ENTER, code: 0 };
    case "Tab":
      return { kind: KEY_TAB, code: 0 };
    case "Backspace":
      return { kind: KEY_BACKSPACE, code: 0 };
    case "Delete":
      return { kind: KEY_DELETE, code: 0 };
    case "Escape":
      return { kind: KEY_ESCAPE, code: 0 };
    case "ArrowLeft":
      return { kind: KEY_LEFT, code: 0 };
    case "ArrowRight":
      return { kind: KEY_RIGHT, code: 0 };
    case "ArrowUp":
      return { kind: KEY_UP, code: 0 };
    case "ArrowDown":
      return { kind: KEY_DOWN, code: 0 };
    case "Home":
      return { kind: KEY_HOME, code: 0 };
    case "End":
      return { kind: KEY_END, code: 0 };
    case "PageUp":
      return { kind: KEY_PAGE_UP, code: 0 };
    case "PageDown":
      return { kind: KEY_PAGE_DOWN, code: 0 };
    case "Insert":
      return { kind: KEY_INSERT, code: 0 };
  }
  if (key.length >= 2 && key.length <= 4 && (key[0] === "F" || key[0] === "f")) {
    const n = Number(key.slice(1));
    if (Number.isInteger(n) && n >= 1 && n <= 255) {
      return { kind: KEY_F, code: n };
    }
  }
  const codePoint = key.codePointAt(0);
  if (codePoint !== undefined && key.length === String.fromCodePoint(codePoint).length) {
    return { kind: KEY_CHAR, code: codePoint, printable: key };
  }
  return null;
}

export class ImeBridge {
  readonly textarea: HTMLTextAreaElement;
  private readonly host: ThingWebLike;
  private readonly focusFallback: HTMLElement;
  private readonly onDirty: () => void;
  private readonly wantsKeyboard: () => boolean;
  private readonly passthrough: boolean;
  private isComposing = false;
  private justEndedComposition = false;
  private composeBaseOffset = 0;
  private active = false;
  private activeImeNode: string | null = null;

  constructor(options: ImeBridgeOptions) {
    this.host = options.host;
    this.focusFallback = options.focusFallback;
    this.onDirty = options.onDirty;
    this.wantsKeyboard = options.wantsKeyboard ?? (() => true);
    this.passthrough = options.passthrough === true;

    const ta = options.container.ownerDocument.createElement("textarea");
    ta.tabIndex = -1;
    ta.setAttribute("aria-hidden", "true");
    ta.setAttribute("autocomplete", "off");
    ta.setAttribute("autocorrect", "off");
    ta.setAttribute("autocapitalize", "off");
    ta.spellcheck = false;
    ta.style.position = "absolute";
    ta.style.left = "0px";
    ta.style.top = "0px";
    ta.style.width = "1px";
    ta.style.height = "1px";
    ta.style.opacity = "0";
    ta.style.pointerEvents = "none";
    ta.style.border = "0";
    ta.style.padding = "0";
    ta.style.margin = "0";
    ta.style.resize = "none";
    ta.style.overflow = "hidden";
    ta.style.background = "transparent";
    ta.style.color = "transparent";

    ta.addEventListener("compositionstart", this.onCompositionStart);
    ta.addEventListener("compositionupdate", this.onCompositionUpdate);
    ta.addEventListener("compositionend", this.onCompositionEnd);
    ta.addEventListener("input", this.onInput);
    ta.addEventListener("paste", this.onPaste);
    if (this.focusFallback !== ta) {
      this.focusFallback.addEventListener("paste", this.onPaste);
    }

    options.container.appendChild(ta);
    this.textarea = ta;
  }

  handleKeyDown(ev: KeyboardEvent): void {
    if (ev.isComposing || ev.keyCode === 229 || ev.key === "Process" || ev.key === "Dead") {
      return;
    }
    if (ev.key === "Unidentified") {
      return;
    }
    // Let native paste event fire for Ctrl/Meta+V and Ctrl/Meta+Shift+V so clipboardData is available without permission prompts.
    if ((ev.ctrlKey || ev.metaKey) && !ev.altKey && ev.key.toLowerCase() === "v") {
      return;
    }

    const mapped = mapDomKey(ev.key);
    if (!mapped) return;

    const isModifiedTab = ev.key === "Tab" && (ev.ctrlKey || ev.altKey || ev.metaKey);
    if (this.passthrough && !this.wantsKeyboard() && ev.key === "Tab" && !isModifiedTab) {
      return;
    }

    const mods = encodeModifiers(ev);
    this.host.push_key(mapped.kind, mapped.code, mods, ev.repeat);
    const isAltGr =
      (typeof ev.getModifierState === "function" && ev.getModifierState("AltGraph")) ||
      (ev.ctrlKey && ev.altKey && !ev.metaKey);
    if (mapped.printable !== undefined && !ev.metaKey && ((!ev.ctrlKey && !ev.altKey) || isAltGr)) {
      this.host.push_text(mapped.printable);
    }
    const isThingTab = ev.key === "Tab" && !isModifiedTab;
    if (!isModifiedTab && (isThingTab || this.wantsKeyboard())) {
      ev.preventDefault();
      if (typeof ev.stopPropagation === "function") {
        ev.stopPropagation();
      }
    }
    this.onDirty();
  }

  reset(): void {
    this.isComposing = false;
    this.justEndedComposition = false;
    this.composeBaseOffset = 0;
    this.active = false;
    this.activeImeNode = null;
  }

  sync(frame: WebFrameLike, hasHostFocus: boolean): void {
    const nextActive = frame.ime_active();
    this.active = nextActive;

    if (!nextActive) {
      if (this.isComposing) {
        this.isComposing = false;
        this.host.push_compose("", false, 0, 0);
      }
      this.activeImeNode = null;
      this.composeBaseOffset = 0;
      this.justEndedComposition = false;
      if (this.textarea.value !== "") {
        this.textarea.value = "";
      }
      if (this.textarea.ownerDocument.activeElement === this.textarea && hasHostFocus) {
        this.focusFallback.focus({ preventScroll: true });
      }
      return;
    }

    const nextNode = frame.ime_node();
    if (nextNode !== this.activeImeNode) {
      this.activeImeNode = nextNode;
      this.isComposing = false;
      this.composeBaseOffset = 0;
      this.justEndedComposition = false;
    }

    const x = Math.max(0, Math.round(frame.ime_caret_x()));
    const y = Math.max(0, Math.round(frame.ime_caret_y()));
    const w = Math.max(1, Math.round(frame.ime_caret_w()));
    const h = Math.max(1, Math.round(frame.ime_caret_h()));
    this.textarea.style.left = `${x}px`;
    this.textarea.style.top = `${y}px`;
    this.textarea.style.width = `${w}px`;
    this.textarea.style.height = `${h}px`;

    if (hasHostFocus && this.textarea.ownerDocument.activeElement !== this.textarea) {
      this.textarea.focus({ preventScroll: true });
    }

    if (!this.isComposing) {
      const value = frame.ime_text();
      if (this.textarea.value !== value) {
        this.textarea.value = value;
      }
      const selStart = frame.ime_selection_start();
      const selEnd = frame.ime_selection_end();
      if (this.textarea.selectionStart !== selStart || this.textarea.selectionEnd !== selEnd) {
        this.textarea.setSelectionRange(selStart, selEnd);
      }
    }
  }

  isActiveElement(el: EventTarget | null): boolean {
    return el === this.textarea;
  }

  dispose(): void {
    this.textarea.removeEventListener("compositionstart", this.onCompositionStart);
    this.textarea.removeEventListener("compositionupdate", this.onCompositionUpdate);
    this.textarea.removeEventListener("compositionend", this.onCompositionEnd);
    this.textarea.removeEventListener("input", this.onInput);
    this.textarea.removeEventListener("paste", this.onPaste);
    if (this.focusFallback !== this.textarea) {
      this.focusFallback.removeEventListener("paste", this.onPaste);
    }
    this.textarea.remove();
  }

  private readonly onCompositionStart = (ev: CompositionEvent): void => {
    this.isComposing = true;
    this.justEndedComposition = false;
    const selStart = this.textarea.selectionStart ?? 0;
    const selEnd = this.textarea.selectionEnd ?? selStart;
    this.composeBaseOffset = Math.min(selStart, selEnd);
    if (ev.data && ev.data.length > 0) {
      this.host.push_compose(ev.data, false, 0, 0);
      this.onDirty();
    }
  };

  private readonly onCompositionUpdate = (ev: CompositionEvent): void => {
    this.isComposing = true;
    const text = ev.data ?? "";
    const selStart = this.textarea.selectionStart;
    const selEnd = this.textarea.selectionEnd;
    if (selStart !== null && selEnd !== null && text.length > 0) {
      const relStart = Math.max(0, Math.min(text.length, selStart - this.composeBaseOffset));
      const relEnd = Math.max(relStart, Math.min(text.length, selEnd - this.composeBaseOffset));
      this.host.push_compose(text, true, relStart, relEnd);
    } else {
      this.host.push_compose(text, false, 0, 0);
    }
    this.onDirty();
  };

  private readonly onCompositionEnd = (ev: CompositionEvent): void => {
    this.isComposing = false;
    const committed = Boolean(ev.data && ev.data.length > 0);
    this.justEndedComposition = committed;
    this.host.push_compose("", false, 0, 0);
    if (committed) {
      this.host.push_text(ev.data);
    }
    this.onDirty();
  };

  private readonly onInput = (ev: Event): void => {
    if (this.isComposing) return;
    if (this.justEndedComposition) {
      this.justEndedComposition = false;
      return;
    }
    const inputEv = ev as InputEvent;
    if (inputEv.isComposing) return;
    if (typeof inputEv.data === "string" && inputEv.data.length > 0 && this.active) {
      this.host.push_text(inputEv.data);
      this.onDirty();
    }
  };

  private readonly onPaste = (ev: ClipboardEvent): void => {
    if (ev.defaultPrevented) return;
    if (!this.active && !this.wantsKeyboard()) return;
    if (ev.target && ev.target !== this.textarea && ev.target !== this.focusFallback) return;
    const text = ev.clipboardData?.getData("text/plain");
    if (text && text.length > 0) {
      ev.preventDefault();
      if (typeof ev.stopPropagation === "function") {
        ev.stopPropagation();
      }
      this.host.push_text(text);
      this.onDirty();
    }
  };
}
