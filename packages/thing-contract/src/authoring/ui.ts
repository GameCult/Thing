import { EMPTY_PAYLOAD_SCHEMA } from "../wire";
import { surfaceKey } from "../keys";
import {
  assertCharKey,
  assertCount,
  assertFiniteF64,
  assertNonNegF64,
  assertOpacity,
  type Anchor,
  type Arg,
  type Bind,
  type Border,
  type BoxStyle,
  type CollectionSource,
  type ColorRef,
  type CommandDecl,
  type CompositionDocument,
  type CompositionRef,
  type ContentAlign,
  type CornerRadii,
  type CursorIcon,
  type DimensionVal,
  type Direction,
  type Display,
  type DragConfig,
  type DropShadow,
  type Edges,
  type FillPaint,
  type FlexWrap,
  type FontAxis,
  type FontFeature,
  type GridAutoFlow,
  type HitMode,
  type ImageFit,
  type InputKind,
  type InsetVal,
  type InteractionStyles,
  type ItemAlign,
  type KeyModifiers,
  type MemberPath,
  type Node,
  type NodeCommon,
  type OptionList,
  type Overflow,
  type Paint,
  type ParamDecl,
  type ParamKind,
  type PathOp,
  type PlotMark,
  type PlotSeries,
  type Position,
  type Role,
  type SelectOption,
  type ShortcutDecl,
  type ShortcutKey,
  type Size2,
  type StaticBorder,
  type StaticCornerRadii,
  type StaticDropShadow,
  type StrokeCap,
  type StrokeJoin,
  type StyleClass,
  type StyleOverride,
  type SurfaceDocument,
  type TextSpan,
  type TranslateVal,
  type WidgetManifest,
  type WidgetSpan,
} from "../gen/index";
import {
  createStateRef,
  toColorVal,
  toCommandRef,
  toDim,
  toFillPaint,
  toStaticFillPaint,
  toValBool,
  toValF64,
  toValOpacity,
  toValString,
  type ColorInput,
  type CommandInput,
  type DimInput,
  type FillInput,
  type ParamRef,
  type SeriesInput,
  type StaticFillInput,
  type ValBoolInput,
  type ValF64Input,
  type ValOpacityInput,
  type ValStringInput,
} from "./state";

const AUTO_ID = "__thing_auto_id__";

export type CursorName =
  | "default"
  | "pointer"
  | "text"
  | "ew-resize"
  | "ns-resize"
  | "grab"
  | "grabbing"
  | "move"
  | "not-allowed"
  | "crosshair"
  | "nesw-resize"
  | "nwse-resize";

export type HitModeName = "auto" | "ignore" | "dropTarget";

const CURSOR_MAP: Record<CursorName, CursorIcon> = {
  default: { kind: "Default" },
  pointer: { kind: "Pointer" },
  text: { kind: "Text" },
  "ew-resize": { kind: "EwResize" },
  "ns-resize": { kind: "NsResize" },
  grab: { kind: "Grab" },
  grabbing: { kind: "Grabbing" },
  move: { kind: "Move" },
  "not-allowed": { kind: "NotAllowed" },
  crosshair: { kind: "Crosshair" },
  "nesw-resize": { kind: "NeswResize" },
  "nwse-resize": { kind: "NwseResize" },
};

const HIT_MODE_MAP: Record<HitModeName, HitMode> = {
  auto: { kind: "Auto" },
  ignore: { kind: "Ignore" },
  dropTarget: { kind: "DropTarget" },
};

export interface StyleOverrideInput {
  readonly bg?: StaticFillInput;
  readonly border?: { readonly width: number; readonly fill: StaticFillInput };
  readonly radius?: number | readonly [number, number, number, number];
  readonly shadow?: { readonly offsetX: number; readonly offsetY: number; readonly blurPx: number; readonly color: ColorRef };
  readonly opacity?: number;
  readonly textColor?: ColorRef;
  readonly pathFill?: StaticFillInput;
  readonly pathStrokePaint?: StaticFillInput;
  readonly cursor?: CursorName;
}

export type TranslateInput =
  | TranslateVal
  | readonly [ValF64Input, ValF64Input]
  | { readonly x: ValF64Input; readonly y: ValF64Input };

export interface DragInput {
  readonly payload: ValStringInput;
  readonly onDrop: CommandInput;
  readonly hideOffSurface?: boolean;
  readonly thresholdPx?: number;
  readonly ghostOpacity?: number | null;
  readonly onDragStart?: CommandInput | null;
  readonly onCancel?: CommandInput | null;
}

export interface NodeCommonInput {
  readonly id?: string;
  readonly visible?: ValBoolInput;
  readonly opacity?: ValOpacityInput;
  readonly a11yLabel?: ValStringInput;
  readonly tooltip?: ValStringInput;
  readonly hitMode?: HitModeName;
  readonly cursor?: CursorName;
  readonly hover?: StyleOverrideInput;
  readonly active?: StyleOverrideInput;
  readonly focus?: StyleOverrideInput;
  readonly disabled?: StyleOverrideInput;
  readonly dragOver?: StyleOverrideInput;
  readonly dragging?: StyleOverrideInput;
  readonly selectedStyle?: StyleOverrideInput;
  readonly translate?: TranslateInput;
  readonly zOrder?: ValF64Input;
  readonly drag?: DragConfig | DragInput;
  readonly selected?: ValBoolInput;
  readonly styleClass?: string | null;
}

