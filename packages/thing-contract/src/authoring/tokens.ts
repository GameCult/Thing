import { channel } from "../domain.js";
import type {
  Border,
  BoxStyle,
  ColorRef,
  ContentAlign,
  CornerRadii,
  Dimension,
  Direction,
  Display,
  DropShadow,
  Edges,
  FillPaint,
  GridAutoFlow,
  ItemAlign,
  Overflow,
  Paint,
  Position,
  Role,
  Size2,
  Wrap,
} from "../types.js";

export type StdColorKey =
  | "thing.surface"
  | "thing.error"
  | "thing.placeholder"
  | "thing.scrim"
  | "thing.scrollbar.thumb"
  | "thing.control.fill"
  | "thing.control.border"
  | "thing.control.accent"
  | "thing.control.text"
  | "thing.control.disabled"
  | "thing.plot.mark"
  | "thing.focus"
  | "thing.selection"
  | "thing.caret"
  | "thing.composition";

export const STD_COLOR_KEYS: readonly StdColorKey[] = Object.freeze([
  "thing.surface",
  "thing.error",
  "thing.placeholder",
  "thing.scrim",
  "thing.scrollbar.thumb",
  "thing.control.fill",
  "thing.control.border",
  "thing.control.accent",
  "thing.control.text",
  "thing.control.disabled",
  "thing.plot.mark",
  "thing.focus",
  "thing.selection",
  "thing.caret",
  "thing.composition",
]);

function colorTok(name: StdColorKey): ColorRef {
  return Object.freeze({ kind: "Token", name });
}

export function rgba(r: number, g: number, b: number, a = 255): ColorRef {
  return Object.freeze({
    kind: "Rgba",
    r: channel.encode(r),
    g: channel.encode(g),
    b: channel.encode(b),
    a: channel.encode(a),
  });
}

function customColorToken(name: string): ColorRef {
  if (typeof name !== "string" || name.length === 0) {
    throw new Error("Theme token name must be non-empty");
  }
  return Object.freeze({ kind: "Token", name });
}

export type ColorToken = ColorRef;

export const ColorToken = Object.freeze({
  Surface: colorTok("thing.surface"),
  Error: colorTok("thing.error"),
  Placeholder: colorTok("thing.placeholder"),
  Scrim: colorTok("thing.scrim"),
  ScrollbarThumb: colorTok("thing.scrollbar.thumb"),
  ControlFill: colorTok("thing.control.fill"),
  ControlBorder: colorTok("thing.control.border"),
  ControlAccent: colorTok("thing.control.accent"),
  ControlText: colorTok("thing.control.text"),
  ControlDisabled: colorTok("thing.control.disabled"),
  PlotMark: colorTok("thing.plot.mark"),
  Focus: colorTok("thing.focus"),
  Selection: colorTok("thing.selection"),
  Caret: colorTok("thing.caret"),
  Composition: colorTok("thing.composition"),
  token: customColorToken,
  rgba,
});

export type StdTextKey = "title" | "body" | "thing.text" | "thing.text.placeholder";

export const STD_TEXT_KEYS: readonly StdTextKey[] = Object.freeze([
  "title",
  "body",
  "thing.text",
  "thing.text.placeholder",
]);

declare const customTextTokenBrand: unique symbol;
export type CustomTextToken = string & { readonly [customTextTokenBrand]: true };
export type TextToken = StdTextKey | CustomTextToken;

export const TextToken = Object.freeze({
  Title: "title" as const,
  Body: "body" as const,
  Text: "thing.text" as const,
  Placeholder: "thing.text.placeholder" as const,
  custom(name: string): CustomTextToken {
    if (typeof name !== "string" || name.length === 0) {
      throw new Error("Text token name must be non-empty");
    }
    return name as CustomTextToken;
  },
});

function finiteScalar(value: number, label: string): number {
  if (typeof value !== "number" || !Number.isFinite(value)) {
    throw new Error(`${label} dimension must be a finite number`);
  }
  return value;
}

