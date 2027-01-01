import type { CultCacheSchemaCatalogMember, SlotsCodec } from "@gamecult/cultcache-ts";
import {
  assertChannel,
  assertFiniteF64,
  assertOpacity,
  type Bind,
  type ColorRef,
  type ColorVal,
  type CommandRef,
  type DimensionVal,
  type FillPaint,
  type Format,
  type GradientUnits,
  type StaticFillPaint,
  type StateSource,
  type ValBool,
  type ValFiniteF64,
  type ValOpacity,
  type ValString,
} from "../gen/index";

/** Compile-time typed reference to a Thing 3 state record. */
export interface TypedStateRef<S extends object> {
  readonly schema: string;
  readonly key: string;
  readonly provider: string | null;
  readonly source: StateSource;
  readonly fields?: readonly (keyof S & string)[];
  readonly members?: readonly CultCacheSchemaCatalogMember[];
  readonly codec?: SlotsCodec<S>;
}

export interface StateRefOptions<S extends object> {
  readonly provider?: string | null;
  readonly fields?: readonly (keyof S & string)[];
  readonly members?: readonly CultCacheSchemaCatalogMember[];
  readonly codec?: SlotsCodec<S>;
}

export function createStateRef<S extends object>(
  schema: string,
  key: string,
  options?: string | StateRefOptions<S>,
): TypedStateRef<S> {
  if (!schema || schema.trim().length === 0) throw new Error("State schema must be non-empty.");
  if (!key || key.trim().length === 0) throw new Error("State record key must be non-empty.");
  const opts: StateRefOptions<S> = typeof options === "string" ? { provider: options } : options ?? {};
  const provider = opts.provider ?? null;
  return {
    schema,
    key,
    provider,
    source: { kind: "Record", provider, schema, key },
    fields: opts.fields,
    members: opts.members,
    codec: opts.codec,
  };
}

/** Zero-magic-string member bind checked against `keyof S`. */
export function bind<S extends object, K extends keyof S & string>(
  ref: TypedStateRef<S>,
  key: K,
  format?: Format | null,
): Bind {
  if (ref.fields && !ref.fields.includes(key)) {
    throw new Error(`Member '${key}' is not declared on state schema '${ref.schema}'.`);
  }
  return {
    source: ref.source,
    member: { steps: [{ kind: "Name", name: key }] },
    format: format ?? null,
    transform: null,
  };
}

export function itemBind(key: string, format?: Format | null): Bind {
  if (!key || key.trim().length === 0) throw new Error("Item member name must be non-empty.");
  return {
    source: { kind: "Item" },
    member: { steps: [{ kind: "Name", name: key }] },
    format: format ?? null,
    transform: null,
  };
}

export interface ParamRef {
  readonly kind: "Param";
  readonly name: string;
}

export function param(name: string): ParamRef {
  if (!name || name.trim().length === 0) throw new Error("Param name must be non-empty.");
  return { kind: "Param", name };
}

export type ValF64Input = number | Bind | ValFiniteF64 | ParamRef;
export type ValStringInput = string | Bind | ValString | ParamRef;
export type ValBoolInput = boolean | Bind | ValBool | ParamRef;
export type ValOpacityInput = number | Bind | ValOpacity | ParamRef;
export type DimInput = number | DimensionVal | Bind | ParamRef;
export type ColorInput = ColorVal | ColorRef | Bind | ParamRef;
export type FillInput = FillPaint | ColorInput;
export type StaticFillInput = StaticFillPaint | ColorRef;
export type CommandInput = string | CommandRef | ParamRef;

export function isBind(value: unknown): value is Bind {
  return (
    typeof value === "object" &&
    value !== null &&
    "source" in value &&
    "member" in value &&
    "format" in value &&
    !("kind" in value)
  );
}

export function toValF64(value: ValF64Input): ValFiniteF64 {
  if (typeof value === "number") return { kind: "Const", value: assertFiniteF64(value) };
  if (isBind(value)) return { kind: "Bind", ...value };
  return value;
}

export function toValString(value: ValStringInput): ValString {
  if (typeof value === "string") return { kind: "Const", value };
  if (isBind(value)) return { kind: "Bind", ...value };
  return value;
}

export function toValBool(value: ValBoolInput): ValBool {
  if (typeof value === "boolean") return { kind: "Const", value };
  if (isBind(value)) return { kind: "Bind", ...value };
  return value;
}

export function toValOpacity(value: ValOpacityInput): ValOpacity {
  if (typeof value === "number") return { kind: "Const", value: assertOpacity(value) };
  if (isBind(value)) return { kind: "Bind", ...value };
  return value;
}

