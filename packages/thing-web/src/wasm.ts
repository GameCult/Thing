export const RENDER_IR_VERSION = 3;

export const OP_FILL_RECT = 0;
export const OP_STROKE_RECT = 1;
export const OP_POLYLINE = 2;
export const OP_POLYGON = 3;
export const OP_PATH = 4;
export const OP_TEXT = 5;
export const OP_IMAGE = 6;
export const OP_EMBED = 7;
export const OP_CLIP_PUSH = 8;
export const OP_CLIP_POP = 9;
export const OP_TRANSFORM_PUSH = 10;
export const OP_TRANSFORM_POP = 11;
export const OP_OPACITY_PUSH = 12;
export const OP_OPACITY_POP = 13;

export const PAINT_NONE = 0;
export const PAINT_SOLID = 1;
export const PAINT_GRADIENT = 2;

export const GRADIENT_LINEAR = 0;
export const GRADIENT_RADIAL = 1;

export const CAP_BUTT = 0;
export const CAP_SQUARE = 1;
export const CAP_ROUND = 2;

export const JOIN_MITER = 0;
export const JOIN_ROUND = 1;
export const JOIN_BEVEL = 2;

export const PATH_MOVE_TO = 0;
export const PATH_LINE_TO = 1;
export const PATH_QUAD_TO = 2;
export const PATH_CUBIC_TO = 3;
export const PATH_CLOSE = 4;
export const PATH_LINE = 5;
export const PATH_RECT = 6;
export const PATH_CIRCLE = 7;
export const PATH_ROUNDED_RECT = 8;
export const PATH_ARC = 9;

export const NO_INDEX = 0xffffffff;

export const EFFECT_OPEN_SURFACE = 0;
export const EFFECT_OPEN_EXTERNAL = 1;

export const CURSOR_DEFAULT = 0;
export const CURSOR_POINTER = 1;
export const CURSOR_TEXT = 2;
export const CURSOR_EW_RESIZE = 3;
export const CURSOR_NS_RESIZE = 4;
export const CURSOR_GRAB = 5;
export const CURSOR_GRABBING = 6;
export const CURSOR_MOVE = 7;
export const CURSOR_NOT_ALLOWED = 8;
export const CURSOR_CROSSHAIR = 9;
export const CURSOR_NESW_RESIZE = 10;
export const CURSOR_NWSE_RESIZE = 11;

export const BUTTON_MASK_PRIMARY = 1;
export const BUTTON_MASK_SECONDARY = 2;
export const BUTTON_MASK_MIDDLE = 4;

export const MOD_SHIFT = 1;
export const MOD_CTRL = 2;
export const MOD_ALT = 4;
export const MOD_META = 8;

export const BUTTON_PRIMARY = 0;
export const BUTTON_SECONDARY = 1;
export const BUTTON_MIDDLE = 2;

export const WHEEL_UNITS = 0;
export const WHEEL_LINES = 1;

export const KEY_CHAR = 0;
export const KEY_ENTER = 1;
export const KEY_TAB = 2;
export const KEY_BACKSPACE = 3;
export const KEY_DELETE = 4;
export const KEY_ESCAPE = 5;
export const KEY_LEFT = 6;
export const KEY_RIGHT = 7;
export const KEY_UP = 8;
export const KEY_DOWN = 9;
export const KEY_HOME = 10;
export const KEY_END = 11;
export const KEY_PAGE_UP = 12;
export const KEY_PAGE_DOWN = 13;
export const KEY_INSERT = 14;
export const KEY_F = 15;

export const STYLE_FLAG_BOLD = 1;
export const STYLE_FLAG_ITALIC = 2;
export const STYLE_FLAG_UNDERLINE = 4;

export const SYNTH_BOLD = 1;
export const SYNTH_ITALIC = 2;

export const COLR_CMD_PUSH_TRANSFORM = 0;
export const COLR_CMD_POP_TRANSFORM = 1;
export const COLR_CMD_PUSH_CLIP_GLYPH = 2;
export const COLR_CMD_PUSH_CLIP_BOX = 3;
export const COLR_CMD_POP_CLIP = 4;
export const COLR_CMD_FILL = 5;
export const COLR_CMD_FILL_GLYPH = 6;
export const COLR_CMD_PUSH_LAYER = 7;
export const COLR_CMD_POP_LAYER = 8;