export interface StyleClassInput {
  readonly base?: StyleOverrideInput;
  readonly hover?: StyleOverrideInput;
  readonly active?: StyleOverrideInput;
  readonly focus?: StyleOverrideInput;
  readonly disabled?: StyleOverrideInput;
  readonly dragOver?: StyleOverrideInput;
  readonly dragging?: StyleOverrideInput;
  readonly selected?: StyleOverrideInput;
}

export type EdgesInput =
  | DimInput
  | readonly [DimInput, DimInput]
  | readonly [DimInput, DimInput, DimInput, DimInput];

export interface InsetInput {
  readonly top?: DimInput | null;
  readonly right?: DimInput | null;
  readonly bottom?: DimInput | null;
  readonly left?: DimInput | null;
}

export type RadiusInput =
  | ValF64Input
  | readonly [ValF64Input, ValF64Input, ValF64Input, ValF64Input];

export interface BoxInput extends NodeCommonInput {
  readonly display?: Display["kind"];
  readonly direction?: Direction["kind"];
  readonly wrap?: FlexWrap["kind"];
  readonly gap?: DimInput | readonly [DimInput, DimInput];
  readonly padding?: EdgesInput;
  readonly margin?: EdgesInput;
  readonly width?: DimInput;
  readonly height?: DimInput;
  readonly minWidth?: DimInput;
  readonly minHeight?: DimInput;
  readonly maxWidth?: DimInput;
  readonly maxHeight?: DimInput;
  readonly position?: Position["kind"];
  readonly inset?: InsetInput;
  readonly overflow?: Overflow["kind"];
  readonly alignItems?: ItemAlign["kind"];
  readonly alignSelf?: ItemAlign["kind"];
  readonly alignContent?: ContentAlign["kind"];
  readonly justifyContent?: ContentAlign["kind"];
  readonly grow?: number;
  readonly shrink?: number;
  readonly basis?: DimInput;
  readonly gridColumns?: readonly DimInput[];
  readonly gridRows?: readonly DimInput[];
  readonly gridAutoFlow?: GridAutoFlow["kind"];
  readonly gridAutoRows?: DimInput;
  readonly gridAutoFillMin?: DimInput;
  readonly gridColumnSpan?: number;
  readonly gridRowSpan?: number;
  readonly role?: Role["kind"];
  readonly bg?: FillInput;
  readonly border?: { readonly width: ValF64Input; readonly fill: FillInput };
  readonly radius?: RadiusInput;
  readonly shadow?: { readonly offsetX: ValF64Input; readonly offsetY: ValF64Input; readonly blurPx: ValF64Input; readonly color: ColorInput };
  readonly onPointer?: CommandInput;
  readonly onWheel?: CommandInput;
  readonly tooltipNode?: Node | null;
}

export interface TextSpanInput {
  readonly text: ValStringInput;
  readonly styleToken?: string | null;
  readonly color?: ColorInput | null;
  readonly bold?: boolean | null;
  readonly italic?: boolean | null;
  readonly underline?: boolean | null;
}

export interface TextInput extends NodeCommonInput {
  readonly styleToken?: string;
  readonly wrap?: boolean;
  readonly maxLines?: number | null;
  readonly selectable?: boolean;
  readonly ellipsis?: boolean | null;
  readonly axes?: readonly FontAxis[];
  readonly features?: readonly FontFeature[];
  readonly palette?: number | null;
  readonly spans?: readonly (TextSpan | TextSpanInput)[] | null;
}

export interface PlotSeriesInput {
  readonly series: SeriesInput;
  readonly mark?: PlotMark["kind"];
  readonly strokePaint?: FillInput | null;
  readonly fillPaint?: FillInput | null;
  readonly strokeWidth?: ValF64Input | null;
}

function toTextSpan(span: TextSpan | TextSpanInput): TextSpan {
  return {
    text: toValString(span.text),
    styleToken: span.styleToken ?? null,
    color: span.color != null ? toColorVal(span.color) : null,
    bold: span.bold ?? null,
    italic: span.italic ?? null,
    underline: span.underline ?? null,
  };
}

function isBuiltPlotSeries(s: PlotSeries | PlotSeriesInput): s is PlotSeries {
  return typeof (s as PlotSeries).mark === "object" && (s as PlotSeries).mark !== null;
}

function toPlotSeries(s: PlotSeries | PlotSeriesInput): PlotSeries {
  if (isBuiltPlotSeries(s)) return s;
  return {
    series: s.series,
    mark: { kind: s.mark ?? "Line" },
    strokePaint: s.strokePaint != null ? toFillPaint(s.strokePaint) : null,
    fillPaint: s.fillPaint != null ? toFillPaint(s.fillPaint) : null,
    strokeWidth: s.strokeWidth != null ? toValF64(s.strokeWidth) : null,
  };
}

export interface PathStrokeInput {
  readonly width: number;
  readonly paint: FillInput;
  readonly cap?: "butt" | "square" | "round";
  readonly join?: "miter" | "round" | "bevel";
  readonly miterLimit?: number;
}

export interface PathInput extends NodeCommonInput {
  readonly width: number;
  readonly height: number;
  readonly ops: readonly PathOp[];
  readonly cacheKey?: number | bigint | null;
  readonly fill?: FillInput;
  readonly stroke?: PathStrokeInput;
  readonly shadow?: { readonly offsetX: ValF64Input; readonly offsetY: ValF64Input; readonly blurPx: ValF64Input; readonly color: ColorInput };
  readonly onPointer?: CommandInput;
  readonly onWheel?: CommandInput;
  readonly tooltipNode?: Node | null;
}