export type Dim = Dimension;

export function px(value: number): Dimension {
  return Object.freeze({ kind: "Px", value: finiteScalar(value, "Px") });
}

export function pct(value: number): Dimension {
  return Object.freeze({ kind: "Percent", value: finiteScalar(value, "Percent") });
}

export function fr(value: number): Dimension {
  return Object.freeze({ kind: "Fr", value: finiteScalar(value, "Fr") });
}

export const auto: Dimension = Object.freeze({ kind: "Auto" });
export const content: Dimension = Object.freeze({ kind: "Content" });

export function size2(width: Dimension, height: Dimension = width): Size2 {
  return Object.freeze({ width, height });
}

export function edges(all: Dimension): Edges {
  return Object.freeze({ top: all, right: all, bottom: all, left: all });
}

export function edgesXY(x: Dimension, y: Dimension): Edges {
  return Object.freeze({ top: y, right: x, bottom: y, left: x });
}

export function edgesTRBL(top: Dimension, right: Dimension, bottom: Dimension, left: Dimension): Edges {
  return Object.freeze({ top, right, bottom, left });
}

export interface LayoutStyle {
  readonly display?: Display["kind"] | Display;
  readonly direction?: Direction["kind"] | Direction;
  readonly wrap?: Wrap["kind"] | Wrap;
  readonly gap?: Size2 | Dimension;
  readonly padding?: Edges | Dimension;
  readonly margin?: Edges | Dimension;
  readonly size?: Size2;
  readonly width?: Dimension;
  readonly height?: Dimension;
  readonly minSize?: Size2;
  readonly maxSize?: Size2;
  readonly position?: Position["kind"] | Position;
  readonly inset?: Edges | Dimension;
  readonly overflow?: Overflow["kind"] | Overflow;
  readonly alignItems?: ItemAlign["kind"] | ItemAlign;
  readonly alignSelf?: ItemAlign["kind"] | ItemAlign;
  readonly alignContent?: ContentAlign["kind"] | ContentAlign;
  readonly justifyContent?: ContentAlign["kind"] | ContentAlign;
  readonly grow?: number;
  readonly shrink?: number;
  readonly basis?: Dimension;
  readonly gridColumns?: readonly Dimension[];
  readonly gridRows?: readonly Dimension[];
  readonly gridAutoFlow?: GridAutoFlow["kind"] | GridAutoFlow;
  readonly gridAutoRows?: Dimension;
  readonly gridAutoFillMin?: Dimension;
  readonly gridColumnSpan?: number;
  readonly gridRowSpan?: number;
  readonly background?: FillPaint | null;
  readonly border?: Border | null;
  readonly radii?: CornerRadii | null;
  readonly shadow?: DropShadow | null;
  readonly role?: Role["kind"] | Role;
}

function asArm<T extends { readonly kind: string }>(value: T["kind"] | T | undefined, fallback: T["kind"]): T {
  if (value === undefined) return { kind: fallback } as T;
  if (typeof value === "string") return { kind: value } as T;
  return value;
}

function asEdges(value: Edges | Dimension | undefined, fallback: Edges): Edges {
  if (value === undefined) return fallback;
  return "kind" in value ? edges(value) : value;
}

function asSize2(value: Size2 | Dimension | undefined, fallback: Size2): Size2 {
  if (value === undefined) return fallback;
  return "kind" in value ? size2(value) : value;
}

const ZERO_EDGES = edges(px(0));
const ZERO_SIZE = size2(px(0));
const AUTO_SIZE = size2(auto);
const AUTO_EDGES = edges(auto);