export const COLR_BRUSH_SOLID = 0;
export const COLR_BRUSH_LINEAR = 1;
export const COLR_BRUSH_RADIAL = 2;
export const COLR_BRUSH_SWEEP = 3;

export const TRANSFORM_HAS_TRANSLATE = 1;
export const TRANSFORM_HAS_Z_ORDER = 2;
export const TRANSFORM_HAS_VISIBLE = 4;
export const TRANSFORM_HAS_ROTATION = 8;
export const TRANSFORM_HAS_SCALE = 16;

export interface NodeTransformUpdate {
  nodeId: string;
  translate?: readonly [number, number];
  rotationRad?: number;
  scaleX?: number;
  scaleY?: number;
  zOrder?: number;
  visible?: boolean;
}

export function setNodeTransforms(
  host: Pick<ThingWebLike, "set_node_transforms">,
  surfaceKey: string,
  updates: readonly NodeTransformUpdate[],
): void {
  if (!host.set_node_transforms) {
    throw new Error("ThingWeb host does not support set_node_transforms");
  }
  const n = updates.length;
  const ids: string[] = [];
  const flags = new Uint32Array(n);
  const txTy = new Float32Array(n * 2);
  const rotationRad = new Float32Array(n);
  const scaleXy = new Float32Array(n * 2);
  const zOrder = new Float64Array(n);
  const visible = new Uint8Array(n);
  for (let i = 0; i < n; i++) {
    const u = updates[i];
    if (u.nodeId.includes("\0")) {
      throw new Error(`nodeId ${JSON.stringify(u.nodeId)} must not contain NUL`);
    }
    ids.push(u.nodeId);
    let f = 0;
    if (u.translate !== undefined) {
      f |= TRANSFORM_HAS_TRANSLATE;
      txTy[i * 2] = u.translate[0];
      txTy[i * 2 + 1] = u.translate[1];
    }
    if (u.rotationRad !== undefined) {
      f |= TRANSFORM_HAS_ROTATION;
      rotationRad[i] = u.rotationRad;
    }
    if (u.scaleX !== undefined || u.scaleY !== undefined) {
      f |= TRANSFORM_HAS_SCALE;
      scaleXy[i * 2] = u.scaleX ?? 1.0;
      scaleXy[i * 2 + 1] = u.scaleY ?? 1.0;
    }
    if (u.zOrder !== undefined) {
      f |= TRANSFORM_HAS_Z_ORDER;
      zOrder[i] = u.zOrder;
    }
    if (u.visible !== undefined) {
      f |= TRANSFORM_HAS_VISIBLE;
      visible[i] = u.visible ? 1 : 0;
    }
    flags[i] = f;
  }
  host.set_node_transforms(surfaceKey, ids.join("\0"), flags, txTy, rotationRad, scaleXy, zOrder, visible);
}

export function clearNodeTransforms(
  host: Pick<ThingWebLike, "clear_node_transforms">,
  surfaceKey?: string,
  nodeIds?: readonly string[],
): void {
  if (!host.clear_node_transforms) {
    throw new Error("ThingWeb host does not support clear_node_transforms");
  }
  if (nodeIds !== undefined) {
    if (nodeIds.length === 0) return;
    for (const id of nodeIds) {
      if (id.includes("\0")) {
        throw new Error(`nodeId ${JSON.stringify(id)} must not contain NUL`);
      }
    }
    host.clear_node_transforms(surfaceKey, nodeIds.join("\0"));
    return;
  }
  host.clear_node_transforms(surfaceKey, undefined);
}

export function scrollTo(
  host: Pick<ThingWebLike, "scroll_to">,
  surfaceKey: string,
  nodeId: string,
  x: number,
  y: number,
): boolean {
  if (!host.scroll_to) {
    throw new Error("ThingWeb host does not support scroll_to");
  }
  return host.scroll_to(surfaceKey, nodeId, x, y);
}

export interface ThemeColorInput {
  name: string;
  rgba: number;
}

export interface ThemeTextStyleInput {
  name: string;
  rgba: number;
  fontId?: number | null;
  size: number;
  bold?: boolean;
  italic?: boolean;
  underline?: boolean;
}

export interface ThemeInput {
  scrollbar?: number;
  colors?: readonly ThemeColorInput[];
  styles?: readonly ThemeTextStyleInput[];
}