export type CommandDeclInput =
  | string
  | {
      readonly id: string;
      readonly payloadSchema?: string;
      readonly captures?: readonly string[];
      readonly confirm?: string | null;
    };

export interface ShortcutDeclInput {
  readonly key: ShortcutKey | string;
  readonly command: string;
  readonly modifiers?: Partial<KeyModifiers>;
  readonly allowRepeat?: boolean;
}

export interface SurfaceInput {
  readonly providerId: string;
  readonly label: string;
  readonly version: number | bigint;
  readonly title: string;
  readonly root: Node;
  readonly commands?: readonly CommandDeclInput[];
  readonly shortcuts?: readonly ShortcutDeclInput[];
  readonly styles?: readonly (StyleClass | (StyleClassInput & { readonly name: string }))[] | Record<string, StyleClassInput>;
}

export interface CompositionInput {
  readonly publisher: string;
  readonly name: string;
  readonly version: number | bigint;
  readonly params: readonly ParamDecl[];
  readonly body: Node;
}

function resolveCursor(cursor?: CursorName): CursorIcon {
  if (cursor === undefined) return { kind: "Default" };
  const mapped = CURSOR_MAP[cursor];
  if (!mapped) throw new Error(`Unknown CursorName: ${String(cursor)}`);
  return mapped;
}

function resolveHitMode(mode?: HitModeName): HitMode {
  if (mode === undefined) return { kind: "Auto" };
  const mapped = HIT_MODE_MAP[mode];
  if (!mapped) throw new Error(`Unknown HitModeName: ${String(mode)}`);
  return mapped;
}

function buildStyleOverride(input: StyleOverrideInput): StyleOverride {
  let radii: StaticCornerRadii | null = null;
  if (input.radius !== undefined) {
    if (typeof input.radius === "number") {
      const r = assertNonNegF64(input.radius);
      radii = { tl: r, tr: r, br: r, bl: r };
    } else {
      radii = {
        tl: assertNonNegF64(input.radius[0]),
        tr: assertNonNegF64(input.radius[1]),
        br: assertNonNegF64(input.radius[2]),
        bl: assertNonNegF64(input.radius[3]),
      };
    }
  }
  const border: StaticBorder | null = input.border
    ? { fill: toStaticFillPaint(input.border.fill), width: assertNonNegF64(input.border.width) }
    : null;
  const shadow: StaticDropShadow | null = input.shadow
    ? {
        offsetX: assertFiniteF64(input.shadow.offsetX),
        offsetY: assertFiniteF64(input.shadow.offsetY),
        blurPx: assertNonNegF64(input.shadow.blurPx),
        color: input.shadow.color,
      }
    : null;
  return {
    background: input.bg !== undefined ? toStaticFillPaint(input.bg) : null,
    border,
    radii,
    shadow,
    opacity: input.opacity !== undefined ? assertOpacity(input.opacity) : null,
    textColor: input.textColor ?? null,
    pathFill: input.pathFill !== undefined ? toStaticFillPaint(input.pathFill) : null,
    pathStrokePaint: input.pathStrokePaint !== undefined ? toStaticFillPaint(input.pathStrokePaint) : null,
    cursor: input.cursor !== undefined ? resolveCursor(input.cursor) : null,
  };
}

function resolveTranslate(input?: TranslateInput): TranslateVal | null {
  if (input === undefined) return null;
  if (Array.isArray(input)) {
    return { x: toValF64(input[0]), y: toValF64(input[1]) };
  }
  const obj = input as { readonly x: ValF64Input; readonly y: ValF64Input };
  return { x: toValF64(obj.x), y: toValF64(obj.y) };
}

function resolveDragConfig(input?: DragConfig | DragInput): DragConfig | null {
  if (input === undefined) return null;
  return {
    payload: toValString(input.payload),
    hideOffSurface: input.hideOffSurface ?? false,
    thresholdPx: assertNonNegF64(input.thresholdPx ?? 4.0),
    onDrop: toCommandRef(input.onDrop),
    ghostOpacity: input.ghostOpacity != null ? assertOpacity(input.ghostOpacity) : null,
    onDragStart: input.onDragStart != null ? toCommandRef(input.onDragStart) : null,
    onCancel: input.onCancel != null ? toCommandRef(input.onCancel) : null,
  };
}

function buildStates(input: {
  readonly hover?: StyleOverrideInput;
  readonly active?: StyleOverrideInput;
  readonly focus?: StyleOverrideInput;
  readonly disabled?: StyleOverrideInput;
  readonly dragOver?: StyleOverrideInput;
  readonly dragging?: StyleOverrideInput;
  readonly selected?: StyleOverrideInput;
}): InteractionStyles | null {
  return input.hover || input.active || input.focus || input.disabled || input.dragOver || input.dragging || input.selected
    ? {
        hover: input.hover ? buildStyleOverride(input.hover) : null,
        active: input.active ? buildStyleOverride(input.active) : null,
        focus: input.focus ? buildStyleOverride(input.focus) : null,
        disabled: input.disabled ? buildStyleOverride(input.disabled) : null,
        dragOver: input.dragOver ? buildStyleOverride(input.dragOver) : null,
        dragging: input.dragging ? buildStyleOverride(input.dragging) : null,
        selected: input.selected ? buildStyleOverride(input.selected) : null,
      }
    : null;
}

function buildStyleClass(name: string, input: StyleClassInput): StyleClass {
  return {
    name,
    base: input.base ? buildStyleOverride(input.base) : null,
    states: buildStates(input),
  };
}

