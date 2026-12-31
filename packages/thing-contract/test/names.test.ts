// The type names the package gives its codecs are the C# package's (tests/thing-contract-parity), and the member names
// follow the owner's: Rust names that C# flattens into arm classes have one codec per arm, a list slot names
// ImmutableArray<T>, and TextInputNode's slot 2 is inputKind, the camelCase of C# InputKind.
import assert from "node:assert/strict";
import { join } from "node:path";
import test from "node:test";

import { codecs } from "@gamecult/thing-contract";

import { nonEmptyLines, parityDir } from "./builders.js";

const NS = "GameCult.Thing.Contract.";
const names = new Set(nonEmptyLines(join(parityDir, "type-names.txt")));
const entries = Object.entries(codecs).filter(
  ([, value]) => typeof value === "object" && value !== null && "decode" in value,
) as [string, { typeName?: string; members?: readonly { typeName: string }[] }][];

test("Scalar is a Rust name the C# package does not have; ParamName is its type for a slot; each Param arm has its own codec", () => {
  assert.equal(names.has(`${NS}Scalar`), false);
  for (const [key, codec] of entries) assert.doesNotMatch(codec.typeName ?? "", /.Scalar$/u, key);
  assert.ok(names.has(`${NS}ParamName`));
  assert.equal(codecs.paramName.typeName, `${NS}ParamName`);
  assert.equal(codecs.slotNode.typeName, `${NS}SlotNode`);
  const arms = {
    textSourceParam: "TextSourceParam",
    numberSourceParam: "NumberSourceParam",
    boolSourceParam: "BoolSourceParam",
    collectionSourceParam: "CollectionSourceParam",
    commandRefParam: "CommandRefParam",
    dimensionPx: "DimensionPx",
    dimensionPercent: "DimensionPercent",
    dimensionFr: "DimensionFr",
  };
  for (const [key, name] of Object.entries(arms)) {
    assert.equal((codecs as unknown as Record<string, { typeName: string }>)[key].typeName, `${NS}${name}`, key);
    assert.ok(names.has(`${NS}${name}`), name);
  }
});

test("a list slot is named ImmutableArray, never List, and the element is a type of the C# package", () => {
  let lists = 0;
  for (const [key, codec] of entries) {
    for (const member of codec.members ?? []) {
      if (!/(List|ImmutableArray)</u.test(member.typeName)) continue;
      lists++;
      const element = /^System\.Collections\.Immutable\.ImmutableArray<(.+)>$/u.exec(member.typeName);
      assert.ok(element !== null, `${key}: ${member.typeName}`);
      assert.ok(element[1] === "System.String" || names.has(element[1]), `${key}: ${member.typeName}`);
    }
  }
  assert.equal(lists, 20);
});

test("TextInputNode's slot 2 is inputKind, and the name set holds no Kind-only spelling", () => {
  const textInputNode = codecs.textInputNode as unknown as { names: readonly string[] };
  assert.equal(textInputNode.names[2], "inputKind");
  assert.ok(names.has(`${NS}InputKind`));
  assert.equal([...names].filter((name) => name.endsWith(".Kind")).length, 0);
});

test("a record keeps its slot names and members through presence, and a union, a list and a leaf carry none", () => {
  const shapes = codecs as unknown as Record<string, object>;
  for (const record of ["boxNode", "bind", "nodeCommon", "rgba", "dimensionPx"]) {
    assert.ok("names" in shapes[record] && "members" in shapes[record], record);
  }
  for (const other of ["node", "memberStep", "dimension", "colorRef"]) {
    assert.ok(!("names" in shapes[other]) && !("members" in shapes[other]), other);
  }
});
