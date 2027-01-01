import type { CultCacheSchemaCatalogMember, SlotsCodec } from "@gamecult/cultcache-ts";
import {
  assertChannel,
  assertCount,
  assertFiniteF64,
  assertOpacity,
  type Bind,
  type ColorRef,
  type ColorVal,
  type CommandRef,
  type CompareOp,
  type DimensionVal,
  type FillPaint,
  type Format,
  type GradientUnits,
  type Rgba,
  type StaticFillPaint,
  type StateSource,
  type ValBool,
  type ValFiniteF64,
  type ValOpacity,
  type ValString,
  type ValueTransform,
} from "../gen/index";

declare const BIND_TYPE_BRAND: unique symbol;

/** Compile-time typed reactive binding carrying phantom value type `T`. */
export interface TypedBind<T> extends Bind {
  readonly [BIND_TYPE_BRAND]: T;
}

/** Explicit field type descriptor for CultCache `SchemaCatalogMember` emission (no runtime sample sniffing). */
export type FieldType =
  | "f64"
  | "i64"
  | "bool"
  | "string"
  | "bytes"
  | "object"
  | { readonly list: FieldType };

export function resolveFieldType(fieldType: FieldType): { readonly typeName: string; readonly isMany: boolean } {
  if (typeof fieldType === "string") {
    switch (fieldType) {
      case "string":
        return { typeName: "System.String", isMany: false };
      case "bool":
        return { typeName: "System.Boolean", isMany: false };
      case "i64":
        return { typeName: "System.Int64", isMany: false };
      case "f64":
        return { typeName: "System.Double", isMany: false };
      case "bytes":
        return { typeName: "System.Byte[]", isMany: false };
      case "object":
        return { typeName: "System.Object", isMany: false };
      default:
        throw new Error(`Unknown FieldType: ${String(fieldType)}`);
    }
  }
  if (fieldType && typeof fieldType === "object" && "list" in fieldType) {
    const inner = resolveFieldType(fieldType.list);
    return {
      typeName: inner.isMany ? `System.Collections.Generic.List<${inner.typeName}>` : inner.typeName,
      isMany: true,
    };
  }
  throw new Error(`Invalid FieldType descriptor: ${String(fieldType)}`);
}

export function fieldTypeToCatalogMember(
  slot: number,
  memberName: string,
  fieldType: FieldType,
): CultCacheSchemaCatalogMember {
  const { typeName, isMany } = resolveFieldType(fieldType);
  return {
    slot,
    memberName,
    typeName,
    isReference: false,
    isMany,
    targetSchemaName: null,
    isName: false,
    indexAlias: null,
  };
}

/** Compile-time typed reference to a Thing 3 state record. */
export interface TypedStateRef<S extends object> {
  readonly schema: string;
  readonly key: string;
  readonly provider: string | null;
  readonly source: StateSource;
  readonly fields?: Readonly<Record<keyof S & string, FieldType>>;
  readonly members?: readonly CultCacheSchemaCatalogMember[];
  readonly codec?: SlotsCodec<S>;
}

export interface StateRefOptions<S extends object> {
  readonly provider?: string | null;
  readonly fields?: Readonly<Record<keyof S & string, FieldType>>;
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
): TypedBind<S[K]>;
export function bind<S extends object, K extends keyof S & string>(
  ref: TypedStateRef<S>,
  key: K,
  format: Format,
): TypedBind<string>;
export function bind<S extends object, K extends keyof S & string>(
  ref: TypedStateRef<S>,
  key: K,
  format: null | undefined,
): TypedBind<S[K]>;
export function bind<S extends object, K extends keyof S & string>(
  ref: TypedStateRef<S>,
  key: K,
  format?: Format | null,
): TypedBind<S[K]> | TypedBind<string> {
  if (ref.fields && !Object.prototype.hasOwnProperty.call(ref.fields, key)) {
    throw new Error(`Member '${key}' is not declared on state schema '${ref.schema}'.`);
  }
  return {
    source: ref.source,
    member: { steps: [{ kind: "Name", name: key }] },
    format: format ?? null,
    transform: null,
  } as unknown as TypedBind<S[K]> | TypedBind<string>;
}

