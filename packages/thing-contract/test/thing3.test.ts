import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";

import {
  codecs,
  decodeDocumentPayload,
  documentPayloadBytes,
  documentPayloadFromBytes,
  encodeDocumentPayload,
} from "@gamecult/cultcache-ts";

import {
  ASSET_CATALOG_DOCUMENT_TYPE,
  ASSET_CATALOG_SCHEMA_NAME,
  ASSET_CATALOG_SCHEMA_VERSION,
  COMMAND_INVOCATION_DOCUMENT_TYPE,
  COMMAND_INVOCATION_SCHEMA_NAME,
  COMMAND_INVOCATION_SCHEMA_VERSION,
  CommandResult,
  COMPOSITION_DOCUMENT_DOCUMENT_TYPE,
  COMPOSITION_DOCUMENT_SCHEMA_NAME,
  COMPOSITION_DOCUMENT_SCHEMA_VERSION,
  EMPTY_PAYLOAD_SCHEMA,
  POINTER_EVENT_SCHEMA,
  SURFACE_DOCUMENT_DOCUMENT_TYPE,
  SURFACE_DOCUMENT_SCHEMA_NAME,
  SURFACE_DOCUMENT_SCHEMA_VERSION,
  WHEEL_EVENT_SCHEMA,
  WIDGET_MANIFEST_DOCUMENT_TYPE,
  WIDGET_MANIFEST_SCHEMA_NAME,
  WIDGET_MANIFEST_SCHEMA_VERSION,
  assetCatalogDocument,
  assetCatalogKey,
  assertChannel,
  assertCharKey,
  assertCount,
  assertFiniteF64,
  assertFontTag,
  assertNonNegF64,
  assertOpacity,
  assertSegment,
  assertSeq,
  assertSpanDim,
  assertVersion,
  commandInvocationDocument,
  commandResultCodec,
  commandResultDocument,
  compositionDocumentDocument,
  compositionKey,
  decodePointerEvent,
  decodeWheelEvent,
  encodePointerEvent,
  encodeWheelEvent,
  invocationKey,
  nonNullImmutableArray,
  nonNullList,
  providerOfSurfaceKey,
  resultKey,
  surfaceDocumentDocument,
  surfaceKey,
  thingContract,
  widgetManifestDocument,
} from "../src/index";

function resolveVectorsDir(): string {
  if (process.env.THING3_VECTORS_DIR) {
    return process.env.THING3_VECTORS_DIR;
  }
  return path.resolve(__dirname, "../../../../contracts/thing3/vectors");
}

test("document identity triples and auxiliary schema constants match Thing 3 Option A", () => {
  assert.equal(SURFACE_DOCUMENT_DOCUMENT_TYPE, "gamecult.thing3.surface");
  assert.equal(SURFACE_DOCUMENT_SCHEMA_NAME, "gamecult.thing3.surface");
  assert.equal(SURFACE_DOCUMENT_SCHEMA_VERSION, "gamecult.thing3.surface.v1");

  assert.equal(COMPOSITION_DOCUMENT_DOCUMENT_TYPE, "gamecult.thing3.composition");
  assert.equal(COMPOSITION_DOCUMENT_SCHEMA_NAME, "gamecult.thing3.composition");
  assert.equal(COMPOSITION_DOCUMENT_SCHEMA_VERSION, "gamecult.thing3.composition.v1");

  assert.equal(COMMAND_INVOCATION_DOCUMENT_TYPE, "gamecult.thing3.command_invocation");
  assert.equal(COMMAND_INVOCATION_SCHEMA_NAME, "gamecult.thing3.command_invocation");
  assert.equal(COMMAND_INVOCATION_SCHEMA_VERSION, "gamecult.thing3.command_invocation.v1");

  assert.equal(CommandResult.DOCUMENT_TYPE, "gamecult.thing3.command_result");
  assert.equal(CommandResult.SCHEMA_NAME, "gamecult.thing3.command_result");
  assert.equal(CommandResult.SCHEMA_VERSION, "gamecult.thing3.command_result.v1");

  assert.equal(ASSET_CATALOG_DOCUMENT_TYPE, "gamecult.thing3.asset_catalog");
  assert.equal(ASSET_CATALOG_SCHEMA_NAME, "gamecult.thing3.asset_catalog");
  assert.equal(ASSET_CATALOG_SCHEMA_VERSION, "gamecult.thing3.asset_catalog.v1");

  assert.equal(WIDGET_MANIFEST_DOCUMENT_TYPE, "gamecult.thing3.widget_manifest.v1");
  assert.equal(WIDGET_MANIFEST_SCHEMA_NAME, "gamecult.thing3.widget_manifest.v1");
  assert.equal(WIDGET_MANIFEST_SCHEMA_VERSION, "gamecult.thing3.widget_manifest.v1");

  assert.equal(EMPTY_PAYLOAD_SCHEMA, "gamecult.thing3.empty.v1");
  assert.equal(POINTER_EVENT_SCHEMA, "gamecult.thing3.pointer_event.v1");
  assert.equal(WHEEL_EVENT_SCHEMA, "gamecult.thing3.wheel_event.v1");

  assert.equal(thingContract.definitions.length, 5);
});

