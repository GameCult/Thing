import {
  CAP_ROUND,
  CAP_SQUARE,
  COLR_BRUSH_LINEAR,
  COLR_BRUSH_RADIAL,
  COLR_BRUSH_SOLID,
  COLR_BRUSH_SWEEP,
  COLR_CMD_FILL,
  COLR_CMD_FILL_GLYPH,
  COLR_CMD_POP_CLIP,
  COLR_CMD_POP_LAYER,
  COLR_CMD_POP_TRANSFORM,
  COLR_CMD_PUSH_CLIP_BOX,
  COLR_CMD_PUSH_CLIP_GLYPH,
  COLR_CMD_PUSH_LAYER,
  COLR_CMD_PUSH_TRANSFORM,
  GRADIENT_LINEAR,
  GRADIENT_RADIAL,
  JOIN_BEVEL,
  JOIN_ROUND,
  NO_INDEX,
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
  SYNTH_BOLD,
  SYNTH_ITALIC,
  type GlyphSource,
  type WebColorGlyphLike,
  type WebFrameLike,
} from "./wasm.js";

export interface Path2DLike {
  // Opaque handle passed to CanvasRenderingContext2D.fill(path).
}

export interface CanvasGradientLike {
  addColorStop(offset: number, color: string): void;
}

export interface ImageLike {
  src: string;
  crossOrigin?: string | null;
  onload: ((ev: Event) => unknown) | null;
  onerror: ((ev: string | Event) => unknown) | null;
}

export interface Canvas2DContextLike<TImage = CanvasImageSource> {
  fillStyle: string | CanvasGradientLike | CanvasPattern;
  strokeStyle: string | CanvasGradientLike | CanvasPattern;
  lineWidth: number;
  lineCap: CanvasLineCap;
  lineJoin: CanvasLineJoin;
  miterLimit: number;
  globalAlpha: number;
  globalCompositeOperation?: string;
  shadowOffsetX: number;
  shadowOffsetY: number;
  shadowBlur: number;
  shadowColor: string;
  clearRect(x: number, y: number, w: number, h: number): void;
  fillRect(x: number, y: number, w: number, h: number): void;
  strokeRect(x: number, y: number, w: number, h: number): void;
  beginPath(): void;
  closePath(): void;
  moveTo(x: number, y: number): void;
  lineTo(x: number, y: number): void;
  quadraticCurveTo(cpx: number, cpy: number, x: number, y: number): void;
  bezierCurveTo(cp1x: number, cp1y: number, cp2x: number, cp2y: number, x: number, y: number): void;
  arcTo(x1: number, y1: number, x2: number, y2: number, radius: number): void;
  arc(x: number, y: number, radius: number, startAngle: number, endAngle: number, counterclockwise?: boolean): void;
  rect(x: number, y: number, w: number, h: number): void;
  fill(path?: Path2DLike): void;
  stroke(path?: Path2DLike): void;
  save(): void;
  restore(): void;
  clip(path?: Path2DLike): void;
  transform(a: number, b: number, c: number, d: number, e: number, f: number): void;
  setTransform(a: number, b: number, c: number, d: number, e: number, f: number): void;
  drawImage(image: TImage, dx: number, dy: number, dw: number, dh: number): void;
  createLinearGradient(x0: number, y0: number, x1: number, y1: number): CanvasGradientLike;
  createRadialGradient(x0: number, y0: number, r0: number, x1: number, y1: number, r1: number): CanvasGradientLike;
  createConicGradient?(startAngle: number, x: number, y: number): CanvasGradientLike;
}

export interface CanvasLike {
  width: number;
  height: number;
}

export interface EmbedCommand {
  rect: { x: number; y: number; w: number; h: number };
  slotKind: string;
  slotId: string;
}

export const MAX_CACHED_PATHS = 4096;
export const MAX_CACHED_GLYPH_BITMAPS = 2048;
export const MAX_CACHED_IMAGES = 512;

export function isAllowedImageUri(uri: string): boolean {
  if (uri.length === 0) return false;
  for (let i = 0; i < uri.length; i++) {
    const c = uri.charCodeAt(i);
    if (c <= 0x1f || c === 0x7f) return false;
  }
  if (uri.startsWith("//") || uri.startsWith("/\\")) return false;
  if (uri.startsWith("/")) {
    try {
      return new URL(uri, "https://thing.invalid").origin === "https://thing.invalid";
    } catch {
      return false;
    }
  }
  const lower = uri.toLowerCase();
  if (
    lower.startsWith("https://") ||
    lower.startsWith("http://") ||
    lower.startsWith("blob:") ||
    lower.startsWith("asset://")
  ) {
    return true;
  }
  return /^data:image\/(?:png|jpeg|jpg|webp|gif|avif|bmp)[;,]/i.test(uri);
}

export interface GlyphBBox {
  minX: number;
  minY: number;
  maxX: number;
  maxY: number;
}

export interface OffscreenCanvasContextLike<TImage = CanvasImageSource> {
  fillStyle: string | CanvasGradientLike | CanvasPattern;
  strokeStyle?: string | CanvasGradientLike | CanvasPattern;
  lineJoin?: CanvasLineJoin;
  lineWidth?: number;
  globalAlpha?: number;
  globalCompositeOperation?: string;
  setTransform(a: number, b: number, c: number, d: number, e: number, f: number): void;
  fill(path?: Path2DLike): void;
  stroke?(path?: Path2DLike): void;
  clearRect?(x: number, y: number, w: number, h: number): void;
  fillRect?(x: number, y: number, w: number, h: number): void;
  beginPath?(): void;
  rect?(x: number, y: number, w: number, h: number): void;
  save?(): void;
  restore?(): void;
  clip?(path?: Path2DLike): void;
  transform?(a: number, b: number, c: number, d: number, e: number, f: number): void;
  drawImage?(image: TImage, dx: number, dy: number, dw: number, dh: number): void;
  createLinearGradient?(x0: number, y0: number, x1: number, y1: number): CanvasGradientLike;
  createRadialGradient?(x0: number, y0: number, r0: number, x1: number, y1: number, r1: number): CanvasGradientLike;
  createConicGradient?(startAngle: number, x: number, y: number): CanvasGradientLike;
  createImageData?(width: number, height: number): ImageData;
  putImageData?(imageData: ImageData, dx: number, dy: number): void;
}

export interface OffscreenCanvasLike {
  width: number;
  height: number;
  getContext(contextId: "2d"): OffscreenCanvasContextLike<unknown> | null;
}

export type OffscreenCanvasConstructor = new (width: number, height: number) => OffscreenCanvasLike;

export interface GlyphBitmapEntry {
  canvas: OffscreenCanvasLike;
  offsetX: number;
  offsetY: number;
  logicalW: number;
  logicalH: number;
}

export interface FontGlyphCache {
  upem: number;
  paths: Map<number, Path2DLike | null>;
  variedPaths: Map<string, Path2DLike | null>;
  pathBboxes?: Map<number, GlyphBBox | null>;
  variedPathBboxes?: Map<string, GlyphBBox | null>;
}

function parseSvgOutlineBBox(d: string): GlyphBBox | null {
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  let count = 0;
  let expectX = true;
  let curX = 0;
  const re = /[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(d)) !== null) {
    const val = Number(m[0]);
    if (!Number.isFinite(val)) continue;
    if (expectX) {
      curX = val;
      expectX = false;
    } else {
      if (curX < minX) minX = curX;
      if (curX > maxX) maxX = curX;
      if (val < minY) minY = val;
      if (val > maxY) maxY = val;
      count += 1;
      expectX = true;
    }
  }
  return count > 0 ? { minX, minY, maxX, maxY } : null;
}

function cacheGet<K, V>(map: Map<K, V>, key: K): V | undefined {
  const val = map.get(key);
  if (val !== undefined) {
    map.delete(key);
    map.set(key, val);
  }
  return val;
}

function releaseGlyphBitmap(entry: GlyphBitmapEntry | undefined, replacement?: GlyphBitmapEntry): void {
  if (entry?.canvas && entry.canvas !== replacement?.canvas) {
    entry.canvas.width = 0;
    entry.canvas.height = 0;
  }
}

function cacheSet<K, V>(
  map: Map<K, V>,
  key: K,
  val: V,
  maxEntries = MAX_CACHED_PATHS,
  onEvict?: (evicted: V, replacement?: V) => void,
): void {
  if (map.has(key)) {
    const prev = map.get(key)!;
    map.delete(key);
    if (onEvict && prev !== val) {
      onEvict(prev, val);
    }
  } else if (map.size >= maxEntries) {
    const oldest = map.keys().next().value;
    if (oldest !== undefined) {
      const evicted = map.get(oldest)!;
      map.delete(oldest);
      onEvict?.(evicted);
    }
  }
  map.set(key, val);
}

function releaseImageEntry<TImage extends ImageLike>(
  entry: ImageCacheEntry<TImage> | undefined,
  replacement?: ImageCacheEntry<TImage>,
): void {
  if (
    entry &&
    "img" in entry &&
    (!replacement || !("img" in replacement) || entry.img !== replacement.img)
  ) {
    entry.img.onload = null;
    entry.img.onerror = null;
  }
}

export type ImageCacheEntry<TImage extends ImageLike = HTMLImageElement> =
  | { status: "loading"; img: TImage }
  | { status: "ready"; img: TImage }
  | { status: "error"; img: TImage; reason: "load_error"; errorNotified: boolean }
  | { status: "blocked"; reason: "blocked_scheme"; errorNotified: boolean };

export interface PaintOptions<TImage extends ImageLike = HTMLImageElement> {
  dpr: number;
  cssWidth: number;
  cssHeight: number;
  bytes?: Uint8Array;
  imageCrossOrigin?: "" | "anonymous" | "use-credentials" | null;
  onImageError?: (uri: string, reason: "blocked_scheme" | "load_error") => void;
  imageLoadingFill?: string;
  imageErrorStroke?: string;
  createPath2D?: (svgPath: string) => Path2DLike;
  createImage?: () => TImage;
  onAssetLoad?: () => void;
  onEmbed?: (embed: EmbedCommand) => void;
}

