// The value domains of the contract's numbers and local names (crates/thing-contract/src/domain.rs). Each is a leaf
// codec of cultcache-ts with the contract's bound added, so the bound holds on both doors of a document: encode and
// decode. A refusal names the domain and its bound, never the value (the leaf's own refusals do not echo one either).
import { codecs } from "@gamecult/cultcache-ts";
import type { Codec, SlotsCodec } from "@gamecult/cultcache-ts";

// A domain's wire form is its value, so its encode hands the checked value back: a caller that holds a number from
// outside (a factory argument, a key part) passes it through `encode` and keeps what comes out.
export interface Domain<TValue> extends Codec<TValue> {
  encode(value: TValue): TValue;
}

function bounded<TValue extends number | bigint | string>(
  leaf: Codec<TValue>,
  refusal: (value: TValue) => string | null,
): Domain<TValue> {
  const hold = (value: TValue): TValue => {
    const refused = refusal(value);
    if (refused !== null) throw new Error(refused);
    return value;
  };
  return {
    typeName: leaf.typeName,
    valueType: leaf.valueType,
    encode: (value) => hold(leaf.encode(value) as TValue),
    decode: (raw) => hold(leaf.decode(raw)),
  };
}

/** A result's position in its invocation's answers, counting from 1. */
export const seq = bounded(codecs.int32, (value) => (value >= 1 ? null : "Seq must be at least 1"));

/** A document or source version, never negative. */
export const version = bounded(codecs.int64, (value) => (value >= 0 ? null : "Version must be at least 0"));

/** A count, an extent or an index, never negative. */
export const count = bounded(codecs.int32, (value) => (value >= 0 ? null : "Count must be at least 0"));

/**
 * A name the contract joins into a record key: non-empty, no '.'. A domain admits no nil, and the library refuses a nil
 * in a value slot, so it is declared one.
 */
export const segment: Domain<string> = {
  ...bounded(codecs.string, (value) =>
    value === "" ? "Segment must be non-empty" : value.includes(".") ? "Segment must be free of '.'" : null,
  ),
  valueType: true,
};

/** An OpenType axis or feature tag: 4 printable ASCII bytes (0x20..=0x7E). */
export const fontTag: Domain<string> = {
  ...bounded(codecs.string, (value) => {
    if (value.length !== 4) return "FontTag must be 4 printable ASCII bytes";
    for (let index = 0; index < 4; index++) {
      const code = value.charCodeAt(index);
      if (code < 0x20 || code > 0x7e) return "FontTag must be 4 printable ASCII bytes";
    }
    return null;
  }),
  valueType: true,
};

/** One colour channel: a byte. */
export const channel = bounded(codecs.int32, (value) => (value >= 0 && value <= 255 ? null : "Rgba channel must be 0 to 255"));

/** A single non-control, non-space Unicode scalar for ShortcutKey.Char. */
export const charKeyScalar: Domain<string> = {
  ...bounded(codecs.string, (value) => {
    if (value.length === 0) return "CharKey must be a single non-control non-space Unicode scalar";
    const cp = value.codePointAt(0);
    if (cp === undefined || (cp >= 0xd800 && cp <= 0xdfff)) {
      return "CharKey must be a single non-control non-space Unicode scalar";
    }
    const expectedLen = cp > 0xffff ? 2 : 1;
    if (value.length !== expectedLen) {
      return "CharKey must be a single non-control non-space Unicode scalar";
    }
    if (cp <= 0x1f || (cp >= 0x7f && cp <= 0x9f) || cp === 0x20) {
      return "CharKey must be a single non-control non-space Unicode scalar";
    }
    return null;
  }),
  valueType: true,
};

/** A function key number (F1..F24), in 1..=24. */
export const functionKeyNumber = bounded(codecs.int32, (value) =>
  value >= 1 && value <= 24 ? null : "FunctionKey must be 1 to 24",
);

/** A finite IEEE 754 float64 (neither NaN nor infinite). */
export const finiteFloat64: Codec<number> = {
  typeName: codecs.float64.typeName,
  valueType: codecs.float64.valueType,
  encode(value) {
    if (typeof value !== "number" || !Number.isFinite(value)) {
      throw new Error("Float must be finite");
    }
    return codecs.float64.encode(value);
  },
  decode(raw) {
    const value = codecs.float64.decode(raw);
    if (!Number.isFinite(value)) {
      throw new Error("Float must be finite");
    }
    return value;
  },
};

/**
 * A slot the Rust type does not make optional. cultcache-ts reads nil in a string, bytes, record, list or union slot as
 * null (the reference's leaf rule), so the slot codec is declared a value type, which makes the library hand it the nil,
 * and a nil is refused here on decode and a null or undefined on encode. Typed names and the slots of a record pass
 * through. The refusal names the domain, never the value; the library's slot path locates it.
 */
export function present<TValue extends object>(codec: SlotsCodec<TValue>): SlotsCodec<TValue>;
export function present<TValue>(codec: Codec<TValue | null>): Codec<TValue>;
export function present(codec: Codec<unknown>): Codec<unknown> {
  const hold = (value: unknown): void => {
    if (value === null || value === undefined) throw new Error("Presence: the slot is required");
  };
  const held: Codec<unknown> = {
    get typeName() {
      return codec.typeName;
    },
    valueType: true,
    encode: (value) => (hold(value), codec.encode(value)),
    decode: (raw) => (hold(raw), codec.decode(raw)),
  };
  if (!("names" in codec)) return held;
  const record = codec as SlotsCodec<object>;
  return Object.defineProperties(held, {
    names: { get: () => record.names },
    members: { get: () => record.members },
  });
}

/** A required string: the string slot of a record whose Rust member is not an Option. */
export const text: Codec<string> = present(codecs.string);
