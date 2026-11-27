// Parity with the C# package, both ways. written-by-cs.cc is a store the C# package's CultCache wrote from its own
// builders (ParityTests.cs writes it); each of its five records re-encodes here to its value golden under keys.ts's
// key. written-by-ts.cc is the store this test writes from the ported builders, and ParityTests.cs reads it the same
// way. THING_PARITY_WRITE=1 rewrites written-by-ts.cc; every other run only reads the committed fixtures and writes a
// temp store whose catalog must equal the C# package's catalog-members.tsv.
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";

import {
  CultCache,
  SingleFileMessagePackBackingStore,
  documentPayloadBytes,
  inspectCultCacheBytes,
} from "@gamecult/cultcache-ts";
import {
  CommandResult,
  assetCatalogDocument,
  assetCatalogKey,
  commandInvocationDocument,
  commandResultDocument,
  compositionDocument,
  compositionKey,
  invocationKey,
  resultKey,
  surfaceDocument,
  surfaceKey,
  thingContract,
} from "@gamecult/thing-contract";

import { assetCatalogValue, fullComposition, fullSurface, golden, invocation, nonEmptyLines, parityDir } from "./builders.js";

const surface = fullSurface();
const composition = fullComposition();
const answered = invocation();
const result = CommandResult.pending(answered, 1, "working");
const catalog = assetCatalogValue();

const records: [key: string, golden: string][] = [
  [surfaceKey(surface.providerId, surface.label), "surface-all-arms.bin"],
  [compositionKey(composition.publisher, composition.name, composition.version), "composition-all-params.bin"],
  [invocationKey(answered.invocationId), "invocation-all-inputs.bin"],
  [resultKey(result.invocationId, result.seq), "result-pending.bin"],
  [assetCatalogKey(catalog.providerId, catalog.catalogId), "asset-catalog.bin"],
];

function openCache(file: string) {
  return CultCache.builder().withRegistry(thingContract).withGenericStore(new SingleFileMessagePackBackingStore(file)).build();
}

async function writeStore(file: string): Promise<void> {
  const cache = openCache(file);
  await cache.pullAllBackingStores();
  await cache.put(surfaceDocument, records[0][0], surface);
  await cache.put(compositionDocument, records[1][0], composition);
  await cache.put(commandInvocationDocument, records[2][0], answered);
  await cache.put(commandResultDocument, records[3][0], result);
  await cache.put(assetCatalogDocument, records[4][0], catalog);
}

/** The five records of an opened store each equal their golden's bytes under the package's own key. */
function assertFiveRecords(cache: CultCache): void {
  const snapshot = cache.snapshot();
  assert.deepEqual(snapshot.map((envelope) => envelope.key).sort(), records.map(([key]) => key).sort());
  for (const [key, file] of records) {
    const envelope = snapshot.find((candidate) => candidate.key === key);
    assert.ok(envelope !== undefined, key);
    assert.deepEqual(documentPayloadBytes(envelope.payload), golden(file), key);
  }
}

/** A store's catalog as the C# members file prints it, one group per document in the file's order of slots. */
function catalogGroups(rows: string[]): string[] {
  const groups = new Map<string, string[]>();
  for (const row of rows) {
    const [schemaId, slot, member, typeName] = row.split("\t");
    groups.set(schemaId, [...(groups.get(schemaId) ?? []), [slot, member, typeName].join("\t")]);
  }
  return [...groups.values()].map((group) => group.join("\n")).sort();
}

test("a store the C# package wrote opens to five records that re-encode to the goldens", async () => {
  const cache = openCache(join(parityDir, "written-by-cs.cc"));
  await cache.pullAllBackingStores();
  assertFiveRecords(cache);
  assert.deepEqual(cache.getRequired(surfaceDocument, records[0][0]), surface);
  assert.deepEqual(cache.getRequired(commandResultDocument, records[3][0]), result);
});

test("the store this package writes opens to the same five records, and its catalog is the C# catalog", async () => {
  const directory = mkdtempSync(join(tmpdir(), "thing-parity-"));
  try {
    const file = join(directory, "written-by-ts.cc");
    await writeStore(file);
    const reopened = openCache(file);
    await reopened.pullAllBackingStores();
    assertFiveRecords(reopened);

    const bytes = new Uint8Array(readFileSync(file));
    const mine = inspectCultCacheBytes(file, bytes).catalog.flatMap((entry) =>
      entry.members.map((member) => [entry.schemaId, member.slot, member.memberName, member.typeName].join("\t")),
    );
    assert.deepEqual(catalogGroups(mine), catalogGroups(nonEmptyLines(join(parityDir, "catalog-members.tsv"))));

    if (process.env.THING_PARITY_WRITE === "1") writeFileSync(join(parityDir, "written-by-ts.cc"), bytes);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test("the committed written-by-ts.cc opens to the five records", async () => {
  const cache = openCache(join(parityDir, "written-by-ts.cc"));
  await cache.pullAllBackingStores();
  assertFiveRecords(cache);
});