export class PainterResources<TImage extends ImageLike = HTMLImageElement> {
  readonly glyphCache = new Map<number, FontGlyphCache>();
  readonly glyphBitmapCache = new Map<string, GlyphBitmapEntry>();
  readonly bitmapEmojiCache = new Map<string, GlyphBitmapEntry | null>();
  readonly colrGlyphCache = new Map<string, GlyphBitmapEntry>();
  readonly nonColrGlyphs = new Map<string, true>();
  readonly imageCache = new Map<string, ImageCacheEntry<TImage>>();
  offscreen2dSupported = true;
  private readonly decoder = new TextDecoder("utf-8");

  decodeString(bytes: Uint8Array, off: number, len: number): string {
    if (len === 0) return "";
    return this.decoder.decode(bytes.subarray(off, off + len));
  }

  clearImageCache(uri?: string): void {
    if (uri !== undefined) {
      const entry = this.imageCache.get(uri);
      if (entry) {
        releaseImageEntry(entry);
        this.imageCache.delete(uri);
      }
      return;
    }
    for (const entry of this.imageCache.values()) {
      releaseImageEntry(entry);
    }
    this.imageCache.clear();
  }

  clear(): void {
    this.glyphCache.clear();
    for (const entry of this.glyphBitmapCache.values()) {
      releaseGlyphBitmap(entry);
    }
    this.glyphBitmapCache.clear();
    for (const entry of this.bitmapEmojiCache.values()) {
      if (entry) releaseGlyphBitmap(entry);
    }
    this.bitmapEmojiCache.clear();
    for (const entry of this.colrGlyphCache.values()) {
      releaseGlyphBitmap(entry);
    }
    this.colrGlyphCache.clear();
    this.nonColrGlyphs.clear();
    this.offscreen2dSupported = true;
    this.clearImageCache();
  }
}

export function rgbaCss(packed: number): string {
  const r = (packed >>> 24) & 0xff;
  const g = (packed >>> 16) & 0xff;
  const b = (packed >>> 8) & 0xff;
  const a = packed & 0xff;
  if (a === 255) return `rgb(${r}, ${g}, ${b})`;
  return `rgba(${r}, ${g}, ${b}, ${(a / 255).toFixed(4)})`;
}

export function resizeCanvasForDpr(
  canvas: CanvasLike,
  cssWidth: number,
  cssHeight: number,
  dpr: number,
): void {
  const safeDpr = Number.isFinite(dpr) && dpr > 0 ? dpr : 1;
  const pixelW = Math.max(0, Math.round(cssWidth * safeDpr));
  const pixelH = Math.max(0, Math.round(cssHeight * safeDpr));
  if (canvas.width !== pixelW) canvas.width = pixelW;
  if (canvas.height !== pixelH) canvas.height = pixelH;
}

function clampCornerRadii(
  w: number,
  h: number,
  tl: number,
  tr: number,
  br: number,
  bl: number,
): [number, number, number, number] {
  const rtl = Math.max(0, tl);
  const rtr = Math.max(0, tr);
  const rbr = Math.max(0, br);
  const rbl = Math.max(0, bl);
  if (w <= 0 || h <= 0) return [0, 0, 0, 0];
  let f = 1;
  const pairs: Array<[number, number]> = [
    [rtl + rtr, w],
    [rbr + rbl, w],
    [rtl + rbl, h],
    [rtr + rbr, h],
  ];
  for (const [sum, side] of pairs) {
    if (sum > side && sum > 0) {
      f = Math.min(f, side / sum);
    }
  }
  return [rtl * f, rtr * f, rbr * f, rbl * f];
}

function appendRoundedRectSubpath<TImage>(
  ctx: Canvas2DContextLike<TImage>,
  x: number,
  y: number,
  w: number,
  h: number,
  tl: number,
  tr: number,
  br: number,
  bl: number,
): void {
  const [rTL, rTR, rBR, rBL] = clampCornerRadii(w, h, tl, tr, br, bl);
  if (rTL <= 0 && rTR <= 0 && rBR <= 0 && rBL <= 0) {
    ctx.moveTo(x, y);
    ctx.lineTo(x + w, y);
    ctx.lineTo(x + w, y + h);
    ctx.lineTo(x, y + h);
    ctx.closePath();
    return;
  }
  ctx.moveTo(x + rTL, y);
  ctx.lineTo(x + w - rTR, y);
  if (rTR > 0) {
    ctx.arcTo(x + w, y, x + w, y + rTR, rTR);
  }
  ctx.lineTo(x + w, y + h - rBR);
  if (rBR > 0) {
    ctx.arcTo(x + w, y + h, x + w - rBR, y + h, rBR);
  }
  ctx.lineTo(x + rBL, y + h);
  if (rBL > 0) {
    ctx.arcTo(x, y + h, x, y + h - rBL, rBL);
  }
  ctx.lineTo(x, y + rTL);
  if (rTL > 0) {
    ctx.arcTo(x, y, x + rTL, y, rTL);
  }
  ctx.closePath();
}

export function traceRoundedRect<TImage>(
  ctx: Canvas2DContextLike<TImage>,
  x: number,
  y: number,
  w: number,
  h: number,
  tl: number,
  tr = tl,
  br = tl,
  bl = tl,
): void {
  ctx.beginPath();
  if (tl === 0 && tr === 0 && br === 0 && bl === 0) {
    ctx.moveTo(x, y);
    ctx.lineTo(x + w, y);
    ctx.lineTo(x + w, y + h);
    ctx.lineTo(x, y + h);
    ctx.closePath();
    return;
  }
  appendRoundedRectSubpath(ctx, x, y, w, h, tl, tr, br, bl);
}

function traceRoundedRectCcwSubpath<TImage>(
  ctx: Canvas2DContextLike<TImage>,
  x: number,
  y: number,
  w: number,
  h: number,
  tl: number,
  tr: number,
  br: number,
  bl: number,
): void {
  const [rTL, rTR, rBR, rBL] = clampCornerRadii(w, h, tl, tr, br, bl);
  ctx.moveTo(x + rTL, y);
  if (rTL > 0) {
    ctx.arcTo(x, y, x, y + rTL, rTL);
  } else {
    ctx.lineTo(x, y);
  }
  ctx.lineTo(x, y + h - rBL);
  if (rBL > 0) {
    ctx.arcTo(x, y + h, x + rBL, y + h, rBL);
  } else {
    ctx.lineTo(x, y + h);
  }
  ctx.lineTo(x + w - rBR, y + h);
  if (rBR > 0) {
    ctx.arcTo(x + w, y + h, x + w, y + h - rBR, rBR);
  } else {
    ctx.lineTo(x + w, y + h);
  }
  ctx.lineTo(x + w, y + rTR);
  if (rTR > 0) {
    ctx.arcTo(x + w, y, x + w - rTR, y, rTR);
  } else {
    ctx.lineTo(x + w, y);
  }
  ctx.closePath();
}

function canvasCap(cap: number): CanvasLineCap {
  switch (cap) {
    case CAP_SQUARE:
      return "square";
    case CAP_ROUND:
      return "round";
    default:
      return "butt";
  }
}

function canvasJoin(join: number): CanvasLineJoin {
  switch (join) {
    case JOIN_ROUND:
      return "round";
    case JOIN_BEVEL:
      return "bevel";
    default:
      return "miter";
  }
}

function resolvePaint<TImage>(
  ctx: Canvas2DContextLike<TImage>,
  paintKind: number,
  paintData: number,
  gradientKinds: Uint32Array,
  gradientFloats: Float32Array,
  gradientSpans: Uint32Array,
  stopOffsets: Float32Array,
  stopColors: Uint32Array,
): string | CanvasGradientLike {
  if (paintKind === PAINT_GRADIENT) {
    const gKind = gradientKinds[paintData];
    const fBase = paintData * 4;
    const sBase = paintData * 2;
    const stopOff = gradientSpans[sBase];
    const stopLen = gradientSpans[sBase + 1];
    let grad: CanvasGradientLike;
    if (gKind === GRADIENT_RADIAL) {
      const cx = gradientFloats[fBase];
      const cy = gradientFloats[fBase + 1];
      const radius = gradientFloats[fBase + 2];
      grad = ctx.createRadialGradient(cx, cy, 0, cx, cy, radius);
    } else {
      grad = ctx.createLinearGradient(
        gradientFloats[fBase],
        gradientFloats[fBase + 1],
        gradientFloats[fBase + 2],
        gradientFloats[fBase + 3],
      );
    }
    for (let s = 0; s < stopLen; s++) {
      grad.addColorStop(stopOffsets[stopOff + s], rgbaCss(stopColors[stopOff + s]));
    }
    return grad;
  }
  return rgbaCss(paintData);
}

function applyShadow<TImage>(
  ctx: Canvas2DContextLike<TImage>,
  shadowIdx: number,
  shadowFloats: Float32Array,
  shadowColors: Uint32Array,
  dpr: number,
): boolean {
  if (shadowIdx === NO_INDEX) return false;
  const sBase = shadowIdx * 3;
  ctx.shadowOffsetX = shadowFloats[sBase] * dpr;
  ctx.shadowOffsetY = shadowFloats[sBase + 1] * dpr;
  ctx.shadowBlur = shadowFloats[sBase + 2] * dpr;
  ctx.shadowColor = rgbaCss(shadowColors[shadowIdx]);
  return true;
}

function clearShadow<TImage>(ctx: Canvas2DContextLike<TImage>): void {
  ctx.shadowOffsetX = 0;
  ctx.shadowOffsetY = 0;
  ctx.shadowBlur = 0;
  ctx.shadowColor = "rgba(0, 0, 0, 0)";
}

