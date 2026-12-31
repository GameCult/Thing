import {
  decodeDocumentPayload,
  defineDocumentType,
  documentPayloadBytes,
  documentPayloadFromBytes,
  encodeDocumentPayload,
  type AnyCultCacheDocumentDefinition,
  type CultCacheSchemaCatalogMember,
} from "@gamecult/cultcache-ts";

import {
  decodePointerEvent,
  decodeWheelEvent,
  encodePointerEvent,
  encodeWheelEvent,
} from "../codecs.js";
import {
  assetCatalogDocument,
  commandInvocationDocument,
  commandResultDocument,
  compositionDocument,
  surfaceDocument,
} from "../documents.js";
import { assetCatalogKey, compositionKey, invocationKey, resultKey, surfaceKey } from "../keys.js";
import type { CommandResult } from "../result.js";
import type {
  AssetCatalog,
  CommandInvocation,
  CompositionDocument,
  SurfaceDocument,
} from "../types.js";
import {
  resolveCatalogMembers,
  resolveSchemaIdentity,
  type CultDocumentDescriptor,
} from "./binding.js";

export interface EncodedDocument {
  readonly key: string;
  readonly bytes: Uint8Array;
}

export interface EncodedState {
  readonly key: string;
  readonly schema: string;
  readonly bytes: Uint8Array;
  readonly members: readonly CultCacheSchemaCatalogMember[];
}

export interface StateSchemaInfo {
  readonly schemaId: string;
  readonly schemaName: string;
  readonly schemaVersion: string;
  readonly members: readonly CultCacheSchemaCatalogMember[];
}

export function schemaMembersOf(desc: CultDocumentDescriptor<any>): readonly CultCacheSchemaCatalogMember[] {
  return resolveCatalogMembers(desc);
}

export function stateSchemaOf(desc: CultDocumentDescriptor<any>): StateSchemaInfo {
  return resolveSchemaIdentity(desc);
}

function isMsgPackArrayPayload(bytes: Uint8Array): boolean {
  if (bytes.length === 0) return false;
  const tag = bytes[0];
  return (tag >= 0x90 && tag <= 0x9f) || tag === 0xdc || tag === 0xdd;
}

function asDocumentDefinition<T extends object>(desc: CultDocumentDescriptor<T>): AnyCultCacheDocumentDefinition {
  const { schemaId, schemaName, schemaVersion, members } = resolveSchemaIdentity(desc);
  if (!desc.codec && !desc.formatter) {
    throw new Error("State record encoding/decoding requires a positional SlotsCodec or array formatter");
  }
  if (desc.type && desc.schema) {
    return desc as AnyCultCacheDocumentDefinition;
  }
  return defineDocumentType({
    type: schemaId,
    schemaName,
    schemaId,
    schemaVersion,
    members: [...members],
    schema: desc.schema ?? { parse: (input: unknown) => input as T },
    codec: desc.codec,
    formatter: desc.formatter,
  });
}

export function encodeSurface(doc: SurfaceDocument): EncodedDocument {
  const key = surfaceKey(doc.providerId, doc.label);
  const bytes = documentPayloadBytes(encodeDocumentPayload(surfaceDocument, doc));
  return { key, bytes };
}

export function decodeSurface(bytes: Uint8Array): SurfaceDocument {
  return decodeDocumentPayload(surfaceDocument, documentPayloadFromBytes(bytes));
}

export function encodeComposition(doc: CompositionDocument): EncodedDocument {
  const key = compositionKey(doc.publisher, doc.name, doc.version);
  const bytes = documentPayloadBytes(encodeDocumentPayload(compositionDocument, doc));
  return { key, bytes };
}

export function decodeComposition(bytes: Uint8Array): CompositionDocument {
  return decodeDocumentPayload(compositionDocument, documentPayloadFromBytes(bytes));
}

export function encodeAssetCatalog(doc: AssetCatalog): EncodedDocument {
  const key = assetCatalogKey(doc.providerId, doc.catalogId);
  const bytes = documentPayloadBytes(encodeDocumentPayload(assetCatalogDocument, doc));
  return { key, bytes };
}

export function decodeAssetCatalog(bytes: Uint8Array): AssetCatalog {
  return decodeDocumentPayload(assetCatalogDocument, documentPayloadFromBytes(bytes));
}

export function encodeInvocation(invocation: CommandInvocation): EncodedDocument {
  const key = invocationKey(invocation.invocationId);
  const bytes = documentPayloadBytes(encodeDocumentPayload(commandInvocationDocument, invocation));
  return { key, bytes };
}

export function decodeInvocation(bytes: Uint8Array): CommandInvocation {
  return decodeDocumentPayload(commandInvocationDocument, documentPayloadFromBytes(bytes));
}

export function encodeResult(result: CommandResult): EncodedDocument {
  const key = resultKey(result.invocationId, result.seq);
  const bytes = documentPayloadBytes(encodeDocumentPayload(commandResultDocument, result));
  return { key, bytes };
}

export function decodeResult(bytes: Uint8Array): CommandResult {
  return decodeDocumentPayload(commandResultDocument, documentPayloadFromBytes(bytes));
}

export function encodeState<T extends object>(
  desc: CultDocumentDescriptor<T>,
  key: string,
  value: T,
): EncodedState {
  if (typeof key !== "string" || key.length === 0) {
    throw new Error("State record key must be non-empty");
  }
  const info = stateSchemaOf(desc);
  const definition = asDocumentDefinition(desc);
  const bytes = documentPayloadBytes(encodeDocumentPayload(definition, value));
  if (!isMsgPackArrayPayload(bytes)) {
    throw new Error("State record payload must be a positional MessagePack array");
  }
  return {
    key,
    schema: info.schemaId,
    bytes,
    members: info.members,
  };
}

export function decodeState<T extends object>(desc: CultDocumentDescriptor<T>, bytes: Uint8Array): T {
  stateSchemaOf(desc);
  const definition = asDocumentDefinition(desc);
  if (!isMsgPackArrayPayload(bytes)) {
    throw new Error("State record payload must be a positional MessagePack array");
  }
  return decodeDocumentPayload(definition, documentPayloadFromBytes(bytes)) as T;
}

export const ThingWire = Object.freeze({
  encodeSurface,
  decodeSurface,
  encodeComposition,
  decodeComposition,
  encodeAssetCatalog,
  decodeAssetCatalog,
  encodeInvocation,
  decodeInvocation,
  encodeResult,
  decodeResult,
  encodePointerEvent,
  decodePointerEvent,
  encodeWheelEvent,
  decodeWheelEvent,
  encodeState,
  decodeState,
  schemaMembersOf,
  stateSchemaOf,
});
