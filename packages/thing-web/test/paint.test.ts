import assert from "node:assert/strict";
import fs from "node:fs";
import test from "node:test";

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
  decodeWsFrame,
  TAG_COMMAND_INVOCATION,
  type Canvas2DContextLike,
  type EmbedCommand,
  type GlyphSource,
  type ImageLike,
  type Path2DLike,
  PainterResources,
  paintFrame,
  resizeCanvasForDpr,
  type WebFrameLike,
} from "../src/index.js";

function packRgba(r: number, g: number, b: number, a: number): number {
  return (((r & 0xff) << 24) | ((g & 0xff) << 16) | ((b & 0xff) << 8) | (a & 0xff)) >>> 0;
}

class FakePath2D implements Path2DLike {
  constructor(readonly d: string) {}
}

class FakeImage implements ImageLike {
  src = "";
  onload: ((ev: Event) => unknown) | null = null;
  onerror: ((ev: string | Event) => unknown) | null = null;
}

interface CommandBuilder {
  kind: number;
  color?: number;
  x?: number;
  y?: number;
  w?: number;
  h?: number;
  radiusOrSize?: number;
  strokeWidth?: number;
  off1?: number;
  len1?: number;
  off2?: number;
  len2?: number;
}

function buildFrame(opts: {
  commands: CommandBuilder[];
  glyphIds?: number[];
  glyphXy?: number[];
  pointsXy?: number[];
  bytes?: Uint8Array;
}): WebFrameLike {
  const n = opts.commands.length;
  const kinds = new Uint32Array(n);
  const colors = new Uint32Array(n);
  const floats = new Float32Array(n * 6);
  const spans = new Uint32Array(n * 4);
  for (let i = 0; i < n; i++) {
    const c = opts.commands[i];
    kinds[i] = c.kind;
    colors[i] = c.color ?? 0;
    floats[i * 6] = c.x ?? 0;
    floats[i * 6 + 1] = c.y ?? 0;
    floats[i * 6 + 2] = c.w ?? 0;
    floats[i * 6 + 3] = c.h ?? 0;
    floats[i * 6 + 4] = c.radiusOrSize ?? 0;
    floats[i * 6 + 5] = c.strokeWidth ?? 0;
    spans[i * 4] = c.off1 ?? 0;
    spans[i * 4 + 1] = c.len1 ?? 0;
    spans[i * 4 + 2] = c.off2 ?? 0;
    spans[i * 4 + 3] = c.len2 ?? 0;
  }
  const gIds = new Uint32Array(opts.glyphIds ?? []);
  const gXy = new Float32Array(opts.glyphXy ?? []);
  const pXy = new Float32Array(opts.pointsXy ?? []);
  const bytes = opts.bytes ?? new Uint8Array(0);
  const emptyU32 = new Uint32Array(0);

  return {
    commands_len: () => n,
    cmd_kinds: () => kinds,
    cmd_colors: () => colors,
    cmd_floats: () => floats,
    cmd_spans: () => spans,
    glyph_ids: () => gIds,
    glyph_xy: () => gXy,
    points_xy: () => pXy,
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
  fillStyle: string | CanvasGradient | CanvasPattern = "";
  strokeStyle: string | CanvasGradient | CanvasPattern = "";
  lineWidth = 1;
  readonly log: Array<{ op: string; args: unknown[] }> = [];

  clearRect(x: number, y: number, w: number, h: number): void {
    this.log.push({ op: "clearRect", args: [x, y, w, h] });
  }
  fillRect(x: number, y: number, w: number, h: number): void {
    this.log.push({ op: "fillRect", args: [this.fillStyle, x, y, w, h] });
  }
  strokeRect(x: number, y: number, w: number, h: number): void {
    this.log.push({ op: "strokeRect", args: [this.strokeStyle, this.lineWidth, x, y, w, h] });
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
  arcTo(x1: number, y1: number, x2: number, y2: number, radius: number): void {
    this.log.push({ op: "arcTo", args: [x1, y1, x2, y2, radius] });
  }
  fill(path?: Path2DLike): void {
    this.log.push({ op: "fill", args: [this.fillStyle, path ?? null] });
  }
  stroke(): void {
    this.log.push({ op: "stroke", args: [this.strokeStyle, this.lineWidth] });
  }
  save(): void {
    this.log.push({ op: "save", args: [] });
  }
  restore(): void {
    this.log.push({ op: "restore", args: [] });
  }
  clip(): void {
    this.log.push({ op: "clip", args: [] });
  }
  setTransform(a: number, b: number, c: number, d: number, e: number, f: number): void {
    this.log.push({ op: "setTransform", args: [a, b, c, d, e, f] });
  }
  drawImage(image: ImageLike, dx: number, dy: number, dw: number, dh: number): void {
    this.log.push({ op: "drawImage", args: [image.src, dx, dy, dw, dh] });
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

test("paintFrame draws all 9 RenderCommands in order with HiDPI Y-flipped glyph transforms and balanced clips", () => {
  const enc = new TextEncoder();
  const uri = "asset://logo.png";
  const alt = "Logo";
  const slotKind = "webview";
  const slotId = "panel-1";
  const bytes = new Uint8Array(
    uri.length + alt.length + slotKind.length + slotId.length,
  );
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

  const frame = buildFrame({
    commands: [
      { kind: CMD_FILL_RECT, color: packRgba(10, 20, 30, 255), x: 1, y: 2, w: 100, h: 40, radiusOrSize: 6 },
      { kind: CMD_CLIP_PUSH, x: 10, y: 10, w: 80, h: 20, radiusOrSize: 4 },
      { kind: CMD_STROKE_RECT, color: packRgba(255, 0, 0, 255), x: 10, y: 10, w: 80, h: 20, strokeWidth: 2 },
      { kind: CMD_TEXT, color: packRgba(255, 255, 255, 255), x: 20, y: 15, radiusOrSize: 20, off1: 0, len1: 2, off2: 7 },
      { kind: CMD_IMAGE, x: 5, y: 5, w: 32, h: 32, off1: uriOff, len1: uriLen, off2: altOff, len2: altLen },
      { kind: CMD_POLYLINE, color: packRgba(0, 255, 0, 255), strokeWidth: 1.5, off1: 0, len1: 2 },
      { kind: CMD_POLYGON, color: packRgba(0, 0, 255, 255), off1: 2, len1: 3 },
      { kind: CMD_EMBED, x: 50, y: 60, w: 200, h: 100, off1: skOff, len1: skLen, off2: siOff, len2: siLen },
      { kind: CMD_CLIP_POP },
    ],
    glyphIds: [65, 32],
    glyphXy: [3, 16, 12, 16],
    pointsXy: [0, 0, 10, 10, 1, 1, 5, 1, 3, 6],
    bytes,
  });

  const outlineCalls: Array<[number, number]> = [];
  const glyphs: GlyphSource = {
    font_upem: (fid) => (fid === 7 ? 1000 : 0),
    glyph_outline: (fid, gid) => {
      outlineCalls.push([fid, gid]);
      return gid === 65 ? "M0,0 L100,700 Z" : undefined;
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

  // Verify zero fillText calls, balanced save/restore, rounded rect arcTo, and Y-flip matrix.
  assert.equal(ctx.log.filter((e) => e.op === "save").length, 1);
  assert.equal(ctx.log.filter((e) => e.op === "clip").length, 1);
  assert.equal(ctx.log.filter((e) => e.op === "restore").length, 1);
  assert.equal(ctx.log.filter((e) => e.op === "arcTo").length, 8); // 4 for FillRect radius>0, 4 for ClipPush radius>0
  assert.deepEqual(embeds, [{ rect: { x: 50, y: 60, w: 200, h: 100 }, slotKind: "webview", slotId: "panel-1" }]);

  // Glyph 65 matrix: dpr=2, s = 20/1000 = 0.02 -> (0.04, 0, 0, -0.04, 2*(20+3)=46, 2*(15+16)=62)
  const transforms = ctx.log.filter((e) => e.op === "setTransform").map((e) => e.args);
  assert.deepEqual(transforms[0], [2, 0, 0, 2, 0, 0]);
  assert.equal(transforms[1][0], 2 * 0.02);
  assert.equal(transforms[1][3], -2 * 0.02);
  assert.equal(transforms[1][4], 46);
  assert.equal(transforms[1][5], 62);
  // Base transform restored after Text command.
  assert.deepEqual(transforms[2], [2, 0, 0, 2, 0, 0]);
  assert.equal(ctx.log.filter((e) => e.op === "fill").length, 3); // 1 rounded fillRect + 1 non-empty glyph (space skipped) + 1 polygon
  assert.equal(ctx.log.filter((e) => e.op === "drawImage").length, 0);

  // Trigger Image onload -> second paint draws image and hits Path2D & null-space caches!
  assert.equal(createdImages.length, 1);
  assert.equal(createdImages[0].src, uri);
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
    [7, 65],
    [7, 32],
  ]);
  assert.deepEqual(
    ctx2.log.filter((e) => e.op === "drawImage").map((e) => e.args),
    [[uri, 5, 5, 32, 32]],
  );
});

test("image error state stops retries on subsequent paints", () => {
  const enc = new TextEncoder();
  const uri = enc.encode("asset://broken.png");
  const frame = buildFrame({
    commands: [{ kind: CMD_IMAGE, x: 0, y: 0, w: 16, h: 16, off1: 0, len1: uri.length }],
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
    commands: [{ kind: CMD_TEXT, color: packRgba(255, 255, 255, 255), x: 10, y: 20, radiusOrSize: 16, off1: 0, len1: 1, off2: 0 }],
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
  fontId: number;
  fontUpem: number;
  glyphOutlines: Record<string, string>;
  cmdKinds: number[];
  cmdColors: number[];
  cmdFloats: number[];
  cmdSpans: number[];
  glyphIds: number[];
  glyphXy: number[];
  pointsXy: number[];
  bytes: number[];
  outboundSpans: number[];
  imeActive: boolean;
  imeNode: string;
  imeText: string;
  cursorShape: number;
}

test("real Rust-emitted WebFrame paints fill/stroke/clip/text/image and decodes 0x10 outbound invocation", () => {
  const fixturePath = new URL("../../test/fixtures/real-webframe.json", import.meta.url);
  const raw = JSON.parse(fs.readFileSync(fixturePath, "utf8")) as RealWebFrameFixture;

  const cmdKinds = new Uint32Array(raw.cmdKinds);
  const cmdColors = new Uint32Array(raw.cmdColors);
  const cmdFloats = new Float32Array(raw.cmdFloats);
  const cmdSpans = new Uint32Array(raw.cmdSpans);
  const glyphIds = new Uint32Array(raw.glyphIds);
  const glyphXy = new Float32Array(raw.glyphXy);
  const pointsXy = new Float32Array(raw.pointsXy);
  const bytes = new Uint8Array(raw.bytes);
  const outboundSpans = new Uint32Array(raw.outboundSpans);
  const emptyU32 = new Uint32Array(0);

  const frame: WebFrameLike = {
    commands_len: () => cmdKinds.length,
    cmd_kinds: () => cmdKinds,
    cmd_colors: () => cmdColors,
    cmd_floats: () => cmdFloats,
    cmd_spans: () => cmdSpans,
    glyph_ids: () => glyphIds,
    glyph_xy: () => glyphXy,
    points_xy: () => pointsXy,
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

  const glyphs: GlyphSource = {
    font_upem: (fid) => (fid === raw.fontId ? raw.fontUpem : 0),
    glyph_outline: (fid, gid) => (fid === raw.fontId ? raw.glyphOutlines[String(gid)] : undefined),
  };

  const images: FakeImage[] = [];
  const resources = new PainterResources<FakeImage>();
  const ctx = new RecordingContext();
  paintFrame(ctx, frame, glyphs, resources, {
    dpr: 2,
    cssWidth: 320,
    cssHeight: 180,
    createPath2D: (d) => new FakePath2D(d),
    createImage: () => {
      const img = new FakeImage();
      images.push(img);
      return img;
    },
  });

  assert.equal(images.length, 1);
  assert.equal(images[0].src, "asset://ygg.dash/logo.png");
  assert.ok(ctx.log.some((e) => e.op === "save"));
  assert.ok(ctx.log.some((e) => e.op === "clip"));
  assert.ok(ctx.log.some((e) => e.op === "restore"));
  assert.ok(ctx.log.some((e) => e.op === "fill" && e.args[1] instanceof FakePath2D));
  assert.equal(ctx.log.filter((e) => e.op === "save").length, ctx.log.filter((e) => e.op === "restore").length);

  // Trigger image ready and repaint -> drawImage fires for the catalog asset URI.
  images[0].onload?.({} as Event);
  const ctx2 = new RecordingContext();
  paintFrame(ctx2, frame, glyphs, resources, {
    dpr: 2,
    cssWidth: 320,
    cssHeight: 180,
    createPath2D: (d) => new FakePath2D(d),
    createImage: () => {
      throw new Error("should reuse cached image");
    },
  });
  assert.equal(
    ctx2.log.filter((e) => e.op === "drawImage" && e.args[0] === "asset://ygg.dash/logo.png").length,
    1,
  );

  // Verify outbound 0x10 frame decodes with ThingWsClient wire codec.
  assert.equal(outboundSpans.length, 2);
  const wsBytes = bytes.slice(outboundSpans[0], outboundSpans[0] + outboundSpans[1]);
  const decoded = decodeWsFrame(wsBytes);
  assert.equal(decoded.tag, TAG_COMMAND_INVOCATION);
  if (decoded.tag === TAG_COMMAND_INVOCATION) {
    assert.equal(decoded.providerId, "ygg.dash");
    assert.ok(decoded.payload.length > 0);
  }
});