function tracePathOps<TImage>(
  ctx: Canvas2DContextLike<TImage>,
  pathOff: number,
  pathLen: number,
  pathKinds: Uint32Array,
  pathFlags: Uint32Array,
  pathFloats: Float32Array,
): void {
  ctx.beginPath();
  for (let p = 0; p < pathLen; p++) {
    const idx = pathOff + p;
    const kind = pathKinds[idx];
    const flags = pathFlags[idx];
    const f = idx * 9;
    switch (kind) {
      case PATH_MOVE_TO:
        ctx.moveTo(pathFloats[f], pathFloats[f + 1]);
        break;
      case PATH_LINE_TO:
        ctx.lineTo(pathFloats[f], pathFloats[f + 1]);
        break;
      case PATH_QUAD_TO:
        ctx.quadraticCurveTo(pathFloats[f], pathFloats[f + 1], pathFloats[f + 2], pathFloats[f + 3]);
        break;
      case PATH_CUBIC_TO:
        ctx.bezierCurveTo(
          pathFloats[f],
          pathFloats[f + 1],
          pathFloats[f + 2],
          pathFloats[f + 3],
          pathFloats[f + 4],
          pathFloats[f + 5],
        );
        break;
      case PATH_CLOSE:
        ctx.closePath();
        break;
      case PATH_LINE: {
        const x0 = pathFloats[f];
        const y0 = pathFloats[f + 1];
        const w0 = pathFloats[f + 2];
        const x1 = pathFloats[f + 3];
        const y1 = pathFloats[f + 4];
        const w1 = pathFloats[f + 5];
        const dx = x1 - x0;
        const dy = y1 - y0;
        const len = Math.hypot(dx, dy);
        if (len === 0) {
          const w = Math.max(w0, w1);
          if (flags === CAP_SQUARE && w > 0) {
            ctx.rect(x0 - w * 0.5, y0 - w * 0.5, w, w);
          }
          break;
        }
        const ux = dx / len;
        const uy = dy / len;
        const nx = -uy;
        const ny = ux;
        const ext0 = flags === CAP_SQUARE ? w0 * 0.5 : 0;
        const ext1 = flags === CAP_SQUARE ? w1 * 0.5 : 0;
        const sx = x0 - ux * ext0;
        const sy = y0 - uy * ext0;
        const ex = x1 + ux * ext1;
        const ey = y1 + uy * ext1;
        const h0 = w0 * 0.5;
        const h1 = w1 * 0.5;
        ctx.moveTo(sx - nx * h0, sy - ny * h0);
        ctx.lineTo(ex - nx * h1, ey - ny * h1);
        ctx.lineTo(ex + nx * h1, ey + ny * h1);
        ctx.lineTo(sx + nx * h0, sy + ny * h0);
        ctx.closePath();
        break;
      }
      case PATH_RECT: {
        const x = pathFloats[f];
        const y = pathFloats[f + 1];
        const w = pathFloats[f + 2];
        const h = pathFloats[f + 3];
        if (flags === 0) {
          ctx.rect(x, y, w, h);
        } else {
          const half = pathFloats[f + 4] * 0.5;
          ctx.moveTo(x - half, y - half);
          ctx.lineTo(x + w + half, y - half);
          ctx.lineTo(x + w + half, y + h + half);
          ctx.lineTo(x - half, y + h + half);
          ctx.closePath();
          if (w > pathFloats[f + 4] && h > pathFloats[f + 4]) {
            ctx.moveTo(x + half, y + half);
            ctx.lineTo(x + half, y + h - half);
            ctx.lineTo(x + w - half, y + h - half);
            ctx.lineTo(x + w - half, y + half);
            ctx.closePath();
          }
        }
        break;
      }
      case PATH_CIRCLE: {
        const cx = pathFloats[f];
        const cy = pathFloats[f + 1];
        const r = pathFloats[f + 2];
        if (flags === 0) {
          ctx.moveTo(cx + r, cy);
          ctx.arc(cx, cy, r, 0, Math.PI * 2, false);
          ctx.closePath();
        } else {
          const half = pathFloats[f + 3] * 0.5;
          const rOuter = r + half;
          const rInner = r - half;
          ctx.moveTo(cx + rOuter, cy);
          ctx.arc(cx, cy, rOuter, 0, Math.PI * 2, false);
          ctx.closePath();
          if (rInner > 0) {
            ctx.moveTo(cx + rInner, cy);
            ctx.arc(cx, cy, rInner, Math.PI * 2, 0, true);
            ctx.closePath();
          }
        }
        break;
      }
      case PATH_ROUNDED_RECT: {
        const x = pathFloats[f];
        const y = pathFloats[f + 1];
        const w = pathFloats[f + 2];
        const h = pathFloats[f + 3];
        const tl = pathFloats[f + 4];
        const tr = pathFloats[f + 5];
        const br = pathFloats[f + 6];
        const bl = pathFloats[f + 7];
        if (flags === 0) {
          appendRoundedRectSubpath(ctx, x, y, w, h, tl, tr, br, bl);
        } else {
          const sw = pathFloats[f + 8];
          const half = sw * 0.5;
          appendRoundedRectSubpath(
            ctx,
            x - half,
            y - half,
            w + sw,
            h + sw,
            tl > 0 ? tl + half : 0,
            tr > 0 ? tr + half : 0,
            br > 0 ? br + half : 0,
            bl > 0 ? bl + half : 0,
          );
          if (w > sw && h > sw) {
            traceRoundedRectCcwSubpath(
              ctx,
              x + half,
              y + half,
              w - sw,
              h - sw,
              Math.max(0, tl - half),
              Math.max(0, tr - half),
              Math.max(0, br - half),
              Math.max(0, bl - half),
            );
          }
        }
        break;
      }
      case PATH_ARC: {
        const cx = pathFloats[f];
        const cy = pathFloats[f + 1];
        const radius = pathFloats[f + 2];
        const startRad = pathFloats[f + 3];
        const endRad = pathFloats[f + 4];
        const sw = pathFloats[f + 5];
        const sweep = endRad - startRad;
        const rOuter = radius + sw * 0.5;
        const rInner = radius - sw * 0.5;
        if (Math.abs(sweep) >= Math.PI * 2) {
          ctx.moveTo(cx + rOuter, cy);
          ctx.arc(cx, cy, rOuter, 0, Math.PI * 2, false);
          ctx.closePath();
          if (rInner > 0) {
            ctx.moveTo(cx + rInner, cy);
            ctx.arc(cx, cy, rInner, Math.PI * 2, 0, true);
            ctx.closePath();
          }
        } else if (sweep !== 0) {
          const a0 = sweep >= 0 ? startRad : endRad;
          const a1 = sweep >= 0 ? endRad : startRad;
          if (rInner <= 0) {
            ctx.moveTo(cx, cy);
            ctx.arc(cx, cy, rOuter, a0, a1, false);
            ctx.closePath();
          } else {
            ctx.moveTo(cx + rOuter * Math.cos(a0), cy + rOuter * Math.sin(a0));
            ctx.arc(cx, cy, rOuter, a0, a1, false);
            ctx.arc(cx, cy, rInner, a1, a0, true);
            ctx.closePath();
          }
        }
        break;
      }
    }
  }
}

function defaultCreatePath2D(d: string): Path2DLike {
  return new Path2D(d);
}

function defaultCreateImage(): HTMLImageElement {
  return new Image();
}

export function axesCacheKey(tags: Uint32Array, values: Float32Array): string {
  const byTag = new Map<number, number>();
  const len = Math.min(tags.length, values.length);
  for (let i = 0; i < len; i++) {
    const val = values[i];
    if (!Number.isFinite(val)) continue;
    const scaled = val * 16;
    const q = (scaled < 0 ? -Math.round(-scaled) : Math.round(scaled)) || 0;
    if (q < -2147483648 || q > 2147483647) continue;
    byTag.set(tags[i], q);
  }
  if (byTag.size === 0) return "";
  return Array.from(byTag.entries())
    .sort((a, b) => a[0] - b[0])
    .map(([tag, q]) => `${tag}=${q}`)
    .join(",");
}

function compositeModeCss(mode: number): string {
  switch (mode) {
    case 1: return "copy";
    case 4: return "destination-over";
    case 5: return "source-in";
    case 6: return "destination-in";
    case 7: return "source-out";
    case 8: return "destination-out";
    case 9: return "source-atop";
    case 10: return "destination-atop";
    case 11: return "xor";
    case 12: return "lighter";
    case 13: return "screen";
    case 14: return "overlay";
    case 15: return "darken";
    case 16: return "lighten";
    case 17: return "color-dodge";
    case 18: return "color-burn";
    case 19: return "hard-light";
    case 20: return "soft-light";
    case 21: return "difference";
    case 22: return "exclusion";
    case 23: return "multiply";
    case 24: return "hue";
    case 25: return "saturation";
    case 26: return "color";
    case 27: return "luminosity";
    default: return "source-over";
  }
}

function resolveColrBrush<TImage>(
  ctx: Pick<
    Canvas2DContextLike<TImage>,
    "createLinearGradient" | "createRadialGradient" | "createConicGradient"
  >,
  brushIdx: number,
  brushKinds: Uint32Array,
  brushData: Uint32Array,
  brushFloats: Float32Array,
  stopOffsets: Float32Array,
  stopColors: Uint32Array,
): string | CanvasGradientLike {
  const kind = brushKinds[brushIdx] ?? COLR_BRUSH_SOLID;
  const d = brushIdx * 4;
  const f = brushIdx * 6;
  if (kind === COLR_BRUSH_SOLID) {
    return rgbaCss(brushData[d] ?? 0);
  }
  const stopOff = brushData[d + 1] ?? 0;
  const stopLen = brushData[d + 2] ?? 0;
  if (stopLen === 0) {
    return "rgba(0, 0, 0, 0)";
  }
  if (stopLen === 1) {
    return rgbaCss(stopColors[stopOff] ?? 0);
  }
  if (kind === COLR_BRUSH_LINEAR) {
    const grad = ctx.createLinearGradient(
      brushFloats[f],
      brushFloats[f + 1],
      brushFloats[f + 2],
      brushFloats[f + 3],
    );
    for (let i = 0; i < stopLen; i++) {
      const idx = stopOff + i;
      grad.addColorStop(Math.min(1, Math.max(0, stopOffsets[idx] ?? 0)), rgbaCss(stopColors[idx] ?? 0));
    }
    return grad;
  }
  if (kind === COLR_BRUSH_RADIAL) {
    const grad = ctx.createRadialGradient(
      brushFloats[f],
      brushFloats[f + 1],
      Math.max(0, brushFloats[f + 2]),
      brushFloats[f + 3],
      brushFloats[f + 4],
      Math.max(0, brushFloats[f + 5]),
    );
    for (let i = 0; i < stopLen; i++) {
      const idx = stopOff + i;
      grad.addColorStop(Math.min(1, Math.max(0, stopOffsets[idx] ?? 0)), rgbaCss(stopColors[idx] ?? 0));
    }
    return grad;
  }
  if (kind === COLR_BRUSH_SWEEP && typeof ctx.createConicGradient === "function") {
    const cx = brushFloats[f];
    const cy = brushFloats[f + 1];
    const startDeg = brushFloats[f + 2];
    const endDeg = brushFloats[f + 3];
    const spanDeg = endDeg - startDeg;
    if (spanDeg > 1e-6) {
      const grad = ctx.createConicGradient((startDeg * Math.PI) / 180, cx, cy);
      for (let i = 0; i < stopLen; i++) {
        const idx = stopOff + i;
        const t = ((stopOffsets[idx] ?? 0) * spanDeg) / 360;
        grad.addColorStop(Math.min(1, Math.max(0, t)), rgbaCss(stopColors[idx] ?? 0));
      }
      return grad;
    }
    if (spanDeg < -1e-6) {
      const absSpan = -spanDeg;
      const grad = ctx.createConicGradient((endDeg * Math.PI) / 180, cx, cy);
      for (let i = stopLen - 1; i >= 0; i--) {
        const idx = stopOff + i;
        const t = ((1 - (stopOffsets[idx] ?? 0)) * absSpan) / 360;
        grad.addColorStop(Math.min(1, Math.max(0, t)), rgbaCss(stopColors[idx] ?? 0));
      }
      return grad;
    }
  }
  return rgbaCss(stopColors[stopOff] ?? 0);
}

