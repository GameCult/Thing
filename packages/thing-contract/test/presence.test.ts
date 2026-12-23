// Presence on the encode door and in the factories (the decode door is nil-positions.test.ts). Every builder value with
// one property set to null, or to undefined, is encoded: the encodes the Rust nil vector accepted are the optional
// slots, so the bytes of an accepted encode must be a spliced golden the vector marked ACCEPT, and every ACCEPT row of
// those goldens must be reached. This package keeps no list of required or optional slots.
import assert from "node:assert/strict";
import { join } from "node:path";
import test from "node:test";

import { documentPayloadBytes, encodeDocumentPayload } from "@gamecult/cultcache-ts";
import {
  CommandResult,
  assetCatalogDocument,
  commandInvocationDocument,
  commandResultDocument,
  compositionDocument,
  surfaceDocument,
} from "@gamecult/thing-contract";

import { assetCatalogValue, fullComposition, fullSurface, golden, goldensDir, invocation, nonEmptyLines } from "./builders.js";

type Definition = Parameters<typeof encodeDocumentPayload>[0];

const answered = invocation();

/** The value with the property at `where` replaced; objects and arrays on the way are copied, bytes are shared. */
function replaced(value: unknown, where: (string | number)[], replacement: unknown): unknown {
  if (where.length === 0) return replacement;
  const [head, ...rest] = where;
  if (Array.isArray(value)) return value.map((element, index) => (index === head ? replaced(element, rest, replacement) : element));
  const copy: Record<string, unknown> = { ...(value as Record<string, unknown>) };
  copy[head as string] = replaced(copy[head as string], rest, replacement);
  return copy;
}

/** The path of every property and array element below `value`, parents first. */
function* paths(value: unknown, here: (string | number)[] = []): Generator<(string | number)[]> {
  if (Array.isArray(value)) {
    for (let index = 0; index < value.length; index++) {
      yield [...here, index];
      yield* paths(value[index], [...here, index]);
    }
  } else if (typeof value === "object" && value !== null && !(value instanceof Uint8Array)) {
    for (const [key, member] of Object.entries(value)) {
      yield [...here, key];
      yield* paths(member, [...here, key]);
    }
  }
}

const hex = (bytes: Uint8Array) => Buffer.from(bytes).toString("hex");

/** The spliced goldens the Rust decode door accepted, as hex. */
function acceptedSplices(name: string): Set<string> {
  const bytes = golden(`${name}.bin`);
  const accepted = new Set<string>();
  for (const line of nonEmptyLines(join(goldensDir, "nil-positions-v2.tsv"))) {
    const [file, , start, end, answer] = line.split("\t");
    if (file === name && answer === "ACCEPT") {
      accepted.add(hex(new Uint8Array([...bytes.subarray(0, Number(start)), 0xc0, ...bytes.subarray(Number(end))])));
    }
  }
  return accepted;
}

const cases: [string, Definition, unknown][] = [
  ["surface-v2-all-arms", surfaceDocument, fullSurface()],
  ["composition-v2-all-params", compositionDocument, fullComposition()],
  ["invocation-all-inputs", commandInvocationDocument, answered],
  ["asset-catalog", assetCatalogDocument, assetCatalogValue()],
];

for (const [name, definition, value] of cases) {
  test(`${name}: a null or undefined property is refused unless Rust made the slot optional`, () => {
    const allowed = acceptedSplices(name);
    const reached = new Set<string>();
    let refused = 0;
    for (const where of paths(value)) {
      const outcomes = [null, undefined].map((replacement) => {
        try {
          return hex(documentPayloadBytes(encodeDocumentPayload(definition, replaced(value, where, replacement))));
        } catch {
          return null;
        }
      });
      assert.equal(outcomes[0], outcomes[1], `${where.join(".")}: null and undefined are decided alike`);
      if (outcomes[0] === null) {
        refused++;
        continue;
      }
      assert.ok(allowed.has(outcomes[0]), `${where.join(".")}: accepted, and Rust did not accept that nil`);
      reached.add(outcomes[0]);
    }
    assert.ok(refused > 0);
    assert.deepEqual([...allowed].filter((splice) => !reached.has(splice)), [], "every optional slot of the golden is reached");
  });
}

test("a factory refuses a null message, reason or invocation id at the call", () => {
  assert.throws(() => CommandResult.pending(answered, 1, null as unknown as string), /Presence/);
  assert.throws(() => CommandResult.pending(answered, 1, undefined as unknown as string), /Presence/);
  assert.throws(() => CommandResult.denied(answered, 1, null as unknown as string, null), /Presence/);
  assert.throws(() => CommandResult.failed(answered, 1, null as unknown as string), /Presence/);
  assert.throws(() => CommandResult.pending({ ...answered, invocationId: null as unknown as string }, 1, "m"), /Presence/);
});

test("completed holds the Version and boolean domains at the call, naming the domain and not the value", () => {
  assert.throws(() => CommandResult.completed(answered, 1, -5, false, null), (error: Error) => /Version must be at least 0/.test(error.message) && !error.message.includes("-5"));
  assert.throws(() => CommandResult.completed(answered, 1, null, null as unknown as boolean, null), /boolean/);
  assert.throws(() => CommandResult.completed(answered, 1, null, undefined as unknown as boolean, null), /boolean/);
  const completed = CommandResult.completed(answered, 1, 8, true, null);
  assert.equal(completed.outcome.kind, "Completed");
});

test("a valid completed result encodes to result-completed's bytes", () => {
  const built = CommandResult.completed(answered, 2, 8, true, null);
  assert.deepEqual(documentPayloadBytes(encodeDocumentPayload(commandResultDocument, built)), golden("result-completed.bin"));
});
