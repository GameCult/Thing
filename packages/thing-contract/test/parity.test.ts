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
  verifyContractCatalog,
  verifyContractCatalogEntry,
  verifyContractVersion,
  verifyStoreCatalog,
} from "@gamecult/thing-contract";

import { assetCatalogValue, fullComposition, fullSurface, golden, invocation, nonEmptyLines, parityDir } from "./builders.js";

const surface = fullSurface();
const composition = fullComposition();
const answered = invocation();
const result = CommandResult.pending(answered, 1, "working");
const catalog = assetCatalogValue();

const records: [key: string, golden: string][] = [
  [surfaceKey(surface.providerId, surface.label), "surface-v2-all-arms.bin"],
  [compositionKey(composition.publisher, composition.name, composition.version), "composition-v2-all-params.bin"],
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
  const cache = openCache(join(parityDir, "written-by-cs-v2.cc"));
  await cache.pullAllBackingStores();
  assertFiveRecords(cache);
  assert.deepEqual(cache.getRequired(surfaceDocument, records[0][0]), surface);
  assert.deepEqual(cache.getRequired(commandResultDocument, records[3][0]), result);
});

test("the store this package writes opens to the same five records, and its catalog is the C# catalog", async () => {
  const directory = mkdtempSync(join(tmpdir(), "thing-parity-"));
  try {
    const file = join(directory, "written-by-ts-v2.cc");
    await writeStore(file);
    const reopened = openCache(file);
    await reopened.pullAllBackingStores();
    assertFiveRecords(reopened);

    const bytes = new Uint8Array(readFileSync(file));
    const mine = inspectCultCacheBytes(file, bytes).catalog.flatMap((entry) =>
      entry.members.map((member) => [entry.schemaId, member.slot, member.memberName, member.typeName].join("\t")),
    );
    assert.deepEqual(catalogGroups(mine), catalogGroups(nonEmptyLines(join(parityDir, "catalog-members.tsv"))));

    if (process.env.THING_PARITY_WRITE === "1") writeFileSync(join(parityDir, "written-by-ts-v2.cc"), bytes);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test("the committed written-by-ts-v2.cc opens to the five records", async () => {
  const cache = openCache(join(parityDir, "written-by-ts-v2.cc"));
  await cache.pullAllBackingStores();
  assertFiveRecords(cache);
});

test("consumer version gate verifies v2 stores and rejects v1, v99, empty, legacy, and compatibleSchemaIds bypasses", () => {
  const rsV2Bytes = new Uint8Array(readFileSync(join(parityDir, "written-by-rs-v2.cc")));
  const csV2Bytes = new Uint8Array(readFileSync(join(parityDir, "written-by-cs-v2.cc")));
  const tsV2Bytes = new Uint8Array(readFileSync(join(parityDir, "written-by-ts-v2.cc")));

  const rsCatalog = verifyStoreCatalog("written-by-rs-v2.cc", rsV2Bytes);
  verifyStoreCatalog("written-by-cs-v2.cc", csV2Bytes);
  verifyStoreCatalog("written-by-ts-v2.cc", tsV2Bytes);

  for (const def of [
    surfaceDocument,
    compositionDocument,
    commandInvocationDocument,
    commandResultDocument,
    assetCatalogDocument,
  ]) {
    verifyContractVersion(rsCatalog, def);
  }

  // Historical v1 stores fail on surface.v1 != surface.v2 and composition.v1 != composition.v2.
  assert.throws(() => verifyStoreCatalog("written-by-rs.cc", new Uint8Array(readFileSync(join(parityDir, "written-by-rs.cc")))), /schemaVersion mismatch/);
  assert.throws(() => verifyStoreCatalog("written-by-cs.cc", new Uint8Array(readFileSync(join(parityDir, "written-by-cs.cc")))), /schemaVersion mismatch/);
  assert.throws(() => verifyStoreCatalog("written-by-ts.cc", new Uint8Array(readFileSync(join(parityDir, "written-by-ts.cc")))), /schemaVersion mismatch/);

  // legacy.envelope-array is refused.
  assert.throws(() => verifyStoreCatalog("legacy.cc", new Uint8Array([0x90])), /legacy\.envelope-array/);

  // Empty slot 2 on surface/composition (inspector substitutes .v1 != .v2) and spoofed versions on all 5 kinds fail verifyStoreCatalog.
  for (const [kind, version] of [
    ["gamecult.thing.surface", "gamecult.thing.surface.v2"],
    ["gamecult.thing.composition", "gamecult.thing.composition.v2"],
  ] as const) {
    const needle = Buffer.concat([Buffer.from([0xa0 + version.length]), Buffer.from(version, "utf8")]);
    const idx = Buffer.from(tsV2Bytes).indexOf(needle);
    assert.ok(idx >= 0, kind);
    const emptySlot2 = new Uint8Array([...tsV2Bytes.subarray(0, idx), 0xa0, ...tsV2Bytes.subarray(idx + needle.length)]);
    assert.throws(() => verifyStoreCatalog(`empty-${kind}.cc`, emptySlot2), /schemaVersion mismatch/);
  }

  for (const [kind, expected] of [
    ["gamecult.thing.surface", "gamecult.thing.surface.v2"],
    ["gamecult.thing.composition", "gamecult.thing.composition.v2"],
    ["gamecult.thing.command_invocation", "gamecult.thing.command_invocation.v1"],
    ["gamecult.thing.command_result", "gamecult.thing.command_result.v1"],
    ["gamecult.thing.asset_catalog", "gamecult.thing.asset_catalog.v1"],
  ] as const) {
    const shaId = `sha256:test-${kind}`;
    const validSha = [{ schemaId: shaId, schemaName: kind, schemaVersion: expected }];
    verifyContractCatalog(validSha, kind);
    verifyContractCatalogEntry(validSha, kind, shaId);

    // Step 2 & Step 4: compatibleSchemaIds resolution.
    const compatEntry = [{ schemaId: "sha256:primary", schemaName: "other.kind", schemaVersion: expected, compatibleSchemaIds: [shaId, kind] }];
    verifyContractCatalogEntry(compatEntry, kind, shaId);
    verifyContractCatalog(compatEntry, kind);

    // Spoofed v99, literal empty "", and missing entry are refused.
    assert.throws(() => verifyContractCatalog([{ schemaId: shaId, schemaName: kind, schemaVersion: `${kind}.v99` }], kind), /schemaVersion mismatch/);
    assert.throws(() => verifyContractCatalog([{ schemaId: shaId, schemaName: kind, schemaVersion: "" }], kind), /schemaVersion mismatch/);
    assert.throws(() => verifyContractCatalog([], kind), /missing catalog schemaVersion/);

    // Foreign entry claiming a contract kind via compatibleSchemaIds with wrong version is refused by verifyStoreCatalog.
    const spoofedNeedle = Buffer.from(expected, "utf8");
    const spoofedIdx = Buffer.from(tsV2Bytes).indexOf(spoofedNeedle);
    if (spoofedIdx >= 0) {
      const spoofedBytes = new Uint8Array(tsV2Bytes);
      Buffer.from(`${expected.slice(0, -1)}9`, "utf8").copy(spoofedBytes, spoofedIdx);
      assert.throws(() => verifyStoreCatalog(`spoof-${kind}.cc`, spoofedBytes), /schemaVersion mismatch/);
    }
  }

  // Foreign entry compatibleSchemaIds bypass inside verifyStoreCatalog (crafted minimal v1 snapshot).
  // [ "cultcache.store.v1", [ [ "foreign.id", "foreign.name", "gamecult.thing.surface.v1", "hash", "{}", ["gamecult.thing.surface"], [] ] ], [] ]
  const str = (s: string) => {
    const b = Buffer.from(s, "utf8");
    return [0xa0 + b.length, ...b];
  };
  const foreignBytes = new Uint8Array([
    0x93,
    ...str("cultcache.store.v1"),
    0x91,
    0x97,
    ...str("foreign.id"),
    ...str("foreign.name"),
    ...str("gamecult.thing.surface.v1"),
    ...str("hash"),
    ...str("{}"),
    0x91,
    ...str("gamecult.thing.surface"),
    0x90,
    0x90,
  ]);
  assert.throws(() => verifyStoreCatalog("foreign-bypass.cc", foreignBytes), /schemaVersion mismatch/);
});
