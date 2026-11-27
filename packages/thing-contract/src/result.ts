// The answer to a command invocation. A CommandResult is built by its four factories, each of which copies the
// invocation's id, and by the command_result document codec when it decodes. Both doors go through `mint`, which runs
// the slot record on the three fields (presence, Seq, Version, the booleans: every check the decode door runs) and
// builds the instance from the copy that came out, so the value core validates is the value it holds: the outcome and
// its effect are frozen deep, and nothing the caller kept points into them. No export takes a state as a string or
// converts a plain object: an object literal, a spread, structuredClone copy or parsed JSON is not a result, and
// encoding one is refused (schema.parse in documents.ts).
//
// The copied invocation id is a convenience and not provenance: core binds a result to an invocation it issued.
import { codecs } from "@gamecult/cultcache-ts";
import type { SlotsCodec } from "@gamecult/cultcache-ts";

import { outcome } from "./codecs.js";
import { seq, text } from "./domain.js";
import type { CommandInvocation, Effect, NodeId, Outcome } from "./types.js";

// The one constructor call. The class's static block sets `mint`; the factories and the codec below use it; it is not
// exported. The constructor refuses a call that does not carry `door`, so a script that reaches the constructor at run
// time (the TypeScript `private` is compile-time only) builds nothing.
function freezeDeep<TValue>(value: TValue): TValue {
  if (typeof value === "object" && value !== null) {
    for (const member of Object.values(value)) freezeDeep(member);
    Object.freeze(value);
  }
  return value;
}

const door: unique symbol = Symbol("CommandResult.door");
let mint: (invocationId: string, position: number, outcome: Outcome) => CommandResult;

export class CommandResult {
  readonly #brand = true;
  readonly invocationId: string;
  readonly seq: number;
  readonly outcome: Outcome;

  private constructor(key: typeof door, invocationId: string, position: number, outcome: Outcome) {
    if (key !== door) throw new Error("a CommandResult is built by its factories");
    this.invocationId = invocationId;
    this.seq = position;
    this.outcome = outcome;
    Object.freeze(this);
  }

  static {
    // The slot record's wire form is a copy, so what is built is what was checked, and nothing the caller holds points
    // into it.
    mint = (invocationId, position, answer) => {
      const checked = slotRecord.decode(slotRecord.encode({ invocationId, seq: position, outcome: answer }));
      return new CommandResult(door, checked.invocationId, checked.seq, freezeDeep(checked.outcome));
    };
  }

  static pending(invocation: CommandInvocation, position: number, message: string): CommandResult {
    return mint(invocation.invocationId, position, { kind: "Pending", message });
  }

  static completed(
    invocation: CommandInvocation,
    position: number,
    sourceVersion: number | bigint | null,
    clearDrafts: boolean,
    effect: Effect | null,
  ): CommandResult {
    return mint(invocation.invocationId, position, { kind: "Completed", sourceVersion, clearDrafts, effect });
  }

  static denied(invocation: CommandInvocation, position: number, reason: string, node: NodeId | null): CommandResult {
    return mint(invocation.invocationId, position, { kind: "Denied", reason, node });
  }

  static failed(invocation: CommandInvocation, position: number, reason: string): CommandResult {
    return mint(invocation.invocationId, position, { kind: "Failed", reason });
  }

  /** True for an instance a factory or the codec made; false for every other value, whatever its shape or prototype. */
  static isResult(value: unknown): value is CommandResult {
    return typeof value === "object" && value !== null && #brand in value;
  }
}

// The command_result document codec: the slot record, with decode minting an instance. Encode reads the instance's
// fields through the same slot record, so the domains are held on both doors, and so is mint.
const slotRecord = codecs.slots<{ invocationId: string; seq: number; outcome: Outcome }>(
  { 0: ["invocationId", text], 1: ["seq", seq], 2: ["outcome", outcome] },
  "GameCult.Thing.Contract.CommandResult",
);

export const commandResult: SlotsCodec<CommandResult> = {
  names: slotRecord.names,
  typeName: slotRecord.typeName,
  get members() {
    return slotRecord.members;
  },
  encode: (value) => slotRecord.encode(value),
  decode: (raw) => {
    const { invocationId, seq: position, outcome: answer } = slotRecord.decode(raw);
    return mint(invocationId, position, answer);
  },
};

