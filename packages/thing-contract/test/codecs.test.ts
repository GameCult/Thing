// Every codec of the package is named by the C# package's name set (tests/thing-contract-parity/type-names.txt), and
// every union names itself in its refusals. The names are read, never restated here: the C# package owns them.
import assert from "node:assert/strict";
import { join } from "node:path";
import test from "node:test";

import { codecs } from "@gamecult/thing-contract";

import { nonEmptyLines, parityDir } from "./builders.js";

const entries = Object.entries(codecs) as [string, { typeName?: string; decode(raw: unknown): unknown }][];
const rustName = (key: string) => key[0].toUpperCase() + key.slice(1);
const names = new Set(nonEmptyLines(join(parityDir, "type-names.txt")));

test("the package exports one hundred and one codecs", () => {
  assert.equal(entries.length, 101);
});

test("every codec's type name is a type of the C# package", () => {
  for (const [key, codec] of entries) {
    assert.ok(codec.typeName !== undefined && names.has(codec.typeName), `${key}: ${codec.typeName}`);
  }
  assert.equal(new Set(entries.map(([, codec]) => codec.typeName)).size, entries.length, "no two codecs share a name");
});

test("every union refuses an unknown arm by its own name, and the twenty-nine unions are all of them", () => {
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
  assert.equal(unions.length, 29);
});
