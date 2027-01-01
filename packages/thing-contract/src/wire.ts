import {
  decodeDocumentPayload,
  defineDocumentRegistry,
  defineDocumentType,
  documentPayloadBytes,
  documentPayloadFromBytes,
  encodeDocumentPayload,
} from "@gamecult/cultcache-ts";

import {
  dragEventPayloadCodec,
  pointerEventPayloadCodec,
  wheelEventPayloadCodec,
} from "./gen/codecs";
import {
  assetCatalogDocument,
  commandInvocationDocument,
  commandResultDocument,
  compositionDocumentDocument,
  surfaceDocumentDocument,
} from "./gen/documents";
import type {
  DragEventPayload,
  PointerEventPayload,
  RecordPayload,
  WheelEventPayload,
} from "./gen/types";

export const EMPTY_PAYLOAD_SCHEMA = "gamecult.thing3.empty.v1";
export const POINTER_EVENT_SCHEMA = "gamecult.thing3.pointer_event.v1";
export const WHEEL_EVENT_SCHEMA = "gamecult.thing3.wheel_event.v1";
export const DRAG_EVENT_SCHEMA = "gamecult.thing3.drag_event.v1";

const pointerEventDef = defineDocumentType({
  type: POINTER_EVENT_SCHEMA,
  schemaName: POINTER_EVENT_SCHEMA,
  schemaVersion: POINTER_EVENT_SCHEMA,
  schema: { parse: (input: unknown) => input as PointerEventPayload },
  codec: pointerEventPayloadCodec,
});

const wheelEventDef = defineDocumentType({
  type: WHEEL_EVENT_SCHEMA,
  schemaName: WHEEL_EVENT_SCHEMA,
  schemaVersion: WHEEL_EVENT_SCHEMA,
  schema: { parse: (input: unknown) => input as WheelEventPayload },
  codec: wheelEventPayloadCodec,
});

const dragEventDef = defineDocumentType({
  type: DRAG_EVENT_SCHEMA,
  schemaName: DRAG_EVENT_SCHEMA,
  schemaVersion: DRAG_EVENT_SCHEMA,
  schema: { parse: (input: unknown) => input as DragEventPayload },
  codec: dragEventPayloadCodec,
});

export function encodePointerEvent(payload: PointerEventPayload): RecordPayload {
  const bytes = documentPayloadBytes(encodeDocumentPayload(pointerEventDef, payload));
  return { schema: POINTER_EVENT_SCHEMA, bytes };
}

export function decodePointerEvent(payload: RecordPayload): PointerEventPayload {
  if (payload === null || typeof payload !== "object") {
    throw new Error("PointerEventPayload RecordPayload must be present");
  }
  if (payload.schema !== POINTER_EVENT_SCHEMA) {
    throw new Error(
      `PointerEventPayload schema mismatch: got ${JSON.stringify(payload.schema)}, expected ${JSON.stringify(POINTER_EVENT_SCHEMA)}`,
    );
  }
  if (!(payload.bytes instanceof Uint8Array) || payload.bytes.length === 0) {
    throw new Error("PointerEventPayload bytes must be a non-empty Uint8Array");
  }
  return decodeDocumentPayload(pointerEventDef, documentPayloadFromBytes(payload.bytes));
}

export function encodeWheelEvent(payload: WheelEventPayload): RecordPayload {
  const bytes = documentPayloadBytes(encodeDocumentPayload(wheelEventDef, payload));
  return { schema: WHEEL_EVENT_SCHEMA, bytes };
}

export function decodeWheelEvent(payload: RecordPayload): WheelEventPayload {
  if (payload === null || typeof payload !== "object") {
    throw new Error("WheelEventPayload RecordPayload must be present");
  }
  if (payload.schema !== WHEEL_EVENT_SCHEMA) {
    throw new Error(
      `WheelEventPayload schema mismatch: got ${JSON.stringify(payload.schema)}, expected ${JSON.stringify(WHEEL_EVENT_SCHEMA)}`,
    );
  }
  if (!(payload.bytes instanceof Uint8Array) || payload.bytes.length === 0) {
    throw new Error("WheelEventPayload bytes must be a non-empty Uint8Array");
  }
  return decodeDocumentPayload(wheelEventDef, documentPayloadFromBytes(payload.bytes));
}

export function encodeDragEvent(payload: DragEventPayload): RecordPayload {
  const bytes = documentPayloadBytes(encodeDocumentPayload(dragEventDef, payload));
  return { schema: DRAG_EVENT_SCHEMA, bytes };
}

export function decodeDragEvent(payload: RecordPayload): DragEventPayload {
  if (payload === null || typeof payload !== "object") {
    throw new Error("DragEventPayload RecordPayload must be present");
  }
  if (payload.schema !== DRAG_EVENT_SCHEMA) {
    throw new Error(
      `DragEventPayload schema mismatch: got ${JSON.stringify(payload.schema)}, expected ${JSON.stringify(DRAG_EVENT_SCHEMA)}`,
    );
  }
  if (!(payload.bytes instanceof Uint8Array) || payload.bytes.length === 0) {
    throw new Error("DragEventPayload bytes must be a non-empty Uint8Array");
  }
  return decodeDocumentPayload(dragEventDef, documentPayloadFromBytes(payload.bytes));
}

/** The five contract document types (WidgetManifest rides 0x01/0x03 state). */
export const thingContract = defineDocumentRegistry(
  surfaceDocumentDocument,
  compositionDocumentDocument,
  commandInvocationDocument,
  commandResultDocument,
  assetCatalogDocument,
);
