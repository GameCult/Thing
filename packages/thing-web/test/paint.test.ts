import assert from "node:assert/strict";
import fs from "node:fs";
import test from "node:test";

import {
  axesCacheKey,
  CAP_BUTT,
  CAP_ROUND,
  CAP_SQUARE,
  COLR_BRUSH_SOLID,
  COLR_BRUSH_SWEEP,
  COLR_CMD_FILL,
  COLR_CMD_FILL_GLYPH,
  COLR_CMD_POP_CLIP,
  COLR_CMD_POP_LAYER,
  COLR_CMD_POP_TRANSFORM,
  COLR_CMD_PUSH_CLIP_BOX,
  COLR_CMD_PUSH_LAYER,
  COLR_CMD_PUSH_TRANSFORM,
  CURSOR_DEFAULT,
  CURSOR_POINTER,
  decodeWsFrame,
  GRADIENT_LINEAR,
  GRADIENT_RADIAL,
  ImeBridge,
  JOIN_BEVEL,
  JOIN_MITER,
  JOIN_ROUND,
  MAX_CACHED_GLYPH_BITMAPS,
  MAX_CACHED_IMAGES,
  MAX_CACHED_PATHS,
  mountThingWeb,
  NO_INDEX,
  isAllowedImageUri,
  OP_CLIP_POP,
  OP_CLIP_PUSH,
  OP_EMBED,
  OP_FILL_RECT,
  OP_IMAGE,
  OP_OPACITY_POP,
  OP_OPACITY_PUSH,
  OP_PATH,
  OP_POLYGON,
  OP_POLYLINE,
  OP_STROKE_RECT,
  OP_TEXT,
  OP_TRANSFORM_POP,
  OP_TRANSFORM_PUSH,
  PAINT_GRADIENT,
  PAINT_NONE,
  PAINT_SOLID,
  PATH_ARC,
  PATH_CIRCLE,
  PATH_CLOSE,
  PATH_CUBIC_TO,
  PATH_LINE,
  PATH_LINE_TO,
  PATH_MOVE_TO,
  PATH_QUAD_TO,
  PATH_RECT,
  PATH_ROUNDED_RECT,
  RENDER_IR_VERSION,
  setNodeTransforms,
  SYNTH_BOLD,
  SYNTH_ITALIC,
  TAG_COMMAND_INVOCATION,
  TRANSFORM_HAS_ROTATION,
  TRANSFORM_HAS_SCALE,
  type Canvas2DContextLike,
  type CanvasGradientLike,
  type EmbedCommand,
  type GlyphSource,
  type ImageLike,
  type Path2DLike,
  PainterResources,
  paintFrame,
  resizeCanvasForDpr,
  type ThingWebLike,
  type WebBitmapGlyphLike,
  type WebColorGlyphLike,
  type WebFrameLike,
  type WebHostHintsLike,
} from "../src/index.js";

function packRgba(r: number, g: number, b: number, a: number): number {
  return (((r & 0xff) << 24) | ((g & 0xff) << 16) | ((b & 0xff) << 8) | (a & 0xff)) >>> 0;
}

class FakePath2D implements Path2DLike {
  constructor(readonly d: string) {}
}

class FakeGradient implements CanvasGradientLike {
  readonly stops: Array<[number, string]> = [];
  constructor(
    readonly kind: "linear" | "radial" | "conic",
    readonly args: number[],
  ) {}
  addColorStop(offset: number, color: string): void {
    this.stops.push([offset, color]);
  }
}

class FakeImage implements ImageLike {
  src = "";
  crossOrigin: string | null = null;
  onload: ((ev: Event) => unknown) | null = null;
  onerror: ((ev: string | Event) => unknown) | null = null;
}

interface OpBuilder {
  kind: number;
  paintKind?: number;
  paintData?: number;
  shadowIdx?: number;
  a0?: number;
  a1?: number;
  a2?: number;
  a3?: number;
  a4?: number;
  floats?: number[];
}

interface PathBuilder {
  kind: number;
  flags?: number;
  floats?: number[];
}

interface GradientBuilder {
  kind: number;
  floats: [number, number, number, number];
  stopOff: number;
  stopLen: number;
}

interface ShadowBuilder {
  ox: number;
  oy: number;
  blur: number;
  color: number;
}

