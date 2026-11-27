// A CommandResult is frozen deep, on both doors: the outcome, its effect and the effect's resume command cannot be
// rewritten after a factory or the decode door produced them, and a factory copies what it is given.
import assert from "node:assert/strict";
import test from "node:test";

import { decodeDocumentPayload, documentPayloadBytes, documentPayloadFromBytes, encodeDocumentPayload } from "@gamecult/cultcache-ts";
import { CommandResult, commandResultDocument } from "@gamecult/thing-contract";
import type { Effect } from "@gamecult/thing-contract";

import { golden, invocation } from "./builders.js";

const answered = invocation();
const bytesOf = (result: CommandResult) => documentPayloadBytes(encodeDocumentPayload(commandResultDocument, result));
const decoded = (file: string) => decodeDocumentPayload(commandResultDocument, documentPayloadFromBytes(golden(file)));

// The assignments are made through a mutable view: the types are readonly, the run time is what is under test.
const rewrite = (target: object, key: string, value: unknown) => () => {
  (target as Record<string, unknown>)[key] = value;
};

test("a factory result is frozen to its outcome", () => {
  const pending = CommandResult.pending(answered, 1, "working");
  const before = bytesOf(pending);
  assert.ok(Object.isFrozen(pending.outcome));
  assert.throws(rewrite(pending.outcome, "kind", "Failed"), TypeError);
  assert.throws(rewrite(pending.outcome, "message", "other"), TypeError);
  assert.throws(rewrite(pending, "outcome", null), TypeError);
  assert.deepEqual(bytesOf(pending), before);

  const denied = CommandResult.denied(answered, 2, "no", "go");
  const deniedBytes = bytesOf(denied);
  assert.throws(rewrite(denied.outcome, "reason", null), TypeError);
  assert.deepEqual(bytesOf(denied), deniedBytes);
});

test("a factory result is frozen to its effect and the effect's resume command", () => {
  const effect: Effect = { kind: "OpenExternal", url: "https://example.test/", resume: { kind: "Id", id: "resume" } };
  const result = CommandResult.completed(answered, 3, null, false, effect);
  const before = bytesOf(result);
  const held = result.outcome as { effect: Effect & { resume: object } };
  assert.ok(Object.isFrozen(held.effect));
  assert.ok(Object.isFrozen(held.effect.resume));
  assert.throws(rewrite(held.effect, "url", "https://other.test/"), TypeError);
  assert.throws(rewrite(held.effect.resume, "id", "other"), TypeError);
  assert.deepEqual(bytesOf(result), before);
});

test("a factory copies what it is given: the caller's effect is neither frozen nor aliased", () => {
  const effect = { kind: "OpenSurface" as const, key: "a.b" };
  const result = CommandResult.completed(answered, 1, null, false, effect);
  const before = bytesOf(result);
  effect.key = "changed";
  assert.ok(!Object.isFrozen(effect));
  assert.deepEqual(bytesOf(result), before);
});

test("a decoded result is frozen the same way", () => {
  for (const file of ["result-pending.bin", "result-completed-open-external.bin", "result-denied.bin", "result-failed.bin"]) {
    const result = decoded(file);
    const before = bytesOf(result);
    assert.ok(Object.isFrozen(result), file);
    assert.ok(Object.isFrozen(result.outcome), file);
    assert.throws(rewrite(result.outcome, "kind", "Failed"), TypeError, file);
    assert.deepEqual(bytesOf(result), before, file);
  }
  const external = decoded("result-completed-open-external.bin").outcome as { effect: { resume: object } };
  assert.ok(Object.isFrozen(external.effect));
  assert.ok(Object.isFrozen(external.effect.resume));
});