function buildCommon(input: NodeCommonInput): NodeCommon {
  const states = buildStates({
    hover: input.hover,
    active: input.active,
    focus: input.focus,
    disabled: input.disabled,
    dragOver: input.dragOver,
    dragging: input.dragging,
    selected: input.selectedStyle,
  });

  return {
    id: input.id ?? AUTO_ID,
    visible: input.visible !== undefined ? toValBool(input.visible) : { kind: "Const", value: true },
    opacity: input.opacity !== undefined ? toValOpacity(input.opacity) : { kind: "Const", value: 1.0 },
    a11yLabel: input.a11yLabel !== undefined ? toValString(input.a11yLabel) : null,
    tooltip: input.tooltip !== undefined ? toValString(input.tooltip) : null,
    hitMode: resolveHitMode(input.hitMode),
    cursor: resolveCursor(input.cursor),
    states,
    translate: resolveTranslate(input.translate),
    zOrder: input.zOrder !== undefined ? toValF64(input.zOrder) : null,
    drag: resolveDragConfig(input.drag),
    selected: input.selected !== undefined ? toValBool(input.selected) : null,
    styleClass: input.styleClass ?? null,
  };
}

function zeroDim(): DimensionVal {
  return { kind: "Px", value: { kind: "Const", value: 0.0 } };
}

function resolveEdges(input?: EdgesInput): Edges {
  if (input === undefined) {
    const z = zeroDim();
    return { top: z, right: z, bottom: z, left: z };
  }
  if (Array.isArray(input)) {
    if (input.length === 2) {
      const v = toDim(input[0]);
      const h = toDim(input[1]);
      return { top: v, right: h, bottom: v, left: h };
    }
    return { top: toDim(input[0]), right: toDim(input[1]), bottom: toDim(input[2]), left: toDim(input[3]) };
  }
  const d = toDim(input as DimInput);
  return { top: d, right: d, bottom: d, left: d };
}

function resolveSize2(w?: DimInput, h?: DimInput, fallback: DimensionVal = { kind: "Auto" }): Size2 {
  return {
    width: w !== undefined ? toDim(w) : fallback,
    height: h !== undefined ? toDim(h) : fallback,
  };
}

function resolveRadii(input?: RadiusInput): CornerRadii {
  if (input === undefined) {
    const z = { kind: "Const", value: 0.0 } as const;
    return { tl: z, tr: z, br: z, bl: z };
  }
  if (Array.isArray(input)) {
    return {
      tl: toValF64(input[0]),
      tr: toValF64(input[1]),
      br: toValF64(input[2]),
      bl: toValF64(input[3]),
    };
  }
  const v = toValF64(input as ValF64Input);
  return { tl: v, tr: v, br: v, bl: v };
}

function resolveDropShadow(
  input?: { readonly offsetX: ValF64Input; readonly offsetY: ValF64Input; readonly blurPx: ValF64Input; readonly color: ColorInput },
): DropShadow | null {
  if (!input) return null;
  return {
    offsetX: toValF64(input.offsetX),
    offsetY: toValF64(input.offsetY),
    blurPx: toValF64(input.blurPx),
    color: toColorVal(input.color),
  };
}

function buildBox(
  defaultDisplay: Display["kind"],
  defaultDirection: Direction["kind"],
  props: BoxInput,
  children: readonly Node[],
): Node {
  const gapSize =
    props.gap === undefined
      ? { width: zeroDim(), height: zeroDim() }
      : Array.isArray(props.gap)
        ? { width: toDim(props.gap[0]), height: toDim(props.gap[1]) }
        : { width: toDim(props.gap as DimInput), height: toDim(props.gap as DimInput) };

  const inset: InsetVal = props.inset
    ? {
        top: props.inset.top != null ? toDim(props.inset.top) : null,
        right: props.inset.right != null ? toDim(props.inset.right) : null,
        bottom: props.inset.bottom != null ? toDim(props.inset.bottom) : null,
        left: props.inset.left != null ? toDim(props.inset.left) : null,
      }
    : { top: null, right: null, bottom: null, left: null };

  const style: BoxStyle = {
    display: { kind: props.display ?? defaultDisplay },
    direction: { kind: props.direction ?? defaultDirection },
    wrap: { kind: props.wrap ?? "NoWrap" },
    gap: gapSize,
    padding: resolveEdges(props.padding),
    margin: resolveEdges(props.margin),
    size: resolveSize2(props.width, props.height),
    minSize: resolveSize2(props.minWidth, props.minHeight),
    maxSize: resolveSize2(props.maxWidth, props.maxHeight),
    position: { kind: props.position ?? "Relative" },
    inset,
    overflow: { kind: props.overflow ?? "Visible" },
    alignItems: { kind: props.alignItems ?? "Stretch" },
    alignSelf: { kind: props.alignSelf ?? "Auto" },
    alignContent: { kind: props.alignContent ?? "Auto" },
    justifyContent: { kind: props.justifyContent ?? "Start" },
    grow: assertNonNegF64(props.grow ?? 0.0),
    shrink: assertNonNegF64(props.shrink ?? 1.0),
    basis: props.basis !== undefined ? toDim(props.basis) : { kind: "Auto" },
    gridColumns: (props.gridColumns ?? []).map(toDim),
    gridRows: (props.gridRows ?? []).map(toDim),
    gridAutoFlow: { kind: props.gridAutoFlow ?? "Row" },
    gridAutoRows: props.gridAutoRows !== undefined ? toDim(props.gridAutoRows) : { kind: "Auto" },
    gridAutoFillMin: props.gridAutoFillMin !== undefined ? toDim(props.gridAutoFillMin) : { kind: "Auto" },
    gridColumnSpan: assertCount(props.gridColumnSpan ?? 1),
    gridRowSpan: assertCount(props.gridRowSpan ?? 1),
  };

  const paint: Paint = {
    background: props.bg !== undefined ? toFillPaint(props.bg) : null,
    border: props.border ? { fill: toFillPaint(props.border.fill), width: toValF64(props.border.width) } : null,
    radii: resolveRadii(props.radius),
    shadow: resolveDropShadow(props.shadow),
  };

  return {
    kind: "Box",
    common: buildCommon(props),
    style,
    paint,
    role: { kind: props.role ?? "Group" },
    children,
    onPointer: props.onPointer !== undefined ? toCommandRef(props.onPointer) : null,
    onWheel: props.onWheel !== undefined ? toCommandRef(props.onWheel) : null,
    tooltipNode: props.tooltipNode ?? null,
  };
}

