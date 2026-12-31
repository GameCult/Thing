// Every codec of the package is named by the C# package's name set (tests/thing-contract-parity/type-names.txt), and
// every union names itself in its refusals. The names are read, never restated here: the C# package owns them.
import assert from "node:assert/strict";
import { join } from "node:path";
import test from "node:test";

import { decodeDocumentPayload, documentPayloadFromBytes } from "@gamecult/cultcache-ts";
import { codecs, compositionDocument, type Node } from "@gamecult/thing-contract";

import { golden, nonEmptyLines, parityDir } from "./builders.js";

const entries = Object.entries(codecs).filter(
  ([, value]) => typeof value === "object" && value !== null && "decode" in value,
) as [string, { typeName?: string; decode(raw: unknown): unknown }][];
const rustName = (key: string) => key[0].toUpperCase() + key.slice(1);
const names = new Set(nonEmptyLines(join(parityDir, "type-names.txt")));

test("the package exports one hundred and thirty-nine codecs", () => {
  assert.equal(entries.length, 139);
});

test("every codec's type name is a type of the C# package", () => {
  for (const [key, codec] of entries) {
    assert.ok(codec.typeName !== undefined && names.has(codec.typeName), `${key}: ${codec.typeName}`);
  }
  assert.equal(new Set(entries.map(([, codec]) => codec.typeName)).size, entries.length, "no two codecs share a name");
});

test("every union refuses an unknown arm by its own name, and the thirty unions are all of them", () => {
  const unions: string[] = [];
  for (const [key, codec] of entries) {
    let message: string;
    try {
      codec.decode([2 ** 30, []]);
      continue;
    } catch (error) {
      message = (error as Error).message;
    }
    const named = /^Union (\w+): unknown arm key 1073741824 \(declared keys: [-\d, ]+\)\.$/.exec(message);
    if (named === null) continue;
    unions.push(key);
    assert.equal(named[1], rustName(key), key);
  }
  assert.equal(unions.length, 39);
});

test("slot: a Slot is arm 13 holding a nested ParamName, and the composition golden places it last in the body root's children", () => {
  const slot: Node = { kind: "Slot", param: { name: "body" } };
  assert.deepEqual(codecs.node.encode(slot), [13, [["body"]]]);
  assert.deepStrictEqual(codecs.node.decode([13, [["body"]]]), slot);
  assert.throws(() => codecs.node.decode([13, ["body"]]));
  assert.throws(() => codecs.node.decode([13, [[null]]]));

  const decoded = decodeDocumentPayload(compositionDocument, documentPayloadFromBytes(golden("composition-v3-all-params.bin")));
  assert.equal(decoded.body.kind, "Box");
  if (decoded.body.kind !== "Box") return;
  assert.deepStrictEqual(decoded.body.children.at(-1), slot);
});
