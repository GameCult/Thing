import assert from "node:assert/strict";
import test from "node:test";

import { CultCachePayloadDepthError, MAX_PAYLOAD_DEPTH } from "@gamecult/cultcache-ts";
import {
  POINTER_EVENT_SCHEMA,
  WHEEL_EVENT_SCHEMA,
  codecs,
  decodePointerEvent,
  decodeWheelEvent,
  domain,
  encodePointerEvent,
  encodeWheelEvent,
  type PointerEventPayload,
  type PointerHitTarget,
  type WheelEventPayload,
} from "@gamecult/thing-contract";

import { CANARY } from "./builders.js";

test("pointer event payload round-trips and enforces schema, finite floats, trailing bytes, and depth", () => {
  const hitTarget: PointerHitTarget = {
    node: "drop-slot",
    items: ["track-1", "clip-4"],
    x: 0.25,
    y: 0.75,
    localX: 30,
    localY: 45,
    width: 120,
    height: 60,
  };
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
    surfaceX: 310.5,
    surfaceY: 192.25,
    overSurface: true,
    target: hitTarget,
  };
  const encoded = encodePointerEvent(payload);
  assert.equal(encoded.schema, POINTER_EVENT_SCHEMA);
  assert.deepStrictEqual(decodePointerEvent(encoded), payload);

  const nullTargetPayload: PointerEventPayload = {
    ...payload,
    overSurface: false,
    target: null,
  };
  assert.deepStrictEqual(decodePointerEvent(encodePointerEvent(nullTargetPayload)), nullTargetPayload);

  // Wrong schema refused.
  assert.throws(() => decodePointerEvent({ schema: WHEEL_EVENT_SCHEMA, bytes: encoded.bytes }), /schema mismatch/);

  // Empty bytes refused.
  assert.throws(() => decodePointerEvent({ schema: POINTER_EVENT_SCHEMA, bytes: new Uint8Array() }));

  // Trailing bytes refused.
  const trailing = new Uint8Array([...encoded.bytes, 0x00]);
  assert.throws(() => decodePointerEvent({ schema: POINTER_EVENT_SCHEMA, bytes: trailing }), /bytes after its first MessagePack value/);

  // Depth 256 passes depth gate (fails schema decode as non-13-slot array, not depth error); depth 257 throws depth error.
  const depth256 = new Uint8Array([...new Array<number>(MAX_PAYLOAD_DEPTH).fill(0x91), 0xc0]);
  assert.throws(
    () => decodePointerEvent({ schema: POINTER_EVENT_SCHEMA, bytes: depth256 }),
    (err: unknown) => !(err instanceof CultCachePayloadDepthError),
  );
  const deep = new Uint8Array([...new Array<number>(MAX_PAYLOAD_DEPTH + 1).fill(0x91), 0xc0]);
  assert.throws(
    () => decodePointerEvent({ schema: POINTER_EVENT_SCHEMA, bytes: deep }),
    (err: unknown) => err instanceof CultCachePayloadDepthError,
  );

  // -0.0 preserved across encode/decode.
  const negZero = encodePointerEvent({ ...payload, x: -0.0, localX: -0.0, surfaceX: -0.0 });
  const negZeroDecoded = decodePointerEvent(negZero);
  assert.ok(Object.is(negZeroDecoded.x, -0.0));
  assert.ok(Object.is(negZeroDecoded.localX, -0.0));
  assert.ok(Object.is(negZeroDecoded.surfaceX, -0.0));

  // Non-finite floats refused on encode and decode (including surfaceX, surfaceY, and PointerHitTarget).
  for (const bad of [Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY]) {
    assert.throws(() => encodePointerEvent({ ...payload, x: bad }), /Float must be finite/);
    assert.throws(() => encodePointerEvent({ ...payload, y: bad }), /Float must be finite/);
    assert.throws(() => encodePointerEvent({ ...payload, localX: bad }), /Float must be finite/);
    assert.throws(() => encodePointerEvent({ ...payload, localY: bad }), /Float must be finite/);
    assert.throws(() => encodePointerEvent({ ...payload, width: bad }), /Float must be finite/);
    assert.throws(() => encodePointerEvent({ ...payload, height: bad }), /Float must be finite/);
    assert.throws(() => encodePointerEvent({ ...payload, surfaceX: bad }), /Float must be finite/);
    assert.throws(() => encodePointerEvent({ ...payload, surfaceY: bad }), /Float must be finite/);

    assert.throws(() => encodePointerEvent({ ...payload, target: { ...hitTarget, x: bad } }), /Float must be finite/);
    assert.throws(() => encodePointerEvent({ ...payload, target: { ...hitTarget, y: bad } }), /Float must be finite/);
    assert.throws(() => encodePointerEvent({ ...payload, target: { ...hitTarget, localX: bad } }), /Float must be finite/);
    assert.throws(() => encodePointerEvent({ ...payload, target: { ...hitTarget, localY: bad } }), /Float must be finite/);
    assert.throws(() => encodePointerEvent({ ...payload, target: { ...hitTarget, width: bad } }), /Float must be finite/);
    assert.throws(() => encodePointerEvent({ ...payload, target: { ...hitTarget, height: bad } }), /Float must be finite/);

    // Raw float64 NaN/Inf bytes refused on decode (0x9d = 13-slot fixarray).
    const f64Buf = new ArrayBuffer(8);
    new DataView(f64Buf).setFloat64(0, bad);
    const rawF64 = new Uint8Array([
      0x9d,
      0x92, 0x00, 0x90,
      0x92, 0x00, 0x90,
      0xcb, ...new Uint8Array(f64Buf),
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xcb, 0x3f, 0xf0, 0, 0, 0, 0, 0, 0,
      0xcb, 0x3f, 0xf0, 0, 0, 0, 0, 0, 0,
      0x94, 0xc2, 0xc2, 0xc2, 0xc2,
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xc3,
      0xc0,
    ]);
    assert.throws(() => decodePointerEvent({ schema: POINTER_EVENT_SCHEMA, bytes: rawF64 }), /Float must be finite/);

    // Raw float64 NaN/Inf in slot 9 (surfaceX) refused on decode.
    const rawSurfaceXF64 = new Uint8Array([
      0x9d,
      0x92, 0x00, 0x90,
      0x92, 0x00, 0x90,
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xcb, 0x3f, 0xf0, 0, 0, 0, 0, 0, 0,
      0xcb, 0x3f, 0xf0, 0, 0, 0, 0, 0, 0,
      0x94, 0xc2, 0xc2, 0xc2, 0xc2,
      0xcb, ...new Uint8Array(f64Buf),
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xc3,
      0xc0,
    ]);
    assert.throws(() => decodePointerEvent({ schema: POINTER_EVENT_SCHEMA, bytes: rawSurfaceXF64 }), /Float must be finite/);

    // Raw float32 NaN/Inf bytes refused on decode.
    const f32Buf = new ArrayBuffer(4);
    new DataView(f32Buf).setFloat32(0, bad);
    const rawF32 = new Uint8Array([
      0x9d,
      0x92, 0x00, 0x90,
      0x92, 0x00, 0x90,
      0xca, ...new Uint8Array(f32Buf),
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xcb, 0x3f, 0xf0, 0, 0, 0, 0, 0, 0,
      0xcb, 0x3f, 0xf0, 0, 0, 0, 0, 0, 0,
      0x94, 0xc2, 0xc2, 0xc2, 0xc2,
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xc3,
      0xc0,
    ]);
    assert.throws(() => decodePointerEvent({ schema: POINTER_EVENT_SCHEMA, bytes: rawF32 }), /Float must be finite/);
  }

  // HitMode union arms round-trip cleanly and refuse arm 3.
  assert.deepStrictEqual(codecs.hitMode.decode(codecs.hitMode.encode({ kind: "Auto" })), { kind: "Auto" });
  assert.deepStrictEqual(codecs.hitMode.decode(codecs.hitMode.encode({ kind: "Ignore" })), { kind: "Ignore" });
  assert.deepStrictEqual(codecs.hitMode.decode(codecs.hitMode.encode({ kind: "DropTarget" })), { kind: "DropTarget" });
  assert.throws(() => codecs.hitMode.decode([3, []]), /Union HitMode/);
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

  // -0.0 preserved across encode/decode.
  const negZero = encodeWheelEvent({ ...payload, deltaX: -0.0, deltaY: -0.0 });
  const negZeroDecoded = decodeWheelEvent(negZero);
  assert.ok(Object.is(negZeroDecoded.deltaX, -0.0));
  assert.ok(Object.is(negZeroDecoded.deltaY, -0.0));

  assert.throws(() => decodeWheelEvent({ schema: POINTER_EVENT_SCHEMA, bytes: encoded.bytes }), /schema mismatch/);
  assert.throws(() => decodeWheelEvent({ schema: WHEEL_EVENT_SCHEMA, bytes: new Uint8Array() }));
  assert.throws(() => decodeWheelEvent({ schema: WHEEL_EVENT_SCHEMA, bytes: new Uint8Array([...encoded.bytes, 0xc0]) }));

  // Depth 256 passes depth gate; depth 257 throws depth error.
  const depth256 = new Uint8Array([...new Array<number>(MAX_PAYLOAD_DEPTH).fill(0x91), 0xc0]);
  assert.throws(
    () => decodeWheelEvent({ schema: WHEEL_EVENT_SCHEMA, bytes: depth256 }),
    (err: unknown) => !(err instanceof CultCachePayloadDepthError),
  );
  const deep = new Uint8Array([...new Array<number>(MAX_PAYLOAD_DEPTH + 1).fill(0x91), 0xc0]);
  assert.throws(
    () => decodeWheelEvent({ schema: WHEEL_EVENT_SCHEMA, bytes: deep }),
    (err: unknown) => err instanceof CultCachePayloadDepthError,
  );

  for (const bad of [Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY]) {
    assert.throws(() => encodeWheelEvent({ ...payload, deltaX: bad }), /Float must be finite/);
    assert.throws(() => encodeWheelEvent({ ...payload, deltaY: bad }), /Float must be finite/);

    // Raw float64 NaN/Inf bytes refused on decode.
    const f64Buf = new ArrayBuffer(8);
    new DataView(f64Buf).setFloat64(0, bad);
    const rawF64 = new Uint8Array([
      0x9a,
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xcb, 0x3f, 0xf0, 0, 0, 0, 0, 0, 0,
      0xcb, 0x3f, 0xf0, 0, 0, 0, 0, 0, 0,
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xcb, ...new Uint8Array(f64Buf),
      0x92, 0x00, 0x90,
      0x94, 0xc2, 0xc2, 0xc2, 0xc2,
    ]);
    assert.throws(() => decodeWheelEvent({ schema: WHEEL_EVENT_SCHEMA, bytes: rawF64 }), /Float must be finite/);

    // Raw float32 NaN/Inf bytes refused on decode.
    const f32Buf = new ArrayBuffer(4);
    new DataView(f32Buf).setFloat32(0, bad);
    const rawF32 = new Uint8Array([
      0x9a,
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xcb, 0x3f, 0xf0, 0, 0, 0, 0, 0, 0,
      0xcb, 0x3f, 0xf0, 0, 0, 0, 0, 0, 0,
      0xcb, 0, 0, 0, 0, 0, 0, 0, 0,
      0xca, ...new Uint8Array(f32Buf),
      0x92, 0x00, 0x90,
      0x94, 0xc2, 0xc2, 0xc2, 0xc2,
    ]);
    assert.throws(() => decodeWheelEvent({ schema: WHEEL_EVENT_SCHEMA, bytes: rawF32 }), /Float must be finite/);
  }
});

test("charKeyScalar and functionKeyNumber hold single-door bounds on encode and decode without echoing CANARY", () => {
  for (const valid of ["a", "Z", "0", "/", "é", "Ω", "😀"]) {
    assert.equal(domain.charKeyScalar.encode(valid), valid);
    assert.equal(domain.charKeyScalar.decode(valid), valid);
  }
  for (const invalid of [
    "", " ", "ab", "\0", "\n", "\r", "\t", "\x1f", "\x7f", "\u0080", "\u009f",
    "\uD800", "\uDC00", "\uDC00\uD800", CANARY,
  ]) {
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
