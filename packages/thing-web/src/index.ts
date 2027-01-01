import { ImeBridge, encodeModifiers } from "./ime.js";
import { type EmbedCommand, PainterResources, paintFrame, resizeCanvasForDpr } from "./paint.js";
import {
  BUTTON_MIDDLE,
  BUTTON_PRIMARY,
  BUTTON_SECONDARY,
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
  EFFECT_OPEN_EXTERNAL,
  EFFECT_OPEN_SURFACE,
  type NodeTransformUpdate,
  type ThingWebLike,
  WHEEL_LINES,
  WHEEL_UNITS,
  type WebConfirmingLike,
  type WebFrameLike,
  clearNodeTransforms,
  scrollTo,
  setNodeTransforms,
} from "./wasm.js";
import { ThingWsClient, type WsConnectionStatus } from "./ws.js";

export * from "./wasm.js";
export * from "./paint.js";
export * from "./ime.js";
export * from "./ws.js";

export type HostEffectEvent =
  | { kind: "open_surface"; key: string }
  | { kind: "open_external"; url: string; resumeBytes: Uint8Array };

export interface DiagnosticEvent {
  code: number;
  surface: string;
  node: string | null;
  detail: string;
}

export interface ConfirmState {
  surface: string;
  node: string;
  command: string;
  text: string;
}

export interface HostHints {
  readonly wantsPointer: boolean;
  readonly wantsWheel: boolean;
  readonly wantsPointerHandler: boolean;
  readonly overSurface: boolean;
  readonly wantsKeyboard: boolean;
  readonly cursorShape: number;
  readonly dragging: boolean;
  readonly dragOverSurface: boolean;
}

export function readHostHintsAt(
  host: Pick<ThingWebLike, "host_hints_at">,
  x: number,
  y: number,
): HostHints | null {
  if (!host.host_hints_at) return null;
  if (!Number.isFinite(x) || !Number.isFinite(y)) {
    return {
      wantsPointer: false,
      wantsWheel: false,
      wantsPointerHandler: false,
      overSurface: false,
      wantsKeyboard: false,
      cursorShape: CURSOR_DEFAULT,
      dragging: false,
      dragOverSurface: false,
    };
  }
  const hints = host.host_hints_at(x, y);
  try {
    return {
      wantsPointer: hints.wants_pointer,
      wantsWheel: hints.wants_wheel,
      wantsPointerHandler: hints.wants_pointer_handler,
      overSurface: hints.over_surface ?? false,
      wantsKeyboard: hints.wants_keyboard,
      cursorShape: hints.cursor_shape,
      dragging: hints.dragging ?? false,
      dragOverSurface: hints.drag_over_surface ?? false,
    };
  } finally {
    hints.free?.();
  }
}

export interface MountThingWebOptions {
  container: HTMLElement;
  host: ThingWebLike;
  wsUrl?: string;
  surfaceKey?: string;
  passthrough?: boolean;
  eventTarget?: EventTarget;
  imageCrossOrigin?: "" | "anonymous" | "use-credentials" | null;
  onImageError?: (uri: string, reason: "blocked_scheme" | "load_error") => void;
  imageLoadingFill?: string;
  imageErrorStroke?: string;
  onEffect?: (effect: HostEffectEvent) => void;
  onConfirmChange?: (confirming: ConfirmState | null) => void;
  onDiagnostic?: (diag: DiagnosticEvent) => void;
  onEmbed?: (embed: EmbedCommand) => void;
  onConnectionChange?: (status: WsConnectionStatus) => void;
  onOutboundFallback?: (frameBytes: Uint8Array) => void;
}

export interface MountedThingWeb {
  readonly canvas: HTMLCanvasElement;
  readonly ws: ThingWsClient | null;
  markDirty(): void;
  confirm(accept: boolean): void;
  resume(resumeBytes: Uint8Array): void;
  scrollTo(surfaceKey: string, nodeId: string, x: number, y: number): boolean;
  setNodeTransforms(surfaceKey: string, updates: readonly NodeTransformUpdate[]): void;
  clearNodeTransforms(surfaceKey?: string, nodeIds?: readonly string[]): void;
  clearImageCache(uri?: string): void;
  dispose(): void;
}