type ColrSurfaceCtx<TImage> = Pick<
  Canvas2DContextLike<TImage>,
  | "fillStyle"
  | "globalCompositeOperation"
  | "clearRect"
  | "fillRect"
  | "beginPath"
  | "rect"
  | "fill"
  | "save"
  | "restore"
  | "clip"
  | "transform"
  | "setTransform"
  | "drawImage"
  | "createLinearGradient"
  | "createRadialGradient"
  | "createConicGradient"
>;

function isColrLayerCapable<TImage>(
  offCtx: OffscreenCanvasContextLike<unknown> | null,
): offCtx is OffscreenCanvasContextLike<unknown> & ColrSurfaceCtx<TImage> {
  return (
    offCtx !== null &&
    typeof offCtx.save === "function" &&
    typeof offCtx.restore === "function" &&
    typeof offCtx.transform === "function" &&
    typeof offCtx.clip === "function" &&
    typeof offCtx.rect === "function" &&
    typeof offCtx.beginPath === "function" &&
    typeof offCtx.clearRect === "function" &&
    typeof offCtx.fillRect === "function" &&
    typeof offCtx.drawImage === "function" &&
    typeof offCtx.createLinearGradient === "function" &&
    typeof offCtx.createRadialGradient === "function"
  );
}

type ColrAffine = readonly [number, number, number, number, number, number];

function mulColrXform(
  a: ColrAffine,
  b: ColrAffine,
): [number, number, number, number, number, number] {
  return [
    a[0] * b[0] + a[2] * b[1],
    a[1] * b[0] + a[3] * b[1],
    a[0] * b[2] + a[2] * b[3],
    a[1] * b[2] + a[3] * b[3],
    a[0] * b[4] + a[2] * b[5] + a[4],
    a[1] * b[4] + a[3] * b[5] + a[5],
  ];
}

function computeColrGlyphBBox(
  cmdKinds: Uint32Array,
  cmdU32: Uint32Array,
  cmdFloats: Float32Array,
  strBytes: Uint8Array,
  decoder: { decodeString(bytes: Uint8Array, off: number, len: number): string },
  upem: number,
): GlyphBBox {
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  const xformStack: Array<[number, number, number, number, number, number]> = [[1, 0, 0, 1, 0, 0]];
  const expandPoint = (x: number, y: number): void => {
    const m = xformStack[xformStack.length - 1];
    const tx = m[0] * x + m[2] * y + m[4];
    const ty = m[1] * x + m[3] * y + m[5];
    if (tx < minX) minX = tx;
    if (tx > maxX) maxX = tx;
    if (ty < minY) minY = ty;
    if (ty > maxY) maxY = ty;
  };
  const expandBox = (x0: number, y0: number, x1: number, y1: number): void => {
    expandPoint(x0, y0);
    expandPoint(x1, y0);
    expandPoint(x0, y1);
    expandPoint(x1, y1);
  };
  let u = 0;
  let f = 0;
  for (let i = 0; i < cmdKinds.length; i++) {
    switch (cmdKinds[i]) {
      case COLR_CMD_PUSH_TRANSFORM: {
        const cur = xformStack[xformStack.length - 1];
        xformStack.push(
          mulColrXform(cur, [
            cmdFloats[f],
            cmdFloats[f + 1],
            cmdFloats[f + 2],
            cmdFloats[f + 3],
            cmdFloats[f + 4],
            cmdFloats[f + 5],
          ]),
        );
        f += 6;
        break;
      }
      case COLR_CMD_POP_TRANSFORM: {
        if (xformStack.length > 1) {
          xformStack.pop();
        }
        break;
      }
      case COLR_CMD_PUSH_CLIP_GLYPH: {
        const off = cmdU32[u++];
        const len = cmdU32[u++];
        const bb = parseSvgOutlineBBox(decoder.decodeString(strBytes, off, len));
        if (bb) {
          expandBox(bb.minX, bb.minY, bb.maxX, bb.maxY);
        }
        break;
      }
      case COLR_CMD_PUSH_CLIP_BOX: {
        const x0 = cmdFloats[f++];
        const y0 = cmdFloats[f++];
        const x1 = cmdFloats[f++];
        const y1 = cmdFloats[f++];
        expandBox(x0, y0, x1, y1);
        break;
      }
      case COLR_CMD_FILL:
      case COLR_CMD_PUSH_LAYER:
      case COLR_CMD_POP_LAYER:
        u += 1;
        break;
      case COLR_CMD_FILL_GLYPH: {
        const off = cmdU32[u++];
        const len = cmdU32[u++];
        const hasXform = cmdU32[u++] !== 0;
        u += 1;
        if (hasXform) f += 6;
        const bb = parseSvgOutlineBBox(decoder.decodeString(strBytes, off, len));
        if (bb) {
          expandBox(bb.minX, bb.minY, bb.maxX, bb.maxY);
        }
        break;
      }
    }
  }
  if (!(minX <= maxX && minY <= maxY)) {
    return { minX: -0.25 * upem, minY: -0.25 * upem, maxX: 1.25 * upem, maxY: 1.25 * upem };
  }
  return { minX, minY, maxX, maxY };
}