test("all six canonical Thing 3 vectors decode and re-encode byte-identically", () => {
  const dir = resolveVectorsDir();
  const cases = [
    { file: "surface.msgpack", def: surfaceDocumentDocument },
    { file: "composition.msgpack", def: compositionDocumentDocument },
    { file: "invocation.msgpack", def: commandInvocationDocument },
    { file: "result.msgpack", def: commandResultDocument },
    { file: "asset_catalog.msgpack", def: assetCatalogDocument },
    { file: "widget_manifest.msgpack", def: widgetManifestDocument },
  ] as const;

  for (const { file, def } of cases) {
    const raw = new Uint8Array(fs.readFileSync(path.join(dir, file)));
    const decoded = decodeDocumentPayload(def as never, documentPayloadFromBytes(raw));
    const reEncoded = documentPayloadBytes(encodeDocumentPayload(def as never, decoded as never));
    assert.deepEqual(reEncoded, raw, `${file} round-trip bytes must match Rust vector`);
  }

  // Verify decoded CommandResult from result.msgpack preserves #brand and frozen immutability
  const rawResult = new Uint8Array(fs.readFileSync(path.join(dir, "result.msgpack")));
  const decodedResult = decodeDocumentPayload(commandResultDocument, documentPayloadFromBytes(rawResult));
  assert.equal(CommandResult.isCommandResult(decodedResult), true);
  assert.equal(Object.isFrozen(decodedResult), true);
  assert.equal(Object.isFrozen(decodedResult.outcome), true);
  assert.equal(decodedResult.seq, 2);
});

test("CommandResult #brand refuses plain objects, spreads, clones, and prototype spoofing", () => {
  const dir = resolveVectorsDir();
  const rawInv = new Uint8Array(fs.readFileSync(path.join(dir, "invocation.msgpack")));
  const inv = decodeDocumentPayload(commandInvocationDocument, documentPayloadFromBytes(rawInv));

  const real = CommandResult.failed(inv, 1, "refused");
  assert.equal(CommandResult.isCommandResult(real), true);
  assert.equal(Object.isFrozen(real), true);

  const plain = {
    invocationId: inv.invocationId,
    seq: 1,
    outcome: { kind: "Failed", reason: "spoofed" },
  };
  const spread = { ...real };
  const cloned = structuredClone(plain);
  const protoFake = Object.assign(Object.create(CommandResult.prototype), plain);

  for (const fake of [plain, spread, cloned, protoFake, null, undefined, "completed"]) {
    assert.equal(CommandResult.isCommandResult(fake), false);
    assert.throws(() => commandResultCodec.encode(fake as CommandResult));
    assert.throws(() => commandResultDocument.schema.parse(fake));
    assert.throws(() => encodeDocumentPayload(commandResultDocument, fake as CommandResult));
  }

  assert.throws(() => CommandResult.failed(inv, 0, "bad seq"));
  assert.throws(() => CommandResult.failed(inv, -1, "bad seq"));
  assert.throws(() => CommandResult.pending(null as never, 1, "missing inv"));
});