export function itemBind<T = unknown>(key: string): TypedBind<T>;
export function itemBind(key: string, format: Format): TypedBind<string>;
export function itemBind<T = unknown>(key: string, format?: Format | null): TypedBind<T> | TypedBind<string> {
  if (!key || key.trim().length === 0) throw new Error("Item member name must be non-empty.");
  return {
    source: { kind: "Item" },
    member: { steps: [{ kind: "Name", name: key }] },
    format: format ?? null,
    transform: null,
  } as unknown as TypedBind<T> | TypedBind<string>;
}

function withFormat(b: Bind, format: Format): TypedBind<string> {
  if (b.transform !== null) throw new Error("Bind cannot set both format and transform.");
  if (b.format !== null) throw new Error("Bind already has a Format.");
  return {
    source: b.source,
    member: b.member,
    format,
    transform: null,
  } as unknown as TypedBind<string>;
}

export function formatNumber(
  b: TypedBind<number>,
  precision: number,
  percent = false,
  unit: string | null = null,
): TypedBind<string> {
  return withFormat(b, {
    kind: "Number",
    precision: assertCount(precision),
    percent,
    unit,
  });
}

export function formatDuration(b: TypedBind<number>): TypedBind<string> {
  return withFormat(b, { kind: "Duration" });
}

export function formatTimestamp(b: TypedBind<number>): TypedBind<string> {
  return withFormat(b, { kind: "Timestamp" });
}

export function formatAffix(
  b: TypedBind<string> | TypedBind<number>,
  prefix: string,
  suffix: string,
): TypedBind<string> {
  return withFormat(b, { kind: "Affix", prefix, suffix });
}

function withTransform<U>(b: Bind, transform: ValueTransform): TypedBind<U> {
  if (b.format !== null) throw new Error("Bind cannot set both format and transform.");
  if (b.transform !== null) throw new Error("Bind already has a ValueTransform.");
  return {
    source: b.source,
    member: b.member,
    format: null,
    transform,
  } as unknown as TypedBind<U>;
}

export function mapRange(
  b: TypedBind<number>,
  inMin: number,
  inMax: number,
  outMin: number,
  outMax: number,
  clamp = true,
): TypedBind<number> {
  const finInMin = assertFiniteF64(inMin);
  const finInMax = assertFiniteF64(inMax);
  if (finInMin === finInMax) {
    throw new RangeError("LinearMap inMin and inMax must be distinct.");
  }
  return withTransform<number>(b, {
    kind: "LinearMap",
    inMin: finInMin,
    inMax: finInMax,
    outMin: assertFiniteF64(outMin),
    outMax: assertFiniteF64(outMax),
    clamp,
  });
}

export type RgbaInput = Rgba | ColorRef | `#${string}`;

function toRgba(c: RgbaInput): Rgba {
  if (typeof c === "string") {
    const parsed = hex(c);
    if (parsed.kind !== "Rgba") throw new Error("Expected Rgba from hex.");
    return { r: parsed.r, g: parsed.g, b: parsed.b, a: parsed.a };
  }
  if ("kind" in c) {
    if (c.kind !== "Rgba") {
      throw new Error(`ThresholdColor requires concrete Rgba, got ThemeToken '${c.name}'.`);
    }
    return { r: c.r, g: c.g, b: c.b, a: c.a };
  }
  return {
    r: assertChannel(c.r),
    g: assertChannel(c.g),
    b: assertChannel(c.b),
    a: assertChannel(c.a),
  };
}

export function thresholdColor(
  b: TypedBind<number>,
  defaultColor: RgbaInput,
  stops: readonly (readonly [number, RgbaInput])[],
): TypedBind<Rgba> {
  return withTransform<Rgba>(b, {
    kind: "ThresholdColor",
    defaultColor: toRgba(defaultColor),
    stops: stops.map(([min, color]) => ({
      min: assertFiniteF64(min),
      color: toRgba(color),
    })),
  });
}