function makeContainer(
  defaultDisplay: Display["kind"],
  defaultDirection: Direction["kind"],
): (propsOrChildren?: BoxInput | readonly Node[], children?: readonly Node[]) => Node {
  return (propsOrChildren, children) => {
    if (Array.isArray(propsOrChildren)) {
      return buildBox(defaultDisplay, defaultDirection, {}, propsOrChildren);
    }
    return buildBox(defaultDisplay, defaultDirection, (propsOrChildren as BoxInput) ?? {}, children ?? []);
  };
}

const SPECIAL_KEYS = new Set([
  "Space", "Enter", "Escape", "Left", "Right", "Up", "Down",
  "Home", "End", "PageUp", "PageDown", "Backspace", "Delete", "Insert", "Tab",
]);

function resolveShortcutKey(key: ShortcutKey | string): ShortcutKey {
  if (typeof key !== "string") return key;
  if (SPECIAL_KEYS.has(key)) return { kind: key } as ShortcutKey;
  if (/^F([1-9]|1\d|2[0-4])$/.test(key)) {
    return { kind: "F", number: Number.parseInt(key.slice(1), 10) };
  }
  return { kind: "Char", ch: assertCharKey(key) };
}

function resolveAutoIdsPreOrder(node: Node, nextId: () => string): Node {
  const resolveCommon = (common: NodeCommon): NodeCommon =>
    common.id === AUTO_ID ? { ...common, id: nextId() } : common;

  switch (node.kind) {
    case "Box": {
      const common = resolveCommon(node.common);
      const children = node.children.map((c) => resolveAutoIdsPreOrder(c, nextId));
      const tooltipNode = node.tooltipNode ? resolveAutoIdsPreOrder(node.tooltipNode, nextId) : null;
      return { ...node, common, children, tooltipNode };
    }
    case "Button": {
      const common = resolveCommon(node.common);
      const content = node.content.map((c) => resolveAutoIdsPreOrder(c, nextId));
      const tooltipNode = node.tooltipNode ? resolveAutoIdsPreOrder(node.tooltipNode, nextId) : null;
      return { ...node, common, content, tooltipNode };
    }
    case "Image": {
      const common = resolveCommon(node.common);
      const tooltipNode = node.tooltipNode ? resolveAutoIdsPreOrder(node.tooltipNode, nextId) : null;
      return { ...node, common, tooltipNode };
    }
    case "Path": {
      const common = resolveCommon(node.common);
      const tooltipNode = node.tooltipNode ? resolveAutoIdsPreOrder(node.tooltipNode, nextId) : null;
      return { ...node, common, tooltipNode };
    }
    case "Repeat": {
      const common = resolveCommon(node.common);
      const template = resolveAutoIdsPreOrder(node.template, nextId);
      return { ...node, common, template };
    }
    case "Overlay": {
      const common = resolveCommon(node.common);
      const children = node.children.map((c) => resolveAutoIdsPreOrder(c, nextId));
      return { ...node, common, children };
    }
    case "Slot":
      return node;
    default: {
      const common = resolveCommon(node.common);
      return { ...node, common };
    }
  }
}

const CAP_MAP: Record<NonNullable<PathStrokeInput["cap"]>, StrokeCap> = {
  butt: { kind: "Butt" },
  square: { kind: "Square" },
  round: { kind: "Round" },
};

const JOIN_MAP: Record<NonNullable<PathStrokeInput["join"]>, StrokeJoin> = {
  miter: { kind: "Miter" },
  round: { kind: "Round" },
  bevel: { kind: "Bevel" },
};