function replayColrStream<TImage extends ImageLike>(
  initialCtx: ColrSurfaceCtx<TImage>,
  colr: WebColorGlyphLike,
  resources: PainterResources<TImage>,
  makePath: (svgPath: string) => Path2DLike,
  layerCfg?: {
    offscreenCtor: OffscreenCanvasConstructor;
    bmpW: number;
    bmpH: number;
    baseTransform: [number, number, number, number, number, number];
  },
): void {
  const cmdKinds = colr.cmd_kinds();
  const cmdU32 = colr.cmd_u32();
  const cmdFloats = colr.cmd_floats();
  const brushKinds = colr.brush_kinds();
  const brushData = colr.brush_data();
  const brushFloats = colr.brush_floats();
  const stopOffsets = colr.stop_offsets();
  const stopColors = colr.stop_colors();
  const strBytes = colr.strings();

  interface LayerFrame {
    canvas: OffscreenCanvasLike | null;
    ctx: ColrSurfaceCtx<TImage>;
    mode: number;
    saveDepth: number;
    xformStack: Array<[number, number, number, number, number, number]>;
    clipStack: Array<
      | { kind: "box"; x: number; y: number; w: number; h: number }
      | { kind: "glyph"; svg: string }
      | null
    >;
  }

  const layers: LayerFrame[] = [
    {
      canvas: null,
      ctx: initialCtx,
      mode: 3,
      saveDepth: 0,
      xformStack: [],
      clipStack: [],
    },
  ];

  let u32Cursor = 0;
  let fCursor = 0;

  try {
    for (let i = 0; i < cmdKinds.length; i++) {
      const top = layers[layers.length - 1];
      const activeCtx = top.ctx;
      switch (cmdKinds[i]) {
        case COLR_CMD_PUSH_TRANSFORM: {
          const m: [number, number, number, number, number, number] = [
            cmdFloats[fCursor],
            cmdFloats[fCursor + 1],
            cmdFloats[fCursor + 2],
            cmdFloats[fCursor + 3],
            cmdFloats[fCursor + 4],
            cmdFloats[fCursor + 5],
          ];
          fCursor += 6;
          activeCtx.save();
          top.saveDepth += 1;
          top.xformStack.push(m);
          top.clipStack.push(null);
          activeCtx.transform(m[0], m[1], m[2], m[3], m[4], m[5]);
          break;
        }
        case COLR_CMD_POP_TRANSFORM: {
          if (top.saveDepth > 0) {
            activeCtx.restore();
            top.saveDepth -= 1;
            top.xformStack.pop();
            top.clipStack.pop();
          }
          break;
        }
        case COLR_CMD_PUSH_CLIP_GLYPH: {
          const off = cmdU32[u32Cursor++];
          const len = cmdU32[u32Cursor++];
          const svg = resources.decodeString(strBytes, off, len);
          activeCtx.save();
          top.saveDepth += 1;
          top.xformStack.push([1, 0, 0, 1, 0, 0]);
          top.clipStack.push({ kind: "glyph", svg });
          if (svg.length > 0) {
            activeCtx.clip(makePath(svg));
          } else {
            activeCtx.beginPath();
            activeCtx.rect(0, 0, 0, 0);
            activeCtx.clip();
          }
          break;
        }
        case COLR_CMD_PUSH_CLIP_BOX: {
          const xMin = cmdFloats[fCursor++];
          const yMin = cmdFloats[fCursor++];
          const xMax = cmdFloats[fCursor++];
          const yMax = cmdFloats[fCursor++];
          activeCtx.save();
          top.saveDepth += 1;
          top.xformStack.push([1, 0, 0, 1, 0, 0]);
          top.clipStack.push({ kind: "box", x: xMin, y: yMin, w: xMax - xMin, h: yMax - yMin });
          activeCtx.beginPath();
          activeCtx.rect(xMin, yMin, xMax - xMin, yMax - yMin);
          activeCtx.clip();
          break;
        }
        case COLR_CMD_POP_CLIP: {
          if (top.saveDepth > 0) {
            activeCtx.restore();
            top.saveDepth -= 1;
            top.xformStack.pop();
            top.clipStack.pop();
          }
          break;
        }
        case COLR_CMD_FILL: {
          const bIdx = cmdU32[u32Cursor++];
          activeCtx.fillStyle = resolveColrBrush(
            activeCtx,
            bIdx,
            brushKinds,
            brushData,
            brushFloats,
            stopOffsets,
            stopColors,
          );
          activeCtx.fillRect(-32768, -32768, 65536, 65536);
          break;
        }
        case COLR_CMD_FILL_GLYPH: {
          const off = cmdU32[u32Cursor++];
          const len = cmdU32[u32Cursor++];
          const hasXform = cmdU32[u32Cursor++] !== 0;
          const bIdx = cmdU32[u32Cursor++];
          const svg = resources.decodeString(strBytes, off, len);
          if (hasXform) {
            const m: [number, number, number, number, number, number] = [
              cmdFloats[fCursor],
              cmdFloats[fCursor + 1],
              cmdFloats[fCursor + 2],
              cmdFloats[fCursor + 3],
              cmdFloats[fCursor + 4],
              cmdFloats[fCursor + 5],
            ];
            fCursor += 6;
            activeCtx.save();
            activeCtx.clip(makePath(svg));
            activeCtx.transform(m[0], m[1], m[2], m[3], m[4], m[5]);
            activeCtx.fillStyle = resolveColrBrush(
              activeCtx,
              bIdx,
              brushKinds,
              brushData,
              brushFloats,
              stopOffsets,
              stopColors,
            );
            activeCtx.fillRect(-32768, -32768, 65536, 65536);
            activeCtx.restore();
          } else {
            activeCtx.fillStyle = resolveColrBrush(
              activeCtx,
              bIdx,
              brushKinds,
              brushData,
              brushFloats,
              stopOffsets,
              stopColors,
            );
            activeCtx.fill(makePath(svg));
          }
          break;
        }
        case COLR_CMD_PUSH_LAYER: {
          const mode = cmdU32[u32Cursor++];
          if (layerCfg) {
            const off = new layerCfg.offscreenCtor(layerCfg.bmpW, layerCfg.bmpH);
            const rawCtx = off.getContext("2d");
            if (isColrLayerCapable<TImage>(rawCtx)) {
              rawCtx.setTransform(
                layerCfg.baseTransform[0],
                layerCfg.baseTransform[1],
                layerCfg.baseTransform[2],
                layerCfg.baseTransform[3],
                layerCfg.baseTransform[4],
                layerCfg.baseTransform[5],
              );
              // Replay cumulative transforms & clips from all parent layers onto the new offscreen layer.
              for (const lf of layers) {
                for (let k = 0; k < lf.xformStack.length; k++) {
                  const xm = lf.xformStack[k];
                  const cl = lf.clipStack[k];
                  rawCtx.transform(xm[0], xm[1], xm[2], xm[3], xm[4], xm[5]);
                  if (cl) {
                    if (cl.kind === "glyph") {
                      if (cl.svg.length > 0) {
                        rawCtx.clip(makePath(cl.svg));
                      } else {
                        rawCtx.beginPath();
                        rawCtx.rect(0, 0, 0, 0);
                        rawCtx.clip();
                      }
                    } else {
                      rawCtx.beginPath();
                      rawCtx.rect(cl.x, cl.y, cl.w, cl.h);
                      rawCtx.clip();
                    }
                  }
                }
              }
              layers.push({
                canvas: off,
                ctx: rawCtx,
                mode,
                saveDepth: 0,
                xformStack: [],
                clipStack: [],
              });
              break;
            }
            off.width = 0;
            off.height = 0;
          }
          // Fallback when OffscreenCanvas is unavailable: isolate save depth without mutating main globalCompositeOperation.
          activeCtx.save();
          layers.push({
            canvas: null,
            ctx: activeCtx,
            mode: 3,
            saveDepth: 1,
            xformStack: [],
            clipStack: [],
          });
          break;
        }
        case COLR_CMD_POP_LAYER: {
          u32Cursor += 1;
          if (layers.length <= 1) {
            break;
          }
          const popped = layers.pop()!;
          while (popped.saveDepth > 0) {
            popped.ctx.restore();
            popped.saveDepth -= 1;
          }
          if (popped.canvas && layerCfg) {
            const parent = layers[layers.length - 1];
            const pCtx = parent.ctx;
            if (popped.mode === 0) {
              // Porter-Duff Clear: destination cleared inside layer bounds.
              pCtx.save();
              pCtx.setTransform(1, 0, 0, 1, 0, 0);
              pCtx.clearRect(0, 0, layerCfg.bmpW, layerCfg.bmpH);
              pCtx.restore();
            } else if (popped.mode !== 2) {
              // Mode 2 (Dest) discards source and leaves destination untouched.
              pCtx.save();
              pCtx.setTransform(1, 0, 0, 1, 0, 0);
              pCtx.globalCompositeOperation = compositeModeCss(popped.mode);
              pCtx.drawImage(popped.canvas as unknown as TImage, 0, 0, layerCfg.bmpW, layerCfg.bmpH);
              pCtx.restore();
            }
            popped.canvas.width = 0;
            popped.canvas.height = 0;
          }
          break;
        }
      }
    }
  } finally {
    while (layers.length > 1) {
      const leaked = layers.pop()!;
      while (leaked.saveDepth > 0) {
        leaked.ctx.restore();
        leaked.saveDepth -= 1;
      }
      if (leaked.canvas) {
        leaked.canvas.width = 0;
        leaked.canvas.height = 0;
      }
    }
    const root = layers[0];
    while (root.saveDepth > 0) {
      root.ctx.restore();
      root.saveDepth -= 1;
    }
  }
}

function rasterizeColrGlyph<TImage extends ImageLike>(
  colr: WebColorGlyphLike,
  resources: PainterResources<TImage>,
  makePath: (svgPath: string) => Path2DLike,
  colrScale: number,
  shearC: number,
  dpr: number,
  offscreenCtor: OffscreenCanvasConstructor,
): GlyphBitmapEntry | null {
  const cmdKinds = colr.cmd_kinds();
  let hasLayers = false;
  for (let i = 0; i < cmdKinds.length; i++) {
    if (cmdKinds[i] === COLR_CMD_PUSH_LAYER) {
      hasLayers = true;
      break;
    }
  }
  const bbox = computeColrGlyphBBox(
    cmdKinds,
    colr.cmd_u32(),
    colr.cmd_floats(),
    colr.strings(),
    resources,
    colr.upem(),
  );
  const effMinX = bbox.minX + shearC * Math.min(bbox.minY, bbox.maxY);
  const effMaxX = bbox.maxX + shearC * Math.max(bbox.minY, bbox.maxY);
  const devLeft = Math.floor(effMinX * colrScale * dpr) - 2;
  const devTop = Math.floor(-bbox.maxY * colrScale * dpr) - 2;
  const devRight = Math.ceil(effMaxX * colrScale * dpr) + 2;
  const devBottom = Math.ceil(-bbox.minY * colrScale * dpr) + 2;
  const bmpW = devRight - devLeft;
  const bmpH = devBottom - devTop;
  if (!(bmpW > 0 && bmpH > 0 && bmpW <= 2048 && bmpH <= 2048)) {
    return null;
  }
  const rootCanvas = new offscreenCtor(bmpW, bmpH);
  const rawRootCtx = rootCanvas.getContext("2d");
  if (!isColrLayerCapable<TImage>(rawRootCtx)) {
    rootCanvas.width = 0;
    rootCanvas.height = 0;
    return null;
  }
  const baseTransform: [number, number, number, number, number, number] = [
    colrScale * dpr,
    0,
    shearC * colrScale * dpr,
    -colrScale * dpr,
    -devLeft,
    -devTop,
  ];
  try {
    rawRootCtx.setTransform(
      baseTransform[0],
      baseTransform[1],
      baseTransform[2],
      baseTransform[3],
      baseTransform[4],
      baseTransform[5],
    );
    replayColrStream(
      rawRootCtx,
      colr,
      resources,
      makePath,
      hasLayers ? { offscreenCtor, bmpW, bmpH, baseTransform } : undefined,
    );
    return {
      canvas: rootCanvas,
      offsetX: devLeft / dpr,
      offsetY: devTop / dpr,
      logicalW: bmpW / dpr,
      logicalH: bmpH / dpr,
    };
  } catch (err) {
    rootCanvas.width = 0;
    rootCanvas.height = 0;
    throw err;
  }
}

function replayColrGlyph<TImage extends ImageLike>(
  ctx: Canvas2DContextLike<TImage>,
  colr: WebColorGlyphLike,
  resources: PainterResources<TImage>,
  makePath: (svgPath: string) => Path2DLike,
  ox: number,
  oy: number,
  gx: number,
  gy: number,
  colrScale: number,
  shearC: number,
  dpr: number,
  offscreenCtor: OffscreenCanvasConstructor | null,
): void {
  const cmdKinds = colr.cmd_kinds();
  let hasLayers = false;
  for (let i = 0; i < cmdKinds.length; i++) {
    if (cmdKinds[i] === COLR_CMD_PUSH_LAYER) {
      hasLayers = true;
      break;
    }
  }

  if (hasLayers && offscreenCtor && typeof ctx.drawImage === "function") {
    const bbox = computeColrGlyphBBox(
      cmdKinds,
      colr.cmd_u32(),
      colr.cmd_floats(),
      colr.strings(),
      resources,
      colr.upem(),
    );
    const effMinX = bbox.minX + shearC * Math.min(bbox.minY, bbox.maxY);
    const effMaxX = bbox.maxX + shearC * Math.max(bbox.minY, bbox.maxY);
    const devLeft = Math.floor(effMinX * colrScale * dpr) - 2;
    const devTop = Math.floor(-bbox.maxY * colrScale * dpr) - 2;
    const devRight = Math.ceil(effMaxX * colrScale * dpr) + 2;
    const devBottom = Math.ceil(-bbox.minY * colrScale * dpr) + 2;
    const bmpW = devRight - devLeft;
    const bmpH = devBottom - devTop;
    if (bmpW > 0 && bmpH > 0 && bmpW <= 2048 && bmpH <= 2048) {
      const rootCanvas = new offscreenCtor(bmpW, bmpH);
      const rawRootCtx = rootCanvas.getContext("2d");
      if (isColrLayerCapable<TImage>(rawRootCtx)) {
        const baseTransform: [number, number, number, number, number, number] = [
          colrScale * dpr,
          0,
          shearC * colrScale * dpr,
          -colrScale * dpr,
          -devLeft,
          -devTop,
        ];
        try {
          rawRootCtx.setTransform(
            baseTransform[0],
            baseTransform[1],
            baseTransform[2],
            baseTransform[3],
            baseTransform[4],
            baseTransform[5],
          );
          replayColrStream(rawRootCtx, colr, resources, makePath, {
            offscreenCtor,
            bmpW,
            bmpH,
            baseTransform,
          });
          ctx.drawImage(
            rootCanvas as unknown as TImage,
            ox + gx + devLeft / dpr,
            oy + gy + devTop / dpr,
            bmpW / dpr,
            bmpH / dpr,
          );
        } finally {
          rootCanvas.width = 0;
          rootCanvas.height = 0;
        }
        return;
      }
      rootCanvas.width = 0;
      rootCanvas.height = 0;
    }
  }

  ctx.save();
  try {
    ctx.transform(colrScale, 0, shearC * colrScale, -colrScale, ox + gx, oy + gy);
    replayColrStream(ctx, colr, resources, makePath);
  } finally {
    ctx.restore();
  }
}