export function px(value: ValF64Input): DimensionVal {
  return { kind: "Px", value: toValF64(value) };
}

export function pct(value: ValF64Input): DimensionVal {
  return { kind: "Percent", value: toValF64(value) };
}

export function fr(value: ValF64Input): DimensionVal {
  return { kind: "Fr", value: toValF64(value) };
}

export function auto(): DimensionVal {
  return { kind: "Auto" };
}

export function content(): DimensionVal {
  return { kind: "Content" };
}

export function toDim(value: DimInput): DimensionVal {
  if (typeof value === "number") return px(value);
  if (isBind(value) || ("kind" in value && value.kind === "Param")) return px(value);
  return value;
}

export function rgba(r: number, g: number, b: number, a = 255): ColorRef {
  return {
    kind: "Rgba",
    r: assertChannel(r),
    g: assertChannel(g),
    b: assertChannel(b),
    a: assertChannel(a),
  };
}

export function hex(value: string): ColorRef {
  if (typeof value !== "string" || !/^#([0-9a-fA-F]{6}|[0-9a-fA-F]{8})$/.test(value)) {
    throw new Error("Hex color must match '#RRGGBB' or '#RRGGBBAA'.");
  }
  const r = Number.parseInt(value.slice(1, 3), 16);
  const g = Number.parseInt(value.slice(3, 5), 16);
  const b = Number.parseInt(value.slice(5, 7), 16);
  const a = value.length === 9 ? Number.parseInt(value.slice(7, 9), 16) : 255;
  return rgba(r, g, b, a);
}

export function token(name: string): ColorRef {
  if (!name || name.trim().length === 0) throw new Error("Theme token name must be non-empty.");
  return { kind: "Token", name };
}

export function toColorVal(value: ColorInput): ColorVal {
  if (isBind(value)) return { kind: "Bind", ...value };
  return value;
}

export function toFillPaint(value: FillInput): FillPaint {
  if (isBind(value)) return { kind: "Solid", color: toColorVal(value) };
  if ("kind" in value && (value.kind === "Solid" || value.kind === "Gradient")) return value;
  return { kind: "Solid", color: value };
}

export function toStaticFillPaint(value: StaticFillInput): StaticFillPaint {
  if (value.kind === "Solid" || value.kind === "Gradient") return value;
  return { kind: "Solid", color: value };
}

export type GradientUnitsName = "objectBoundingBox" | "userSpace";

export type GradientColorInput = ColorInput | `#${string}`;

function toGradColor(c: GradientColorInput): ColorVal {
  if (typeof c === "string") return hex(c);
  return toColorVal(c);
}

function resolveGradientUnits(units?: GradientUnitsName | GradientUnits | null): GradientUnits | null {
  if (units === undefined || units === null) return null;
  if (typeof units === "string") {
    return units === "userSpace" ? { kind: "UserSpace" } : { kind: "ObjectBoundingBox" };
  }
  return units;
}

export function linearGrad(
  startX: number,
  startY: number,
  endX: number,
  endY: number,
  stops: readonly (readonly [number, GradientColorInput])[],
  opts?: { readonly units?: GradientUnitsName | GradientUnits | null },
): FillPaint {
  return {
    kind: "Gradient",
    gradientKind: {
      kind: "Linear",
      startX: assertFiniteF64(startX),
      startY: assertFiniteF64(startY),
      endX: assertFiniteF64(endX),
      endY: assertFiniteF64(endY),
      units: resolveGradientUnits(opts?.units),
    },
    stops: stops.map(([offset, color]) => ({
      offset: assertFiniteF64(offset),
      color: toGradColor(color),
    })),
  };
}

export function radialGrad(
  cx: number,
  cy: number,
  radius: number,
  stops: readonly (readonly [number, GradientColorInput])[],
  opts?: { readonly units?: GradientUnitsName | GradientUnits | null },
): FillPaint {
  return {
    kind: "Gradient",
    gradientKind: {
      kind: "Radial",
      cx: assertFiniteF64(cx),
      cy: assertFiniteF64(cy),
      radius: assertFiniteF64(radius),
      units: resolveGradientUnits(opts?.units),
    },
    stops: stops.map(([offset, color]) => ({
      offset: assertFiniteF64(offset),
      color: toGradColor(color),
    })),
  };
}

export function toCommandRef(value: CommandInput): CommandRef {
  if (typeof value === "string") return { kind: "Id", id: value };
  return value;
}
