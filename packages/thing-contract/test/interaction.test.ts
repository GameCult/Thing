import assert from "node:assert/strict";
import test from "node:test";

import { CultCachePayloadDepthError, MAX_PAYLOAD_DEPTH } from "@gamecult/cultcache-ts";
import {
  POINTER_EVENT_SCHEMA,
  WHEEL_EVENT_SCHEMA,
  decodePointerEvent,
  decodeWheelEvent,
  domain,
  encodePointerEvent,
  encodeWheelEvent,
  type PointerEventPayload,
  type WheelEventPayload,
} from "@gamecult/thing-contract";

import { CANARY } from "./builders.js";

test("pointer event payload round-trips and enforces schema, finite floats, trailing bytes, and depth", () => {
  const payload: PointerEventPayload = {
    phase: { kind: "Down" },
    button: { kind: "Secondary" },
    x: 120.5,
    y: 84.25,
    localX: 12.5,
    localY: 4.25,
    width: 240,
    height: 160,
    modifiers: { shift: true, ctrl: false, alt: true, meta: false },
  };
  const encoded = encodePointerEvent(payload);
  assert.equal(encoded.schema, POINTER_EVENT_SCHEMA);
  assert.deepStrictEqual(decodePointerEvent(encoded), payload);

  // Wrong schema refused.
  assert.throws(() => decodePointerEvent({ schema: WHEEL_EVENT_SCHEMA, bytes: encoded.bytes }), /schema mismatch/);

  // Empty bytes refused.
  assert.throws(() => decodePointerEvent({ schema: POINTER_EVENT_SCHEMA, bytes: new Uint8Array() }));

  // Trailing bytes refused.
  const trailing = new Uint8Array([...encoded.bytes, 0x00]);
  assert.throws(() => decodePointerEvent({ schema: POINTER_EVENT_SCHEMA, bytes: trailing }), /bytes after its value/);

  // Depth > 256 refused.
  const deep = new Uint8Array([...new Array<number>(MAX_PAYLOAD_DEPTH + 1).fill(0x91), 0xc0]);
  assert.throws(
    () => decodePointerEvent({ schema: POINTER_EVENT_SCHEMA, bytes: deep }),
    (err: unknown) => err instanceof CultCachePayloadDepthError,
  );

  // Non-finite floats refused on encode and decode.
  for (const bad of [Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY]) {
    assert.throws(() => encodePointerEvent({ ...payload, x: bad }), /Float must be finite/);
    assert.throws(() => encodePointerEvent({ ...payload, y: bad }), /Float must be finite/);
    assert.throws(() => encodePointerEvent({ ...payload, localX: bad }), /Float must be finite/);
    assert.throws(() => encodePointerEvent({ ...payload, localY: bad }), /Float must be finite/);
    assert.throws(() => encodePointerEvent({ ...payload, width: bad }), /Float must be finite/);
    assert.throws(() => encodePointerEvent({ ...payload, height: bad }), /Float must be finite/);
  }

  // Raw float64 NaN bytes refused on decode.
  const buf = new ArrayBuffer(8);
  new DataView(buf).setFloat64(0, Number.NaN);
  const nanBytes = new Uint8Array(buf);
  const rawNan = new Uint8Array([
    0x99,
    0x92, 0x00, 0x90,
    0x92, 0x00, 0x90,
    0xcb, ...nanBytes,
    0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
    0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
    0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
    0xcb, 0x3f, 0xf0, 0, 0, 0, 0, 0, 0,
    0xcb, 0x3f, 0xf0, 0, 0, 0, 0, 0, 0,
    0x94, 0xc2, 0xc2, 0xc2, 0xc2,
  ]);
  assert.throws(() => decodePointerEvent({ schema: POINTER_EVENT_SCHEMA, bytes: rawNan }), /Float must be finite/);
});

test("wheel event payload round-trips and enforces schema, finite floats, trailing bytes, and depth", () => {
  const payload: WheelEventPayload = {
    x: 10,
    y: 20,
    localX: 5,
    localY: 6,
    width: 100,
    height: 200,
    deltaX: -1.5,
    deltaY: 3.25,
    unit: { kind: "Lines" },
    modifiers: { shift: false, ctrl: true, alt: false, meta: true },
  };
  const encoded = encodeWheelEvent(payload);
  assert.equal(encoded.schema, WHEEL_EVENT_SCHEMA);
  assert.deepStrictEqual(decodeWheelEvent(encoded), payload);

  assert.throws(() => decodeWheelEvent({ schema: POINTER_EVENT_SCHEMA, bytes: encoded.bytes }), /schema mismatch/);
  assert.throws(() => decodeWheelEvent({ schema: WHEEL_EVENT_SCHEMA, bytes: new Uint8Array([...encoded.bytes, 0xc0]) }));

  const deep = new Uint8Array([...new Array<number>(MAX_PAYLOAD_DEPTH + 1).fill(0x91), 0xc0]);
  assert.throws(
    () => decodeWheelEvent({ schema: WHEEL_EVENT_SCHEMA, bytes: deep }),
    (err: unknown) => err instanceof CultCachePayloadDepthError,
  );

  for (const bad of [Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY]) {
    assert.throws(() => encodeWheelEvent({ ...payload, deltaX: bad }), /Float must be finite/);
    assert.throws(() => encodeWheelEvent({ ...payload, deltaY: bad }), /Float must be finite/);
  }
});

test("charKeyScalar and functionKeyNumber hold single-door bounds on encode and decode without echoing CANARY", () => {
  for (const valid of ["a", "Z", "0", "/", "é", "Ω", "😀"]) {
    assert.equal(domain.charKeyScalar.encode(valid), valid);
    assert.equal(domain.charKeyScalar.decode(valid), valid);
  }
  for (const invalid of ["", " ", "ab", "\0", "\n", "\r", "\t", "\x1f", "\x7f", "\u0080", "\u009f", "\uD800", CANARY]) {
    assert.throws(
      () => domain.charKeyScalar.encode(invalid),
      (err: unknown) =>
        err instanceof Error &&
        err.message === "CharKey must be a single non-control non-space Unicode scalar" &&
        !err.message.includes(CANARY),
    );
    assert.throws(
      () => domain.charKeyScalar.decode(invalid),
      (err: unknown) =>
        err instanceof Error &&
        err.message === "CharKey must be a single non-control non-space Unicode scalar" &&
        !err.message.includes(CANARY),
    );
  }

  for (let n = 1; n <= 24; n++) {
    assert.equal(domain.functionKeyNumber.encode(n), n);
    assert.equal(domain.functionKeyNumber.decode(n), n);
  }
  for (const bad of [-1, 0, 25, 100]) {
    assert.throws(() => domain.functionKeyNumber.encode(bad), /FunctionKey must be 1 to 24/);
    assert.throws(() => domain.functionKeyNumber.decode(bad), /FunctionKey must be 1 to 24/);
  }
});
