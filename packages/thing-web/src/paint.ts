import {
  CMD_CLIP_POP,
  CMD_CLIP_PUSH,
  CMD_EMBED,
  CMD_FILL_RECT,
  CMD_IMAGE,
  CMD_POLYGON,
  CMD_POLYLINE,
  CMD_STROKE_RECT,
  CMD_TEXT,
  type GlyphSource,
  type WebFrameLike,
} from "./wasm.js";

export interface Path2DLike {
  // Opaque handle passed to CanvasRenderingContext2D.fill(path).
}

export interface ImageLike {
  src: string;
  onload: ((ev: Event) => unknown) | null;
  onerror: ((ev: string | Event) => unknown) | null;
}

export interface Canvas2DContextLike<TImage = CanvasImageSource> {
  fillStyle: string | CanvasGradient | CanvasPattern;
  strokeStyle: string | CanvasGradient | CanvasPattern;
  lineWidth: number;
  clearRect(x: number, y: number, w: number, h: number): void;
  fillRect(x: number, y: number, w: number, h: number): void;
  strokeRect(x: number, y: number, w: number, h: number): void;
  beginPath(): void;
  closePath(): void;
  moveTo(x: number, y: number): void;
  lineTo(x: number, y: number): void;
  arcTo(x1: number, y1: number, x2: number, y2: number, radius: number): void;
  fill(path?: Path2DLike): void;
  stroke(): void;
  save(): void;
  restore(): void;
  clip(): void;
  setTransform(a: number, b: number, c: number, d: number, e: number, f: number): void;
  drawImage(image: TImage, dx: number, dy: number, dw: number, dh: number): void;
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

export interface FontGlyphCache {
  upem: number;
  paths: Map<number, Path2DLike | null>;
}

export type ImageCacheEntry<TImage extends ImageLike = HTMLImageElement> =
  | { status: "loading"; img: TImage }
  | { status: "ready"; img: TImage }
  | { status: "error"; img: TImage };

export interface PaintOptions<TImage extends ImageLike = HTMLImageElement> {
  dpr: number;
  cssWidth: number;
  cssHeight: number;
  createPath2D?: (svgPath: string) => Path2DLike;
  createImage?: () => TImage;
  onAssetLoad?: () => void;
  onEmbed?: (embed: EmbedCommand) => void;
}

export class PainterResources<TImage extends ImageLike = HTMLImageElement> {
  readonly glyphCache = new Map<number, FontGlyphCache>();
  readonly imageCache = new Map<string, ImageCacheEntry<TImage>>();
  private readonly decoder = new TextDecoder("utf-8");

  decodeString(bytes: Uint8Array, off: number, len: number): string {
    if (len === 0) return "";
    return this.decoder.decode(bytes.subarray(off, off + len));
  }