test("nonNullList and nonNullImmutableArray refuse null/undefined containers and items", () => {
  const listCodec = nonNullList(codecs.string);
  const immCodec = nonNullImmutableArray(codecs.string);

  assert.deepEqual(listCodec.decode(listCodec.encode(["a", "b"])), ["a", "b"]);
  assert.deepEqual(immCodec.decode(immCodec.encode(["a", "b"])), ["a", "b"]);

  for (const bad of [null, undefined, ["a", null], ["a", undefined]]) {
    assert.throws(() => listCodec.encode(bad as never));
    assert.throws(() => immCodec.encode(bad as never));
  }
  assert.throws(() => listCodec.decode(null));
  assert.throws(() => listCodec.decode(["a", null]));
  assert.throws(() => immCodec.decode(null));
  assert.throws(() => immCodec.decode(["a", null]));
});

test("all eleven domain validators, key helpers, and pointer/wheel codecs enforce bounds", () => {
  assert.equal(assertSeq(1), 1);
  assert.throws(() => assertSeq(0));
  assert.equal(assertVersion(0), 0);
  assert.throws(() => assertVersion(-1));
  assert.equal(assertCount(0), 0);
  assert.throws(() => assertCount(-1));
  assert.equal(assertSegment("main"), "main");
  assert.throws(() => assertSegment(""));
  assert.throws(() => assertSegment("a.b"));
  assert.equal(assertFontTag("wght"), "wght");
  assert.throws(() => assertFontTag("wgt"));
  assert.equal(assertCharKey("k"), "k");
  assert.equal(assertCharKey("🎉"), "🎉");
  assert.throws(() => assertCharKey(""));
  assert.throws(() => assertCharKey("ab"));
  assert.equal(assertFiniteF64(-12.5), -12.5);
  assert.throws(() => assertFiniteF64(Number.NaN));
  assert.throws(() => assertFiniteF64(Number.POSITIVE_INFINITY));
  assert.equal(assertNonNegF64(0), 0);
  assert.throws(() => assertNonNegF64(-0.01));
  assert.equal(assertOpacity(0.5), 0.5);
  assert.throws(() => assertOpacity(-0.1));
  assert.throws(() => assertOpacity(1.1));
  assert.equal(assertChannel(255), 255);
  assert.throws(() => assertChannel(256));
  assert.equal(assertSpanDim(6), 6);
  assert.throws(() => assertSpanDim(0));
  assert.throws(() => assertSpanDim(7));

  assert.equal(surfaceKey("org.p", "main"), "thing:surface:org.p.main");
  assert.equal(providerOfSurfaceKey("thing:surface:org.p.main"), "org.p");
  assert.equal(compositionKey("org.p", "card", 2), "thing:composition:org.p.card.v2");
  assert.equal(invocationKey("inv-1"), "thing:invocation:inv-1");
  assert.equal(resultKey("inv-1", 3), "thing:result:inv-1.3");
  assert.equal(assetCatalogKey("org.p", "icons"), "thing:asset_catalog:org.p.icons");

  const ptr = encodePointerEvent({
    phase: { kind: "Down" },
    button: { kind: "Primary" },
    x: 1,
    y: 2,
    localX: 1,
    localY: 2,
    width: 100,
    height: 40,
    modifiers: { shift: false, ctrl: false, alt: false, meta: false },
    surfaceX: 1,
    surfaceY: 2,
    overSurface: true,
    target: null,
  });
  assert.equal(ptr.schema, POINTER_EVENT_SCHEMA);
  assert.equal(decodePointerEvent(ptr).overSurface, true);
  assert.throws(() => decodePointerEvent({ schema: "wrong", bytes: ptr.bytes }));

  const whl = encodeWheelEvent({
    x: 1,
    y: 2,
    localX: 1,
    localY: 2,
    width: 100,
    height: 40,
    deltaX: 0,
    deltaY: -12,
    unit: { kind: "Units" },
    modifiers: { shift: false, ctrl: false, alt: false, meta: false },
  });
  assert.equal(whl.schema, WHEEL_EVENT_SCHEMA);
  assert.equal(decodeWheelEvent(whl).deltaY, -12);
});