export function defaultBoxStyle(): BoxStyle {
  return {
    display: { kind: "Flex" },
    direction: { kind: "Column" },
    wrap: { kind: "NoWrap" },
    gap: ZERO_SIZE,
    padding: ZERO_EDGES,
    margin: ZERO_EDGES,
    size: AUTO_SIZE,
    minSize: AUTO_SIZE,
    maxSize: AUTO_SIZE,
    position: { kind: "Relative" },
    inset: AUTO_EDGES,
    overflow: { kind: "Visible" },
    alignItems: { kind: "Stretch" },
    alignSelf: { kind: "Auto" },
    alignContent: { kind: "Start" },
    justifyContent: { kind: "Start" },
    grow: 0,
    shrink: 1,
    basis: auto,
    gridColumns: [],
    gridRows: [],
    gridAutoFlow: { kind: "Row" },
    gridAutoRows: auto,
    gridAutoFillMin: auto,
    gridColumnSpan: 0,
    gridRowSpan: 0,
  };
}

export const ZERO_RADII: CornerRadii = Object.freeze({ tl: 0, tr: 0, br: 0, bl: 0 });

export function uniformRadii(radius: number): CornerRadii {
  return Object.freeze({ tl: radius, tr: radius, br: radius, bl: radius });
}

export function solidFill(color: ColorRef): FillPaint {
  return Object.freeze({ kind: "Solid", color });
}

export function defaultPaint(): Paint {
  return { background: null, border: null, radii: ZERO_RADII, shadow: null };
}

export function resolveBoxStyle(style?: LayoutStyle, defaults?: Partial<BoxStyle>): BoxStyle {
  const base = { ...defaultBoxStyle(), ...defaults };
  if (!style) return base;
  const resolvedSize = style.size
    ? style.size
    : style.width !== undefined || style.height !== undefined
      ? size2(style.width ?? base.size.width, style.height ?? base.size.height)
      : base.size;
  return {
    display: asArm<Display>(style.display, base.display.kind),
    direction: asArm<Direction>(style.direction, base.direction.kind),
    wrap: asArm<Wrap>(style.wrap, base.wrap.kind),
    gap: asSize2(style.gap, base.gap),
    padding: asEdges(style.padding, base.padding),
    margin: asEdges(style.margin, base.margin),
    size: resolvedSize,
    minSize: style.minSize ?? base.minSize,
    maxSize: style.maxSize ?? base.maxSize,
    position: asArm<Position>(style.position, base.position.kind),
    inset: asEdges(style.inset, base.inset),
    overflow: asArm<Overflow>(style.overflow, base.overflow.kind),
    alignItems: asArm<ItemAlign>(style.alignItems, base.alignItems.kind),
    alignSelf: asArm<ItemAlign>(style.alignSelf, base.alignSelf.kind),
    alignContent: asArm<ContentAlign>(style.alignContent, base.alignContent.kind),
    justifyContent: asArm<ContentAlign>(style.justifyContent, base.justifyContent.kind),
    grow: style.grow ?? base.grow,
    shrink: style.shrink ?? base.shrink,
    basis: style.basis ?? base.basis,
    gridColumns: style.gridColumns ? [...style.gridColumns] : base.gridColumns,
    gridRows: style.gridRows ? [...style.gridRows] : base.gridRows,
    gridAutoFlow: asArm<GridAutoFlow>(style.gridAutoFlow, base.gridAutoFlow.kind),
    gridAutoRows: style.gridAutoRows ?? base.gridAutoRows,
    gridAutoFillMin: style.gridAutoFillMin ?? base.gridAutoFillMin,
    gridColumnSpan: style.gridColumnSpan ?? base.gridColumnSpan,
    gridRowSpan: style.gridRowSpan ?? base.gridRowSpan,
  };
}

export function resolvePaint(style?: LayoutStyle): Paint {
  if (!style) return defaultPaint();
  return {
    background: style.background ?? null,
    border: style.border ?? null,
    radii: style.radii ?? ZERO_RADII,
    shadow: style.shadow ?? null,
  };
}

export function resolveRole(role?: Role["kind"] | Role, fallback: Role["kind"] = "Group"): Role {
  return asArm<Role>(role, fallback);
}