export function setTheme(host: Pick<ThingWebLike, "set_theme">, theme: ThemeInput): void {
  const scrollbar = theme.scrollbar ?? -1;
  if (!Number.isFinite(scrollbar)) {
    throw new RangeError("theme scrollbar must be finite");
  }

  const colors = theme.colors ?? [];
  const colorNames: string[] = [];
  const colorRgba = new Uint32Array(colors.length);
  for (let i = 0; i < colors.length; i++) {
    const c = colors[i];
    if (c.name.includes("\0")) {
      throw new Error(`theme color name ${JSON.stringify(c.name)} must not contain NUL`);
    }
    colorNames.push(c.name);
    colorRgba[i] = c.rgba >>> 0;
  }

  const styles = theme.styles ?? [];
  const styleNames: string[] = [];
  const styleRgba = new Uint32Array(styles.length);
  const styleFonts = new Int32Array(styles.length);
  const styleSizes = new Float32Array(styles.length);
  const styleFlags = new Uint8Array(styles.length);
  for (let i = 0; i < styles.length; i++) {
    const s = styles[i];
    if (s.name.includes("\0")) {
      throw new Error(`theme style name ${JSON.stringify(s.name)} must not contain NUL`);
    }
    if (!Number.isFinite(s.size) || s.size <= 0) {
      throw new RangeError(`theme style ${JSON.stringify(s.name)} size must be finite and positive`);
    }
    styleNames.push(s.name);
    styleRgba[i] = s.rgba >>> 0;
    styleFonts[i] = s.fontId !== undefined && s.fontId !== null ? s.fontId | 0 : -1;
    styleSizes[i] = s.size;
    let flags = 0;
    if (s.bold) flags |= STYLE_FLAG_BOLD;
    if (s.italic) flags |= STYLE_FLAG_ITALIC;
    if (s.underline) flags |= STYLE_FLAG_UNDERLINE;
    styleFlags[i] = flags;
  }

  host.set_theme(
    scrollbar,
    colorNames.join("\0"),
    colorRgba,
    styleNames.join("\0"),
    styleRgba,
    styleFonts,
    styleSizes,
    styleFlags,
  );
}

export interface WebHostHintsLike {
  readonly wants_pointer: boolean;
  readonly wants_wheel: boolean;
  readonly wants_pointer_handler: boolean;
  readonly over_surface?: boolean;
  readonly wants_keyboard: boolean;
  readonly cursor_shape: number;
  readonly dragging?: boolean;
  readonly drag_over_surface?: boolean;
  free?(): void;
}

export interface WebConfirmingLike {
  readonly surface: string;
  readonly node: string;
  readonly command: string;
  readonly text: string;
  free?(): void;
}

export interface WebFrameLike {
  version(): number;
  ops_len(): number;
  op_kinds(): Uint32Array;
  op_data(): Uint32Array;
  op_floats(): Float32Array;
  text_meta?(): Uint32Array;
  glyph_ids(): Uint32Array;
  glyph_xy(): Float32Array;
  points_xy(): Float32Array;
  path_kinds(): Uint32Array;
  path_flags(): Uint32Array;
  path_floats(): Float32Array;
  gradient_kinds(): Uint32Array;
  gradient_floats(): Float32Array;
  gradient_spans(): Uint32Array;
  stop_offsets(): Float32Array;
  stop_colors(): Uint32Array;
  shadow_floats(): Float32Array;
  shadow_colors(): Uint32Array;
  axis_tags(): Uint32Array;
  axis_values(): Float32Array;
  bytes(): Uint8Array;
  outbound_spans(): Uint32Array;
  effect_kinds(): Uint32Array;
  effect_spans(): Uint32Array;
  diag_codes(): Uint32Array;
  diag_spans(): Uint32Array;
  has_next_wake(): boolean;
  next_wake_ms(): number;
  has_clipboard(): boolean;
  clipboard_text(): string;
  wants_pointer(): boolean;
  wants_wheel?(): boolean;
  wants_pointer_handler?(): boolean;
  over_surface?(): boolean;
  dragging?(): boolean;
  drag_over_surface?(): boolean;
  active_drag_payload?(): string;
  wants_keyboard(): boolean;
  cursor_shape(): number;
  is_confirming(): boolean;
  ime_active(): boolean;
  ime_multiline(): boolean;
  ime_caret_x(): number;
  ime_caret_y(): number;
  ime_caret_w(): number;
  ime_caret_h(): number;
  ime_node(): string;
  ime_text(): string;
  ime_selection_start(): number;
  ime_selection_end(): number;
  ime_has_composition(): boolean;
  ime_composition_start(): number;
  ime_composition_end(): number;
  free?(): void;
}