export function cursorCss(shape: number): string {
  switch (shape) {
    case CURSOR_POINTER:
      return "pointer";
    case CURSOR_TEXT:
      return "text";
    case CURSOR_EW_RESIZE:
      return "ew-resize";
    case CURSOR_NS_RESIZE:
      return "ns-resize";
    case CURSOR_GRAB:
      return "grab";
    case CURSOR_GRABBING:
      return "grabbing";
    case CURSOR_MOVE:
      return "move";
    case CURSOR_NOT_ALLOWED:
      return "not-allowed";
    case CURSOR_CROSSHAIR:
      return "crosshair";
    case CURSOR_NESW_RESIZE:
      return "nesw-resize";
    case CURSOR_NWSE_RESIZE:
      return "nwse-resize";
    case CURSOR_DEFAULT:
    default:
      return "default";
  }
}

const INACTIVE_IME_FRAME = {
  ime_active: () => false,
} as unknown as WebFrameLike;

function pointerButton(button: number): number | null {
  switch (button) {
    case 0:
      return BUTTON_PRIMARY;
    case 2:
      return BUTTON_SECONDARY;
    case 1:
      return BUTTON_MIDDLE;
    default:
      return null;
  }
}

export function mountThingWeb(options: MountThingWebOptions): MountedThingWeb {
  const { container, host } = options;
  const doc = container.ownerDocument;
  const win = doc.defaultView ?? window;

  if (win.getComputedStyle(container).position === "static") {
    container.style.position = "relative";
  }

  const canvas = doc.createElement("canvas");
  canvas.tabIndex = 0;
  canvas.style.display = "block";
  canvas.style.width = "100%";
  canvas.style.height = "100%";
  canvas.style.outline = "none";
  canvas.style.touchAction = "none";
  const passthrough = options.passthrough === true;
  const passthroughTarget: EventTarget =
    options.eventTarget ?? container.parentElement ?? win;
  let prevContainerPointerEvents: string | null = null;
  if (passthrough) {
    canvas.style.pointerEvents = "none";
    if ((container as EventTarget) !== passthroughTarget) {
      prevContainerPointerEvents = container.style.pointerEvents ?? "";
      container.style.pointerEvents = "none";
    }
  }
  container.appendChild(canvas);

  const ctx = canvas.getContext("2d");
  if (!ctx) {
    if (prevContainerPointerEvents !== null) {
      container.style.pointerEvents = prevContainerPointerEvents;
      prevContainerPointerEvents = null;
    }
    canvas.remove();
    throw new Error("CanvasRenderingContext2D unavailable");
  }

  const resources = new PainterResources<HTMLImageElement>();
  let disposed = false;
  let dirty = true;
  let rafId: number | null = null;
  let wakeTimer: number | null = null;
  let dppxQuery: MediaQueryList | null = null;
  let cssWidth = Math.max(1, container.clientWidth);
  let cssHeight = Math.max(1, container.clientHeight);
  let dpr = win.devicePixelRatio > 0 ? win.devicePixelRatio : 1;
  let hasHostFocus = doc.activeElement === canvas;
  let lastWantsKeyboard = false;
  let lastConfirmKey: string | null = null;
  let capturedPointer: { pointerId: number; button: number } | null = null;
  let activePointer: { pointerId: number; button: number } | null = null;
  let suppressNextCompatMouse = false;
  let suppressNextClick = false;
  let wasOverSurface = false;
  const utf8Decoder = new TextDecoder("utf-8");

  const passthroughTargetStyle =
    "style" in passthroughTarget &&
    typeof (passthroughTarget as { style?: unknown }).style === "object" &&
    (passthroughTarget as { style?: unknown }).style !== null
      ? (passthroughTarget as { style: { cursor: string } }).style
      : null;
  let cursorOwned = false;
  let priorTargetCursor = "";

  const applyPassthroughCursor = (shape: number): void => {
    if (!passthroughTargetStyle) return;
    if (!cursorOwned) {
      priorTargetCursor = passthroughTargetStyle.cursor ?? "";
      cursorOwned = true;
    }
    passthroughTargetStyle.cursor = cursorCss(shape);
  };

  const restorePassthroughCursor = (): void => {
    if (!passthroughTargetStyle || !cursorOwned) return;
    passthroughTargetStyle.cursor = priorTargetCursor;
    cursorOwned = false;
  };

  const decodeSpan = (bytes: Uint8Array, off: number, len: number): string =>
    len === 0 ? "" : utf8Decoder.decode(bytes.subarray(off, off + len));

  const scheduleFrame = (): void => {
    if (disposed) return;
    dirty = true;
    if (rafId === null) {
      rafId = win.requestAnimationFrame(renderTick);
    }
  };

  const clearWakeTimer = (): void => {
    if (wakeTimer !== null) {
      win.clearTimeout(wakeTimer);
      wakeTimer = null;
    }
  };

  const scheduleWake = (nextWakeMs: number): void => {
    clearWakeTimer();
    const delay = Math.max(0, Math.min(2_147_483_647, Math.ceil(nextWakeMs - Date.now())));
    wakeTimer = win.setTimeout(() => {
      wakeTimer = null;
      scheduleFrame();
    }, delay);
  };

  const ime = new ImeBridge({
    container,
    focusFallback: canvas,
    host,
    onDirty: scheduleFrame,
    wantsKeyboard: () => lastWantsKeyboard,
    passthrough,
  });

  const ws = options.wsUrl
    ? new ThingWsClient({
        url: options.wsUrl,
        onReset: () => {
          if (capturedPointer !== null) {
            const prev = capturedPointer;
            capturedPointer = null;
            try {
              if (canvas.hasPointerCapture(prev.pointerId)) {
                canvas.releasePointerCapture(prev.pointerId);
              }
            } catch {
              // Ignore synthetic or already-released pointer captures.
            }
          }
          activePointer = null;
          suppressNextCompatMouse = false;
          suppressNextClick = false;
          wasOverSurface = false;
          restorePassthroughCursor();
          ime.reset();
          lastWantsKeyboard = false;
          host.reset_store();
          if (options.surfaceKey !== undefined) {
            host.show_surface_key(options.surfaceKey);
          }
          if (hasHostFocus) {
            host.push_focus(true);
          }
          scheduleFrame();
        },
        onFrame: (bytes) => {
          try {
            if (host.apply_ws_frame(bytes)) {
              scheduleFrame();
            }
          } catch (err) {
            options.onDiagnostic?.({
              code: 0,
              surface: "",
              node: null,
              detail: err instanceof Error ? err.message : String(err),
            });
          }
        },
        onStatusChange: options.onConnectionChange,
      })
    : null;

  const syncConfirmState = (frame: WebFrameLike): void => {
    if (!options.onConfirmChange) return;
    if (!frame.is_confirming()) {
      if (lastConfirmKey !== null) {
        lastConfirmKey = null;
        options.onConfirmChange(null);
      }
      return;
    }
    const c: WebConfirmingLike | undefined = host.confirming();
    try {
      if (!c) {
        if (lastConfirmKey !== null) {
          lastConfirmKey = null;
          options.onConfirmChange(null);
        }
        return;
      }
      const key = `${c.surface}\0${c.node}\0${c.command}\0${c.text}`;
      if (key !== lastConfirmKey) {
        lastConfirmKey = key;
        options.onConfirmChange({
          surface: c.surface,
          node: c.node,
          command: c.command,
          text: c.text,
        });
      }
    } finally {
      c?.free?.();
    }
  };

  const renderTick = (): void => {
    rafId = null;
    if (disposed || !dirty) return;
    dirty = false;
    clearWakeTimer();

    resizeCanvasForDpr(canvas, cssWidth, cssHeight, dpr);
    const frame = host.frame(Math.trunc(Date.now()), cssWidth, cssHeight, dpr);
    try {
      const bytes = frame.bytes();
      paintFrame<HTMLImageElement>(ctx, frame, host, resources, {
        dpr,
        cssWidth,
        cssHeight,
        bytes,
        imageCrossOrigin: options.imageCrossOrigin,
        onImageError: options.onImageError,
        imageLoadingFill: options.imageLoadingFill,
        imageErrorStroke: options.imageErrorStroke,
        onAssetLoad: scheduleFrame,
        onEmbed: options.onEmbed,
      });

      if (passthrough) {
        const over = frame.over_surface?.();
        if (over === true || activePointer !== null) {
          applyPassthroughCursor(frame.cursor_shape());
        } else if (over === false) {
          restorePassthroughCursor();
        } else if (cursorOwned) {
          applyPassthroughCursor(frame.cursor_shape());
        }
      } else {
        canvas.style.cursor = cursorCss(frame.cursor_shape());
      }
      lastWantsKeyboard = frame.wants_keyboard();
      ime.sync(frame, hasHostFocus);
      syncConfirmState(frame);

      if (frame.has_clipboard()) {
        const text = frame.clipboard_text();
        if (text.length > 0 && win.navigator?.clipboard?.writeText) {
          void win.navigator.clipboard.writeText(text).catch(() => {});
        }
      }

      const outSpans = frame.outbound_spans();
      for (let i = 0; i < outSpans.length; i += 2) {
        const off = outSpans[i];
        const len = outSpans[i + 1];
        const payload = bytes.slice(off, off + len);
        if (ws) {
          if (!ws.send(payload)) {
            try {
              if (host.fail_disconnected_invocation?.(payload, "disconnected")) {
                scheduleFrame();
              }
            } catch (err) {
              options.onDiagnostic?.({
                code: 0,
                surface: "",
                node: null,
                detail: err instanceof Error ? err.message : String(err),
              });
            }
          }
        } else {
          options.onOutboundFallback?.(payload);
        }
      }

      const effectKinds = frame.effect_kinds();
      if (effectKinds.length > 0 && options.onEffect) {
        const effectSpans = frame.effect_spans();
        for (let i = 0; i < effectKinds.length; i++) {
          const base = i * 4;
          const target = decodeSpan(bytes, effectSpans[base], effectSpans[base + 1]);
          if (effectKinds[i] === EFFECT_OPEN_SURFACE) {
            options.onEffect({ kind: "open_surface", key: target });
          } else if (effectKinds[i] === EFFECT_OPEN_EXTERNAL) {
            const rOff = effectSpans[base + 2];
            const rLen = effectSpans[base + 3];
            options.onEffect({
              kind: "open_external",
              url: target,
              resumeBytes: bytes.slice(rOff, rOff + rLen),
            });
          }
        }
      }

      const diagCodes = frame.diag_codes();
      if (diagCodes.length > 0 && options.onDiagnostic) {
        const diagSpans = frame.diag_spans();
        for (let i = 0; i < diagCodes.length; i++) {
          const base = i * 7;
          const hasNode = diagSpans[base] !== 0;
          const surface = decodeSpan(bytes, diagSpans[base + 1], diagSpans[base + 2]);
          const node = hasNode ? decodeSpan(bytes, diagSpans[base + 3], diagSpans[base + 4]) : null;
          const detail = decodeSpan(bytes, diagSpans[base + 5], diagSpans[base + 6]);
          options.onDiagnostic({ code: diagCodes[i], surface, node, detail });
        }
      }

      if (frame.has_next_wake()) {
        scheduleWake(frame.next_wake_ms());
      }
    } finally {
      frame.free?.();
    }
  };

  const localPoint = (ev: MouseEvent): [number, number] => {
    const rect = canvas.getBoundingClientRect();
    return [ev.clientX - rect.left, ev.clientY - rect.top];
  };

  const shouldClaim = (hints: HostHints | null): boolean =>
    hints === null || hints.wantsPointer || hints.wantsPointerHandler || hints.overSurface;

  const onPointerDown = (ev: PointerEvent): void => {
    const btn = pointerButton(ev.button);
    if (btn === null) return;
    const [x, y] = localPoint(ev);
    const hints = readHostHintsAt(host, x, y);
    const claim = shouldClaim(hints);
    if (passthrough) {
      if (!claim) {
        if (activePointer === null) {
          suppressNextCompatMouse = false;
          suppressNextClick = false;
        }
        hasHostFocus = false;
        lastWantsKeyboard = false;
        wasOverSurface = false;
        restorePassthroughCursor();
        if (ime.isActiveElement(doc.activeElement)) {
          ime.textarea.blur();
        }
        canvas.blur();
        host.clear_focus?.();
        ime.sync(INACTIVE_IME_FRAME, false);
        scheduleFrame();
        return;
      }
      ev.stopPropagation();
      if (ev.button === 1) {
        ev.preventDefault();
      } else {
        suppressNextCompatMouse = true;
        if (ev.button === 0) {
          suppressNextClick = true;
        }
      }
      if (!hasHostFocus) {
        canvas.focus({ preventScroll: true });
      }
      if (activePointer === null) {
        activePointer = { pointerId: ev.pointerId, button: ev.button };
      }
      if (hints !== null) {
        applyPassthroughCursor(hints.cursorShape);
      }
      wasOverSurface = hints?.overSurface ?? true;
      host.push_pointer_down(x, y, btn, encodeModifiers(ev));
      const postHints = readHostHintsAt(host, x, y);
      if (postHints !== null) {
        lastWantsKeyboard = postHints.wantsKeyboard;
      }
      scheduleFrame();
      return;
    }
    if (claim && !hasHostFocus) {
      canvas.focus({ preventScroll: true });
    }
    if (claim && capturedPointer === null) {
      try {
        canvas.setPointerCapture(ev.pointerId);
        capturedPointer = { pointerId: ev.pointerId, button: ev.button };
      } catch {
        capturedPointer = null;
      }
    }
    host.push_pointer_down(x, y, btn, encodeModifiers(ev));
    const postHints = readHostHintsAt(host, x, y);
    if (postHints !== null) {
      lastWantsKeyboard = postHints.wantsKeyboard;
    }
    scheduleFrame();
  };

  const onPointerMove = (ev: PointerEvent): void => {
    const [x, y] = localPoint(ev);
    if (passthrough) {
      if (activePointer === null && (ev.buttons ?? 0) !== 0) {
        restorePassthroughCursor();
        if (wasOverSurface) {
          wasOverSurface = false;
          host.push_cursor_left();
          scheduleFrame();
        }
        return;
      }
      const hints = readHostHintsAt(host, x, y);
      if (activePointer !== null) {
        if (!(hints !== null && hints.dragging && !hints.dragOverSurface)) {
          ev.stopPropagation();
        }
        if (hints !== null) {
          applyPassthroughCursor(hints.cursorShape);
        }
        wasOverSurface = hints?.overSurface ?? wasOverSurface;
        host.push_pointer_move(x, y, ev.buttons ?? 0, encodeModifiers(ev));
        scheduleFrame();
        return;
      }
      if (hints !== null && !hints.overSurface) {
        restorePassthroughCursor();
        if (wasOverSurface) {
          wasOverSurface = false;
          host.push_pointer_move(x, y, ev.buttons ?? 0, encodeModifiers(ev));
          scheduleFrame();
        }
        return;
      }
      if (hints !== null) {
        applyPassthroughCursor(hints.cursorShape);
        wasOverSurface = true;
      } else {
        wasOverSurface = true;
      }
      host.push_pointer_move(x, y, ev.buttons ?? 0, encodeModifiers(ev));
      scheduleFrame();
      return;
    }
    host.push_pointer_move(x, y, ev.buttons ?? 0, encodeModifiers(ev));
    scheduleFrame();
  };

  const onPointerUp = (ev: PointerEvent): void => {
    const btn = pointerButton(ev.button);
    if (btn === null) return;
    if (passthrough) {
      if (
        activePointer === null ||
        ev.pointerId !== activePointer.pointerId ||
        ev.button !== activePointer.button
      ) {
        return;
      }
      activePointer = null;
      const [x, y] = localPoint(ev);
      const hints = readHostHintsAt(host, x, y);
      if (hints !== null && hints.dragging && !hints.dragOverSurface) {
        suppressNextClick = false;
        suppressNextCompatMouse = false;
      } else {
        ev.stopPropagation();
      }
      if (hints !== null && !hints.overSurface) {
        restorePassthroughCursor();
        wasOverSurface = false;
      } else if (hints !== null) {
        applyPassthroughCursor(hints.cursorShape);
        wasOverSurface = true;
      }
      host.push_pointer_up(x, y, btn, encodeModifiers(ev));
      scheduleFrame();
      return;
    }
    if (
      capturedPointer !== null &&
      ev.pointerId === capturedPointer.pointerId &&
      ev.button === capturedPointer.button
    ) {
      capturedPointer = null;
      try {
        if (canvas.hasPointerCapture(ev.pointerId)) {
          canvas.releasePointerCapture(ev.pointerId);
        }
      } catch {
        // Ignore synthetic events without active pointer ids.
      }
    }
    const [x, y] = localPoint(ev);
    host.push_pointer_up(x, y, btn, encodeModifiers(ev));
    scheduleFrame();
  };

  const onPointerCancel = (ev: PointerEvent): void => {
    if (passthrough) {
      if (activePointer !== null && ev.pointerId === activePointer.pointerId) {
        const [x, y] = localPoint(ev);
        const hints = readHostHintsAt(host, x, y);
        if (!(hints !== null && hints.dragging && !hints.dragOverSurface)) {
          ev.stopPropagation();
        }
        activePointer = null;
        suppressNextCompatMouse = false;
        suppressNextClick = false;
        wasOverSurface = false;
        restorePassthroughCursor();
        host.push_pointer_cancel();
        scheduleFrame();
      }
      return;
    }
    if (capturedPointer !== null && ev.pointerId === capturedPointer.pointerId) {
      capturedPointer = null;
      host.push_pointer_cancel();
      scheduleFrame();
    }
  };

  const onLostPointerCapture = (ev: PointerEvent): void => {
    if (capturedPointer !== null && ev.pointerId === capturedPointer.pointerId) {
      capturedPointer = null;
      host.push_pointer_cancel();
      scheduleFrame();
    }
  };

  const onPointerLeave = (): void => {
    if (passthrough) {
      wasOverSurface = false;
      if (activePointer === null) {
        restorePassthroughCursor();
      }
      host.push_cursor_left();
      scheduleFrame();
      return;
    }
    host.push_cursor_left();
    scheduleFrame();
  };

  const onMouseDown = (ev: MouseEvent): void => {
    if (ev.button === 1) {
      ev.preventDefault();
    }
  };

  const onPassthroughMouseDown = (ev: MouseEvent): void => {
    if (activePointer !== null || suppressNextCompatMouse) {
      ev.stopPropagation();
      return;
    }
    const [x, y] = localPoint(ev);
    if (shouldClaim(readHostHintsAt(host, x, y))) {
      ev.stopPropagation();
    }
  };

  const onPassthroughMouseUp = (ev: MouseEvent): void => {
    if (!suppressNextCompatMouse) return;
    suppressNextCompatMouse = false;
    const [x, y] = localPoint(ev);
    const hints = readHostHintsAt(host, x, y);
    if (!(hints !== null && hints.dragging && !hints.dragOverSurface)) {
      ev.stopPropagation();
    }
  };

  const onPassthroughClick = (ev: MouseEvent): void => {
    if (!suppressNextClick) return;
    suppressNextClick = false;
    const t = ev.target;
    const pt = passthroughTarget as unknown as { contains?: (n: unknown) => boolean };
    const onStage =
      t == null ||
      t === win ||
      t === passthroughTarget ||
      (typeof pt.contains === "function" && pt.contains(t));
    if (onStage) {
      ev.stopPropagation();
    }
  };

  const onWheel = (ev: WheelEvent): void => {
    const [x, y] = localPoint(ev);
    const unit = ev.deltaMode === 1 ? WHEEL_LINES : WHEEL_UNITS;
    const dx = ev.deltaMode === 2 ? ev.deltaX * cssWidth : ev.deltaX;
    const dy = ev.deltaMode === 2 ? ev.deltaY * cssHeight : ev.deltaY;
    if (host.wants_wheel_delta) {
      if (!Number.isFinite(x) || !Number.isFinite(y) || !Number.isFinite(dx) || !Number.isFinite(dy)) {
        return;
      }
      if (!host.wants_wheel_delta(x, y, dx, dy)) {
        return;
      }
    } else {
      const hints = readHostHintsAt(host, x, y);
      if (hints !== null && !hints.wantsWheel) {
        return;
      }
    }
    if (passthrough) {
      ev.stopPropagation();
    }
    host.push_wheel(x, y, dx, dy, unit, encodeModifiers(ev));
    ev.preventDefault();
    scheduleFrame();
  };

  const onKeyDown = (ev: KeyboardEvent): void => {
    if (ev.target !== canvas && !ime.isActiveElement(ev.target)) return;
    ime.handleKeyDown(ev);
    if (ev.key === "Escape" && !ev.ctrlKey && !ev.altKey && !ev.metaKey) {
      const postHints = readHostHintsAt(host, 0, 0);
      if (postHints !== null) {
        lastWantsKeyboard = postHints.wantsKeyboard;
      }
    }
  };

  const onFocusIn = (ev: FocusEvent): void => {
    if (ev.target === canvas || ime.isActiveElement(ev.target)) {
      if (!hasHostFocus) {
        hasHostFocus = true;
        host.push_focus(true);
        scheduleFrame();
      }
    }
  };

  const onFocusOut = (ev: FocusEvent): void => {
    const next = ev.relatedTarget;
    if (next === canvas || ime.isActiveElement(next)) return;
    if (hasHostFocus) {
      hasHostFocus = false;
      host.push_focus(false);
      scheduleFrame();
    }
  };

  const onContextMenu = (ev: MouseEvent): void => {
    const [x, y] = localPoint(ev);
    const hints = readHostHintsAt(host, x, y);
    if (hints === null || hints.overSurface) {
      if (passthrough) {
        ev.stopPropagation();
      }
      ev.preventDefault();
    }
  };

  const bindDppxListener = (): void => {
    dppxQuery?.removeEventListener("change", onDppxChange);
    if (typeof win.matchMedia === "function") {
      dppxQuery = win.matchMedia(`(resolution: ${dpr}dppx)`);
      dppxQuery.addEventListener("change", onDppxChange);
    }
  };

  const onDppxChange = (): void => {
    const nextDpr = win.devicePixelRatio > 0 ? win.devicePixelRatio : 1;
    if (nextDpr !== dpr) {
      dpr = nextDpr;
      scheduleFrame();
    }
    bindDppxListener();
  };

  const resizeObserver = new ResizeObserver((entries) => {
    for (const entry of entries) {
      const box = entry.contentRect;
      const w = Math.max(1, box.width);
      const h = Math.max(1, box.height);
      if (w !== cssWidth || h !== cssHeight) {
        cssWidth = w;
        cssHeight = h;
        scheduleFrame();
      }
    }
  });
  resizeObserver.observe(container);
  bindDppxListener();

  if (passthrough) {
    passthroughTarget.addEventListener("pointerdown", onPointerDown as EventListener, true);
    passthroughTarget.addEventListener("pointermove", onPointerMove as EventListener, true);
    passthroughTarget.addEventListener("mousedown", onPassthroughMouseDown as EventListener, true);
    passthroughTarget.addEventListener("pointerleave", onPointerLeave as EventListener);
    passthroughTarget.addEventListener("wheel", onWheel as EventListener, {
      capture: true,
      passive: false,
    });
    passthroughTarget.addEventListener("contextmenu", onContextMenu as EventListener, true);
    win.addEventListener("pointerup", onPointerUp as EventListener, true);
    win.addEventListener("pointercancel", onPointerCancel as EventListener, true);
    win.addEventListener("mouseup", onPassthroughMouseUp as EventListener, true);
    win.addEventListener("click", onPassthroughClick as EventListener, true);
  } else {
    canvas.addEventListener("pointerdown", onPointerDown);
    canvas.addEventListener("pointermove", onPointerMove);
    canvas.addEventListener("pointerup", onPointerUp);
    canvas.addEventListener("pointercancel", onPointerCancel);
    canvas.addEventListener("pointerleave", onPointerLeave);
    canvas.addEventListener("lostpointercapture", onLostPointerCapture);
    canvas.addEventListener("mousedown", onMouseDown);
    canvas.addEventListener("wheel", onWheel, { passive: false });
    canvas.addEventListener("contextmenu", onContextMenu);
  }
  container.addEventListener("keydown", onKeyDown);
  container.addEventListener("focusin", onFocusIn);
  container.addEventListener("focusout", onFocusOut);

  const destroy = (): void => {
    if (disposed) return;
    disposed = true;
    if (rafId !== null) {
      win.cancelAnimationFrame(rafId);
      rafId = null;
    }
    clearWakeTimer();
    resizeObserver.disconnect();
    dppxQuery?.removeEventListener("change", onDppxChange);
    if (passthrough) {
      suppressNextCompatMouse = false;
      suppressNextClick = false;
      passthroughTarget.removeEventListener("pointerdown", onPointerDown as EventListener, true);
      passthroughTarget.removeEventListener("pointermove", onPointerMove as EventListener, true);
      passthroughTarget.removeEventListener("mousedown", onPassthroughMouseDown as EventListener, true);
      passthroughTarget.removeEventListener("pointerleave", onPointerLeave as EventListener);
      passthroughTarget.removeEventListener("wheel", onWheel as EventListener, true);
      passthroughTarget.removeEventListener("contextmenu", onContextMenu as EventListener, true);
      win.removeEventListener("pointerup", onPointerUp as EventListener, true);
      win.removeEventListener("pointercancel", onPointerCancel as EventListener, true);
      win.removeEventListener("mouseup", onPassthroughMouseUp as EventListener, true);
      win.removeEventListener("click", onPassthroughClick as EventListener, true);
      restorePassthroughCursor();
    } else {
      canvas.removeEventListener("pointerdown", onPointerDown);
      canvas.removeEventListener("pointermove", onPointerMove);
      canvas.removeEventListener("pointerup", onPointerUp);
      canvas.removeEventListener("pointercancel", onPointerCancel);
      canvas.removeEventListener("pointerleave", onPointerLeave);
      canvas.removeEventListener("lostpointercapture", onLostPointerCapture);
      canvas.removeEventListener("mousedown", onMouseDown);
      canvas.removeEventListener("wheel", onWheel);
      canvas.removeEventListener("contextmenu", onContextMenu);
    }
    container.removeEventListener("keydown", onKeyDown);
    container.removeEventListener("focusin", onFocusIn);
    container.removeEventListener("focusout", onFocusOut);
    ime.dispose();
    ws?.dispose();
    resources.clear();
    if (prevContainerPointerEvents !== null) {
      container.style.pointerEvents = prevContainerPointerEvents;
      prevContainerPointerEvents = null;
    }
    canvas.remove();
  };

  try {
    if (options.surfaceKey !== undefined) {
      host.show_surface_key(options.surfaceKey);
    }
    ws?.connect();
  } catch (err) {
    destroy();
    throw err;
  }
  scheduleFrame();

  return {
    canvas,
    ws,
    markDirty: scheduleFrame,
    confirm(accept: boolean): void {
      host.confirm(accept, Math.trunc(Date.now()));
      scheduleFrame();
    },
    resume(resumeBytes: Uint8Array): void {
      host.resume(resumeBytes, Math.trunc(Date.now()));
      scheduleFrame();
    },
    scrollTo(surfaceKey: string, nodeId: string, x: number, y: number): boolean {
      const applied = scrollTo(host, surfaceKey, nodeId, x, y);
      if (applied) scheduleFrame();
      return applied;
    },
    setNodeTransforms(surfaceKey: string, updates: readonly NodeTransformUpdate[]): void {
      setNodeTransforms(host, surfaceKey, updates);
      scheduleFrame();
    },
    clearNodeTransforms(surfaceKey?: string, nodeIds?: readonly string[]): void {
      clearNodeTransforms(host, surfaceKey, nodeIds);
      scheduleFrame();
    },
    clearImageCache(uri?: string): void {
      resources.clearImageCache(uri);
      scheduleFrame();
    },
    dispose: destroy,
  };
}