function compareNum(b: TypedBind<number>, op: CompareOp, value: number): TypedBind<boolean> {
  return withTransform<boolean>(b, {
    kind: "CompareBool",
    op,
    value: assertFiniteF64(value),
  });
}

export function gt(b: TypedBind<number>, value: number): TypedBind<boolean> {
  return compareNum(b, { kind: "Gt" }, value);
}

export function gte(b: TypedBind<number>, value: number): TypedBind<boolean> {
  return compareNum(b, { kind: "Gte" }, value);
}

export function lt(b: TypedBind<number>, value: number): TypedBind<boolean> {
  return compareNum(b, { kind: "Lt" }, value);
}

export function lte(b: TypedBind<number>, value: number): TypedBind<boolean> {
  return compareNum(b, { kind: "Lte" }, value);
}

export function eqNum(b: TypedBind<number>, value: number): TypedBind<boolean> {
  return compareNum(b, { kind: "Eq" }, value);
}

export function neqNum(b: TypedBind<number>, value: number): TypedBind<boolean> {
  return compareNum(b, { kind: "Neq" }, value);
}

export function eqStr(b: TypedBind<string>, value: string): TypedBind<boolean> {
  return withTransform<boolean>(b, { kind: "StringEq", value, invert: false });
}

export function neqStr(b: TypedBind<string>, value: string): TypedBind<boolean> {
  return withTransform<boolean>(b, { kind: "StringEq", value, invert: true });
}

export function asColor(b: TypedBind<string>): TypedBind<Rgba> {
  if (b.format !== null) throw new Error("asColor cannot be called on a formatted Bind.");
  if (b.transform !== null) throw new Error("asColor cannot be called on a transformed Bind.");
  return b as unknown as TypedBind<Rgba>;
}

export interface ParamRef {
  readonly kind: "Param";
  readonly name: string;
}

export function param(name: string): ParamRef {
  if (!name || name.trim().length === 0) throw new Error("Param name must be non-empty.");
  return { kind: "Param", name };
}

export type ValF64Input = number | TypedBind<number> | ValFiniteF64 | ParamRef;
export type ValStringInput = string | TypedBind<string> | ValString | ParamRef;
export type ValBoolInput = boolean | TypedBind<boolean> | ValBool | ParamRef;
export type ValOpacityInput = number | TypedBind<number> | ValOpacity | ParamRef;
export type DimInput = number | DimensionVal | ParamRef;
export type ColorInput = ColorVal | ColorRef | TypedBind<Rgba> | TypedBind<ColorRef> | TypedBind<string> | ParamRef;
export type FillInput = FillPaint | ColorInput;
export type StaticFillInput = StaticFillPaint | ColorRef;
export type SeriesInput = TypedBind<readonly number[]> | TypedBind<number[]>;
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

function toWireBind(value: Bind): Bind {
  return {
    source: value.source,
    member: value.member,
    format: value.format,
    transform: value.transform,
  };
}

export function toValF64(value: ValF64Input): ValFiniteF64 {
  if (typeof value === "number") return { kind: "Const", value: assertFiniteF64(value) };
  if (isBind(value)) return { kind: "Bind", ...toWireBind(value) };
  return value;
}

export function toValString(value: ValStringInput): ValString {
  if (typeof value === "string") return { kind: "Const", value };
  if (isBind(value)) return { kind: "Bind", ...toWireBind(value) };
  return value;
}

export function toValBool(value: ValBoolInput): ValBool {
  if (typeof value === "boolean") return { kind: "Const", value };
  if (isBind(value)) return { kind: "Bind", ...toWireBind(value) };
  return value;
}

export function toValOpacity(value: ValOpacityInput): ValOpacity {
  if (typeof value === "number") return { kind: "Const", value: assertOpacity(value) };
  if (isBind(value)) return { kind: "Bind", ...toWireBind(value) };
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
  if ("kind" in value && value.kind === "Param") return px(value);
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
  if (isBind(value)) return { kind: "Bind", ...toWireBind(value) };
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