export interface WebBitmapGlyphLike {
  width(): number;
  height(): number;
  rgba(): Uint8Array;
  bearing_x(): number;
  bearing_y(): number;
  inner_bearing_x(): number;
  inner_bearing_y(): number;
  ppem_x(): number;
  ppem_y(): number;
  upem(): number;
  origin_bottom_left(): boolean;
  free?(): void;
}

export interface WebColorGlyphLike {
  upem(): number;
  cmd_kinds(): Uint32Array;
  cmd_u32(): Uint32Array;
  cmd_floats(): Float32Array;
  brush_kinds(): Uint32Array;
  brush_data(): Uint32Array;
  brush_floats(): Float32Array;
  stop_offsets(): Float32Array;
  stop_colors(): Uint32Array;
  strings(): Uint8Array;
  free?(): void;
}

export interface GlyphSource {
  font_upem(font_id: number): number;
  glyph_outline(font_id: number, glyph_id: number): string | undefined;
  glyph_outline_varied?(
    font_id: number,
    glyph_id: number,
    axis_tags: Uint32Array,
    axis_values: Float32Array,
  ): string | undefined;
  bitmap_glyph?(font_id: number, glyph_id: number, ppem: number): WebBitmapGlyphLike | undefined;
  color_glyph?(
    font_id: number,
    glyph_id: number,
    palette: number,
    fg_rgba: number,
    axis_tags: Uint32Array,
    axis_values: Float32Array,
  ): WebColorGlyphLike | undefined;
}

export interface ThingWebLike extends GlyphSource {
  register_font(bytes: Uint8Array, wght: number, wdth: number, slnt: number): number;
  register_face?(bytes: Uint8Array, face_index: number): number;
  register_font_variant?(
    base_font_id: number,
    bold: boolean,
    italic: boolean,
    bytes: Uint8Array,
    face_index: number,
  ): number;
  set_font_fallback?(font_ids: Uint32Array, inherit_axes: boolean): void;
  set_text_change_debounce_ms?(ms: number): void;
  set_stream_timeout_ms?(ms: number): void;
  set_theme(
    scrollbar: number,
    color_names: string,
    color_rgba: Uint32Array,
    style_names: string,
    style_rgba: Uint32Array,
    style_fonts: Int32Array,
    style_sizes: Float32Array,
    style_flags: Uint8Array,
  ): void;
  apply_ws_frame(bytes: Uint8Array): boolean;
  fail_disconnected_invocation?(invocation_bytes: Uint8Array, reason: string): boolean;
  reset_store(): void;
  show_surface_key(key: string): void;
  clear_surface(): void;
  clear_focus?(): void;
  reset_drafts?(): void;
  would_start_pointer_press?(x: number, y: number, button: number, fresh: boolean): boolean;
  wants_wheel_delta?(x: number, y: number, dx: number, dy: number): boolean;
  scroll_to?(surface_key: string, node_id: string, x: number, y: number): boolean;
  set_node_transforms?(
    surface_key: string,
    ids_nul: string,
    flags: Uint32Array,
    tx_ty: Float32Array,
    rotation_rad: Float32Array,
    scale_x_y: Float32Array,
    z_order: Float64Array,
    visible: Uint8Array,
  ): void;
  clear_node_transforms?(surface_key?: string | null, ids_nul?: string | null): void;
  push_key(key_kind: number, key_code: number, modifiers: number, repeat: boolean): void;
  push_text(text: string): void;
  push_compose(text: string, has_cursor: boolean, cursor_start_utf16: number, cursor_end_utf16: number): void;
  push_pointer_down(x: number, y: number, button: number, modifiers: number): void;
  push_pointer_move(x: number, y: number, buttons: number, modifiers: number): void;
  push_pointer_up(x: number, y: number, button: number, modifiers: number): void;
  push_pointer_cancel(): void;
  push_cursor_left(): void;
  push_wheel(x: number, y: number, dx: number, dy: number, wheel_unit: number, modifiers: number): void;
  push_focus(focused: boolean): void;
  host_hints_at?(x: number, y: number): WebHostHintsLike;
  active_drag_payload?(): string;
  confirm(accept: boolean, now_ms: number): void;
  confirming(): WebConfirmingLike | undefined;
  resume(resume_bytes: Uint8Array, now_ms: number): void;
  frame(now_ms: number, viewport_w: number, viewport_h: number, scale: number): WebFrameLike;
  free?(): void;
}