/** Slim Thing 3 UI authoring DSL matching C# `Ui` and Rust `thing_contract::authoring`. */
export const ui = {
  state: createStateRef,

  surface(input: SurfaceInput): SurfaceDocument {
    let counter = 0;
    const root = resolveAutoIdsPreOrder(input.root, () => `n${counter++}`);
    const commands: CommandDecl[] = (input.commands ?? []).map((cmd) =>
      typeof cmd === "string"
        ? { id: cmd, payloadSchema: EMPTY_PAYLOAD_SCHEMA, captures: [], confirm: null }
        : {
            id: cmd.id,
            payloadSchema: cmd.payloadSchema ?? EMPTY_PAYLOAD_SCHEMA,
            captures: cmd.captures ?? [],
            confirm: cmd.confirm ?? null,
          },
    );
    const shortcuts: ShortcutDecl[] = (input.shortcuts ?? []).map((s) => ({
      key: resolveShortcutKey(s.key),
      modifiers: {
        shift: s.modifiers?.shift ?? false,
        ctrl: s.modifiers?.ctrl ?? false,
        alt: s.modifiers?.alt ?? false,
        meta: s.modifiers?.meta ?? false,
      },
      command: s.command,
      allowRepeat: s.allowRepeat ?? false,
    }));
    const styles: readonly StyleClass[] | null = (() => {
      if (!input.styles) return null;
      if (Array.isArray(input.styles)) {
        const list = input.styles.map((entry) =>
          "states" in entry && entry.states !== undefined && !("hover" in entry)
            ? (entry as StyleClass)
            : buildStyleClass(entry.name, entry as StyleClassInput),
        );
        return list.length > 0 ? list : null;
      }
      const entries = Object.entries(input.styles).map(([name, spec]) => buildStyleClass(name, spec));
      return entries.length > 0 ? entries : null;
    })();
    return {
      providerId: input.providerId,
      label: input.label,
      version: input.version,
      title: input.title,
      root,
      commands,
      shortcuts,
      styles,
    };
  },

  composition(input: CompositionInput): CompositionDocument {
    let counter = 0;
    return {
      publisher: input.publisher,
      name: input.name,
      version: input.version,
      params: input.params,
      body: resolveAutoIdsPreOrder(input.body, () => `n${counter++}`),
    };
  },

  paramDecl(name: string, kind: ParamKind["kind"]): ParamDecl {
    return { name, kind: { kind } };
  },

  manifest(input: {
    readonly providerId: string;
    readonly displayName: string;
    readonly cards?: readonly {
      readonly surface: SurfaceDocument;
      readonly span: WidgetSpan | readonly [number, number];
      readonly id?: string;
      readonly title?: string;
      readonly order?: number;
    }[];
    readonly modals?: readonly (SurfaceDocument | string)[];
  }): WidgetManifest {
    const widgets = (input.cards ?? []).map((card, index) => ({
      id: card.id ?? card.surface.label,
      title: card.title ?? card.surface.title,
      surfaceKey: surfaceKey(card.surface.providerId, card.surface.label),
      span: Array.isArray(card.span) ? { cols: card.span[0], rows: card.span[1] } : (card.span as WidgetSpan),
      order: card.order ?? index,
    }));
    const allowedModalKeys = (input.modals ?? []).map((m) =>
      typeof m === "string" ? m : surfaceKey(m.providerId, m.label),
    );
    return {
      manifestVersion: 1,
      providerId: input.providerId,
      displayName: input.displayName,
      widgets,
      allowedModalKeys,
    };
  },

  col: makeContainer("Flex", "Column"),
  row: makeContainer("Flex", "Row"),
  grid: makeContainer("Grid", "Row"),
  box: makeContainer("Flex", "Column"),

  text(content: ValStringInput, opts: TextInput = {}): Node {
    return {
      kind: "Text",
      common: buildCommon(opts),
      content: toValString(content),
      styleToken: opts.styleToken ?? "body",
      wrap: opts.wrap ?? true,
      maxLines: opts.maxLines ?? null,
      selectable: opts.selectable ?? false,
      axes: opts.axes ?? [],
      features: opts.features ?? [],
      palette: opts.palette ?? null,
      ellipsis: opts.ellipsis ?? null,
      spans: opts.spans != null ? opts.spans.map(toTextSpan) : null,
    };
  },

  textSpan(
    text: ValStringInput,
    opts: Omit<TextSpanInput, "text"> = {},
  ): TextSpan {
    return toTextSpan({ text, ...opts });
  },

  richText(
    spans: readonly (TextSpan | TextSpanInput)[],
    opts: TextInput = {},
  ): Node {
    return ui.text("", { ...opts, spans });
  },

  button(
    contentOrLabel: ValStringInput | readonly Node[],
    onActivate: CommandInput,
    opts: NodeCommonInput & {
      readonly enabled?: ValBoolInput;
      readonly active?: ValBoolInput | null;
      readonly styleToken?: string;
      readonly tooltipNode?: Node | null;
      readonly arg?: ValStringInput | null;
    } = {},
  ): Node {
    const content: readonly Node[] = Array.isArray(contentOrLabel)
      ? contentOrLabel
      : [ui.text(contentOrLabel as ValStringInput, { styleToken: opts.styleToken ?? "body" })];
    return {
      kind: "Button",
      common: buildCommon(opts),
      content,
      onActivate: toCommandRef(onActivate),
      enabled: opts.enabled !== undefined ? toValBool(opts.enabled) : { kind: "Const", value: true },
      active: opts.active != null ? toValBool(opts.active) : null,
      tooltipNode: opts.tooltipNode ?? null,
      arg: opts.arg != null ? toValString(opts.arg) : null,
    };
  },

  toggle(
    checked: ValBoolInput,
    onChange: CommandInput,
    opts: NodeCommonInput & {
      readonly enabled?: ValBoolInput | null;
    } = {},
  ): Node {
    return {
      kind: "Toggle",
      common: buildCommon(opts),
      checked: toValBool(checked),
      onChange: toCommandRef(onChange),
      enabled: opts.enabled != null ? toValBool(opts.enabled) : null,
    };
  },

  slider(opts: NodeCommonInput & {
    readonly min: number;
    readonly max: number;
    readonly step: number;
    readonly value: ValF64Input;
    readonly commit: CommandInput;
    readonly onScrub?: CommandInput | null;
    readonly enabled?: ValBoolInput | null;
  }): Node {
    return {
      kind: "Slider",
      common: buildCommon(opts),
      min: assertFiniteF64(opts.min),
      max: assertFiniteF64(opts.max),
      step: assertNonNegF64(opts.step),
      value: toValF64(opts.value),
      commit: toCommandRef(opts.commit),
      onScrub: opts.onScrub != null ? toCommandRef(opts.onScrub) : null,
      enabled: opts.enabled != null ? toValBool(opts.enabled) : null,
    };
  },

  textInput(opts: NodeCommonInput & {
    readonly submit: CommandInput;
    readonly placeholder?: ValStringInput;
    readonly initial?: ValStringInput;
    readonly multiline?: boolean;
    readonly inputKind?: InputKind["kind"];
    readonly password?: boolean;
    readonly onChange?: CommandInput | null;
    readonly enabled?: ValBoolInput | null;
    readonly readOnly?: boolean | null;
    readonly maxLength?: number | null;
  }): Node {
    if (opts.password === true && opts.inputKind !== undefined && opts.inputKind !== "Password") {
      throw new Error(`Conflicting inputKind '${opts.inputKind}' and password: true on ui.textInput.`);
    }
    if (opts.password === false && opts.inputKind === "Password") {
      throw new Error("Conflicting inputKind 'Password' and password: false on ui.textInput.");
    }
    const kind: InputKind["kind"] = opts.password ? "Password" : (opts.inputKind ?? "Text");
    return {
      kind: "TextInput",
      common: buildCommon(opts),
      multiline: opts.multiline ?? false,
      inputKind: { kind },
      placeholder: toValString(opts.placeholder ?? ""),
      initial: toValString(opts.initial ?? ""),
      submit: toCommandRef(opts.submit),
      onChange: opts.onChange != null ? toCommandRef(opts.onChange) : null,
      enabled: opts.enabled != null ? toValBool(opts.enabled) : null,
      readOnly: opts.readOnly ?? null,
      maxLength: opts.maxLength != null ? assertCount(opts.maxLength) : null,
    };
  },

  select(opts: NodeCommonInput & {
    readonly options: OptionList | readonly SelectOption[];
    readonly value: Bind;
    readonly onChange: CommandInput;
    readonly enabled?: ValBoolInput | null;
  }): Node {
    const optionList: OptionList = Array.isArray(opts.options)
      ? { kind: "Literal", options: opts.options }
      : (opts.options as OptionList);
    return {
      kind: "Select",
      common: buildCommon(opts),
      options: optionList,
      value: opts.value,
      onChange: toCommandRef(opts.onChange),
      enabled: opts.enabled != null ? toValBool(opts.enabled) : null,
    };
  },

  image(opts: NodeCommonInput & {
    readonly catalog: string;
    readonly asset: string;
    readonly alt: ValStringInput;
    readonly fit?: ImageFit["kind"];
    readonly tooltipNode?: Node | null;
  }): Node {
    return {
      kind: "Image",
      common: buildCommon(opts),
      catalog: opts.catalog,
      asset: opts.asset,
      fit: { kind: opts.fit ?? "Contain" },
      alt: toValString(opts.alt),
      tooltipNode: opts.tooltipNode ?? null,
    };
  },

  repeat(opts: NodeCommonInput & {
    readonly collection: CollectionSource;
    readonly keyMember: string | MemberPath;
    readonly template: Node;
  }): Node {
    const keyMember: MemberPath =
      typeof opts.keyMember === "string"
        ? { steps: [{ kind: "Name", name: opts.keyMember }] }
        : opts.keyMember;
    return {
      kind: "Repeat",
      common: buildCommon(opts),
      collection: opts.collection,
      keyMember,
      template: opts.template,
    };
  },

  overlay(opts: NodeCommonInput & {
    readonly anchor: Anchor;
    readonly dismiss: CommandInput;
    readonly children: readonly Node[];
    readonly modal?: boolean;
  }): Node {
    return {
      kind: "Overlay",
      common: buildCommon(opts),
      anchor: opts.anchor,
      modal: opts.modal ?? true,
      dismiss: toCommandRef(opts.dismiss),
      children: opts.children,
    };
  },

  plotSeries(opts: PlotSeriesInput): PlotSeries {
    return toPlotSeries(opts);
  },

  plot(opts: NodeCommonInput & {
    readonly series: SeriesInput;
    readonly mark?: PlotMark["kind"];
    readonly xMin?: number | null;
    readonly xMax?: number | null;
    readonly yMin?: number | null;
    readonly yMax?: number | null;
    readonly width?: DimInput | null;
    readonly height?: DimInput | null;
    readonly onPointer?: CommandInput | null;
    readonly onWheel?: CommandInput | null;
    readonly strokePaint?: FillInput | null;
    readonly fillPaint?: FillInput | null;
    readonly strokeWidth?: ValF64Input | null;
    readonly glow?: { readonly offsetX: ValF64Input; readonly offsetY: ValF64Input; readonly blurPx: ValF64Input; readonly color: ColorInput } | null;
    readonly guides?: ColorInput | null;
    readonly guideColor?: ColorInput | null;
    readonly peakMarker?: boolean | null;
    readonly extraSeries?: readonly (PlotSeries | PlotSeriesInput)[] | null;
  }): Node {
    const guide = opts.guides !== undefined ? opts.guides : opts.guideColor;
    return {
      kind: "Plot",
      common: buildCommon(opts),
      series: opts.series,
      mark: { kind: opts.mark ?? "Line" },
      xMin: opts.xMin ?? null,
      xMax: opts.xMax ?? null,
      yMin: opts.yMin ?? null,
      yMax: opts.yMax ?? null,
      width: opts.width != null ? toDim(opts.width) : null,
      height: opts.height != null ? toDim(opts.height) : null,
      onPointer: opts.onPointer != null ? toCommandRef(opts.onPointer) : null,
      onWheel: opts.onWheel != null ? toCommandRef(opts.onWheel) : null,
      strokePaint: opts.strokePaint != null ? toFillPaint(opts.strokePaint) : null,
      fillPaint: opts.fillPaint != null ? toFillPaint(opts.fillPaint) : null,
      strokeWidth: opts.strokeWidth != null ? toValF64(opts.strokeWidth) : null,
      glow: resolveDropShadow(opts.glow ?? undefined),
      guideColor: guide != null ? toColorVal(guide) : null,
      peakMarker: opts.peakMarker ?? null,
      extraSeries: opts.extraSeries != null && opts.extraSeries.length > 0
        ? opts.extraSeries.map(toPlotSeries)
        : null,
    };
  },

  path(opts: PathInput): Node {
    return {
      kind: "Path",
      common: buildCommon(opts),
      width: assertNonNegF64(opts.width),
      height: assertNonNegF64(opts.height),
      ops: opts.ops,
      cacheKey: opts.cacheKey ?? null,
      fill: opts.fill !== undefined ? toFillPaint(opts.fill) : null,
      stroke: opts.stroke
        ? {
            width: assertNonNegF64(opts.stroke.width),
            cap: CAP_MAP[opts.stroke.cap ?? "butt"],
            join: JOIN_MAP[opts.stroke.join ?? "miter"],
            miterLimit: assertFiniteF64(opts.stroke.miterLimit ?? 4.0),
          }
        : null,
      strokePaint: opts.stroke ? toFillPaint(opts.stroke.paint) : null,
      shadow: resolveDropShadow(opts.shadow),
      onPointer: opts.onPointer !== undefined ? toCommandRef(opts.onPointer) : null,
      onWheel: opts.onWheel !== undefined ? toCommandRef(opts.onWheel) : null,
      tooltipNode: opts.tooltipNode ?? null,
    };
  },

  embed(opts: NodeCommonInput & { readonly slotKind: string; readonly slotId: string; readonly width: number; readonly height: number }): Node {
    return {
      kind: "Embed",
      common: buildCommon(opts),
      slotKind: opts.slotKind,
      slotId: opts.slotId,
      width: assertNonNegF64(opts.width),
      height: assertNonNegF64(opts.height),
    };
  },

  use(opts: NodeCommonInput & { readonly composition: CompositionRef; readonly args?: readonly Arg[] }): Node {
    return {
      kind: "Use",
      common: buildCommon(opts),
      composition: opts.composition,
      args: opts.args ?? [],
    };
  },

  slot(paramOrName: string | ParamRef): Node {
    const name = typeof paramOrName === "string" ? paramOrName : paramOrName.name;
    return { kind: "Slot", param: { name } };
  },

  translate(x: ValF64Input, y: ValF64Input): TranslateVal {
    return { x: toValF64(x), y: toValF64(y) };
  },

  drag(input: DragConfig | DragInput): DragConfig {
    return resolveDragConfig(input)!;
  },

  // PathOp builders
  moveTo: (x: number, y: number): PathOp => ({ kind: "MoveTo", x: assertFiniteF64(x), y: assertFiniteF64(y) }),
  lineTo: (x: number, y: number): PathOp => ({ kind: "LineTo", x: assertFiniteF64(x), y: assertFiniteF64(y) }),
  quadTo: (cx: number, cy: number, x: number, y: number): PathOp => ({ kind: "QuadTo", cx, cy, x, y }),
  cubicTo: (c1x: number, c1y: number, c2x: number, c2y: number, x: number, y: number): PathOp => ({
    kind: "CubicTo", c1x, c1y, c2x, c2y, x, y,
  }),
  closePath: (): PathOp => ({ kind: "Close" }),
  line: (x0: number, y0: number, w0: number, x1: number, y1: number, w1: number, cap: "butt" | "square" | "round" = "butt"): PathOp => ({
    kind: "Line", x0, y0, w0, x1, y1, w1, cap: CAP_MAP[cap],
  }),
  rect: (x: number, y: number, w: number, h: number, strokeWidth: number | null = null): PathOp => ({
    kind: "Rect", x, y, w, h, strokeWidth,
  }),
  circle: (cx: number, cy: number, r: number, strokeWidth: number | null = null): PathOp => ({
    kind: "Circle", cx, cy, r, strokeWidth,
  }),
  roundedRect: (x: number, y: number, w: number, h: number, radii: RadiusInput, strokeWidth: number | null = null): PathOp => ({
    kind: "RoundedRect", x, y, w, h, radii: resolveRadii(radii), strokeWidth,
  }),
  arc: (cx: number, cy: number, radius: number, startRad: number, endRad: ValF64Input, strokeWidth: ValF64Input): PathOp => ({
    kind: "Arc",
    cx: assertFiniteF64(cx),
    cy: assertFiniteF64(cy),
    radius: assertNonNegF64(radius),
    startRad: assertFiniteF64(startRad),
    endRad: toValF64(endRad),
    strokeWidth: toValF64(strokeWidth),
  }),
};
