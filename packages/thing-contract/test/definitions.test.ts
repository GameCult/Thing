// The five definitions carry the crate's cultcache(type, schema) and, per document slot, the reference's member name
// and C# type name that a store's schema catalog is compared on. The members are read from the C# package's catalog
// (tests/thing-contract-parity/catalog-members.tsv), never restated here.
import assert from "node:assert/strict";
import { join } from "node:path";
import test from "node:test";

import {
  assetCatalogDocument,
  commandInvocationDocument,
  commandResultDocument,
  compositionDocument,
  surfaceDocument,
  thingContract,
} from "@gamecult/thing-contract";

import { nonEmptyLines, parityDir } from "./builders.js";

const NS = "GameCult.Thing.Contract.";

const rustName: Record<string, string> = {
  "gamecult.thing.surface": "SurfaceDocument",
  "gamecult.thing.composition": "CompositionDocument",
  "gamecult.thing.command_invocation": "CommandInvocation",
  "gamecult.thing.command_result": "CommandResult",
  "gamecult.thing.asset_catalog": "AssetCatalog",
};

const definitions = [
  [surfaceDocument, "gamecult.thing.surface", "gamecult.thing.surface.v2"],
  [compositionDocument, "gamecult.thing.composition", "gamecult.thing.composition.v2"],
  [commandInvocationDocument, "gamecult.thing.command_invocation", "gamecult.thing.command_invocation.v1"],
  [commandResultDocument, "gamecult.thing.command_result", "gamecult.thing.command_result.v1"],
  [assetCatalogDocument, "gamecult.thing.asset_catalog", "gamecult.thing.asset_catalog.v1"],
] as const;

/** The catalog's rows grouped by C# schema id, each group as `slot:Member:TypeName` strings. */
function catalogGroups(): string[][] {
  const groups = new Map<string, string[]>();
  for (const row of nonEmptyLines(join(parityDir, "catalog-members.tsv"))) {
    const [schemaId, slot, member, typeName] = row.split("\t");
    groups.set(schemaId, [...(groups.get(schemaId) ?? []), `${slot}:${member}:${typeName}`]);
  }
  return [...groups.values()];
}

/** The slot and member names of a group, which tell the five documents apart: the schema id is the C# hash. */
const shape = (members: readonly string[]): string => members.map((member) => member.split(":").slice(0, 2).join(":")).join(",");

for (const [definition, type, expectedVersion] of definitions) {
  test(`${type}: type, schema and catalog members`, () => {
    assert.equal(definition.type, type);
    assert.equal(definition.schemaName, type);
    assert.equal(definition.schemaVersion, expectedVersion);
    assert.equal(definition.codec?.typeName, `${NS}${rustName[type]}`);
    const actual = definition.members?.map((member) => `${member.slot}:${member.memberName}:${member.typeName}`) ?? [];
    const rows = catalogGroups().filter((group) => shape(group) === shape(actual));
    assert.equal(rows.length, 1, "exactly one group of the C# catalog has this definition's slots and member names");
    assert.deepEqual(actual, rows[0]);
  });
}

test("the C# catalog holds the five definitions and nothing else", () => {
  const groups = catalogGroups();
  assert.equal(groups.length, 5);
  assert.equal(new Set(groups.map(shape)).size, 5);
});

test("the registry lists the five definitions, in the crate's order", () => {
  assert.deepEqual(
    thingContract.definitions.map((definition) => definition.type),
    definitions.map(([, type]) => type),
  );
  assert.equal(new Set(thingContract.definitions).size, 5);
});
