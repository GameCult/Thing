import { inspectCultCacheBytes } from "@gamecult/cultcache-ts";
import type { InspectedCatalogEntry } from "@gamecult/cultcache-ts";

import {
  assetCatalogDocument,
  commandInvocationDocument,
  commandResultDocument,
  compositionDocument,
  surfaceDocument,
} from "./documents.js";

export interface CatalogEntryLike {
  readonly schemaId: string;
  readonly schemaName: string;
  readonly schemaVersion: string;
  readonly compatibleSchemaIds?: readonly string[];
}

export interface ContractDocumentVersion {
  readonly type: string;
  readonly schemaName?: string;
  readonly schemaVersion?: string;
}

const CONTRACT_DEFINITIONS: readonly ContractDocumentVersion[] = [
  surfaceDocument,
  compositionDocument,
  commandInvocationDocument,
  commandResultDocument,
  assetCatalogDocument,
];

const EXPECTED_VERSIONS = new Map<string, string>(
  CONTRACT_DEFINITIONS.map((definition) => {
    const schemaName = definition.schemaName ?? definition.type;
    if (!definition.schemaVersion) {
      throw new Error(`${schemaName}: contract document definition is missing schemaVersion`);
    }
    return [schemaName, definition.schemaVersion];
  }),
);

export function isContractKind(contractKind: string): boolean {
  return EXPECTED_VERSIONS.has(contractKind);
}

function resolveCatalogEntry(
  catalog: readonly CatalogEntryLike[],
  type: string,
  entryId?: string,
): CatalogEntryLike | undefined {
  if (entryId !== undefined) {
    const exactEntry = catalog.find((entry) => entry.schemaId === entryId);
    if (exactEntry !== undefined) return exactEntry;
    const compatEntry = catalog.find((entry) => (entry.compatibleSchemaIds ?? []).includes(entryId));
    if (compatEntry !== undefined) return compatEntry;
  }
  const exactType = catalog.find((entry) => entry.schemaId === type);
  if (exactType !== undefined) return exactType;
  const compatType = catalog.find((entry) => (entry.compatibleSchemaIds ?? []).includes(type));
  if (compatType !== undefined) return compatType;
  return catalog.find((entry) => entry.schemaName === type || entry.schemaId === type);
}

function verifyExpected(
  catalog: readonly CatalogEntryLike[],
  type: string,
  expected: string,
  entryId?: string,
): void {
  const entry = resolveCatalogEntry(catalog, type, entryId);
  const label = entryId ?? type;
  if (entry === undefined) {
    throw new Error(`${label}: missing catalog schemaVersion (expected ${JSON.stringify(expected)})`);
  }
  if (entry.schemaVersion !== expected) {
    throw new Error(
      `${label}: schemaVersion mismatch (got ${JSON.stringify(entry.schemaVersion)}, expected ${JSON.stringify(expected)})`,
    );
  }
}

export function verifyContractVersion(
  catalog: readonly CatalogEntryLike[],
  definition: ContractDocumentVersion,
  entryId?: string,
): void {
  const schemaName = definition.schemaName ?? definition.type;
  const expected = definition.schemaVersion ?? EXPECTED_VERSIONS.get(schemaName);
  if (!expected) {
    throw new Error(`${schemaName}: contract document definition is missing schemaVersion`);
  }
  verifyExpected(catalog, schemaName, expected, entryId);
}

export function verifyContractCatalogEntry(
  catalog: readonly CatalogEntryLike[],
  contractKind: string,
  entryId?: string,
): void {
  const expected = EXPECTED_VERSIONS.get(contractKind);
  if (expected === undefined) return;
  verifyExpected(catalog, contractKind, expected, entryId);
}

export function verifyContractCatalog(catalog: readonly CatalogEntryLike[], contractKind: string): void {
  verifyContractCatalogEntry(catalog, contractKind, undefined);
}

export function verifyStoreCatalog(filePath: string, bytes: Uint8Array): InspectedCatalogEntry[] {
  const inspection = inspectCultCacheBytes(filePath, bytes);
  if (inspection.format === "legacy.envelope-array") {
    throw new Error(`${filePath}: legacy.envelope-array stores are rejected by Thing v2 version gate`);
  }
  for (const entry of inspection.catalog) {
    const candidates = [entry.schemaId, entry.schemaName, ...entry.compatibleSchemaIds];
    for (const candidate of candidates) {
      const expected = EXPECTED_VERSIONS.get(candidate);
      if (expected !== undefined && entry.schemaVersion !== expected) {
        throw new Error(
          `${entry.schemaId}: schemaVersion mismatch (got ${JSON.stringify(entry.schemaVersion)}, expected ${JSON.stringify(expected)})`,
        );
      }
    }
  }
  return inspection.catalog;
}