export function paintFrame<TImage extends ImageLike = HTMLImageElement>(
  ctx: Canvas2DContextLike<TImage>,
  frame: WebFrameLike,
  glyphs: GlyphSource,
  resources: PainterResources<TImage>,
  options: PaintOptions<TImage>,
): void {
  const version = frame.version();
  if (version !== RENDER_IR_VERSION) {
    throw new Error(`unsupported RenderIr version ${version}, expected ${RENDER_IR_VERSION}`);
  }

  const dpr = Number.isFinite(options.dpr) && options.dpr > 0 ? options.dpr : 1;
  const makePath = options.createPath2D ?? defaultCreatePath2D;
  const makeImage: () => TImage =
    options.createImage ?? (() => defaultCreateImage() as unknown as TImage);

  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, options.cssWidth, options.cssHeight);
  clearShadow(ctx);
  ctx.globalAlpha = 1;
  ctx.lineCap = "butt";
  ctx.lineJoin = "miter";
  ctx.miterLimit = 10;

  const count = frame.ops_len();
  if (count === 0) return;

  const opKinds = frame.op_kinds();
  const opData = frame.op_data();
  const opFloats = frame.op_floats();

  let needsText = false;
  let needsAxes = false;
  let needsPoints = false;
  let needsPath = false;
  let needsGradient = false;
  let needsShadow = false;
  let needsBytes = false;
  for (let i = 0; i < count; i++) {
    const kind = opKinds[i];
    const dBase = i * 8;
    const paintKind = opData[dBase];
    const shadowIdx = opData[dBase + 2];
    if (paintKind === PAINT_GRADIENT) needsGradient = true;
    if (shadowIdx !== NO_INDEX) needsShadow = true;
    if (kind === OP_TEXT) {
      needsText = true;
      if (opData[dBase + 7] > 0) needsAxes = true;
    } else if (kind === OP_POLYLINE || kind === OP_POLYGON) {
      needsPoints = true;
    } else if (kind === OP_PATH) {
      needsPath = true;
    } else if (kind === OP_IMAGE || kind === OP_EMBED) {
      needsBytes = true;
    }
  }

  const emptyU32 = new Uint32Array(0);
  const emptyF32 = new Float32Array(0);
  const emptyU8 = new Uint8Array(0);
  const glyphIds = needsText ? frame.glyph_ids() : emptyU32;
  const glyphXy = needsText ? frame.glyph_xy() : emptyF32;
  const textMeta = needsText && frame.text_meta ? frame.text_meta() : emptyU32;
  const pointsXy = needsPoints ? frame.points_xy() : emptyF32;
  const pathKinds = needsPath ? frame.path_kinds() : emptyU32;
  const pathFlags = needsPath ? frame.path_flags() : emptyU32;
  const pathFloats = needsPath ? frame.path_floats() : emptyF32;
  const gradientKinds = needsGradient ? frame.gradient_kinds() : emptyU32;
  const gradientFloats = needsGradient ? frame.gradient_floats() : emptyF32;
  const gradientSpans = needsGradient ? frame.gradient_spans() : emptyU32;
  const stopOffsets = needsGradient ? frame.stop_offsets() : emptyF32;
  const stopColors = needsGradient ? frame.stop_colors() : emptyU32;
  const shadowFloats = needsShadow ? frame.shadow_floats() : emptyF32;
  const shadowColors = needsShadow ? frame.shadow_colors() : emptyU32;
  const axisTags = needsAxes ? frame.axis_tags() : emptyU32;
  const axisValues = needsAxes ? frame.axis_values() : emptyF32;
  const bytes = needsBytes ? (options.bytes ?? frame.bytes()) : (options.bytes ?? emptyU8);

  let transformDepth = 0;
  let textCursor = 0;

  for (let i = 0; i < count; i++) {
    const kind = opKinds[i];
    const dBase = i * 8;
    const paintKind = opData[dBase];
    const paintData = opData[dBase + 1];
    const shadowIdx = opData[dBase + 2];
    const a0 = opData[dBase + 3];
    const a1 = opData[dBase + 4];
    const a2 = opData[dBase + 5];
    const a3 = opData[dBase + 6];
    const a4 = opData[dBase + 7];

    const fBase = i * 9;

    switch (kind) {
      case OP_FILL_RECT: {
        const x = opFloats[fBase];
        const y = opFloats[fBase + 1];
        const w = opFloats[fBase + 2];
        const h = opFloats[fBase + 3];
        const tl = opFloats[fBase + 4];
        const tr = opFloats[fBase + 5];
        const br = opFloats[fBase + 6];
        const bl = opFloats[fBase + 7];
        const hasShadow = applyShadow(ctx, shadowIdx, shadowFloats, shadowColors, dpr);
        ctx.fillStyle = resolvePaint(
          ctx,
          paintKind,
          paintData,
          gradientKinds,
          gradientFloats,
          gradientSpans,
          stopOffsets,
          stopColors,
        );
        if (tl > 0 || tr > 0 || br > 0 || bl > 0) {
          traceRoundedRect(ctx, x, y, w, h, tl, tr, br, bl);
          ctx.fill();
        } else {
          ctx.fillRect(x, y, w, h);
        }
        if (hasShadow) clearShadow(ctx);
        break;
      }
      case OP_STROKE_RECT: {
        const x = opFloats[fBase];
        const y = opFloats[fBase + 1];
        const w = opFloats[fBase + 2];
        const h = opFloats[fBase + 3];
        const tl = opFloats[fBase + 4];
        const tr = opFloats[fBase + 5];
        const br = opFloats[fBase + 6];
        const bl = opFloats[fBase + 7];
        const strokeWidth = opFloats[fBase + 8];
        const hasShadow = applyShadow(ctx, shadowIdx, shadowFloats, shadowColors, dpr);
        ctx.strokeStyle = resolvePaint(
          ctx,
          paintKind,
          paintData,
          gradientKinds,
          gradientFloats,
          gradientSpans,
          stopOffsets,
          stopColors,
        );
        ctx.lineWidth = strokeWidth;
        ctx.lineJoin = "miter";
        if (tl > 0 || tr > 0 || br > 0 || bl > 0) {
          traceRoundedRect(ctx, x, y, w, h, tl, tr, br, bl);
          ctx.stroke();
        } else {
          ctx.strokeRect(x, y, w, h);
        }
        if (hasShadow) clearShadow(ctx);
        break;
      }
      case OP_POLYLINE: {
        if (a1 < 2) break;
        ctx.save();
        ctx.strokeStyle = rgbaCss(paintData);
        ctx.lineWidth = opFloats[fBase];
        ctx.lineCap = canvasCap(a2);
        ctx.lineJoin = canvasJoin(a3);
        ctx.beginPath();
        const p0 = a0 * 2;
        ctx.moveTo(pointsXy[p0], pointsXy[p0 + 1]);
        for (let p = 1; p < a1; p++) {
          const pi = (a0 + p) * 2;
          ctx.lineTo(pointsXy[pi], pointsXy[pi + 1]);
        }
        ctx.stroke();
        ctx.restore();
        break;
      }
      case OP_POLYGON: {
        if (a1 < 3) break;
        ctx.fillStyle = resolvePaint(
          ctx,
          paintKind,
          paintData,
          gradientKinds,
          gradientFloats,
          gradientSpans,
          stopOffsets,
          stopColors,
        );
        ctx.beginPath();
        const p0 = a0 * 2;
        ctx.moveTo(pointsXy[p0], pointsXy[p0 + 1]);
        for (let p = 1; p < a1; p++) {
          const pi = (a0 + p) * 2;
          ctx.lineTo(pointsXy[pi], pointsXy[pi + 1]);
        }
        ctx.closePath();
        ctx.fill();
        break;
      }
      case OP_PATH: {
        if (a1 === 0) break;
        const originX = opFloats[fBase];
        const originY = opFloats[fBase + 1];

        ctx.save();
        if (originX !== 0 || originY !== 0) {
          ctx.transform(1, 0, 0, 1, originX, originY);
        }
        tracePathOps(ctx, a0, a1, pathKinds, pathFlags, pathFloats);

        const paint =
          paintKind !== PAINT_NONE
            ? resolvePaint(
                ctx,
                paintKind,
                paintData,
                gradientKinds,
                gradientFloats,
                gradientSpans,
                stopOffsets,
                stopColors,
              )
            : null;

        const hasShadow = applyShadow(ctx, shadowIdx, shadowFloats, shadowColors, dpr);
        if (paint !== null) {
          ctx.fillStyle = paint;
          ctx.fill();
        }
        if (hasShadow) clearShadow(ctx);
        ctx.restore();
        break;
      }
      case OP_TEXT: {
        const gOff = a0;
        const gLen = a1;
        const fontId = a2;
        const axOff = a3;
        const axLen = a4;
        const palette = textCursor + 1 < textMeta.length ? textMeta[textCursor] : NO_INDEX;
        const synth = textCursor + 1 < textMeta.length ? textMeta[textCursor + 1] : 0;
        textCursor += 2;
        if (gLen === 0) break;

        let fontEntry = resources.glyphCache.get(fontId);
        if (!fontEntry) {
          const upem = glyphs.font_upem(fontId);
          if (!(upem > 0)) break;
          fontEntry = {
            upem,
            paths: new Map(),
            variedPaths: new Map(),
            pathBboxes: new Map(),
            variedPathBboxes: new Map(),
          };
          resources.glyphCache.set(fontId, fontEntry);
        }
        const pathBboxes = fontEntry.pathBboxes ?? (fontEntry.pathBboxes = new Map());
        const variedPathBboxes = fontEntry.variedPathBboxes ?? (fontEntry.variedPathBboxes = new Map());

        const ox = opFloats[fBase];
        const oy = opFloats[fBase + 1];
        const fontSize = opFloats[fBase + 2];
        const scale = fontSize / fontEntry.upem;
        const synthBold = (synth & SYNTH_BOLD) !== 0;
        const synthItalic = (synth & SYNTH_ITALIC) !== 0;
        const shearC = synthItalic ? 0.2125 : 0;

        const runTags = axLen > 0 ? axisTags.subarray(axOff, axOff + axLen) : null;
        const runVals = axLen > 0 ? axisValues.subarray(axOff, axOff + axLen) : null;
        const varKey = runTags && runVals ? axesCacheKey(runTags, runVals) : "";

        const colorCss = rgbaCss(paintData);
        const colorAlpha = (paintData & 0xff) / 255;
        const opaqueColorCss = rgbaCss((paintData | 0xff) >>> 0);
        ctx.fillStyle = colorCss;

        let shadowActive = false;
        const ensureShadow = (want: boolean): void => {
          if (want && !shadowActive) {
            shadowActive = applyShadow(ctx, shadowIdx, shadowFloats, shadowColors, dpr);
          } else if (!want && shadowActive) {
            clearShadow(ctx);
            shadowActive = false;
          }
        };

        const offscreenCtor =
          (globalThis as unknown as { OffscreenCanvas?: OffscreenCanvasConstructor }).OffscreenCanvas ??
          null;
        const canUseBitmaps =
          transformDepth === 0 &&
          resources.offscreen2dSupported &&
          typeof offscreenCtor === "function" &&
          typeof ctx.drawImage === "function" &&
          Number.isFinite(fontSize) &&
          fontSize > 0 &&
          Number.isFinite(dpr) &&
          dpr > 0;
        const colorHex = (paintData >>> 0).toString(16).padStart(8, "0");
        const colPalette = palette !== NO_INDEX ? palette : 0;

        for (let g = 0; g < gLen; g++) {
          const idx = gOff + g;
          const glyphId = glyphIds[idx];
          const gx = glyphXy[idx * 2];
          const gy = glyphXy[idx * 2 + 1];

          // 1. COLR / CPAL vector color glyph priority
          const colrCacheKey = `${fontId}:${varKey}:${glyphId}`;
          if (glyphs.color_glyph && cacheGet(resources.nonColrGlyphs, colrCacheKey) === undefined) {
            const canCacheColr = canUseBitmaps && !synthItalic;
            const colrBitmapKey = `${fontId}:${varKey}:${colPalette}:${colorHex}:${glyphId}:${fontSize}:${dpr}`;
            if (canCacheColr) {
              const cachedColr = cacheGet(resources.colrGlyphCache, colrBitmapKey);
              if (cachedColr !== undefined) {
                ensureShadow(shadowIdx !== NO_INDEX);
                ctx.drawImage(
                  cachedColr.canvas as unknown as TImage,
                  ox + gx + cachedColr.offsetX,
                  oy + gy + cachedColr.offsetY,
                  cachedColr.logicalW,
                  cachedColr.logicalH,
                );
                continue;
              }
            }
            const colr = glyphs.color_glyph(
              fontId,
              glyphId,
              colPalette,
              paintData >>> 0,
              runTags ?? emptyU32,
              runVals ?? emptyF32,
            );
            if (colr) {
              try {
                const colrUpem = colr.upem();
                if (colrUpem > 0) {
                  ensureShadow(shadowIdx !== NO_INDEX);
                  const colrScale = fontSize / colrUpem;
                  if (canCacheColr && offscreenCtor) {
                    const entry = rasterizeColrGlyph(
                      colr,
                      resources,
                      makePath,
                      colrScale,
                      shearC,
                      dpr,
                      offscreenCtor,
                    );
                    if (entry !== null) {
                      cacheSet(
                        resources.colrGlyphCache,
                        colrBitmapKey,
                        entry,
                        MAX_CACHED_GLYPH_BITMAPS,
                        releaseGlyphBitmap,
                      );
                      ctx.drawImage(
                        entry.canvas as unknown as TImage,
                        ox + gx + entry.offsetX,
                        oy + gy + entry.offsetY,
                        entry.logicalW,
                        entry.logicalH,
                      );
                      continue;
                    }
                  }
                  replayColrGlyph(
                    ctx,
                    colr,
                    resources,
                    makePath,
                    ox,
                    oy,
                    gx,
                    gy,
                    colrScale,
                    shearC,
                    dpr,
                    offscreenCtor,
                  );
                  continue;
                }
              } finally {
                colr.free?.();
              }
            } else {
              cacheSet(resources.nonColrGlyphs, colrCacheKey, true, MAX_CACHED_PATHS);
            }
          }

          // 2. Embedded CBDT / CBLC / sbix bitmap emoji priority (straight RGBA8, skip drop shadow)
          if (glyphs.bitmap_glyph && typeof offscreenCtor === "function" && typeof ctx.drawImage === "function") {
            const bmpEmojiKey = `${fontId}:${glyphId}:${fontSize}:${dpr}`;
            let bmpEntry = cacheGet(resources.bitmapEmojiCache, bmpEmojiKey);
            if (bmpEntry === undefined) {
              const bg = glyphs.bitmap_glyph(fontId, glyphId, fontSize * dpr);
              if (bg) {
                try {
                  const bw = bg.width();
                  const bh = bg.height();
                  const rgba = bg.rgba();
                  if (bw > 0 && bh > 0 && bw <= 4096 && bh <= 4096 && rgba.length === bw * bh * 4) {
                    const off = new offscreenCtor(bw, bh);
                    const offCtx = off.getContext("2d");
                    if (offCtx && typeof offCtx.createImageData === "function" && typeof offCtx.putImageData === "function") {
                      const imgData = offCtx.createImageData(bw, bh);
                      imgData.data.set(rgba);
                      offCtx.putImageData(imgData, 0, 0);
                      const upemF = Math.max(1, bg.upem());
                      const ppemX = bg.ppem_x() > 0 ? bg.ppem_x() : Math.max(1, fontSize);
                      const ppemY = bg.ppem_y() > 0 ? bg.ppem_y() : ppemX;
                      const sx = fontSize / ppemX;
                      const sy = fontSize / ppemY;
                      const logicalW = bw * sx;
                      const logicalH = bh * sy;
                      const offsetX = (bg.bearing_x() / upemF) * fontSize + bg.inner_bearing_x() * sx;
                      const offsetY = bg.origin_bottom_left()
                        ? -(bg.bearing_y() / upemF) * fontSize - bg.inner_bearing_y() * sy - logicalH
                        : -(bg.bearing_y() / upemF) * fontSize - bg.inner_bearing_y() * sy;
                      bmpEntry = { canvas: off, offsetX, offsetY, logicalW, logicalH };
                    } else {
                      off.width = 0;
                      off.height = 0;
                      bmpEntry = null;
                    }
                  } else {
                    bmpEntry = null;
                  }
                } finally {
                  bg.free?.();
                }
              } else {
                bmpEntry = null;
              }
              cacheSet(
                resources.bitmapEmojiCache,
                bmpEmojiKey,
                bmpEntry,
                MAX_CACHED_GLYPH_BITMAPS,
                (evicted, replacement) => {
                  if (evicted) releaseGlyphBitmap(evicted, replacement ?? undefined);
                },
              );
            }
            if (bmpEntry !== null && bmpEntry !== undefined) {
              ensureShadow(false);
              ctx.drawImage(
                bmpEntry.canvas as unknown as TImage,
                ox + gx + bmpEntry.offsetX,
                oy + gy + bmpEntry.offsetY,
                bmpEntry.logicalW,
                bmpEntry.logicalH,
              );
              continue;
            }
          }

          // 3. Vector outline + optional offscreen bitmap cache + faux bold / italic synthesis
          let path: Path2DLike | null | undefined;
          let bbox: GlyphBBox | null | undefined;
          if (axLen === 0) {
            path = cacheGet(fontEntry.paths, glyphId);
            bbox = cacheGet(pathBboxes, glyphId);
            if (path === undefined) {
              const d = glyphs.glyph_outline(fontId, glyphId);
              path = d && d.length > 0 ? makePath(d) : null;
              bbox = d && d.length > 0 ? parseSvgOutlineBBox(d) : null;
              cacheSet(fontEntry.paths, glyphId, path);
              cacheSet(pathBboxes, glyphId, bbox);
            }
          } else {
            const cacheKey = `${varKey}:${glyphId}`;
            path = cacheGet(fontEntry.variedPaths, cacheKey);
            bbox = cacheGet(variedPathBboxes, cacheKey);
            if (path === undefined) {
              const d = glyphs.glyph_outline_varied
                ? glyphs.glyph_outline_varied(fontId, glyphId, runTags!, runVals!)
                : glyphs.glyph_outline(fontId, glyphId);
              path = d && d.length > 0 ? makePath(d) : null;
              bbox = d && d.length > 0 ? parseSvgOutlineBBox(d) : null;
              cacheSet(fontEntry.variedPaths, cacheKey, path);
              cacheSet(variedPathBboxes, cacheKey, bbox);
            }
          }
          if (path !== null && path !== undefined) {
            ensureShadow(shadowIdx !== NO_INDEX);
            if (canUseBitmaps && resources.offscreen2dSupported && bbox !== null && bbox !== undefined) {
              const bmpKey = `${fontId}:${varKey}:${synth}:${glyphId}:${fontSize}:${colorHex}:${dpr}`;
              let bmp = cacheGet(resources.glyphBitmapCache, bmpKey);
              if (bmp === undefined) {
                const boldPadDev = synthBold ? Math.ceil(0.05 * fontSize * dpr) : 0;
                const effMinX = bbox.minX + (synthItalic ? shearC * Math.min(bbox.minY, bbox.maxY) : 0);
                const effMaxX = bbox.maxX + (synthItalic ? shearC * Math.max(bbox.minY, bbox.maxY) : 0);
                const devLeft = Math.floor(effMinX * scale * dpr) - 1 - boldPadDev;
                const devTop = Math.floor(-bbox.maxY * scale * dpr) - 1 - boldPadDev;
                const devRight = Math.ceil(effMaxX * scale * dpr) + 1 + boldPadDev;
                const devBottom = Math.ceil(-bbox.minY * scale * dpr) + 1 + boldPadDev;
                const bmpW = devRight - devLeft;
                const bmpH = devBottom - devTop;
                if (bmpW > 0 && bmpH > 0 && bmpW <= 2048 && bmpH <= 2048) {
                  const off = new offscreenCtor!(bmpW, bmpH);
                  const offCtx = off.getContext("2d");
                  if (offCtx) {
                    offCtx.setTransform(
                      scale * dpr,
                      0,
                      shearC * scale * dpr,
                      -scale * dpr,
                      -devLeft,
                      -devTop,
                    );
                    if (synthBold) {
                      offCtx.fillStyle = opaqueColorCss;
                      if (typeof offCtx.stroke === "function") {
                        offCtx.strokeStyle = opaqueColorCss;
                        offCtx.lineJoin = "round";
                        offCtx.lineWidth = fontEntry.upem * 0.035;
                        offCtx.stroke(path);
                      }
                      offCtx.fill(path);
                    } else {
                      offCtx.fillStyle = colorCss;
                      offCtx.fill(path);
                    }
                    bmp = {
                      canvas: off,
                      offsetX: devLeft / dpr,
                      offsetY: devTop / dpr,
                      logicalW: bmpW / dpr,
                      logicalH: bmpH / dpr,
                    };
                    cacheSet(
                      resources.glyphBitmapCache,
                      bmpKey,
                      bmp,
                      MAX_CACHED_GLYPH_BITMAPS,
                      releaseGlyphBitmap,
                    );
                  } else {
                    off.width = 0;
                    off.height = 0;
                    resources.offscreen2dSupported = false;
                  }
                }
              }
              if (bmp !== undefined) {
                if (synthBold && colorAlpha < 1) {
                  ctx.save();
                  ctx.globalAlpha *= colorAlpha;
                  ctx.drawImage(
                    bmp.canvas as unknown as TImage,
                    ox + gx + bmp.offsetX,
                    oy + gy + bmp.offsetY,
                    bmp.logicalW,
                    bmp.logicalH,
                  );
                  ctx.restore();
                } else {
                  ctx.drawImage(
                    bmp.canvas as unknown as TImage,
                    ox + gx + bmp.offsetX,
                    oy + gy + bmp.offsetY,
                    bmp.logicalW,
                    bmp.logicalH,
                  );
                }
                continue;
              }
            }
            if (
              synthBold &&
              colorAlpha < 1 &&
              resources.offscreen2dSupported &&
              typeof offscreenCtor === "function" &&
              typeof ctx.drawImage === "function" &&
              bbox !== null &&
              bbox !== undefined
            ) {
              const boldPadDev = Math.ceil(0.05 * fontSize * dpr);
              const effMinX = bbox.minX + (synthItalic ? shearC * Math.min(bbox.minY, bbox.maxY) : 0);
              const effMaxX = bbox.maxX + (synthItalic ? shearC * Math.max(bbox.minY, bbox.maxY) : 0);
              const devLeft = Math.floor(effMinX * scale * dpr) - 1 - boldPadDev;
              const devTop = Math.floor(-bbox.maxY * scale * dpr) - 1 - boldPadDev;
              const devRight = Math.ceil(effMaxX * scale * dpr) + 1 + boldPadDev;
              const devBottom = Math.ceil(-bbox.minY * scale * dpr) + 1 + boldPadDev;
              const bmpW = devRight - devLeft;
              const bmpH = devBottom - devTop;
              if (bmpW > 0 && bmpH > 0 && bmpW <= 2048 && bmpH <= 2048) {
                const off = new offscreenCtor(bmpW, bmpH);
                try {
                  const offCtx = off.getContext("2d");
                  if (offCtx) {
                    offCtx.setTransform(
                      scale * dpr,
                      0,
                      shearC * scale * dpr,
                      -scale * dpr,
                      -devLeft,
                      -devTop,
                    );
                    offCtx.fillStyle = opaqueColorCss;
                    if (typeof offCtx.stroke === "function") {
                      offCtx.strokeStyle = opaqueColorCss;
                      offCtx.lineJoin = "round";
                      offCtx.lineWidth = fontEntry.upem * 0.035;
                      offCtx.stroke(path);
                    }
                    offCtx.fill(path);
                    ctx.save();
                    ctx.transform(1, 0, 0, 1, ox + gx, oy + gy);
                    ctx.globalAlpha *= colorAlpha;
                    ctx.drawImage(
                      off as unknown as TImage,
                      devLeft / dpr,
                      devTop / dpr,
                      bmpW / dpr,
                      bmpH / dpr,
                    );
                    ctx.restore();
                    continue;
                  }
                } finally {
                  off.width = 0;
                  off.height = 0;
                }
              }
            }
            ctx.save();
            ctx.transform(scale, 0, shearC * scale, -scale, ox + gx, oy + gy);
            if (synthBold) {
              ctx.strokeStyle = colorCss;
              ctx.lineJoin = "round";
              ctx.lineWidth = fontEntry.upem * 0.035;
              ctx.stroke(path);
            }
            ctx.fillStyle = colorCss;
            ctx.fill(path);
            ctx.restore();
          }
        }
        ensureShadow(false);
        break;
      }
      case OP_IMAGE: {
        const x = opFloats[fBase];
        const y = opFloats[fBase + 1];
        const w = opFloats[fBase + 2];
        const h = opFloats[fBase + 3];
        const uri = resources.decodeString(bytes, a0, a1);
        if (uri.length === 0) break;
        let entry = cacheGet(resources.imageCache, uri);
        if (!entry) {
          if (!isAllowedImageUri(uri)) {
            const blocked: ImageCacheEntry<TImage> = {
              status: "blocked",
              reason: "blocked_scheme",
              errorNotified: true,
            };
            cacheSet(resources.imageCache, uri, blocked, MAX_CACHED_IMAGES, releaseImageEntry);
            options.onImageError?.(uri, "blocked_scheme");
            entry = blocked;
          } else {
            const img = makeImage();
            const created: ImageCacheEntry<TImage> = { status: "loading", img };
            cacheSet(resources.imageCache, uri, created, MAX_CACHED_IMAGES, releaseImageEntry);
            img.onload = () => {
              if (resources.imageCache.get(uri) === created) {
                cacheSet(
                  resources.imageCache,
                  uri,
                  { status: "ready", img },
                  MAX_CACHED_IMAGES,
                  releaseImageEntry,
                );
                options.onAssetLoad?.();
              }
            };
            img.onerror = () => {
              if (resources.imageCache.get(uri) === created) {
                cacheSet(
                  resources.imageCache,
                  uri,
                  { status: "error", img, reason: "load_error", errorNotified: true },
                  MAX_CACHED_IMAGES,
                  releaseImageEntry,
                );
                options.onImageError?.(uri, "load_error");
                options.onAssetLoad?.();
              }
            };
            if (options.imageCrossOrigin !== undefined && options.imageCrossOrigin !== null) {
              img.crossOrigin = options.imageCrossOrigin;
            }
            img.src = uri;
            entry = resources.imageCache.get(uri);
          }
        }
        if (entry?.status === "ready") {
          ctx.drawImage(entry.img, x, y, w, h);
        } else if (entry?.status === "loading") {
          if (w > 0 && h > 0) {
            ctx.save();
            ctx.fillStyle = options.imageLoadingFill ?? "#6e6e8040";
            ctx.fillRect(x, y, w, h);
            ctx.restore();
          }
        } else if (entry && (entry.status === "error" || entry.status === "blocked")) {
          if (!entry.errorNotified) {
            entry.errorNotified = true;
            options.onImageError?.(uri, entry.reason);
          }
          if (w > 0 && h > 0) {
            ctx.save();
            ctx.fillStyle = options.imageLoadingFill ?? "#6e6e8040";
            ctx.fillRect(x, y, w, h);
            ctx.strokeStyle = options.imageErrorStroke ?? "#e5484dff";
            ctx.lineWidth = 1;
            ctx.strokeRect(x + 0.5, y + 0.5, Math.max(0, w - 1), Math.max(0, h - 1));
            ctx.restore();
          }
        }
        break;
      }
      case OP_EMBED: {
        if (options.onEmbed) {
          const x = opFloats[fBase];
          const y = opFloats[fBase + 1];
          const w = opFloats[fBase + 2];
          const h = opFloats[fBase + 3];
          const slotKind = resources.decodeString(bytes, a0, a1);
          const slotId = resources.decodeString(bytes, a2, a3);
          options.onEmbed({ rect: { x, y, w, h }, slotKind, slotId });
        }
        break;
      }
      case OP_CLIP_PUSH: {
        const x = opFloats[fBase];
        const y = opFloats[fBase + 1];
        const w = opFloats[fBase + 2];
        const h = opFloats[fBase + 3];
        const tl = opFloats[fBase + 4];
        const tr = opFloats[fBase + 5];
        const br = opFloats[fBase + 6];
        const bl = opFloats[fBase + 7];
        ctx.save();
        traceRoundedRect(ctx, x, y, w, h, tl, tr, br, bl);
        ctx.clip();
        break;
      }
      case OP_CLIP_POP: {
        ctx.restore();
        break;
      }
      case OP_TRANSFORM_PUSH: {
        transformDepth += 1;
        ctx.save();
        ctx.transform(
          opFloats[fBase],
          opFloats[fBase + 1],
          opFloats[fBase + 2],
          opFloats[fBase + 3],
          opFloats[fBase + 4],
          opFloats[fBase + 5],
        );
        break;
      }
      case OP_TRANSFORM_POP: {
        transformDepth = Math.max(0, transformDepth - 1);
        ctx.restore();
        break;
      }
      case OP_OPACITY_PUSH: {
        ctx.save();
        ctx.globalAlpha *= opFloats[fBase];
        break;
      }
      case OP_OPACITY_POP: {
        ctx.restore();
        break;
      }
    }
  }
}
