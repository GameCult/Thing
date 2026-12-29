// The nil vector, written by the Rust crate and read here (crates/thing-contract/tests/goldens/nil-positions.tsv): for
// every array element of every value golden, the golden with that element replaced by nil, and whether Rust's decode
// door accepted it. A slot is required exactly when its Rust type is not optional, so this package keeps no list of
// required slots: it is held to every row, and an accepted row re-encodes to the spliced bytes.
import assert from "node:assert/strict";
import { join } from "node:path";
import test from "node:test";

import {
  decodeDocumentPayload,
  documentPayloadBytes,
  documentPayloadFromBytes,
  encodeDocumentPayload,
} from "@gamecult/cultcache-ts";
import {
  assetCatalogDocument,
  commandInvocationDocument,
  commandResultDocument,
  compositionDocument,
  surfaceDocument,
} from "@gamecult/thing-contract";

import { golden, goldensDir, nonEmptyLines } from "./builders.js";

type Definition = Parameters<typeof decodeDocumentPayload>[0];

const kinds: Record<string, Definition> = {
  "surface-v2-all-arms": surfaceDocument,
  "composition-v2-all-params": compositionDocument,
  "invocation-all-inputs": commandInvocationDocument,
  "result-pending": commandResultDocument,
  "result-completed": commandResultDocument,
  "result-completed-open-surface": commandResultDocument,
  "result-completed-open-external": commandResultDocument,
  "result-denied": commandResultDocument,
  "result-denied-no-node": commandResultDocument,
  "result-failed": commandResultDocument,
  "asset-catalog": assetCatalogDocument,
};

interface Row {
  golden: string;
  path: string;
  start: number;
  end: number;
  accept: boolean;
}

const rows: Row[] = nonEmptyLines(join(goldensDir, "nil-positions-v2.tsv")).map((line) => {
  const cells = line.split("\t");
  assert.equal(cells.length, 5, line);
  assert.ok(cells[4] === "ACCEPT" || cells[4] === "REFUSE", line);
  return { golden: cells[0], path: cells[1], start: Number(cells[2]), end: Number(cells[3]), accept: cells[4] === "ACCEPT" };
});

test("the vector names every value golden and nothing else", () => {
  assert.deepEqual([...new Set(rows.map((row) => row.golden))].sort(), Object.keys(kinds).sort());
  assert.ok(rows.length > 1500);
  assert.ok(rows.some((row) => row.accept));
});

for (const [name, definition] of Object.entries(kinds)) {
  test(`${name}: every nil position is decided as Rust decided it`, () => {
    const bytes = golden(`${name}.bin`);
    const own = rows.filter((row) => row.golden === name);
    assert.ok(own.length > 0);
    const wrong: string[] = [];
    for (const row of own) {
      const spliced = new Uint8Array([...bytes.subarray(0, row.start), 0xc0, ...bytes.subarray(row.end)]);
      let decoded: unknown;
      try {
        decoded = decodeDocumentPayload(definition, documentPayloadFromBytes(spliced));
      } catch {
        if (row.accept) wrong.push(`${row.path}: refused though Rust accepted`);
        continue;
      }
      if (!row.accept) wrong.push(`${row.path}: accepted though Rust refused`);
      else if (!Buffer.from(documentPayloadBytes(encodeDocumentPayload(definition, decoded))).equals(spliced)) {
        wrong.push(`${row.path}: accepted but re-encodes to other bytes`);
      }
    }
    assert.deepEqual(wrong.slice(0, 20), [], `${name}: ${wrong.length} rows differ from Rust`);
  });
}