function buildFrame(opts: {
  ops: OpBuilder[];
  glyphIds?: number[];
  glyphXy?: number[];
  pointsXy?: number[];
  paths?: PathBuilder[];
  gradients?: GradientBuilder[];
  stopOffsets?: number[];
  stopColors?: number[];
  shadows?: ShadowBuilder[];
  axisTags?: number[];
  axisValues?: number[];
  textMeta?: number[];
  bytes?: Uint8Array;
  version?: number;
}): WebFrameLike {
  const n = opts.ops.length;
  const opKinds = new Uint32Array(n);
  const opData = new Uint32Array(n * 8);
  const opFloats = new Float32Array(n * 9);
  for (let i = 0; i < n; i++) {
    const o = opts.ops[i];
    opKinds[i] = o.kind;
    opData[i * 8] = o.paintKind ?? PAINT_NONE;
    opData[i * 8 + 1] = o.paintData ?? 0;
    opData[i * 8 + 2] = o.shadowIdx ?? NO_INDEX;
    opData[i * 8 + 3] = o.a0 ?? 0;
    opData[i * 8 + 4] = o.a1 ?? 0;
    opData[i * 8 + 5] = o.a2 ?? 0;
    opData[i * 8 + 6] = o.a3 ?? 0;
    opData[i * 8 + 7] = o.a4 ?? 0;
    if (o.floats) {
      for (let f = 0; f < o.floats.length && f < 9; f++) {
        opFloats[i * 9 + f] = o.floats[f];
      }
    }
  }

  const paths = opts.paths ?? [];
  const pathKinds = new Uint32Array(paths.length);
  const pathFlags = new Uint32Array(paths.length);
  const pathFloats = new Float32Array(paths.length * 9);
  for (let i = 0; i < paths.length; i++) {
    pathKinds[i] = paths[i].kind;
    pathFlags[i] = paths[i].flags ?? 0;
    const fs = paths[i].floats ?? [];
    for (let j = 0; j < fs.length && j < 9; j++) {
      pathFloats[i * 9 + j] = fs[j];
    }
  }

  const grads = opts.gradients ?? [];
  const gradientKinds = new Uint32Array(grads.length);
  const gradientFloats = new Float32Array(grads.length * 4);
  const gradientSpans = new Uint32Array(grads.length * 2);
  for (let i = 0; i < grads.length; i++) {
    gradientKinds[i] = grads[i].kind;
    gradientFloats.set(grads[i].floats, i * 4);
    gradientSpans[i * 2] = grads[i].stopOff;
    gradientSpans[i * 2 + 1] = grads[i].stopLen;
  }

  const shadows = opts.shadows ?? [];
  const shadowFloats = new Float32Array(shadows.length * 3);
  const shadowColors = new Uint32Array(shadows.length);
  for (let i = 0; i < shadows.length; i++) {
    shadowFloats[i * 3] = shadows[i].ox;
    shadowFloats[i * 3 + 1] = shadows[i].oy;
    shadowFloats[i * 3 + 2] = shadows[i].blur;
    shadowColors[i] = shadows[i].color;
  }

  const gIds = new Uint32Array(opts.glyphIds ?? []);
  const gXy = new Float32Array(opts.glyphXy ?? []);
  const pXy = new Float32Array(opts.pointsXy ?? []);
  const stopOffsets = new Float32Array(opts.stopOffsets ?? []);
  const stopColors = new Uint32Array(opts.stopColors ?? []);
  const axisTags = new Uint32Array(opts.axisTags ?? []);
  const axisValues = new Float32Array(opts.axisValues ?? []);
  const textMeta = new Uint32Array(opts.textMeta ?? []);
  const bytes = opts.bytes ?? new Uint8Array(0);
  const emptyU32 = new Uint32Array(0);

  return {
    version: () => opts.version ?? RENDER_IR_VERSION,
    ops_len: () => n,
    op_kinds: () => opKinds,
    op_data: () => opData,
    op_floats: () => opFloats,
    text_meta: () => textMeta,
    glyph_ids: () => gIds,
    glyph_xy: () => gXy,
    points_xy: () => pXy,
    path_kinds: () => pathKinds,
    path_flags: () => pathFlags,
    path_floats: () => pathFloats,
    gradient_kinds: () => gradientKinds,
    gradient_floats: () => gradientFloats,
    gradient_spans: () => gradientSpans,
    stop_offsets: () => stopOffsets,
    stop_colors: () => stopColors,
    shadow_floats: () => shadowFloats,
    shadow_colors: () => shadowColors,
    axis_tags: () => axisTags,
    axis_values: () => axisValues,
    bytes: () => bytes,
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

class RecordingContext implements Canvas2DContextLike<FakeImage> {
  fillStyle: string | CanvasGradientLike | CanvasPattern = "";
  strokeStyle: string | CanvasGradientLike | CanvasPattern = "";
  lineWidth = 1;
  lineCap: CanvasLineCap = "butt";
  lineJoin: CanvasLineJoin = "miter";
  miterLimit = 10;
  globalAlpha = 1;
  shadowOffsetX = 0;
  shadowOffsetY = 0;
  shadowBlur = 0;
  shadowColor = "rgba(0, 0, 0, 0)";
  readonly log: Array<{ op: string; args: unknown[] }> = [];
  private readonly stack: Array<{
    globalAlpha: number;
    lineCap: CanvasLineCap;
    lineJoin: CanvasLineJoin;
    miterLimit: number;
    lineWidth: number;
    strokeStyle: string | CanvasGradientLike | CanvasPattern;
    fillStyle: string | CanvasGradientLike | CanvasPattern;
  }> = [];

  clearRect(x: number, y: number, w: number, h: number): void {
    this.log.push({ op: "clearRect", args: [x, y, w, h] });
  }
  fillRect(x: number, y: number, w: number, h: number): void {
    this.log.push({
      op: "fillRect",
      args: [this.fillStyle, x, y, w, h, this.shadowOffsetX, this.shadowOffsetY, this.shadowBlur, this.shadowColor, this.globalAlpha],
    });
  }
  strokeRect(x: number, y: number, w: number, h: number): void {
    this.log.push({
      op: "strokeRect",
      args: [this.strokeStyle, this.lineWidth, x, y, w, h, this.shadowBlur, this.lineJoin, this.lineCap, this.miterLimit],
    });
  }
  beginPath(): void {
    this.log.push({ op: "beginPath", args: [] });
  }
  closePath(): void {
    this.log.push({ op: "closePath", args: [] });
  }
  moveTo(x: number, y: number): void {
    this.log.push({ op: "moveTo", args: [x, y] });
  }
  lineTo(x: number, y: number): void {
    this.log.push({ op: "lineTo", args: [x, y] });
  }
  quadraticCurveTo(cpx: number, cpy: number, x: number, y: number): void {
    this.log.push({ op: "quadraticCurveTo", args: [cpx, cpy, x, y] });
  }
  bezierCurveTo(cp1x: number, cp1y: number, cp2x: number, cp2y: number, x: number, y: number): void {
    this.log.push({ op: "bezierCurveTo", args: [cp1x, cp1y, cp2x, cp2y, x, y] });
  }
  arcTo(x1: number, y1: number, x2: number, y2: number, radius: number): void {
    this.log.push({ op: "arcTo", args: [x1, y1, x2, y2, radius] });
  }
  arc(x: number, y: number, radius: number, startAngle: number, endAngle: number, counterclockwise = false): void {
    this.log.push({ op: "arc", args: [x, y, radius, startAngle, endAngle, counterclockwise] });
  }
  rect(x: number, y: number, w: number, h: number): void {
    this.log.push({ op: "rect", args: [x, y, w, h] });
  }
  fill(path?: Path2DLike): void {
    this.log.push({
      op: "fill",
      args: [this.fillStyle, path ?? null, this.shadowOffsetX, this.shadowOffsetY, this.shadowBlur, this.shadowColor, this.globalAlpha],
    });
  }
  stroke(path?: Path2DLike): void {
    this.log.push({
      op: "stroke",
      args: [this.strokeStyle, this.lineWidth, this.lineCap, this.lineJoin, this.miterLimit, this.shadowBlur, path ?? null],
    });
  }
  save(): void {
    this.stack.push({
      globalAlpha: this.globalAlpha,
      lineCap: this.lineCap,
      lineJoin: this.lineJoin,
      miterLimit: this.miterLimit,
      lineWidth: this.lineWidth,
      strokeStyle: this.strokeStyle,
      fillStyle: this.fillStyle,
    });
    this.log.push({ op: "save", args: [] });
  }
  restore(): void {
    const saved = this.stack.pop();
    if (saved) {
      this.globalAlpha = saved.globalAlpha;
      this.lineCap = saved.lineCap;
      this.lineJoin = saved.lineJoin;
      this.miterLimit = saved.miterLimit;
      this.lineWidth = saved.lineWidth;
      this.strokeStyle = saved.strokeStyle;
      this.fillStyle = saved.fillStyle;
    }
    this.log.push({ op: "restore", args: [] });
  }
  clip(path?: Path2DLike): void {
    this.log.push({ op: "clip", args: [path ?? null] });
  }
  transform(a: number, b: number, c: number, d: number, e: number, f: number): void {
    this.log.push({ op: "transform", args: [a, b, c, d, e, f] });
  }
  setTransform(a: number, b: number, c: number, d: number, e: number, f: number): void {
    this.log.push({ op: "setTransform", args: [a, b, c, d, e, f] });
  }
  drawImage(image: ImageLike, dx: number, dy: number, dw: number, dh: number): void {
    this.log.push({ op: "drawImage", args: [image.src, dx, dy, dw, dh] });
  }
  createLinearGradient(x0: number, y0: number, x1: number, y1: number): CanvasGradientLike {
    const g = new FakeGradient("linear", [x0, y0, x1, y1]);
    this.log.push({ op: "createLinearGradient", args: [x0, y0, x1, y1] });
    return g;
  }
  createRadialGradient(x0: number, y0: number, r0: number, x1: number, y1: number, r1: number): CanvasGradientLike {
    const g = new FakeGradient("radial", [x0, y0, r0, x1, y1, r1]);
    this.log.push({ op: "createRadialGradient", args: [x0, y0, r0, x1, y1, r1] });
    return g;
  }
  createConicGradient(startAngle: number, x: number, y: number): CanvasGradientLike {
    const g = new FakeGradient("conic", [startAngle, x, y]);
    this.log.push({ op: "createConicGradient", args: [startAngle, x, y] });
    return g;
  }
  fillText(): void {
    throw new Error("forbidden: fillText must never be called");
  }
  strokeText(): void {
    throw new Error("forbidden: strokeText must never be called");
  }
  measureText(): void {
    throw new Error("forbidden: measureText must never be called");
  }
}

test("paintFrame draws all RenderIr v2 ops with gradients, per-corner radii, shadows, paths, transforms, opacity, and varied glyphs", () => {
  const enc = new TextEncoder();
  const uri = "asset://logo.png";
  const alt = "Logo";
  const slotKind = "webview";
  const slotId = "panel-1";
  const bytes = new Uint8Array(uri.length + alt.length + slotKind.length + slotId.length);
  let cursor = 0;
  const push = (s: string): [number, number] => {
    const b = enc.encode(s);
    bytes.set(b, cursor);
    const out: [number, number] = [cursor, b.length];
    cursor += b.length;
    return out;
  };
  const [uriOff, uriLen] = push(uri);
  const [altOff, altLen] = push(alt);
  const [skOff, skLen] = push(slotKind);
  const [siOff, siLen] = push(slotId);

  const wghtTag = 0x77676874; // "wght"
  const frame = buildFrame({
    ops: [
      // 0: LinearGradient FillRect with per-corner radii [2, 4, 6, 8] and DropShadow 0
      {
        kind: OP_FILL_RECT,
        paintKind: PAINT_GRADIENT,
        paintData: 0,
        shadowIdx: 0,
        floats: [1, 2, 100, 40, 2, 4, 6, 8],
      },
      // 1: Subsequent unshadowed FillRect must see zero shadow leakage!
      {
        kind: OP_FILL_RECT,
        paintKind: PAINT_SOLID,
        paintData: packRgba(20, 30, 40, 255),
        floats: [10, 10, 20, 20],
      },
      // 2: TransformPush + OpacityPush + ClipPush
      { kind: OP_TRANSFORM_PUSH, floats: [1, 0, 0, 1, 12, 24] },
      { kind: OP_OPACITY_PUSH, floats: [0.5] },
      { kind: OP_CLIP_PUSH, floats: [10, 10, 80, 20, 1, 2, 3, 4] },
      // 5: RadialGradient StrokeRect
      {
        kind: OP_STROKE_RECT,
        paintKind: PAINT_GRADIENT,
        paintData: 1,
        floats: [10, 10, 80, 20, 0, 0, 0, 0, 2],
      },
      // 6: Path covering all 10 PathOps (first 5 in path 0, next 5 in path 1)
      {
        kind: OP_PATH,
        paintKind: PAINT_SOLID,
        paintData: packRgba(200, 100, 50, 255),
        a0: 0,
        a1: 5,
        a2: 1,
        a3: CAP_ROUND,
        a4: JOIN_BEVEL,
        floats: [5, 6, 2, 4],
      },
      {
        kind: OP_PATH,
        paintKind: PAINT_SOLID,
        paintData: packRgba(80, 200, 120, 255),
        a0: 5,
        a1: 5,
        floats: [0, 0],
      },
      // 8: Varied Text inside TransformPush + OpacityPush (must use ctx.save + ctx.transform, NOT reset setTransform!)
      {
        kind: OP_TEXT,
        paintKind: PAINT_SOLID,
        paintData: packRgba(255, 255, 255, 255),
        a0: 0,
        a1: 2,
        a2: 7,
        a3: 0,
        a4: 1,
        floats: [20, 15, 20],
      },
      // 9: Image + Polyline + Polygon + Embed
      { kind: OP_IMAGE, a0: uriOff, a1: uriLen, a2: altOff, a3: altLen, floats: [5, 5, 32, 32] },
      {
        kind: OP_POLYLINE,
        paintKind: PAINT_SOLID,
        paintData: packRgba(0, 255, 0, 255),
        a0: 0,
        a1: 2,
        a2: CAP_SQUARE,
        a3: JOIN_MITER,
        floats: [1.5],
      },
      { kind: OP_POLYGON, paintKind: PAINT_SOLID, paintData: packRgba(0, 0, 255, 255), a0: 2, a1: 3 },
      { kind: OP_EMBED, a0: skOff, a1: skLen, a2: siOff, a3: siLen, floats: [50, 60, 200, 100] },
      // 13..15: Pop stack in strict LIFO order
      { kind: OP_CLIP_POP },
      { kind: OP_OPACITY_POP },
      { kind: OP_TRANSFORM_POP },
    ],
    paths: [
      { kind: PATH_MOVE_TO, floats: [0, 0] },
      { kind: PATH_LINE_TO, floats: [10, 0] },
      { kind: PATH_QUAD_TO, floats: [15, 5, 20, 0] },
      { kind: PATH_CUBIC_TO, floats: [22, 2, 26, 8, 30, 0] },
      { kind: PATH_CLOSE },
      { kind: PATH_LINE, flags: CAP_BUTT, floats: [0, 0, 2, 10, 0, 4] },
      { kind: PATH_RECT, flags: 1, floats: [2, 2, 10, 10, 2] },
      { kind: PATH_CIRCLE, flags: 1, floats: [20, 20, 8, 2] },
      { kind: PATH_ROUNDED_RECT, flags: 0, floats: [2, 14, 16, 10, 1, 2, 3, 4] },
      { kind: PATH_ARC, floats: [30, 30, 8, 0, Math.PI, 2] },
    ],
    gradients: [
      { kind: GRADIENT_LINEAR, floats: [1, 2, 101, 42], stopOff: 0, stopLen: 2 },
      { kind: GRADIENT_RADIAL, floats: [50, 20, 40, 0], stopOff: 0, stopLen: 2 },
    ],
    stopOffsets: [0, 1],
    stopColors: [packRgba(10, 20, 30, 255), packRgba(40, 60, 80, 255)],
    shadows: [{ ox: 2, oy: 4, blur: 6, color: packRgba(0, 0, 0, 160) }],
    axisTags: [wghtTag],
    axisValues: [700],
    glyphIds: [65, 32],
    glyphXy: [3, 16, 12, 16],
    pointsXy: [0, 0, 10, 10, 1, 1, 5, 1, 3, 6],
    bytes,
  });

  const outlineCalls: Array<[number, number, number[]]> = [];
  const glyphs: GlyphSource = {
    font_upem: (fid) => (fid === 7 ? 1000 : 0),
    glyph_outline: (fid, gid) => {
      outlineCalls.push([fid, gid, []]);
      return gid === 65 ? "M0,0 L100,700 Z" : undefined;
    },
    glyph_outline_varied: (fid, gid, tags, vals) => {
      outlineCalls.push([fid, gid, [...tags, ...vals]]);
      return gid === 65 ? "M0,0 L140,700 Z" : undefined;
    },
  };

  const createdImages: FakeImage[] = [];
  let assetLoadedCount = 0;
  const embeds: EmbedCommand[] = [];
  const resources = new PainterResources<FakeImage>();
  const ctx = new RecordingContext();
  const canvas = { width: 0, height: 0 };

  resizeCanvasForDpr(canvas, 300, 150, 2);
  assert.deepEqual(canvas, { width: 600, height: 300 });

  paintFrame(ctx, frame, glyphs, resources, {
    dpr: 2,
    cssWidth: 300,
    cssHeight: 150,
    createPath2D: (d) => new FakePath2D(d),
    createImage: () => {
      const img = new FakeImage();
      createdImages.push(img);
      return img;
    },
    onAssetLoad: () => {
      assetLoadedCount += 1;
    },
    onEmbed: (e) => embeds.push(e),
  });

  // Balanced save/restore across TransformPush, OpacityPush, ClipPush, Path, and Text glyphs.
  assert.equal(ctx.log.filter((e) => e.op === "save").length, ctx.log.filter((e) => e.op === "restore").length);
  assert.equal(ctx.log.filter((e) => e.op === "clip").length, 1);

  // DropShadow applied to op 0 (scaled by dpr=2 -> 4, 8, 12) and cleared before op 1 (0, 0, 0)!
  const fills = ctx.log.filter((e) => e.op === "fill");
  assert.ok(fills[0].args[0] instanceof FakeGradient);
  assert.equal(fills[0].args[2], 4);
  assert.equal(fills[0].args[3], 8);
  assert.equal(fills[0].args[4], 12);

  const fillRects = ctx.log.filter((e) => e.op === "fillRect");
  assert.equal(fillRects.length, 2);
  assert.equal(fillRects[0].args[5], 0);
  assert.equal(fillRects[0].args[6], 0);
  assert.equal(fillRects[0].args[7], 0);
  assert.equal(fillRects[1].args[0], "#6e6e8040");

  // OpacityPush(0.5) was active during op 1? No, OpacityPush is op 2; it was active during Path & Text!
  const textFill = fills.find((f) => f.args[1] instanceof FakePath2D)!;
  assert.equal(textFill.args[6], 0.5);

  // setTransform was only called once at frame start; TransformPush & Text used ctx.transform!
  const setTransforms = ctx.log.filter((e) => e.op === "setTransform");
  assert.equal(setTransforms.length, 1);
  const transforms = ctx.log.filter((e) => e.op === "transform").map((e) => e.args);
  assert.deepEqual(transforms[0], [1, 0, 0, 1, 12, 24]); // TransformPush
  assert.deepEqual(transforms[1], [1, 0, 0, 1, 5, 6]); // Path 0 origin
  assert.deepEqual(transforms[2], [0.02, 0, 0, -0.02, 23, 31]); // Glyph 65 relative to CTM

  // All path curve verbs & arc/rect emitted cleanly.
  assert.ok(ctx.log.some((e) => e.op === "quadraticCurveTo"));
  assert.ok(ctx.log.some((e) => e.op === "bezierCurveTo"));
  assert.ok(ctx.log.some((e) => e.op === "arc"));
  assert.ok(ctx.log.some((e) => e.op === "createLinearGradient"));
  assert.ok(ctx.log.some((e) => e.op === "createRadialGradient"));
  assert.deepEqual(embeds, [{ rect: { x: 50, y: 60, w: 200, h: 100 }, slotKind: "webview", slotId: "panel-1" }]);

  // Trigger image onload and repaint -> caches hit for image and varied glyph outlines!
  createdImages[0].onload?.({} as Event);
  assert.equal(assetLoadedCount, 1);
  const ctx2 = new RecordingContext();
  paintFrame(ctx2, frame, glyphs, resources, {
    dpr: 2,
    cssWidth: 300,
    cssHeight: 150,
    createPath2D: (d) => new FakePath2D(d),
    createImage: () => {
      throw new Error("should reuse cached image");
    },
  });
  assert.deepEqual(outlineCalls, [
    [7, 65, [wghtTag, 700]],
    [7, 32, [wghtTag, 700]],
  ]);
  assert.deepEqual(
    ctx2.log.filter((e) => e.op === "drawImage").map((e) => e.args),
    [[uri, 5, 5, 32, 32]],
  );
});

test("paintFrame rejects unsupported RenderIr version", () => {
  const frame = buildFrame({ ops: [], version: 1 });
  const ctx = new RecordingContext();
  const resources = new PainterResources<FakeImage>();
  const glyphs: GlyphSource = { font_upem: () => 1000, glyph_outline: () => undefined };
  assert.throws(
    () => paintFrame(ctx, frame, glyphs, resources, { dpr: 1, cssWidth: 100, cssHeight: 100 }),
    /unsupported RenderIr version/,
  );
});

test("image error state stops retries on subsequent paints", () => {
  const enc = new TextEncoder();
  const uri = enc.encode("asset://broken.png");
  const frame = buildFrame({
    ops: [{ kind: OP_IMAGE, a0: 0, a1: uri.length, floats: [0, 0, 16, 16] }],
    bytes: uri,
  });
  const resources = new PainterResources<FakeImage>();
  const glyphs: GlyphSource = { font_upem: () => 1000, glyph_outline: () => undefined };
  let creates = 0;
  const images: FakeImage[] = [];

  const ctx = new RecordingContext();
  paintFrame(ctx, frame, glyphs, resources, {
    dpr: 1,
    cssWidth: 100,
    cssHeight: 100,
    createImage: () => {
      creates += 1;
      const img = new FakeImage();
      images.push(img);
      return img;
    },
  });
  assert.equal(creates, 1);
  images[0].onerror?.("err");

  paintFrame(ctx, frame, glyphs, resources, {
    dpr: 1,
    cssWidth: 100,
    cssHeight: 100,
    createImage: () => {
      creates += 1;
      return new FakeImage();
    },
  });
  assert.equal(creates, 1, "failed image must not retry");
  assert.equal(ctx.log.filter((e) => e.op === "drawImage").length, 0);
});

test("PainterResources.glyphCache does not poison font_id when font_upem is 0 before registration", () => {
  const frame = buildFrame({
    ops: [
      {
        kind: OP_TEXT,
        paintKind: PAINT_SOLID,
        paintData: packRgba(255, 255, 255, 255),
        a0: 0,
        a1: 1,
        a2: 0,
        floats: [10, 20, 16],
      },
    ],
    glyphIds: [65],
    glyphXy: [0, 12],
  });
  let registered = false;
  const glyphs: GlyphSource = {
    font_upem: (fid) => (registered && fid === 0 ? 1000 : 0),
    glyph_outline: (fid, gid) => (registered && fid === 0 && gid === 65 ? "M0,0 L100,700 Z" : undefined),
  };
  const resources = new PainterResources<FakeImage>();

  const ctx1 = new RecordingContext();
  paintFrame(ctx1, frame, glyphs, resources, {
    dpr: 1,
    cssWidth: 100,
    cssHeight: 100,
    createPath2D: (d) => new FakePath2D(d),
  });
  assert.equal(resources.glyphCache.has(0), false, "unregistered font 0 must not poison glyphCache");
  assert.equal(ctx1.log.filter((e) => e.op === "fill").length, 0);

  registered = true;
  const ctx2 = new RecordingContext();
  paintFrame(ctx2, frame, glyphs, resources, {
    dpr: 1,
    cssWidth: 100,
    cssHeight: 100,
    createPath2D: (d) => new FakePath2D(d),
  });
  assert.equal(resources.glyphCache.get(0)?.upem, 1000);
  assert.equal(ctx2.log.filter((e) => e.op === "fill").length, 1);
});

interface RealWebFrameFixture {
  version: number;
  fontId: number;
  fontUpem: number;
  glyphOutlines: Record<string, string>;
  opKinds: number[];
  opData: number[];
  opFloats: number[];
  textMeta?: number[];
  glyphIds: number[];
  glyphXy: number[];
  pointsXy: number[];
  pathKinds: number[];
  pathFlags: number[];
  pathFloats: number[];
  gradientKinds: number[];
  gradientFloats: number[];
  gradientSpans: number[];
  stopOffsets: number[];
  stopColors: number[];
  shadowFloats: number[];
  shadowColors: number[];
  axisTags: number[];
  axisValues: number[];
  bytes: number[];
  outboundSpans: number[];
  imeActive: boolean;
  imeNode: string;
  imeText: string;
  cursorShape: number;
}

test("real Rust-emitted RenderIr v2 WebFrame paints gradients/radii/shadows/paths/clip/text/image and decodes 0x10 outbound invocation", () => {
  const fixturePath = new URL("../../test/fixtures/real-webframe.json", import.meta.url);
  const raw = JSON.parse(fs.readFileSync(fixturePath, "utf8")) as RealWebFrameFixture;

  const opKinds = new Uint32Array(raw.opKinds);
  const opData = new Uint32Array(raw.opData);
  const opFloats = new Float32Array(raw.opFloats);
  const textMeta = new Uint32Array(raw.textMeta ?? []);
  const glyphIds = new Uint32Array(raw.glyphIds);
  const glyphXy = new Float32Array(raw.glyphXy);
  const pointsXy = new Float32Array(raw.pointsXy);
  const pathKinds = new Uint32Array(raw.pathKinds);
  const pathFlags = new Uint32Array(raw.pathFlags);
  const pathFloats = new Float32Array(raw.pathFloats);
  const gradientKinds = new Uint32Array(raw.gradientKinds);
  const gradientFloats = new Float32Array(raw.gradientFloats);
  const gradientSpans = new Uint32Array(raw.gradientSpans);
  const stopOffsets = new Float32Array(raw.stopOffsets);
  const stopColors = new Uint32Array(raw.stopColors);
  const shadowFloats = new Float32Array(raw.shadowFloats);
  const shadowColors = new Uint32Array(raw.shadowColors);
  const axisTags = new Uint32Array(raw.axisTags);
  const axisValues = new Float32Array(raw.axisValues);
  const bytes = new Uint8Array(raw.bytes);
  const outboundSpans = new Uint32Array(raw.outboundSpans);
  const emptyU32 = new Uint32Array(0);

  const frame: WebFrameLike = {
    version: () => raw.version,
    ops_len: () => opKinds.length,
    op_kinds: () => opKinds,
    op_data: () => opData,
    op_floats: () => opFloats,
    text_meta: () => textMeta,
    glyph_ids: () => glyphIds,
    glyph_xy: () => glyphXy,
    points_xy: () => pointsXy,
    path_kinds: () => pathKinds,
    path_flags: () => pathFlags,
    path_floats: () => pathFloats,
    gradient_kinds: () => gradientKinds,
    gradient_floats: () => gradientFloats,
    gradient_spans: () => gradientSpans,
    stop_offsets: () => stopOffsets,
    stop_colors: () => stopColors,
    shadow_floats: () => shadowFloats,
    shadow_colors: () => shadowColors,
    axis_tags: () => axisTags,
    axis_values: () => axisValues,
    bytes: () => bytes,
    outbound_spans: () => outboundSpans,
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
    cursor_shape: () => raw.cursorShape,
    is_confirming: () => false,
    ime_active: () => raw.imeActive,
    ime_multiline: () => false,
    ime_caret_x: () => 0,
    ime_caret_y: () => 0,
    ime_caret_w: () => 0,
    ime_caret_h: () => 0,
    ime_node: () => raw.imeNode,
    ime_text: () => raw.imeText,
    ime_selection_start: () => 0,
    ime_selection_end: () => 0,
    ime_has_composition: () => false,
    ime_composition_start: () => 0,
    ime_composition_end: () => 0,
  };

  const lookupOutline = (fid: number, gid: number, tags?: Uint32Array, vals?: Float32Array): string | undefined => {
    if (fid !== raw.fontId) return undefined;
    if (tags && vals && tags.length > 0) {
      const parts: string[] = [];
      for (let i = 0; i < tags.length; i++) {
        const b = [
          (tags[i] >>> 24) & 0xff,
          (tags[i] >>> 16) & 0xff,
          (tags[i] >>> 8) & 0xff,
          tags[i] & 0xff,
        ];
        parts.push(`${String.fromCharCode(...b)}=${Math.round(vals[i] * 16)}`);
      }
      const key = `${gid}@${parts.join(",")}`;
      if (raw.glyphOutlines[key] !== undefined) return raw.glyphOutlines[key];
    }
    return raw.glyphOutlines[String(gid)];
  };

  const glyphs: GlyphSource = {
    font_upem: (fid) => (fid === raw.fontId ? raw.fontUpem : 0),
    glyph_outline: (fid, gid) => lookupOutline(fid, gid),
    glyph_outline_varied: (fid, gid, tags, vals) => lookupOutline(fid, gid, tags, vals),
  };

  const images: FakeImage[] = [];
  const resources = new PainterResources<FakeImage>();
  const ctx = new RecordingContext();
  paintFrame(ctx, frame, glyphs, resources, {
    dpr: 2,
    cssWidth: 320,
    cssHeight: 240,
    createPath2D: (d) => new FakePath2D(d),
    createImage: () => {
      const img = new FakeImage();
      images.push(img);
      return img;
    },
  });

  assert.equal(images.length, 1);
  assert.equal(images[0].src, "asset://ygg.dash/logo.png");
  assert.ok(ctx.log.some((e) => e.op === "createLinearGradient"));
  assert.ok(ctx.log.some((e) => e.op === "arcTo"));
  assert.ok(ctx.log.some((e) => e.op === "bezierCurveTo"));
  assert.ok(ctx.log.some((e) => e.op === "arc"));
  assert.ok(ctx.log.some((e) => e.op === "save"));
  assert.ok(ctx.log.some((e) => e.op === "clip"));
  assert.ok(ctx.log.some((e) => e.op === "restore"));
  assert.ok(ctx.log.some((e) => e.op === "fill" && e.args[1] instanceof FakePath2D));
  assert.ok(ctx.log.some((e) => e.op === "stroke"));
  assert.equal(ctx.log.filter((e) => e.op === "save").length, ctx.log.filter((e) => e.op === "restore").length);

  images[0].onload?.({} as Event);
  const ctx2 = new RecordingContext();
  paintFrame(ctx2, frame, glyphs, resources, {
    dpr: 2,
    cssWidth: 320,
    cssHeight: 240,
    createPath2D: (d) => new FakePath2D(d),
    createImage: () => {
      throw new Error("should reuse cached image");
    },
  });
  assert.equal(
    ctx2.log.filter((e) => e.op === "drawImage" && e.args[0] === "asset://ygg.dash/logo.png").length,
    1,
  );

  assert.equal(outboundSpans.length, 2);
  const wsBytes = bytes.slice(outboundSpans[0], outboundSpans[0] + outboundSpans[1]);
  const decoded = decodeWsFrame(wsBytes);
  assert.equal(decoded.tag, TAG_COMMAND_INVOCATION);
  if (decoded.tag === TAG_COMMAND_INVOCATION) {
    assert.equal(decoded.providerId, "ygg.dash");
    assert.ok(decoded.payload.length > 0);
  }
});

test("stroked PATH_CIRCLE and full-sweep PATH_ARC emit non-degenerate CCW inner arc (startAngle - endAngle >= 2pi)", () => {
  const frame = buildFrame({
    ops: [
      { kind: OP_PATH, paintKind: PAINT_SOLID, paintData: packRgba(255, 0, 0, 255), a0: 0, a1: 2 },
    ],
    paths: [
      { kind: PATH_CIRCLE, flags: 1, floats: [50, 50, 20, 4] },
      { kind: PATH_ARC, floats: [120, 50, 20, 0, Math.PI * 2, 4] },
    ],
  });
  const ctx = new RecordingContext();
  paintFrame(ctx, frame, { font_upem: () => 0, glyph_outline: () => undefined }, new PainterResources<FakeImage>(), {
    dpr: 1,
    cssWidth: 200,
    cssHeight: 100,
  });

  const ccwArcs = ctx.log.filter((e) => e.op === "arc" && e.args[5] === true);
  assert.equal(ccwArcs.length, 2, "expected 2 inner CCW arcs (PATH_CIRCLE and full-sweep PATH_ARC)");
  for (const arcCall of ccwArcs) {
    const startAngle = arcCall.args[3] as number;
    const endAngle = arcCall.args[4] as number;
    assert.ok(
      startAngle - endAngle >= Math.PI * 2,
      `CCW full-circle arc must satisfy startAngle - endAngle >= 2pi, got ${startAngle} - ${endAngle}`,
    );
  }
});

function shoelaceSignedAreaYDown(points: Array<[number, number]>): number {
  let sum = 0;
  for (let i = 0; i < points.length; i++) {
    const [x0, y0] = points[i];
    const [x1, y1] = points[(i + 1) % points.length];
    sum += x0 * y1 - x1 * y0;
  }
  return sum * 0.5;
}

test("PATH_LINE quad winds CW (positive Y-down signed area) consistently with filled PathOp primitives", () => {
  const frame = buildFrame({
    ops: [
      { kind: OP_PATH, paintKind: PAINT_SOLID, paintData: packRgba(255, 255, 255, 255), a0: 0, a1: 1 },
      { kind: OP_PATH, paintKind: PAINT_SOLID, paintData: packRgba(255, 255, 255, 255), a0: 1, a1: 1 },
      { kind: OP_PATH, paintKind: PAINT_SOLID, paintData: packRgba(255, 255, 255, 255), a0: 2, a1: 1 },
    ],
    paths: [
      { kind: PATH_LINE, flags: CAP_BUTT, floats: [0, 10, 4, 20, 10, 6] },
      { kind: PATH_RECT, flags: 0, floats: [0, 0, 20, 10] },
      { kind: PATH_ROUNDED_RECT, flags: 0, floats: [0, 0, 20, 10, 2, 2, 2, 2] },
    ],
  });
  const ctx = new RecordingContext();
  paintFrame(ctx, frame, { font_upem: () => 0, glyph_outline: () => undefined }, new PainterResources<FakeImage>(), {
    dpr: 1,
    cssWidth: 100,
    cssHeight: 100,
  });

  // Extract vertices emitted between the first beginPath() and closePath() (the PATH_LINE op).
  const firstBegin = ctx.log.findIndex((e) => e.op === "beginPath");
  const firstClose = ctx.log.findIndex((e, idx) => idx > firstBegin && e.op === "closePath");
  const lineVertices: Array<[number, number]> = [];
  for (let i = firstBegin + 1; i < firstClose; i++) {
    const e = ctx.log[i];
    if (e.op === "moveTo" || e.op === "lineTo") {
      lineVertices.push([e.args[0] as number, e.args[1] as number]);
    }
  }
  assert.equal(lineVertices.length, 4);
  const lineArea = shoelaceSignedAreaYDown(lineVertices);
  assert.ok(lineArea > 0, `PATH_LINE Y-down signed area must be > 0 (CW), got ${lineArea}`);

  // Filled PATH_ROUNDED_RECT outer trace also winds CW (positive Y-down signed area).
  const thirdBegin = ctx.log.map((e, i) => (e.op === "beginPath" ? i : -1)).filter((i) => i >= 0)[2];
  const thirdClose = ctx.log.findIndex((e, idx) => idx > thirdBegin && e.op === "closePath");
  const rrectVerts: Array<[number, number]> = [];
  for (let i = thirdBegin + 1; i < thirdClose; i++) {
    const e = ctx.log[i];
    if (e.op === "moveTo" || e.op === "lineTo") {
      rrectVerts.push([e.args[0] as number, e.args[1] as number]);
    } else if (e.op === "arcTo") {
      rrectVerts.push([e.args[2] as number, e.args[3] as number]);
    }
  }
  assert.ok(shoelaceSignedAreaYDown(rrectVerts) > 0, "filled PATH_ROUNDED_RECT must also wind CW in Y-down");
});

test("paintFrame resets Canvas 2D state at frame start and OP_POLYLINE does not leak lineJoin/lineCap into OP_STROKE_RECT", () => {
  const frame = buildFrame({
    ops: [
      { kind: OP_FILL_RECT, paintKind: PAINT_SOLID, paintData: packRgba(10, 20, 30, 255), floats: [0, 0, 10, 10] },
      {
        kind: OP_POLYLINE,
        paintKind: PAINT_SOLID,
        paintData: packRgba(255, 0, 0, 255),
        a0: 0,
        a1: 2,
        a2: CAP_ROUND,
        a3: JOIN_ROUND,
        floats: [3],
      },
      {
        kind: OP_STROKE_RECT,
        paintKind: PAINT_SOLID,
        paintData: packRgba(0, 255, 0, 255),
        floats: [5, 5, 20, 20, 0, 0, 0, 0, 2],
      },
    ],
    pointsXy: [0, 0, 10, 10],
  });

  const ctx = new RecordingContext();
  ctx.globalAlpha = 0.25;
  ctx.lineCap = "round";
  ctx.lineJoin = "bevel";
  ctx.miterLimit = 2;

  paintFrame(ctx, frame, { font_upem: () => 0, glyph_outline: () => undefined }, new PainterResources<FakeImage>(), {
    dpr: 1,
    cssWidth: 100,
    cssHeight: 100,
  });

  const fillRect = ctx.log.find((e) => e.op === "fillRect");
  assert.ok(fillRect);
  assert.equal(fillRect.args[9], 1, "globalAlpha must be reset to 1 at frame start");

  const strokeRect = ctx.log.find((e) => e.op === "strokeRect");
  assert.ok(strokeRect);
  assert.equal(strokeRect.args[7], "miter", "OP_STROKE_RECT after OP_POLYLINE must preserve miter join");
  assert.equal(ctx.lineCap, "butt", "OP_POLYLINE must not leak lineCap after frame");
  assert.equal(ctx.lineJoin, "miter", "OP_POLYLINE must not leak lineJoin after frame");
  assert.equal(ctx.miterLimit, 10);
});

test("axesCacheKey canonicalizes reordered/duplicate tags and glyph caches stay bounded at MAX_CACHED_PATHS", () => {
  const wght = 0x77676874;
  const wdth = 0x77647468;
  const k1 = axesCacheKey(new Uint32Array([wght, wdth]), new Float32Array([700, 100]));
  const k2 = axesCacheKey(new Uint32Array([wdth, wght, wdth]), new Float32Array([75, 700, 100]));
  assert.equal(k1, k2, "reordered/duplicate axis tags with last-writer-wins must share canonical key");

  // Verify through paintFrame OP_TEXT that reordered/duplicate tags hit the same cache entry.
  const resources = new PainterResources<FakeImage>();
  let variedCalls = 0;
  const glyphs: GlyphSource = {
    font_upem: () => 1000,
    glyph_outline: (_fid, gid) => `M0,0 L${gid},10 Z`,
    glyph_outline_varied: (_fid, gid) => {
      variedCalls += 1;
      return `M0,0 L${gid},10 Z`;
    },
  };
  const ctx = new RecordingContext();
  paintFrame(
    ctx,
    buildFrame({
      ops: [
        { kind: OP_TEXT, paintKind: PAINT_SOLID, paintData: packRgba(255, 255, 255, 255), a0: 0, a1: 1, a2: 1, a3: 0, a4: 2, floats: [0, 0, 16] },
        { kind: OP_TEXT, paintKind: PAINT_SOLID, paintData: packRgba(255, 255, 255, 255), a0: 0, a1: 1, a2: 1, a3: 2, a4: 3, floats: [0, 20, 16] },
      ],
      glyphIds: [65],
      glyphXy: [0, 0],
      axisTags: [wght, wdth, wdth, wght, wdth],
      axisValues: [700, 100, 75, 700, 100],
    }),
    glyphs,
    resources,
    { dpr: 1, cssWidth: 100, cssHeight: 100, createPath2D: (d) => new FakePath2D(d) },
  );
  assert.equal(variedCalls, 1, "canonicalized variedPaths must hit on reordered/duplicate axis tags");

  // Drive > MAX_CACHED_PATHS distinct glyphs through both paths and variedPaths.
  const total = MAX_CACHED_PATHS + 200;
  const manyGlyphIds = Array.from({ length: total }, (_, i) => i + 1);
  const manyGlyphXy = new Array<number>(total * 2).fill(0);
  paintFrame(
    new RecordingContext(),
    buildFrame({
      ops: [
        { kind: OP_TEXT, paintKind: PAINT_SOLID, paintData: packRgba(255, 255, 255, 255), a0: 0, a1: total, a2: 1, a3: 0, a4: 0, floats: [0, 0, 16] },
        { kind: OP_TEXT, paintKind: PAINT_SOLID, paintData: packRgba(255, 255, 255, 255), a0: 0, a1: total, a2: 1, a3: 0, a4: 1, floats: [0, 0, 16] },
      ],
      glyphIds: manyGlyphIds,
      glyphXy: manyGlyphXy,
      axisTags: [wght],
      axisValues: [600],
    }),
    glyphs,
    resources,
    { dpr: 1, cssWidth: 100, cssHeight: 100, createPath2D: (d) => new FakePath2D(d) },
  );

  const fontEntry = resources.glyphCache.get(1)!;
  assert.equal(fontEntry.paths.size, MAX_CACHED_PATHS);
  assert.equal(fontEntry.variedPaths.size, MAX_CACHED_PATHS);
});

test("axesCacheKey rounds half away from zero and skips out-of-i32-range values before last-writer-wins", () => {
  const wght = 0x77676874;
  const wdth = 0x77647468;

  const negHalf = axesCacheKey(new Uint32Array([wght]), new Float32Array([-0.03125]));
  const zero = axesCacheKey(new Uint32Array([wght]), new Float32Array([0.0]));
  assert.equal(negHalf, `${wght}=-1`);
  assert.equal(zero, `${wght}=0`);
  assert.notEqual(negHalf, zero, "-0.03125 must round half away from zero to -1, not collide with 0.0");

  const negTenHalf = axesCacheKey(new Uint32Array([wght]), new Float32Array([-10.03125]));
  const negTen = axesCacheKey(new Uint32Array([wght]), new Float32Array([-10.0]));
  assert.equal(negTenHalf, `${wght}=-161`);
  assert.equal(negTen, `${wght}=-160`);
  assert.notEqual(negTenHalf, negTen, "-10.03125 must round half away from zero to -161, not collide with -10.0");

  const preserved = axesCacheKey(
    new Uint32Array([wght, wght, wdth]),
    new Float32Array([400, 1e20, -1e20]),
  );
  assert.equal(preserved, `${wght}=6400`, "out-of-i32-range axis values must be skipped before last-writer-wins deduplication");
});

test("two-OP_PATH blue fill + red stroke paints distinct fills and PAINT_NONE hasStroke never invents white", () => {
  const frame = buildFrame({
    ops: [
      { kind: OP_PATH, paintKind: PAINT_SOLID, paintData: packRgba(0, 0, 255, 255), a0: 0, a1: 1 },
      { kind: OP_PATH, paintKind: PAINT_SOLID, paintData: packRgba(255, 0, 0, 255), a0: 1, a1: 1 },
      { kind: OP_PATH, paintKind: PAINT_NONE, paintData: 0, a0: 0, a1: 1, a2: 1, floats: [0, 0, 4, 4] },
    ],
    paths: [
      { kind: PATH_RECT, flags: 0, floats: [10, 10, 40, 20] },
      { kind: PATH_LINE, flags: CAP_BUTT, floats: [10, 10, 50, 10, 2, 0] },
    ],
  });
  const ctx = new RecordingContext();
  paintFrame(ctx, frame, { font_upem: () => 0, glyph_outline: () => undefined }, new PainterResources<FakeImage>(), {
    dpr: 1,
    cssWidth: 100,
    cssHeight: 100,
  });

  const fills = ctx.log.filter((e) => e.op === "fill").map((e) => e.args[0]);
  assert.deepEqual(fills, ["rgb(0, 0, 255)", "rgb(255, 0, 0)"]);
  assert.equal(ctx.log.filter((e) => e.op === "stroke").length, 0);
});

test("paintFrame glyph bitmap cache hits, distinguishes 16.0 vs 16.1, bypasses under transform, latches null 2d, and evicts LRU", () => {
  const prevOffscreen = (globalThis as unknown as { OffscreenCanvas?: unknown }).OffscreenCanvas;
  let offscreenConstructs = 0;
  let returnNullContext = false;
  const createdCanvases: FakeOffscreenCanvas[] = [];

  class FakeOffscreenCanvas {
    readonly fills: number[] = [];
    width: number;
    height: number;
    constructor(width: number, height: number) {
      this.width = width;
      this.height = height;
      offscreenConstructs += 1;
      createdCanvases.push(this);
    }
    getContext(kind: string) {
      if (kind !== "2d" || returnNullContext) return null;
      return {
        fillStyle: "",
        setTransform: () => {},
        fill: () => {
          this.fills.push(1);
        },
      };
    }
  }

  try {
    const glyphs: GlyphSource = {
      font_upem: () => 1000,
      glyph_outline: (_fontId, glyphId) => `M0,0 L${100 + (glyphId % 50)},0 L${100 + (glyphId % 50)},700 L0,700 Z`,
    };
    const resources = new PainterResources<FakeImage>();

    // 1. Exact drawImage coordinates/dimensions + hit on repeated glyph.
    (globalThis as unknown as { OffscreenCanvas: unknown }).OffscreenCanvas = FakeOffscreenCanvas;
    const ctx1 = new RecordingContext();
    const drawnImages: Array<[unknown, number, number, number, number]> = [];
    ctx1.drawImage = (img, dx, dy, dw, dh) => {
      drawnImages.push([img, dx, dy, dw, dh]);
    };

    const twoSameGlyphs = buildFrame({
      ops: [
        { kind: OP_TEXT, paintKind: PAINT_SOLID, paintData: packRgba(255, 255, 255, 255), a0: 0, a1: 2, a2: 1, a3: 0, a4: 0, floats: [10, 20, 16] },
      ],
      glyphIds: [65, 65],
      glyphXy: [0, 0, 12, 0],
    });
    paintFrame(ctx1, twoSameGlyphs, glyphs, resources, {
      dpr: 2,
      cssWidth: 200,
      cssHeight: 100,
      createPath2D: (d) => new FakePath2D(d),
    });

    assert.equal(offscreenConstructs, 1, "second occurrence of glyph 65 must hit bitmap cache");
    assert.equal(resources.glyphBitmapCache.size, 1);
    assert.equal(drawnImages.length, 2, "both glyphs must blit via ctx.drawImage");
    assert.equal(ctx1.log.filter((e) => e.op === "fill").length, 0, "cached glyphs must not call main ctx.fill");

    // Glyph 65 bbox: [0, 0]..[115, 700] at fontSize=16, upem=1000, dpr=2 -> scale*dpr = 0.032
    // devLeft = floor(0)-1 = -1, devTop = floor(-22.4)-1 = -24, devRight = ceil(3.68)+1 = 5, devBottom = ceil(0)+1 = 1
    // bmpW = 6, bmpH = 25; offsetX = -0.5, offsetY = -12, logicalW = 3, logicalH = 12.5
    assert.deepEqual(drawnImages[0].slice(1), [10 - 0.5, 20 - 12, 3, 12.5]);
    assert.deepEqual(drawnImages[1].slice(1), [22 - 0.5, 20 - 12, 3, 12.5]);

    // 2. fontSize 16.0 vs 16.1 must NOT collide in glyphBitmapCache.
    const font161 = buildFrame({
      ops: [
        { kind: OP_TEXT, paintKind: PAINT_SOLID, paintData: packRgba(255, 255, 255, 255), a0: 0, a1: 1, a2: 1, a3: 0, a4: 0, floats: [10, 20, 16.1] },
      ],
      glyphIds: [65],
      glyphXy: [0, 0],
    });
    paintFrame(ctx1, font161, glyphs, resources, {
      dpr: 2,
      cssWidth: 200,
      cssHeight: 100,
      createPath2D: (d) => new FakePath2D(d),
    });
    assert.equal(offscreenConstructs, 2, "16.1 must not collide with 16.0");
    assert.equal(resources.glyphBitmapCache.size, 2);

    // 3. Active OP_TRANSFORM_PUSH bypasses bitmap cache (uses ctx.fill), OP_TRANSFORM_POP restores it.
    const ctxTx = new RecordingContext();
    let txDrawn = 0;
    ctxTx.drawImage = () => {
      txDrawn += 1;
    };
    paintFrame(
      ctxTx,
      buildFrame({
        ops: [
          { kind: OP_TRANSFORM_PUSH, floats: [2, 0, 0, 2, 5, 5] },
          { kind: OP_TEXT, paintKind: PAINT_SOLID, paintData: packRgba(255, 255, 255, 255), a0: 0, a1: 1, a2: 1, a3: 0, a4: 0, floats: [10, 20, 16] },
          { kind: OP_TRANSFORM_POP },
          { kind: OP_TEXT, paintKind: PAINT_SOLID, paintData: packRgba(255, 255, 255, 255), a0: 0, a1: 1, a2: 1, a3: 0, a4: 0, floats: [10, 20, 16] },
        ],
        glyphIds: [65],
        glyphXy: [0, 0],
      }),
      glyphs,
      resources,
      { dpr: 2, cssWidth: 200, cssHeight: 100, createPath2D: (d) => new FakePath2D(d) },
    );
    assert.equal(ctxTx.log.filter((e) => e.op === "fill").length, 1, "OP_TEXT under OP_TRANSFORM_PUSH must fall back to vector ctx.fill");
    assert.equal(txDrawn, 1, "OP_TEXT after OP_TRANSFORM_POP must resume cached drawImage");

    // 4. Null OffscreenCanvas 2d context latches offscreen2dSupported = false after first attempt.
    const resNull = new PainterResources<FakeImage>();
    offscreenConstructs = 0;
    returnNullContext = true;
    const ctxNull = new RecordingContext();
    paintFrame(ctxNull, twoSameGlyphs, glyphs, resNull, {
      dpr: 2,
      cssWidth: 200,
      cssHeight: 100,
      createPath2D: (d) => new FakePath2D(d),
    });
    assert.equal(offscreenConstructs, 1, "null getContext('2d') must latch offscreen2dSupported = false");
    assert.equal(resNull.offscreen2dSupported, false);
    assert.equal(ctxNull.log.filter((e) => e.op === "fill").length, 2);
    const nullCanvas = createdCanvases.find((c) => c.fills.length === 0);
    assert.ok(nullCanvas, "expected failed OffscreenCanvas instance");
    assert.equal(nullCanvas.width, 0, "null getContext('2d') must shrink OffscreenCanvas width to 0");
    assert.equal(nullCanvas.height, 0, "null getContext('2d') must shrink OffscreenCanvas height to 0");

    // 5. Absent OffscreenCanvas falls back seamlessly to ctx.fill(path).
    (globalThis as unknown as { OffscreenCanvas?: unknown }).OffscreenCanvas = undefined;
    const ctxAbsent = new RecordingContext();
    paintFrame(ctxAbsent, twoSameGlyphs, glyphs, new PainterResources<FakeImage>(), {
      dpr: 2,
      cssWidth: 200,
      cssHeight: 100,
      createPath2D: (d) => new FakePath2D(d),
    });
    assert.equal(ctxAbsent.log.filter((e) => e.op === "fill").length, 2);

    // 6. Painting > MAX_CACHED_GLYPH_BITMAPS unique glyphs caps cache at MAX_CACHED_GLYPH_BITMAPS.
    returnNullContext = false;
    (globalThis as unknown as { OffscreenCanvas: unknown }).OffscreenCanvas = FakeOffscreenCanvas;
    const total = MAX_CACHED_GLYPH_BITMAPS + 64;
    const manyIds = new Array<number>(total);
    const manyXy = new Array<number>(total * 2);
    for (let i = 0; i < total; i++) {
      manyIds[i] = 100 + i;
      manyXy[i * 2] = i;
      manyXy[i * 2 + 1] = 0;
    }
    const ctx2 = new RecordingContext();
    ctx2.drawImage = () => {};
    paintFrame(
      ctx2,
      buildFrame({
        ops: [
          { kind: OP_TEXT, paintKind: PAINT_SOLID, paintData: packRgba(255, 255, 255, 255), a0: 0, a1: total, a2: 1, a3: 0, a4: 0, floats: [0, 0, 16] },
        ],
        glyphIds: manyIds,
        glyphXy: manyXy,
      }),
      glyphs,
      resources,
      { dpr: 2, cssWidth: 200, cssHeight: 100, createPath2D: (d) => new FakePath2D(d) },
    );
    assert.equal(resources.glyphBitmapCache.size, MAX_CACHED_GLYPH_BITMAPS);

    const cachedCanvases = createdCanvases.filter((c) => c.fills.length > 0);
    const activeSet = new Set(Array.from(resources.glyphBitmapCache.values(), (entry) => entry.canvas));
    assert.equal(activeSet.size, MAX_CACHED_GLYPH_BITMAPS);
    const evictedCanvases = cachedCanvases.filter((c) => !activeSet.has(c));
    assert.equal(evictedCanvases.length, 66, "2 earlier + 64 overflow entries must be evicted from LRU");
    for (const c of evictedCanvases) {
      assert.equal(c.width, 0, "evicted OffscreenCanvas must shrink width to 0");
      assert.equal(c.height, 0, "evicted OffscreenCanvas must shrink height to 0");
    }
    for (const entry of resources.glyphBitmapCache.values()) {
      assert.ok(entry.canvas.width > 0 && entry.canvas.height > 0, "live cached entries stay sized");
    }

    resources.clear();
    assert.equal(resources.glyphBitmapCache.size, 0);
    for (const c of cachedCanvases) {
      assert.equal(c.width, 0, "clear() must shrink all cached OffscreenCanvas widths to 0");
      assert.equal(c.height, 0, "clear() must shrink all cached OffscreenCanvas heights to 0");
    }

    // 7. clear() tolerates entries with missing canvas or a shared/reused canvas.
    const sharedCanvas = new FakeOffscreenCanvas(16, 16);
    resources.glyphBitmapCache.set("missing", {
      canvas: undefined as unknown as FakeOffscreenCanvas,
      offsetX: 0,
      offsetY: 0,
      logicalW: 1,
      logicalH: 1,
    });
    resources.glyphBitmapCache.set("reused-a", {
      canvas: sharedCanvas,
      offsetX: 0,
      offsetY: 0,
      logicalW: 8,
      logicalH: 8,
    });
    resources.glyphBitmapCache.set("reused-b", {
      canvas: sharedCanvas,
      offsetX: 0,
      offsetY: 0,
      logicalW: 8,
      logicalH: 8,
    });
    resources.clear();
    assert.equal(resources.glyphBitmapCache.size, 0);
    assert.equal(sharedCanvas.width, 0);
    assert.equal(sharedCanvas.height, 0);
  } finally {
    (globalThis as unknown as { OffscreenCanvas?: unknown }).OffscreenCanvas = prevOffscreen;
  }
});

test("OP_IMAGE hardening: allowlist, crossOrigin, placeholders, onImageError, clearImageCache, and LRU 512", () => {
  // 1. Allowlist checks
  assert.equal(isAllowedImageUri("https://cdn.example.com/a.png"), true);
  assert.equal(isAllowedImageUri("http://localhost:8080/a.png"), true);
  assert.equal(isAllowedImageUri("blob:https://example.com/123"), true);
  assert.equal(isAllowedImageUri("asset://ygg.dash/logo.png"), true);
  assert.equal(isAllowedImageUri("/assets/icon.png"), true);
  assert.equal(isAllowedImageUri("data:image/png;base64,AAAA"), true);
  assert.equal(isAllowedImageUri("DATA:IMAGE/WEBP;base64,AAAA"), true);
  assert.equal(isAllowedImageUri("data:image/jpeg;base64,AAAA"), true);
  assert.equal(isAllowedImageUri("data:image/avif;base64,AAAA"), true);
  assert.equal(isAllowedImageUri("data:image/gif;base64,AAAA"), true);
  assert.equal(isAllowedImageUri("data:image/bmp;base64,AAAA"), true);

  assert.equal(isAllowedImageUri(""), false);
  assert.equal(isAllowedImageUri("javascript:alert(1)"), false);
  assert.equal(isAllowedImageUri("file:///etc/passwd"), false);
  assert.equal(isAllowedImageUri("//evil.com/x.png"), false);
  assert.equal(isAllowedImageUri("/\\evil.com/x.png"), false);
  assert.equal(isAllowedImageUri("/\\/evil.com/x.png"), false);
  assert.equal(isAllowedImageUri("data:image/svg+xml,<svg/>"), false);
  assert.equal(isAllowedImageUri("data:image/svg+xml;base64,PHN2Zz4="), false);
  assert.equal(isAllowedImageUri("data:image/png+xml;base64,AAAA"), false);
  assert.equal(isAllowedImageUri("https://example.com/a\n.png"), false);

  const enc = new TextEncoder();
  const makeImgFrame = (uri: string): WebFrameLike => {
    const uriBytes = enc.encode(uri);
    return buildFrame({
      ops: [{ kind: OP_IMAGE, a0: 0, a1: uriBytes.length, a2: 0, a3: 0, floats: [10, 20, 40, 30] }],
      bytes: uriBytes,
    });
  };

  // 2. Blocked scheme: never creates Image / sets img.src, notifies once, draws error box
  const resBlocked = new PainterResources<FakeImage>();
  const createdBlocked: FakeImage[] = [];
  const errors: Array<[string, string]> = [];
  const ctxBlocked = new RecordingContext();
  const badUri = "data:image/svg+xml,<svg/>";
  paintFrame(ctxBlocked, makeImgFrame(badUri), { font_upem: () => 1000, glyph_outline: () => undefined }, resBlocked, {
    dpr: 1,
    cssWidth: 200,
    cssHeight: 200,
    createImage: () => {
      const img = new FakeImage();
      createdBlocked.push(img);
      return img;
    },
    onImageError: (u, r) => errors.push([u, r]),
  });
  paintFrame(ctxBlocked, makeImgFrame(badUri), { font_upem: () => 1000, glyph_outline: () => undefined }, resBlocked, {
    dpr: 1,
    cssWidth: 200,
    cssHeight: 200,
    createImage: () => {
      const img = new FakeImage();
      createdBlocked.push(img);
      return img;
    },
    onImageError: (u, r) => errors.push([u, r]),
  });
  assert.equal(createdBlocked.length, 0, "blocked URI must never construct Image or touch src");
  assert.deepEqual(errors, [[badUri, "blocked_scheme"]], "onImageError must fire once per blocked entry");
  assert.ok(ctxBlocked.log.some((e) => e.op === "fillRect" && e.args[0] === "#6e6e8040"));
  assert.ok(ctxBlocked.log.some((e) => e.op === "strokeRect" && e.args[0] === "#e5484dff" && e.args[1] === 1));

  // 3. Allowed URI: sets crossOrigin before src, draws loading placeholder, handles onerror + clearImageCache retry
  const resValid = new PainterResources<FakeImage>();
  const validImgs: FakeImage[] = [];
  const loadErrors: Array<[string, string]> = [];
  let assetLoadCalls = 0;
  const goodUri = "https://cdn.example.com/hero.png";
  const glyphs: GlyphSource = { font_upem: () => 1000, glyph_outline: () => undefined };
  const ctxLoad = new RecordingContext();
  paintFrame(ctxLoad, makeImgFrame(goodUri), glyphs, resValid, {
    dpr: 1,
    cssWidth: 200,
    cssHeight: 200,
    imageCrossOrigin: "anonymous",
    onImageError: (u, r) => loadErrors.push([u, r]),
    onAssetLoad: () => {
      assetLoadCalls += 1;
    },
    createImage: () => {
      const img = new FakeImage();
      validImgs.push(img);
      return img;
    },
  });
  assert.equal(validImgs.length, 1);
  assert.equal(validImgs[0].crossOrigin, "anonymous");
  assert.equal(validImgs[0].src, goodUri);
  assert.ok(ctxLoad.log.some((e) => e.op === "fillRect" && e.args[0] === "#6e6e8040"));

  validImgs[0].onerror?.("fail");
  assert.deepEqual(loadErrors, [[goodUri, "load_error"]]);
  assert.equal(assetLoadCalls, 1);

  const ctxErr = new RecordingContext();
  paintFrame(ctxErr, makeImgFrame(goodUri), glyphs, resValid, {
    dpr: 1,
    cssWidth: 200,
    cssHeight: 200,
    onImageError: (u, r) => loadErrors.push([u, r]),
    createImage: () => new FakeImage(),
  });
  assert.equal(loadErrors.length, 1, "load_error must not re-fire before clearImageCache");
  assert.ok(ctxErr.log.some((e) => e.op === "strokeRect" && e.args[0] === "#e5484dff"));

  resValid.clearImageCache(goodUri);
  paintFrame(new RecordingContext(), makeImgFrame(goodUri), glyphs, resValid, {
    dpr: 1,
    cssWidth: 200,
    cssHeight: 200,
    createImage: () => {
      const img = new FakeImage();
      validImgs.push(img);
      return img;
    },
  });
  assert.equal(validImgs.length, 2, "clearImageCache(uri) must retry with fresh Image");

  // 4. Bounded LRU cap MAX_CACHED_IMAGES = 512
  const resLru = new PainterResources<FakeImage>();
  for (let i = 0; i < MAX_CACHED_IMAGES + 10; i++) {
    paintFrame(new RecordingContext(), makeImgFrame(`https://cdn.example.com/${i}.png`), glyphs, resLru, {
      dpr: 1,
      cssWidth: 200,
      cssHeight: 200,
      createImage: () => new FakeImage(),
    });
  }
  assert.equal(resLru.imageCache.size, MAX_CACHED_IMAGES);
});

test("paintFrame skips unreferenced side-table getters when ops_len is 0 or op kinds absent", () => {
  const glyphs: GlyphSource = { font_upem: () => 1000, glyph_outline: () => undefined };
  const resources = new PainterResources<FakeImage>();

  const throwIfCalled = (): never => {
    throw new Error("unreferenced getter must not be called");
  };
  const zeroOpsFrame: WebFrameLike = {
    version: () => RENDER_IR_VERSION,
    ops_len: () => 0,
    op_kinds: throwIfCalled,
    op_data: throwIfCalled,
    op_floats: throwIfCalled,
    glyph_ids: throwIfCalled,
    glyph_xy: throwIfCalled,
    points_xy: throwIfCalled,
    path_kinds: throwIfCalled,
    path_flags: throwIfCalled,
    path_floats: throwIfCalled,
    gradient_kinds: throwIfCalled,
    gradient_floats: throwIfCalled,
    gradient_spans: throwIfCalled,
    stop_offsets: throwIfCalled,
    stop_colors: throwIfCalled,
    shadow_floats: throwIfCalled,
    shadow_colors: throwIfCalled,
    axis_tags: throwIfCalled,
    axis_values: throwIfCalled,
    bytes: throwIfCalled,
    outbound_spans: throwIfCalled,
    effect_kinds: throwIfCalled,
    effect_spans: throwIfCalled,
    diag_codes: throwIfCalled,
    diag_spans: throwIfCalled,
    has_next_wake: () => false,
    next_wake_ms: () => 0,
    has_clipboard: () => false,
    clipboard_text: () => "",
    wants_pointer: () => false,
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
  paintFrame(new RecordingContext(), zeroOpsFrame, glyphs, resources, {
    dpr: 1,
    cssWidth: 100,
    cssHeight: 100,
  });

  // Solid FillRect only -> skips glyph, points, path, gradient, stop, shadow, axis, bytes getters.
  const solidRectOnly: WebFrameLike = {
    ...zeroOpsFrame,
    ops_len: () => 1,
    op_kinds: () => new Uint32Array([OP_FILL_RECT]),
    op_data: () => new Uint32Array([PAINT_SOLID, packRgba(10, 20, 30, 255), NO_INDEX, 0, 0, 0, 0, 0]),
    op_floats: () => new Float32Array([0, 0, 20, 20, 0, 0, 0, 0, 0]),
  };
  const ctx = new RecordingContext();
  paintFrame(ctx, solidRectOnly, glyphs, resources, { dpr: 1, cssWidth: 100, cssHeight: 100 });
  assert.equal(ctx.log.filter((e) => e.op === "fillRect").length, 1);
});

test("H8e: COLR replay, bitmap emoji straight RGBA & shadow skip, and synth bold/italic parity", () => {
  const resources = new PainterResources<FakeImage>();

  // 1. Version 2 rejected by v3 painter
  const oldFrame = buildFrame({ ops: [], version: 2 });
  assert.throws(
    () => paintFrame(new RecordingContext(), oldFrame, { font_upem: () => 1000, glyph_outline: () => "" }, resources, { dpr: 1, cssWidth: 100, cssHeight: 100 }),
    /unsupported RenderIr version 2, expected 3/,
  );

  // 2. COLR -> Bitmap -> Outline priority + default palette 0 + axis forwarding + bitmap shadow skip
  let colrFreed = false;
  let bmpFreed = false;
  let seenPalette = -1;
  let seenTags: number[] = [];
  let seenVals: number[] = [];
  const colrGlyph: WebColorGlyphLike = {
    upem: () => 1000,
    cmd_kinds: () => new Uint32Array([COLR_CMD_PUSH_CLIP_BOX, COLR_CMD_PUSH_TRANSFORM, COLR_CMD_FILL_GLYPH, COLR_CMD_POP_TRANSFORM, COLR_CMD_FILL, COLR_CMD_POP_CLIP]),
    cmd_u32: () => new Uint32Array([0, 9, 0, 0, 1]),
    cmd_floats: () => new Float32Array([0, 0, 500, 500, 1, 0, 0, 1, 10, 20]),
    brush_kinds: () => new Uint32Array([COLR_BRUSH_SWEEP, COLR_BRUSH_SOLID]),
    brush_data: () => new Uint32Array([0, 0, 2, 0, packRgba(10, 20, 30, 255), 0, 0, 0]),
    brush_floats: () => new Float32Array([250, 250, 0, 180, 0, 0, 0, 0, 0, 0, 0, 0]),
    stop_offsets: () => new Float32Array([0, 1]),
    stop_colors: () => new Uint32Array([packRgba(255, 0, 0, 255), packRgba(0, 0, 255, 255)]),
    strings: () => new TextEncoder().encode("M0,0L10,10Z"),
    free: () => { colrFreed = true; },
  };
  const bmpGlyph: WebBitmapGlyphLike = {
    width: () => 2,
    height: () => 2,
    rgba: () => new Uint8Array([0, 0, 128, 128, 255, 0, 0, 255, 0, 255, 0, 255, 255, 255, 255, 255]),
    bearing_x: () => 0,
    bearing_y: () => 0,
    inner_bearing_x: () => 2,
    inner_bearing_y: () => -4,
    ppem_x: () => 32,
    ppem_y: () => 32,
    upem: () => 1000,
    origin_bottom_left: () => true,
    free: () => { bmpFreed = true; },
  };

  interface MockOffCtx {
    fillStyle: string;
    strokeStyle?: string;
    lineJoin?: CanvasLineJoin;
    lineWidth?: number;
    transforms: number[][];
    fills: unknown[];
    strokes: Array<{ path: unknown; strokeStyle: unknown; lineJoin: unknown; lineWidth: unknown }>;
    putImages: Array<{ data: Uint8ClampedArray; w: number; h: number }>;
    setTransform(a: number, b: number, c: number, d: number, e: number, f: number): void;
    fill(path?: Path2DLike): void;
    stroke(path?: Path2DLike): void;
    createImageData(w: number, h: number): ImageData;
    putImageData(img: ImageData, dx: number, dy: number): void;
  }
  const offContexts: MockOffCtx[] = [];
  const prevOffscreen = (globalThis as unknown as { OffscreenCanvas?: unknown }).OffscreenCanvas;
  class MockOffscreenCanvas {
    width: number;
    height: number;
    ctx: MockOffCtx;
    constructor(w: number, h: number) {
      this.width = w;
      this.height = h;
      this.ctx = {
        fillStyle: "#000",
        transforms: [],
        fills: [],
        strokes: [],
        putImages: [],
        setTransform: (a, b, c, d, e, f) => this.ctx.transforms.push([a, b, c, d, e, f]),
        fill: (p) => this.ctx.fills.push({ path: p, fillStyle: this.ctx.fillStyle }),
        stroke: (p) => this.ctx.strokes.push({ path: p, strokeStyle: this.ctx.strokeStyle, lineJoin: this.ctx.lineJoin, lineWidth: this.ctx.lineWidth }),
        createImageData: (iw, ih) => ({ width: iw, height: ih, data: new Uint8ClampedArray(iw * ih * 4), colorSpace: "srgb" } as unknown as ImageData),
        putImageData: (img) => this.ctx.putImages.push({ data: img.data, w: img.width, h: img.height }),
      };
      offContexts.push(this.ctx);
    }
    getContext(): MockOffCtx { return this.ctx; }
  }
  (globalThis as unknown as { OffscreenCanvas: unknown }).OffscreenCanvas = MockOffscreenCanvas;

  try {
    const glyphs: GlyphSource = {
      font_upem: () => 1000,
      glyph_outline: (_fid, gid) => (gid === 3 ? "M0,0 L100,0 L100,500 L0,500 Z" : undefined),
      color_glyph: (_fid, gid, pal, _fg, tags, vals) => {
        if (gid !== 1) return undefined;
        seenPalette = pal;
        seenTags = Array.from(tags);
        seenVals = Array.from(vals);
        return colrGlyph;
      },
      bitmap_glyph: (_fid, gid) => (gid === 2 ? bmpGlyph : undefined),
    };

    const frame = buildFrame({
      ops: [
        // Op 0: COLR + Bitmap glyphs with palette=NO_INDEX (defaults to 0) and shadowIdx=0
        { kind: OP_TEXT, paintKind: PAINT_SOLID, paintData: packRgba(20, 40, 60, 255), shadowIdx: 0, a0: 0, a1: 2, a2: 0, a3: 0, a4: 1, floats: [10, 50, 32] },
        // Op 1: Translucent outline glyph with SYNTH_BOLD | SYNTH_ITALIC
        { kind: OP_TEXT, paintKind: PAINT_SOLID, paintData: packRgba(200, 100, 50, 128), a0: 2, a1: 1, a2: 0, a3: 0, a4: 0, floats: [20, 60, 20] },
        // Op 2: Direct-path fallback under OP_TRANSFORM_PUSH with SYNTH_BOLD | SYNTH_ITALIC
        { kind: OP_TRANSFORM_PUSH, paintKind: PAINT_NONE, paintData: 0, a0: 0, a1: 0, a2: 0, a3: 0, a4: 0, floats: [1, 0, 0, 1, 5, 5] },
        { kind: OP_TEXT, paintKind: PAINT_SOLID, paintData: packRgba(10, 20, 30, 255), a0: 2, a1: 1, a2: 0, a3: 0, a4: 0, floats: [30, 70, 20] },
        { kind: OP_TRANSFORM_POP, paintKind: PAINT_NONE, paintData: 0, a0: 0, a1: 0, a2: 0, a3: 0, a4: 0 },
      ],
      glyphIds: [1, 2, 3],
      glyphXy: [0, 0, 32, 0, 0, 0],
      axisTags: [0x77676874],
      axisValues: [650],
      shadows: [{ ox: 2, oy: 3, blur: 4, color: packRgba(0, 0, 0, 180) }],
      textMeta: [NO_INDEX, 0, NO_INDEX, SYNTH_BOLD | SYNTH_ITALIC, NO_INDEX, SYNTH_BOLD | SYNTH_ITALIC],
    });

    const ctx = new RecordingContext();
    const drawnCalls: Array<{ dx: number; dy: number; dw: number; dh: number; alpha: number; shadowBlur: number }> = [];
    ctx.drawImage = (_img, dx, dy, dw, dh) => {
      drawnCalls.push({ dx, dy, dw, dh, alpha: ctx.globalAlpha, shadowBlur: ctx.shadowBlur });
    };
    paintFrame(ctx, frame, glyphs, resources, {
      dpr: 1,
      cssWidth: 200,
      cssHeight: 200,
      createPath2D: (d) => new FakePath2D(d),
    });

    assert.equal(seenPalette, 0, "palette=NO_INDEX must default to palette 0 for COLR");
    assert.deepEqual(seenTags, [0x77676874]);
    assert.deepEqual(seenVals, [650]);
    assert.ok(colrFreed && bmpFreed, "COLR and Bitmap handles must be freed");
    assert.equal(ctx.log.some((e) => e.op === "createConicGradient"), true, "COLR sweep gradient must invoke createConicGradient");

    // Bitmap emoji drawImage must have shadowBlur === 0 and bottom-left originY = 50 - (-4)*1 - 2*1 = 52
    assert.equal(drawnCalls.length, 2, "expected 1 bitmap emoji drawImage + 1 synth outline drawImage");
    assert.equal(drawnCalls[0].shadowBlur, 0, "bitmap emoji must skip drop shadow");
    assert.equal(drawnCalls[0].dy, 52, "sbix origin_bottom_left must place top at y - innerY - h");
    const bmpOff = offContexts.find((c) => c.putImages.length > 0)!;
    assert.deepEqual(bmpOff.putImages[0].data.slice(0, 4), new Uint8ClampedArray([0, 0, 128, 128]));

    // Synth bold+italic offscreen ctx must use opaque alpha=1, round join, 0.035*upem stroke, +0.2125 shear, and alpha blit
    const synthOff = offContexts.find((c) => c.strokes.length > 0)!;
    assert.ok(Math.abs(synthOff.transforms[0][2] - 0.2125 * (20 / 1000)) < 1e-6, "SYNTH_ITALIC offscreen must use +0.2125 shear");
    assert.equal(synthOff.strokes[0].lineJoin, "round");
    assert.equal(synthOff.strokes[0].lineWidth, 35);
    assert.equal(synthOff.strokes[0].strokeStyle, "rgb(200, 100, 50)", "offscreen faux-bold must draw opaque alpha=1");
    assert.ok(Math.abs(drawnCalls[1].alpha - 128 / 255) < 1e-4, "translucent faux-bold must blit with globalAlpha");
    assert.equal(ctx.globalAlpha, 1, "globalAlpha must not leak after translucent faux-bold blit");

    // Direct-path fallback under OP_TRANSFORM_PUSH must also apply +0.2125 shear and round stroke
    const txDirect = ctx.log.filter((e) => e.op === "transform");
    const lastTextTx = txDirect[txDirect.length - 1].args;
    assert.ok(Math.abs((lastTextTx[2] as number) - 0.2125 * (20 / 1000)) < 1e-6, "direct-path SYNTH_ITALIC must use +0.2125 shear");
    const directStrokes = ctx.log.filter((e) => e.op === "stroke");
    assert.equal(directStrokes[0].args[3], "round");
    assert.equal(directStrokes[0].args[1], 35);
  } finally {
    (globalThis as unknown as { OffscreenCanvas?: unknown }).OffscreenCanvas = prevOffscreen;
  }
});

test("H8e Soul regressions: FILL_GLYPH clips before brush_transform, PUSH_LAYER isolates offscreen, nonColrGlyphs bounded, direct translucent SYNTH_BOLD zero double-alpha", () => {
  const resources = new PainterResources<FakeImage>();

  // 1. FILL_GLYPH with hasXform=1 must call ctx.clip(path) BEFORE ctx.transform(brush_transform)
  const fillGlyphXform: WebColorGlyphLike = {
    upem: () => 1000,
    cmd_kinds: () => new Uint32Array([COLR_CMD_FILL_GLYPH]),
    cmd_u32: () => new Uint32Array([0, 14, 1, 0]),
    cmd_floats: () => new Float32Array([2, 0, 0, 2, 15, 25]),
    brush_kinds: () => new Uint32Array([COLR_BRUSH_SOLID]),
    brush_data: () => new Uint32Array([packRgba(255, 100, 0, 255), 0, 0, 0]),
    brush_floats: () => new Float32Array([0, 0, 0, 0, 0, 0]),
    stop_offsets: () => new Float32Array(0),
    stop_colors: () => new Uint32Array(0),
    strings: () => new TextEncoder().encode("M0,0L100,100Z"),
  };
  const ctxClipOrder = new RecordingContext();
  paintFrame(
    ctxClipOrder,
    buildFrame({
      ops: [{ kind: OP_TEXT, paintKind: PAINT_SOLID, paintData: packRgba(255, 255, 255, 255), a0: 0, a1: 1, a2: 0, a3: 0, a4: 0, floats: [0, 20, 20] }],
      glyphIds: [1],
      glyphXy: [0, 0],
      textMeta: [NO_INDEX, 0],
    }),
    {
      font_upem: () => 1000,
      glyph_outline: () => undefined,
      color_glyph: () => fillGlyphXform,
    },
    resources,
    { dpr: 1, cssWidth: 100, cssHeight: 100, createPath2D: (d) => new FakePath2D(d) },
  );
  const clipIdx = ctxClipOrder.log.findIndex((e) => e.op === "clip");
  const brushTxIdx = ctxClipOrder.log.findIndex(
    (e) => e.op === "transform" && e.args[0] === 2 && e.args[4] === 15 && e.args[5] === 25,
  );
  assert.ok(clipIdx >= 0 && brushTxIdx > clipIdx, "COLR_CMD_FILL_GLYPH must clip glyph path BEFORE applying brush_transform");

  // 2. COLR_CMD_PUSH_LAYER with Clear(0)/SrcIn(5)/Dest(2) + unbalanced POP_* isolates offscreen & preserves main ctx
  interface LayerMockCtx {
    fillStyle: string | CanvasGradientLike;
    strokeStyle?: string | CanvasGradientLike;
    lineJoin?: CanvasLineJoin;
    lineWidth?: number;
    globalCompositeOperation: string;
    ops: Array<{ op: string; args: unknown[] }>;
    save(): void;
    restore(): void;
    transform(a: number, b: number, c: number, d: number, e: number, f: number): void;
    setTransform(a: number, b: number, c: number, d: number, e: number, f: number): void;
    clip(p?: Path2DLike): void;
    beginPath(): void;
    rect(x: number, y: number, w: number, h: number): void;
    clearRect(x: number, y: number, w: number, h: number): void;
    fillRect(x: number, y: number, w: number, h: number): void;
    fill(p?: Path2DLike): void;
    stroke(p?: Path2DLike): void;
    drawImage(img: unknown, dx: number, dy: number, dw: number, dh: number): void;
    createLinearGradient(x0: number, y0: number, x1: number, y1: number): CanvasGradientLike;
    createRadialGradient(x0: number, y0: number, r0: number, x1: number, y1: number, r1: number): CanvasGradientLike;
  }
  const layerCanvases: Array<{ canvas: { width: number; height: number }; ctx: LayerMockCtx }> = [];
  const prevOffscreen = (globalThis as unknown as { OffscreenCanvas?: unknown }).OffscreenCanvas;
  class LayerOffscreenCanvas {
    width: number;
    height: number;
    ctx: LayerMockCtx;
    constructor(w: number, h: number) {
      this.width = w;
      this.height = h;
      const ops: Array<{ op: string; args: unknown[] }> = [];
      let depth = 0;
      this.ctx = {
        fillStyle: "#000",
        globalCompositeOperation: "source-over",
        ops,
        save: () => { depth += 1; ops.push({ op: "save", args: [depth] }); },
        restore: () => { depth -= 1; ops.push({ op: "restore", args: [depth] }); },
        transform: (a, b, c, d, e, f) => ops.push({ op: "transform", args: [a, b, c, d, e, f] }),
        setTransform: (a, b, c, d, e, f) => ops.push({ op: "setTransform", args: [a, b, c, d, e, f] }),
        clip: (p) => ops.push({ op: "clip", args: [p ?? null] }),
        beginPath: () => ops.push({ op: "beginPath", args: [] }),
        rect: (x, y, rw, rh) => ops.push({ op: "rect", args: [x, y, rw, rh] }),
        clearRect: (x, y, rw, rh) => ops.push({ op: "clearRect", args: [x, y, rw, rh] }),
        fillRect: (x, y, rw, rh) => ops.push({ op: "fillRect", args: [x, y, rw, rh] }),
        fill: (p) => ops.push({ op: "fill", args: [p ?? null, this.ctx.fillStyle] }),
        stroke: (p) => ops.push({ op: "stroke", args: [p ?? null, this.ctx.strokeStyle] }),
        drawImage: (img, dx, dy, dw, dh) => ops.push({ op: "drawImage", args: [img, dx, dy, dw, dh, this.ctx.globalCompositeOperation] }),
        createLinearGradient: (x0, y0, x1, y1) => new FakeGradient("linear", [x0, y0, x1, y1]),
        createRadialGradient: (x0, y0, r0, x1, y1, r1) => new FakeGradient("radial", [x0, y0, r0, x1, y1, r1]),
      };
      layerCanvases.push({ canvas: this, ctx: this.ctx });
    }
    getContext(): LayerMockCtx { return this.ctx; }
  }
  (globalThis as unknown as { OffscreenCanvas: unknown }).OffscreenCanvas = LayerOffscreenCanvas;

  try {
    const layeredGlyph: WebColorGlyphLike = {
      upem: () => 1000,
      cmd_kinds: () => new Uint32Array([
        COLR_CMD_FILL_GLYPH, // backdrop
        COLR_CMD_PUSH_LAYER, COLR_CMD_FILL_GLYPH, COLR_CMD_POP_LAYER, // SrcIn (5)
        COLR_CMD_PUSH_LAYER, COLR_CMD_FILL_GLYPH, COLR_CMD_POP_LAYER, // Clear (0)
        COLR_CMD_PUSH_LAYER, COLR_CMD_FILL_GLYPH, COLR_CMD_POP_LAYER, // Dest (2) -> skipped on parent!
        COLR_CMD_POP_TRANSFORM, COLR_CMD_POP_CLIP, COLR_CMD_POP_LAYER, // unbalanced pops must be ignored!
      ]),
      cmd_u32: () => new Uint32Array([
        0, 14, 0, 0,
        5, 0, 14, 0, 0, 5,
        0, 0, 14, 0, 0, 0,
        2, 0, 14, 0, 0, 2,
        0,
      ]),
      cmd_floats: () => new Float32Array(0),
      brush_kinds: () => new Uint32Array([COLR_BRUSH_SOLID]),
      brush_data: () => new Uint32Array([packRgba(10, 200, 30, 255), 0, 0, 0]),
      brush_floats: () => new Float32Array([0, 0, 0, 0, 0, 0]),
      stop_offsets: () => new Float32Array(0),
      stop_colors: () => new Uint32Array(0),
      strings: () => new TextEncoder().encode("M0,0L500,500Z"),
    };

    const mainCtx = new RecordingContext();
    (mainCtx as unknown as { globalCompositeOperation: string }).globalCompositeOperation = "source-over";
    const mainDraws: Array<{ alpha: number; op: string }> = [];
    mainCtx.drawImage = () => {
      mainDraws.push({
        alpha: mainCtx.globalAlpha,
        op: (mainCtx as unknown as { globalCompositeOperation: string }).globalCompositeOperation,
      });
    };

    paintFrame(
      mainCtx,
      buildFrame({
        ops: [
          { kind: OP_TEXT, paintKind: PAINT_SOLID, paintData: packRgba(255, 255, 255, 255), a0: 0, a1: 1, a2: 0, a3: 0, a4: 0, floats: [10, 30, 24] },
          // 4. Direct-path translucent SYNTH_BOLD under OP_TRANSFORM_PUSH
          { kind: OP_TRANSFORM_PUSH, paintKind: PAINT_NONE, paintData: 0, a0: 0, a1: 0, a2: 0, a3: 0, a4: 0, floats: [1, 0, 0, 1, 5, 5] },
          { kind: OP_TEXT, paintKind: PAINT_SOLID, paintData: packRgba(200, 50, 50, 128), a0: 1, a1: 1, a2: 0, a3: 0, a4: 0, floats: [10, 30, 20] },
          { kind: OP_TRANSFORM_POP, paintKind: PAINT_NONE, paintData: 0, a0: 0, a1: 0, a2: 0, a3: 0, a4: 0 },
        ],
        glyphIds: [1, 2],
        glyphXy: [0, 0, 0, 0],
        textMeta: [NO_INDEX, 0, NO_INDEX, SYNTH_BOLD],
      }),
      {
        font_upem: () => 1000,
        glyph_outline: (_f, gid) => (gid === 2 ? "M0,0 L100,0 L100,500 L0,500 Z" : undefined),
        color_glyph: (_f, gid) => (gid === 1 ? layeredGlyph : undefined),
      },
      resources,
      { dpr: 1, cssWidth: 200, cssHeight: 200, createPath2D: (d) => new FakePath2D(d) },
    );

    assert.equal((mainCtx as unknown as { globalCompositeOperation: string }).globalCompositeOperation, "source-over");
    // Unbalanced POP_* did NOT pop mainCtx's save stack
    const mainSaves = mainCtx.log.filter((e) => e.op === "save").length;
    const mainRestores = mainCtx.log.filter((e) => e.op === "restore").length;
    assert.equal(mainSaves, mainRestores, "unbalanced COLR pops must not underflow main ctx save/restore");

    // Root offscreen layer received: 1 drawImage (SrcIn), 1 clearRect (Clear), and 0 draws for Dest!
    const rootLayerOps = layerCanvases[0].ctx.ops;
    const layerDraws = rootLayerOps.filter((e) => e.op === "drawImage");
    const layerClears = rootLayerOps.filter((e) => e.op === "clearRect");
    assert.equal(layerDraws.length, 1, "only SrcIn composites via drawImage; Dest must be discarded");
    assert.equal(layerDraws[0].args[5], "source-in");
    assert.equal(layerClears.length, 1, "Clear(0) layer must invoke clearRect on parent layer");
    for (let idx = 1; idx < layerCanvases.length; idx++) {
      const lc = layerCanvases[idx];
      assert.equal(lc.canvas.width, 0, "temporary COLR/synth offscreen canvas must be released (width=0)");
      assert.equal(lc.canvas.height, 0, "temporary COLR/synth offscreen canvas must be released (height=0)");
    }
    assert.equal(resources.colrGlyphCache.size, 1, "root COLR offscreen canvas must be cached in colrGlyphCache");
    resources.clear();
    assert.equal(resources.colrGlyphCache.size, 0);
    assert.equal(layerCanvases[0].canvas.width, 0, "clear() must release cached COLR OffscreenCanvas width=0");
    assert.equal(layerCanvases[0].canvas.height, 0, "clear() must release cached COLR OffscreenCanvas height=0");

    // 4. Direct-path translucent SYNTH_BOLD under OP_TRANSFORM_PUSH drew opaque offscreen + blitted with globalAlpha
    assert.equal(mainDraws.length, 2);
    assert.ok(Math.abs(mainDraws[1].alpha - 128 / 255) < 1e-4, "direct-path translucent SYNTH_BOLD must blit with globalAlpha");
    const synthTempCtx = layerCanvases[layerCanvases.length - 1].ctx;
    assert.equal(synthTempCtx.ops.find((e) => e.op === "stroke")?.args[1], "rgb(200, 50, 50)", "direct translucent SYNTH_BOLD offscreen must draw opaque alpha=1");

    // 3. nonColrGlyphs must stay bounded at MAX_CACHED_PATHS
    const resBounded = new PainterResources<FakeImage>();
    const totalNonColr = MAX_CACHED_PATHS + 64;
    const gIds = Array.from({ length: totalNonColr }, (_, i) => i + 1);
    const gXy = new Array(totalNonColr * 2).fill(0);
    paintFrame(
      new RecordingContext(),
      buildFrame({
        ops: [{ kind: OP_TEXT, paintKind: PAINT_SOLID, paintData: packRgba(0, 0, 0, 255), a0: 0, a1: totalNonColr, a2: 0, a3: 0, a4: 0, floats: [0, 16, 16] }],
        glyphIds: gIds,
        glyphXy: gXy,
        textMeta: [NO_INDEX, 0],
      }),
      {
        font_upem: () => 1000,
        glyph_outline: () => undefined,
        color_glyph: () => undefined,
      },
      resBounded,
      { dpr: 1, cssWidth: 100, cssHeight: 100 },
    );
    assert.equal(resBounded.nonColrGlyphs.size, MAX_CACHED_PATHS);

    // 5. Layered COLR glyph with PUSH_TRANSFORM translating [0,0,400,400] by (600, 0) must expand root offscreen canvas to cover [600..1000]
    const allocatedSizes: Array<{ w: number; h: number }> = [];
    const mainBlits: Array<{ dx: number; dy: number; dw: number; dh: number }> = [];
    class SizingLayerCanvas extends LayerOffscreenCanvas {
      constructor(w: number, h: number) {
        super(w, h);
        allocatedSizes.push({ w, h });
      }
    }
    (globalThis as unknown as { OffscreenCanvas: unknown }).OffscreenCanvas = SizingLayerCanvas;
    const translatedLayerGlyph: WebColorGlyphLike = {
      upem: () => 1000,
      cmd_kinds: () => new Uint32Array([
        COLR_CMD_FILL_GLYPH, // [0..400]
        COLR_CMD_PUSH_LAYER,
        COLR_CMD_PUSH_TRANSFORM, // translate(+600, 0)
        COLR_CMD_FILL_GLYPH, // [600..1000]
        COLR_CMD_POP_TRANSFORM,
        COLR_CMD_POP_LAYER,
      ]),
      cmd_u32: () => new Uint32Array([
        0, 14, 0, 0,
        3,
        0, 14, 0, 0,
        3,
      ]),
      cmd_floats: () => new Float32Array([1, 0, 0, 1, 600, 0]),
      brush_kinds: () => new Uint32Array([COLR_BRUSH_SOLID]),
      brush_data: () => new Uint32Array([packRgba(50, 150, 250, 255), 0, 0, 0]),
      brush_floats: () => new Float32Array([0, 0, 0, 0, 0, 0]),
      stop_offsets: () => new Float32Array(0),
      stop_colors: () => new Uint32Array(0),
      strings: () => new TextEncoder().encode("M0,0L400,400Z"),
    };
    const ctxTxColr = new RecordingContext();
    ctxTxColr.drawImage = (_img, dx, dy, dw, dh) => {
      mainBlits.push({ dx, dy, dw, dh });
    };
    paintFrame(
      ctxTxColr,
      buildFrame({
        ops: [{ kind: OP_TEXT, paintKind: PAINT_SOLID, paintData: packRgba(255, 255, 255, 255), a0: 0, a1: 1, a2: 0, a3: 0, a4: 0, floats: [0, 100, 100] }],
        glyphIds: [1],
        glyphXy: [0, 0],
        textMeta: [NO_INDEX, 0],
      }),
      { font_upem: () => 1000, glyph_outline: () => undefined, color_glyph: () => translatedLayerGlyph },
      new PainterResources<FakeImage>(),
      { dpr: 1, cssWidth: 200, cssHeight: 200, createPath2D: (d) => new FakePath2D(d) },
    );
    assert.equal(mainBlits.length, 1);
    // Font size 100 / upem 1000 => 0.1px/unit: [0..1000] maps to [0..100] px (+4px pad = 104px), NOT [0..40] (44px)!
    assert.ok(allocatedSizes[0].w >= 104, `expected root OffscreenCanvas width >= 104 covering [0..1000], got ${allocatedSizes[0].w}`);
    assert.ok(mainBlits[0].dx + mainBlits[0].dw >= 100, `expected blit right >= 100, got ${mainBlits[0].dx + mainBlits[0].dw}`);
  } finally {
    (globalThis as unknown as { OffscreenCanvas?: unknown }).OffscreenCanvas = prevOffscreen;
  }
});

test("H9b: colrGlyphCache caches COLR glyphs across frames and releases on clear or LRU eviction", () => {
  const prevOffscreen = (globalThis as unknown as { OffscreenCanvas?: unknown }).OffscreenCanvas;
  const createdCanvases: Array<{ width: number; height: number }> = [];
  class ColrCacheOffscreenCanvas {
    width: number;
    height: number;
    ctx: Record<string, unknown>;
    constructor(w: number, h: number) {
      this.width = w;
      this.height = h;
      this.ctx = {
        fillStyle: "#000",
        globalCompositeOperation: "source-over",
        save: () => {},
        restore: () => {},
        transform: () => {},
        setTransform: () => {},
        clip: () => {},
        beginPath: () => {},
        rect: () => {},
        clearRect: () => {},
        fillRect: () => {},
        fill: () => {},
        drawImage: () => {},
        createLinearGradient: () => new FakeGradient("linear", [0, 0, 1, 1]),
        createRadialGradient: () => new FakeGradient("radial", [0, 0, 0, 1, 1, 1]),
      };
      createdCanvases.push(this);
    }
    getContext(): Record<string, unknown> {
      return this.ctx;
    }
  }
  (globalThis as unknown as { OffscreenCanvas: unknown }).OffscreenCanvas = ColrCacheOffscreenCanvas;

  try {
    const resources = new PainterResources<FakeImage>();
    let colorGlyphCalls = 0;
    const colrGlyph: WebColorGlyphLike = {
      upem: () => 1000,
      cmd_kinds: () => new Uint32Array([COLR_CMD_FILL_GLYPH]),
      cmd_u32: () => new Uint32Array([0, 14, 0, 0]),
      cmd_floats: () => new Float32Array(0),
      brush_kinds: () => new Uint32Array([COLR_BRUSH_SOLID]),
      brush_data: () => new Uint32Array([packRgba(255, 128, 0, 255), 0, 0, 0]),
      brush_floats: () => new Float32Array([0, 0, 0, 0, 0, 0]),
      stop_offsets: () => new Float32Array(0),
      stop_colors: () => new Uint32Array(0),
      strings: () => new TextEncoder().encode("M0,0L400,400Z"),
    };
    const glyphs: GlyphSource = {
      font_upem: () => 1000,
      glyph_outline: () => undefined,
      color_glyph: () => {
        colorGlyphCalls += 1;
        return colrGlyph;
      },
    };
    const frame = buildFrame({
      ops: [
        {
          kind: OP_TEXT,
          paintKind: PAINT_SOLID,
          paintData: packRgba(255, 255, 255, 255),
          a0: 0,
          a1: 1,
          a2: 0,
          a3: 0,
          a4: 0,
          floats: [10, 40, 24],
        },
      ],
      glyphIds: [1],
      glyphXy: [0, 0],
      textMeta: [NO_INDEX, 0],
    });

    // 1. Paint 3 identical frames: color_glyph() called ONCE; frames 2 & 3 hit colrGlyphCache.
    const blits: Array<[number, number, number, number]> = [];
    for (let i = 0; i < 3; i++) {
      const ctx = new RecordingContext();
      ctx.drawImage = (_img, dx, dy, dw, dh) => blits.push([dx, dy, dw, dh]);
      paintFrame(ctx, frame, glyphs, resources, {
        dpr: 1,
        cssWidth: 200,
        cssHeight: 200,
        createPath2D: (d) => new FakePath2D(d),
      });
    }
    assert.equal(colorGlyphCalls, 1, "glyphs.color_glyph must be called ONCE across 3 identical frames");
    assert.equal(resources.colrGlyphCache.size, 1);
    assert.equal(blits.length, 3, "all 3 frames must blit the cached COLR OffscreenCanvas");
    assert.deepEqual(blits[0], blits[1]);
    assert.deepEqual(blits[1], blits[2]);

    // 2. resources.clear() releases cached OffscreenCanvas and clears map.
    resources.clear();
    assert.equal(resources.colrGlyphCache.size, 0);
    assert.equal(createdCanvases[0].width, 0);
    assert.equal(createdCanvases[0].height, 0);

    // 3. LRU eviction caps colrGlyphCache at MAX_CACHED_GLYPH_BITMAPS (2048) and releases evicted canvases.
    const total = MAX_CACHED_GLYPH_BITMAPS + 10;
    const gIds = Array.from({ length: total }, (_, i) => i + 1);
    const gXy = new Array(total * 2).fill(0);
    const bigFrame = buildFrame({
      ops: [
        {
          kind: OP_TEXT,
          paintKind: PAINT_SOLID,
          paintData: packRgba(255, 255, 255, 255),
          a0: 0,
          a1: total,
          a2: 0,
          a3: 0,
          a4: 0,
          floats: [10, 40, 24],
        },
      ],
      glyphIds: gIds,
      glyphXy: gXy,
      textMeta: [NO_INDEX, 0],
    });
    const ctxEvict = new RecordingContext();
    ctxEvict.drawImage = () => {};
    paintFrame(ctxEvict, bigFrame, glyphs, resources, {
      dpr: 1,
      cssWidth: 200,
      cssHeight: 200,
      createPath2D: (d) => new FakePath2D(d),
    });
    assert.equal(resources.colrGlyphCache.size, MAX_CACHED_GLYPH_BITMAPS);
    const activeCanvases = new Set<unknown>(Array.from(resources.colrGlyphCache.values(), (e) => e.canvas));
    const allPostClear = createdCanvases.slice(1);
    const evicted = allPostClear.filter((c) => !activeCanvases.has(c));
    assert.equal(evicted.length, 10);
    for (const c of evicted) {
      assert.equal(c.width, 0);
      assert.equal(c.height, 0);
    }
    resources.clear();
  } finally {
    (globalThis as unknown as { OffscreenCanvas?: unknown }).OffscreenCanvas = prevOffscreen;
  }
});

test("H13b: passthrough Tab propagates when !wantsKeyboard, passthrough ignores 3D camera-drag pointermove, and CCW COLR_BRUSH_SWEEP keeps non-collapsed stops", () => {
  // 1. ImeBridge passthrough: true Tab behavior
  let pushedKeys = 0;
  let dirtyCalls = 0;
  let wantsKeyboard = false;
  type EvListener = (ev: unknown) => void;
  class MiniEl {
    tabIndex = 0;
    spellcheck = false;
    value = "";
    selectionStart: number | null = 0;
    selectionEnd: number | null = 0;
    clientWidth = 300;
    clientHeight = 200;
    readonly style: Record<string, string> = {};
    readonly listeners = new Map<string, Set<EvListener>>();
    readonly captureListeners = new Map<string, Set<EvListener>>();
    readonly children: MiniEl[] = [];
    parent: MiniEl | null = null;
    constructor(
      readonly tagName: string,
      readonly ownerDocument: MiniDoc,
    ) {}
    setAttribute(): void {}
    addEventListener(type: string, fn: EvListener, opts?: boolean | { capture?: boolean }): void {
      const cap = typeof opts === "boolean" ? opts : Boolean(opts?.capture);
      const map = cap ? this.captureListeners : this.listeners;
      let set = map.get(type);
      if (!set) {
        set = new Set();
        map.set(type, set);
      }
      set.add(fn);
    }
    removeEventListener(type: string, fn: EvListener, opts?: boolean | { capture?: boolean }): void {
      const cap = typeof opts === "boolean" ? opts : Boolean(opts?.capture);
      const map = cap ? this.captureListeners : this.listeners;
      map.get(type)?.delete(fn);
    }
    dispatch(type: string, ev: Record<string, unknown>, capturePhase = false): void {
      const map = capturePhase ? this.captureListeners : this.listeners;
      for (const fn of [...(map.get(type) ?? [])]) {
        fn({ target: this, ...ev });
      }
    }
    appendChild(c: MiniEl): MiniEl {
      c.parent = this;
      this.children.push(c);
      return c;
    }
    remove(): void {}
    focus(): void {
      this.ownerDocument.activeElement = this;
    }
    blur(): void {
      if (this.ownerDocument.activeElement === this) {
        this.ownerDocument.activeElement = null;
      }
    }
    setSelectionRange(s: number, e: number): void {
      this.selectionStart = s;
      this.selectionEnd = e;
    }
    getBoundingClientRect(): { left: number; top: number } {
      return { left: 0, top: 0 };
    }
    getContext(): RecordingContext {
      return new RecordingContext();
    }
  }
  class MiniWin {
    devicePixelRatio = 1;
    readonly listeners = new Map<string, Set<EvListener>>();
    readonly captureListeners = new Map<string, Set<EvListener>>();
    getComputedStyle(): { position: string } {
      return { position: "relative" };
    }
    requestAnimationFrame(): number {
      return 1;
    }
    cancelAnimationFrame(): void {}
    setTimeout(): number {
      return 1;
    }
    clearTimeout(): void {}
    addEventListener(type: string, fn: EvListener, opts?: boolean | { capture?: boolean }): void {
      const cap = typeof opts === "boolean" ? opts : Boolean(opts?.capture);
      const map = cap ? this.captureListeners : this.listeners;
      let set = map.get(type);
      if (!set) {
        set = new Set();
        map.set(type, set);
      }
      set.add(fn);
    }
    removeEventListener(type: string, fn: EvListener, opts?: boolean | { capture?: boolean }): void {
      const cap = typeof opts === "boolean" ? opts : Boolean(opts?.capture);
      const map = cap ? this.captureListeners : this.listeners;
      map.get(type)?.delete(fn);
    }
  }
  class MiniDoc {
    activeElement: MiniEl | null = null;
    defaultView = new MiniWin();
    createElement(tag: string): MiniEl {
      return new MiniEl(tag.toUpperCase(), this);
    }
  }

  const fakeHostBase: ThingWebLike = {
    font_upem: () => 1000,
    glyph_outline: () => undefined,
    register_font: () => 0,
    set_theme: () => {},
    apply_ws_frame: () => false,
    reset_store: () => {},
    show_surface_key: () => {},
    clear_surface: () => {},
    push_key: () => {
      pushedKeys += 1;
    },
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
    frame: () => buildFrame({ ops: [] }),
  };

  const doc = new MiniDoc();
  const container = doc.createElement("div");
  const fallback = doc.createElement("canvas");
  const ime = new ImeBridge({
    container: container as unknown as HTMLElement,
    focusFallback: fallback as unknown as HTMLElement,
    host: fakeHostBase,
    onDirty: () => {
      dirtyCalls += 1;
    },
    wantsKeyboard: () => wantsKeyboard,
    passthrough: true,
  });

  let tabPrevented = false;
  let tabStopped = false;
  ime.handleKeyDown({
    key: "Tab",
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
    repeat: false,
    isComposing: false,
    keyCode: 9,
    preventDefault: () => {
      tabPrevented = true;
    },
    stopPropagation: () => {
      tabStopped = true;
    },
  } as unknown as KeyboardEvent);
  assert.equal(tabPrevented, false, "passthrough Tab must not preventDefault when !wantsKeyboard");
  assert.equal(tabStopped, false, "passthrough Tab must not stopPropagation when !wantsKeyboard");
  assert.equal(pushedKeys, 0, "passthrough Tab must not push_key when !wantsKeyboard");
  assert.equal(dirtyCalls, 0);

  wantsKeyboard = true;
  ime.handleKeyDown({
    key: "Tab",
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
    repeat: false,
    isComposing: false,
    keyCode: 9,
    preventDefault: () => {
      tabPrevented = true;
    },
    stopPropagation: () => {
      tabStopped = true;
    },
  } as unknown as KeyboardEvent);
  assert.equal(tabPrevented, true, "Tab must preventDefault when wantsKeyboard is true");
  assert.equal(tabStopped, true, "Tab must stopPropagation when wantsKeyboard is true");
  assert.equal(pushedKeys, 1, "Tab must push_key when wantsKeyboard is true");
  ime.dispose();

  // 2. passthrough: true ignores pointer-move hover/cursor updates during 3D camera drag (activePointer === null && buttons !== 0)
  const prevRO = globalThis.ResizeObserver;
  (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = class {
    observe(): void {}
    disconnect(): void {}
  };
  try {
    const doc2 = new MiniDoc();
    const stage = doc2.createElement("div");
    stage.style.cursor = "crosshair";
    const uiContainer = doc2.createElement("div");
    stage.appendChild(uiContainer);

    let moveCount = 0;
    let cursorLeftCount = 0;
    let overSurface = true;
    const host2: ThingWebLike = {
      ...fakeHostBase,
      push_pointer_move: () => {
        moveCount += 1;
      },
      push_cursor_left: () => {
        cursorLeftCount += 1;
      },
      host_hints_at: (): WebHostHintsLike => ({
        wants_pointer: overSurface,
        wants_wheel: false,
        wants_pointer_handler: false,
        over_surface: overSurface,
        wants_keyboard: false,
        cursor_shape: overSurface ? CURSOR_POINTER : CURSOR_DEFAULT,
        dragging: false,
        drag_over_surface: false,
      }),
    };

    const mounted = mountThingWeb({
      container: uiContainer as unknown as HTMLElement,
      host: host2,
      passthrough: true,
      eventTarget: stage as unknown as EventTarget,
    });

    // Hover onto UI panel first -> sets cursor to pointer and wasOverSurface = true.
    stage.dispatch("pointermove", { clientX: 50, clientY: 50, buttons: 0 }, true);
    assert.equal(stage.style.cursor, "pointer");
    assert.equal(moveCount, 1);

    // Now simulate 3D camera orbit drag initiated on 3D viewport (activePointer === null, buttons === 1)
    // crossing over the HUD panel: restores prior cursor, emits push_cursor_left once, and ignores move!
    stage.dispatch("pointermove", { clientX: 60, clientY: 60, buttons: 1 }, true);
    assert.equal(stage.style.cursor, "crosshair", "3D camera drag must restore prior passthrough cursor");
    assert.equal(cursorLeftCount, 1, "transitioning from hovered HUD into 3D drag must call push_cursor_left once");
    assert.equal(moveCount, 1, "3D camera drag must NOT forward push_pointer_move to Thing");

    // Subsequent moves during same 3D drag do not emit duplicate push_cursor_left or change cursor.
    stage.dispatch("pointermove", { clientX: 70, clientY: 70, buttons: 1 }, true);
    assert.equal(stage.style.cursor, "crosshair");
    assert.equal(cursorLeftCount, 1);
    assert.equal(moveCount, 1);

    mounted.dispose();
  } finally {
    (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = prevRO;
  }

  // 3. Counter-clockwise COLR_BRUSH_SWEEP (spanDeg < 0) maps non-collapsed stops in [0, 1].
  const prevOffscreen = (globalThis as unknown as { OffscreenCanvas?: unknown }).OffscreenCanvas;
  const createdGrads: FakeGradient[] = [];
  class SweepOffscreenCanvas {
    width: number;
    height: number;
    ctx: Record<string, unknown>;
    constructor(w: number, h: number) {
      this.width = w;
      this.height = h;
      this.ctx = {
        fillStyle: "#000",
        save: () => {},
        restore: () => {},
        transform: () => {},
        setTransform: () => {},
        clip: () => {},
        beginPath: () => {},
        rect: () => {},
        clearRect: () => {},
        fillRect: () => {},
        fill: () => {},
        drawImage: () => {},
        createLinearGradient: () => new FakeGradient("linear", [0, 0, 1, 1]),
        createRadialGradient: () => new FakeGradient("radial", [0, 0, 0, 1, 1, 1]),
        createConicGradient: (angle: number, cx: number, cy: number) => {
          const g = new FakeGradient("conic", [angle, cx, cy]);
          createdGrads.push(g);
          return g;
        },
      };
    }
    getContext(): Record<string, unknown> {
      return this.ctx;
    }
  }
  (globalThis as unknown as { OffscreenCanvas: unknown }).OffscreenCanvas = SweepOffscreenCanvas;
  try {
    const ccwSweepGlyph: WebColorGlyphLike = {
      upem: () => 1000,
      cmd_kinds: () => new Uint32Array([COLR_CMD_FILL_GLYPH]),
      cmd_u32: () => new Uint32Array([0, 14, 0, 0]),
      cmd_floats: () => new Float32Array(0),
      brush_kinds: () => new Uint32Array([COLR_BRUSH_SWEEP]),
      brush_data: () => new Uint32Array([0, 0, 3, 0]),
      // startDeg = 180, endDeg = 0 => spanDeg = -180 (CCW)
      brush_floats: () => new Float32Array([250, 250, 180, 0, 0, 0]),
      stop_offsets: () => new Float32Array([0, 0.5, 1]),
      stop_colors: () => new Uint32Array([
        packRgba(255, 0, 0, 255),
        packRgba(0, 255, 0, 255),
        packRgba(0, 0, 255, 255),
      ]),
      strings: () => new TextEncoder().encode("M0,0L400,400Z"),
    };
    const ctxSweep = new RecordingContext();
    ctxSweep.drawImage = () => {};
    paintFrame(
      ctxSweep,
      buildFrame({
        ops: [{ kind: OP_TEXT, paintKind: PAINT_SOLID, paintData: packRgba(255, 255, 255, 255), a0: 0, a1: 1, a2: 0, a3: 0, a4: 0, floats: [0, 50, 50] }],
        glyphIds: [1],
        glyphXy: [0, 0],
        textMeta: [NO_INDEX, 0],
      }),
      { font_upem: () => 1000, glyph_outline: () => undefined, color_glyph: () => ccwSweepGlyph },
      new PainterResources<FakeImage>(),
      { dpr: 1, cssWidth: 100, cssHeight: 100, createPath2D: (d) => new FakePath2D(d) },
    );
    assert.equal(createdGrads.length, 1);
    assert.equal(createdGrads[0].args[0], 0, "CCW conic gradient must start at endDeg (0 rad)");
    assert.deepEqual(
      createdGrads[0].stops,
      [
        [0, "rgb(0, 0, 255)"],
        [0.25, "rgb(0, 255, 0)"],
        [0.5, "rgb(255, 0, 0)"],
      ],
      "CCW sweep stops must be added in ascending t order into [0..=0.5] without collapsing to 0",
    );

    // 3b. CCW sweep with hard two-tone color step at offset 0.5 ([0: red, 0.5: red, 0.5: blue, 1: blue])
    //     must add ascending offsets [0, 0.25, 0.25, 0.5] with blue BEFORE red at 0.25.
    createdGrads.length = 0;
    const hardStepSweepGlyph: WebColorGlyphLike = {
      upem: () => 1000,
      cmd_kinds: () => new Uint32Array([COLR_CMD_FILL_GLYPH]),
      cmd_u32: () => new Uint32Array([0, 14, 0, 0]),
      cmd_floats: () => new Float32Array(0),
      brush_kinds: () => new Uint32Array([COLR_BRUSH_SWEEP]),
      brush_data: () => new Uint32Array([0, 0, 4, 0]),
      brush_floats: () => new Float32Array([250, 250, 180, 0, 0, 0]),
      stop_offsets: () => new Float32Array([0, 0.5, 0.5, 1]),
      stop_colors: () => new Uint32Array([
        packRgba(255, 0, 0, 255),
        packRgba(255, 0, 0, 255),
        packRgba(0, 0, 255, 255),
        packRgba(0, 0, 255, 255),
      ]),
      strings: () => new TextEncoder().encode("M0,0L400,400Z"),
    };
    paintFrame(
      ctxSweep,
      buildFrame({
        ops: [{ kind: OP_TEXT, paintKind: PAINT_SOLID, paintData: packRgba(255, 255, 255, 255), a0: 0, a1: 1, a2: 0, a3: 0, a4: 0, floats: [0, 50, 50] }],
        glyphIds: [2],
        glyphXy: [0, 0],
        textMeta: [NO_INDEX, 0],
      }),
      { font_upem: () => 1000, glyph_outline: () => undefined, color_glyph: () => hardStepSweepGlyph },
      new PainterResources<FakeImage>(),
      { dpr: 1, cssWidth: 100, cssHeight: 100, createPath2D: (d) => new FakePath2D(d) },
    );
    assert.equal(createdGrads.length, 1);
    assert.deepEqual(
      createdGrads[0].stops,
      [
        [0, "rgb(0, 0, 255)"],
        [0.25, "rgb(0, 0, 255)"],
        [0.25, "rgb(255, 0, 0)"],
        [0.5, "rgb(255, 0, 0)"],
      ],
      "hard-step CCW sweep must preserve blue before red at t=0.25",
    );
  } finally {
    (globalThis as unknown as { OffscreenCanvas?: unknown }).OffscreenCanvas = prevOffscreen;
  }
});

test("ImeBridge lets Ctrl+Shift+V and Meta+Shift+V pass through for native paste", () => {
  let pushedKeys = 0;
  let pushedText = 0;
  let dirtyCalls = 0;
  const fakeHost: ThingWebLike = {
    font_upem: () => 1000,
    glyph_outline: () => undefined,
    register_font: () => 0,
    set_theme: () => {},
    apply_ws_frame: () => false,
    reset_store: () => {},
    show_surface_key: () => {},
    clear_surface: () => {},
    push_key: () => {
      pushedKeys += 1;
    },
    push_text: () => {
      pushedText += 1;
    },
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
    frame: () => buildFrame({ ops: [] }),
  };

  const fakeEl = () => ({
    style: {} as Record<string, string>,
    value: "",
    tabIndex: 0,
    spellcheck: true,
    ownerDocument: { activeElement: null },
    setAttribute: () => {},
    addEventListener: () => {},
    removeEventListener: () => {},
    appendChild: () => {},
    remove: () => {},
    focus: () => {},
  });
  const container = {
    ownerDocument: {
      activeElement: null,
      createElement: () => fakeEl(),
    },
    appendChild: () => {},
  };
  const fallback = fakeEl();
  const ime = new ImeBridge({
    container: container as unknown as HTMLElement,
    focusFallback: fallback as unknown as HTMLElement,
    host: fakeHost,
    onDirty: () => {
      dirtyCalls += 1;
    },
    wantsKeyboard: () => true,
  });

  for (const chord of [
    { ctrlKey: true, metaKey: false, key: "V" },
    { ctrlKey: false, metaKey: true, key: "v" },
  ]) {
    let prevented = false;
    ime.handleKeyDown({
      key: chord.key,
      shiftKey: true,
      ctrlKey: chord.ctrlKey,
      altKey: false,
      metaKey: chord.metaKey,
      repeat: false,
      isComposing: false,
      keyCode: 86,
      preventDefault: () => {
        prevented = true;
      },
    } as unknown as KeyboardEvent);
    assert.equal(prevented, false, "Ctrl/Meta+Shift+V must not call preventDefault");
  }
  assert.equal(pushedKeys, 0, "Ctrl/Meta+Shift+V must not call push_key");
  assert.equal(pushedText, 0, "Ctrl/Meta+Shift+V must not call push_text");
  assert.equal(dirtyCalls, 0);
  ime.dispose();
});

test("ImeBridge forwards paste on focusFallback canvas when ime_active is false and wantsKeyboard is true (Password input)", () => {
  const pushed: string[] = [];
  let dirtyCalls = 0;
  let wantsKb = true;
  const fakeHost: ThingWebLike = {
    font_upem: () => 1000,
    glyph_outline: () => undefined,
    register_font: () => 0,
    set_theme: () => {},
    apply_ws_frame: () => false,
    reset_store: () => {},
    show_surface_key: () => {},
    clear_surface: () => {},
    push_key: () => {},
    push_text: (text) => {
      pushed.push(text);
    },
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
    frame: () => buildFrame({ ops: [] }),
  };

  type Listener = (ev: unknown) => void;
  const makeEl = () => {
    const listeners = new Map<string, Set<Listener>>();
    const el = {
      style: {} as Record<string, string>,
      value: "",
      selectionStart: 0,
      selectionEnd: 0,
      tabIndex: 0,
      spellcheck: true,
      ownerDocument: { activeElement: null as unknown },
      setAttribute: () => {},
      setSelectionRange: (s: number, e: number) => {
        el.selectionStart = s;
        el.selectionEnd = e;
      },
      addEventListener: (type: string, fn: Listener) => {
        let set = listeners.get(type);
        if (!set) {
          set = new Set();
          listeners.set(type, set);
        }
        set.add(fn);
      },
      removeEventListener: (type: string, fn: Listener) => {
        listeners.get(type)?.delete(fn);
      },
      dispatch: (type: string, ev: Record<string, unknown>) => {
        const event = { target: el, defaultPrevented: false, ...ev };
        for (const fn of [...(listeners.get(type) ?? [])]) {
          fn(event);
        }
      },
      appendChild: () => {},
      remove: () => {},
      focus: () => {
        el.ownerDocument.activeElement = el;
      },
    };
    return el;
  };
  const doc = {
    activeElement: null as unknown,
    createElement: () => {
      const child = makeEl();
      child.ownerDocument = doc;
      return child;
    },
  };
  const container = { ownerDocument: doc, appendChild: () => {} };
  const canvas = makeEl();
  canvas.ownerDocument = doc;

  const ime = new ImeBridge({
    container: container as unknown as HTMLElement,
    focusFallback: canvas as unknown as HTMLElement,
    host: fakeHost,
    onDirty: () => {
      dirtyCalls += 1;
    },
    wantsKeyboard: () => wantsKb,
  });

  // Start on an active IME input so textarea holds DOM focus, then switch to a Password input
  // (ime_active() === false, wantsKeyboard() === true, host has focus) so sync() returns focus to canvas.
  ime.sync(
    {
      ...buildFrame({ ops: [] }),
      ime_active: () => true,
      ime_node: () => "user",
      ime_text: () => "",
      ime_selection_start: () => 0,
      ime_selection_end: () => 0,
      ime_caret_x: () => 10,
      ime_caret_y: () => 10,
      ime_caret_w: () => 2,
      ime_caret_h: () => 16,
    },
    true,
  );
  assert.equal(doc.activeElement, ime.textarea);

  ime.sync(
    {
      ...buildFrame({ ops: [] }),
      ime_active: () => false,
    },
    true,
  );
  assert.equal(doc.activeElement, canvas, "inactive IME returns DOM focus to focusFallback canvas");

  let prevented = false;
  canvas.dispatch("paste", {
    clipboardData: { getData: (t: string) => (t === "text/plain" ? "s3cr3t!" : "") },
    preventDefault: () => {
      prevented = true;
    },
  });
  assert.equal(prevented, true);
  assert.deepEqual(pushed, ["s3cr3t!"]);
  assert.equal(dirtyCalls, 1);

  // When wantsKeyboard is false, canvas paste must NOT forward or preventDefault.
  wantsKb = false;
  let preventedOff = false;
  canvas.dispatch("paste", {
    clipboardData: { getData: () => "ignored" },
    preventDefault: () => {
      preventedOff = true;
    },
  });
  assert.equal(preventedOff, false);
  assert.deepEqual(pushed, ["s3cr3t!"]);
  assert.equal(dirtyCalls, 1);

  // dispose() detaches the paste listener from focusFallback cleanly.
  ime.dispose();
  wantsKb = true;
  canvas.dispatch("paste", {
    clipboardData: { getData: () => "after-dispose" },
    preventDefault: () => {},
  });
  assert.deepEqual(pushed, ["s3cr3t!"]);
});

test("H15c setNodeTransforms rotationRad/scaleX/scaleY and OP_TRANSFORM_PUSH Canvas 2D parity", () => {
  const calls: unknown[][] = [];
  const fakeHost: Pick<ThingWebLike, "set_node_transforms"> = {
    set_node_transforms: (...args) => {
      calls.push(args);
    },
  };
  setNodeTransforms(fakeHost, "hud/main", [
    { nodeId: "rot-btn", translate: [10, -5], rotationRad: Math.PI / 2, scaleX: 2, scaleY: 3 },
    { nodeId: "mirror", scaleX: -1 },
  ]);
  assert.equal(calls.length, 1);
  assert.equal(calls[0][1], "rot-btn\0mirror");
  assert.deepEqual(
    calls[0][2],
    new Uint32Array([
      1 | TRANSFORM_HAS_ROTATION | TRANSFORM_HAS_SCALE,
      TRANSFORM_HAS_SCALE,
    ]),
  );
  assert.deepEqual(calls[0][3], new Float32Array([10, -5, 0, 0]));
  assert.deepEqual(calls[0][4], new Float32Array([Math.PI / 2, 0]));
  assert.deepEqual(calls[0][5], new Float32Array([2, 3, -1, 1]));

  // Paint OP_TRANSFORM_PUSH + OP_FILL_RECT + OP_TRANSFORM_POP through paintFrame
  const ctx = new RecordingContext();
  const frame = buildFrame({
    ops: [
      { kind: OP_TRANSFORM_PUSH, floats: [0, 2, -2, 0, 100, 50] },
      { kind: OP_FILL_RECT, paintKind: PAINT_SOLID, paintData: packRgba(255, 0, 0, 255), floats: [10, 20, 40, 20, 0, 0, 0, 0] },
      { kind: OP_TRANSFORM_POP },
    ],
  });
  paintFrame(
    ctx,
    frame,
    { font_upem: () => 0, glyph_outline: () => undefined },
    new PainterResources<FakeImage>(),
    { dpr: 1, cssWidth: 200, cssHeight: 200 },
  );
  assert.ok(ctx.log.some((e) => e.op === "save"));
  assert.ok(ctx.log.some((e) => e.op === "transform" && e.args[0] === 0 && e.args[1] === 2 && e.args[2] === -2 && e.args[3] === 0 && e.args[4] === 100 && e.args[5] === 50));
  assert.ok(ctx.log.some((e) => e.op === "fillRect" && e.args[1] === 10 && e.args[2] === 20 && e.args[3] === 40 && e.args[4] === 20));
  assert.ok(ctx.log.some((e) => e.op === "restore"));
});