  clear(): void {
    this.glyphCache.clear();
    for (const entry of this.imageCache.values()) {
      entry.img.onload = null;
      entry.img.onerror = null;
    }
    this.imageCache.clear();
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

export function traceRoundedRect<TImage>(
  ctx: Canvas2DContextLike<TImage>,
  x: number,
  y: number,
  w: number,
  h: number,
  radius: number,
): void {
  const r = Math.max(0, Math.min(radius, w * 0.5, h * 0.5));
  ctx.beginPath();
  if (r <= 0) {
    ctx.moveTo(x, y);
    ctx.lineTo(x + w, y);
    ctx.lineTo(x + w, y + h);
    ctx.lineTo(x, y + h);
    ctx.closePath();
    return;
  }
  ctx.moveTo(x + r, y);
  ctx.arcTo(x + w, y, x + w, y + h, r);
  ctx.arcTo(x + w, y + h, x, y + h, r);
  ctx.arcTo(x, y + h, x, y, r);
  ctx.arcTo(x, y, x + w, y, r);
  ctx.closePath();
}

function defaultCreatePath2D(d: string): Path2DLike {
  return new Path2D(d);
}

function defaultCreateImage(): HTMLImageElement {
  return new Image();
}

export function paintFrame<TImage extends ImageLike = HTMLImageElement>(
  ctx: Canvas2DContextLike<TImage>,
  frame: WebFrameLike,
  glyphs: GlyphSource,
  resources: PainterResources<TImage>,
  options: PaintOptions<TImage>,
): void {
  const dpr = Number.isFinite(options.dpr) && options.dpr > 0 ? options.dpr : 1;
  const makePath = options.createPath2D ?? defaultCreatePath2D;
  const makeImage: () => TImage =
    options.createImage ?? (() => defaultCreateImage() as unknown as TImage);

  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, options.cssWidth, options.cssHeight);

  const count = frame.commands_len();
  if (count === 0) return;

  const kinds = frame.cmd_kinds();
  const colors = frame.cmd_colors();
  const floats = frame.cmd_floats();
  const spans = frame.cmd_spans();
  const glyphIds = frame.glyph_ids();
  const glyphXy = frame.glyph_xy();
  const pointsXy = frame.points_xy();
  const bytes = frame.bytes();

  for (let i = 0; i < count; i++) {
    const kind = kinds[i];
    const fBase = i * 6;
    const x = floats[fBase];
    const y = floats[fBase + 1];
    const w = floats[fBase + 2];
    const h = floats[fBase + 3];
    const radiusOrSize = floats[fBase + 4];
    const strokeWidth = floats[fBase + 5];

    const sBase = i * 4;
    const off1 = spans[sBase];
    const len1 = spans[sBase + 1];
    const off2 = spans[sBase + 2];
    const len2 = spans[sBase + 3];

    switch (kind) {
      case CMD_FILL_RECT: {
        ctx.fillStyle = rgbaCss(colors[i]);
        if (radiusOrSize > 0) {
          traceRoundedRect(ctx, x, y, w, h, radiusOrSize);
          ctx.fill();
        } else {
          ctx.fillRect(x, y, w, h);
        }
        break;
      }
      case CMD_STROKE_RECT: {
        ctx.strokeStyle = rgbaCss(colors[i]);
        ctx.lineWidth = strokeWidth;
        if (radiusOrSize > 0) {
          traceRoundedRect(ctx, x, y, w, h, radiusOrSize);
          ctx.stroke();
        } else {
          ctx.strokeRect(x, y, w, h);
        }
        break;
      }
      case CMD_TEXT: {
        if (len1 === 0) break;
        const fontId = off2;
        let fontEntry = resources.glyphCache.get(fontId);
        if (!fontEntry) {
          const upem = glyphs.font_upem(fontId);
          fontEntry = { upem, paths: new Map() };
          resources.glyphCache.set(fontId, fontEntry);
        }
        if (fontEntry.upem <= 0) break;

        const scale = radiusOrSize / fontEntry.upem;
        ctx.fillStyle = rgbaCss(colors[i]);

        for (let g = 0; g < len1; g++) {
          const idx = off1 + g;
          const glyphId = glyphIds[idx];
          let path = fontEntry.paths.get(glyphId);
          if (path === undefined) {
            const d = glyphs.glyph_outline(fontId, glyphId);
            path = d && d.length > 0 ? makePath(d) : null;
            fontEntry.paths.set(glyphId, path);
          }
          if (path !== null) {
            const gx = glyphXy[idx * 2];
            const gy = glyphXy[idx * 2 + 1];
            ctx.setTransform(
              dpr * scale,
              0,
              0,
              -dpr * scale,
              dpr * (x + gx),
              dpr * (y + gy),
            );
            ctx.fill(path);
          }
        }
        ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
        break;
      }
      case CMD_IMAGE: {
        const uri = resources.decodeString(bytes, off1, len1);
        if (uri.length === 0) break;
        let entry = resources.imageCache.get(uri);
        if (!entry) {
          const img = makeImage();
          const created: ImageCacheEntry<TImage> = { status: "loading", img };
          resources.imageCache.set(uri, created);
          img.onload = () => {
            if (resources.imageCache.get(uri) === created) {
              resources.imageCache.set(uri, { status: "ready", img });
              options.onAssetLoad?.();
            }
          };
          img.onerror = () => {
            if (resources.imageCache.get(uri) === created) {
              resources.imageCache.set(uri, { status: "error", img });
            }
          };
          img.src = uri;
          entry = resources.imageCache.get(uri);
        }
        if (entry && entry.status === "ready") {
          ctx.drawImage(entry.img, x, y, w, h);
        }
        break;
      }
      case CMD_CLIP_PUSH: {
        ctx.save();
        traceRoundedRect(ctx, x, y, w, h, radiusOrSize);
        ctx.clip();
        break;
      }
      case CMD_CLIP_POP: {
        ctx.restore();
        break;
      }
      case CMD_POLYLINE: {
        if (len1 < 2) break;
        ctx.strokeStyle = rgbaCss(colors[i]);
        ctx.lineWidth = strokeWidth;
        ctx.beginPath();
        const p0 = off1 * 2;
        ctx.moveTo(pointsXy[p0], pointsXy[p0 + 1]);
        for (let p = 1; p < len1; p++) {
          const pi = (off1 + p) * 2;
          ctx.lineTo(pointsXy[pi], pointsXy[pi + 1]);
        }
        ctx.stroke();
        break;
      }
      case CMD_POLYGON: {
        if (len1 < 3) break;
        ctx.fillStyle = rgbaCss(colors[i]);
        ctx.beginPath();
        const p0 = off1 * 2;
        ctx.moveTo(pointsXy[p0], pointsXy[p0 + 1]);
        for (let p = 1; p < len1; p++) {
          const pi = (off1 + p) * 2;
          ctx.lineTo(pointsXy[pi], pointsXy[pi + 1]);
        }
        ctx.closePath();
        ctx.fill();
        break;
      }
      case CMD_EMBED: {
        if (options.onEmbed) {
          const slotKind = resources.decodeString(bytes, off1, len1);
          const slotId = resources.decodeString(bytes, off2, len2);
          options.onEmbed({ rect: { x, y, w, h }, slotKind, slotId });
        }
        break;
      }
    }
  }
}
