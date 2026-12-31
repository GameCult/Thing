import { seq as seqDomain } from "../domain.js";
import { surfaceKey as buildSurfaceKey } from "../keys.js";
import { CommandResult } from "../result.js";
import type {
  Bind,
  BoolSource,
  CapturedInput,
  CommandInvocation,
  Effect,
  HitMode,
  NodeId,
  NumberSource,
  TextSource,
} from "../types.js";
import {
  isBoundValue,
  isFormattedBind,
  type BoundValue,
  type UiBool,
  type UiNumber,
  type UiSeries,
  type UiText,
} from "./binding.js";

export type InputValueKind = "Text" | "Number" | "Bool" | "Choice";

export interface IdCoordinator {
  readonly isFinalized: () => boolean;
  renameExplicit(handle: NodeHandle, newId: string): void;
}

export interface NodeCommonDraft {
  id: string;
  visible: BoolSource;
  a11yLabel: TextSource | null;
  hitMode: HitMode;
}

export function lowerUiText(value: UiText): TextSource {
  if (typeof value === "string") {
    return { kind: "Literal", value };
  }
  if (isFormattedBind(value) || isBoundValue(value)) {
    return { kind: "Bound", ...value.bind };
  }
  throw new Error("Invalid UiText value");
}

export function lowerUiBool(value: UiBool): BoolSource {
  if (typeof value === "boolean") {
    return { kind: "Literal", value };
  }
  if (isBoundValue(value)) {
    return { kind: "Bound", ...value.bind };
  }
  throw new Error("Invalid UiBool value");
}

export function lowerUiNumber(value: UiNumber): NumberSource {
  if (typeof value === "number") {
    if (!Number.isFinite(value)) {
      throw new Error("UiNumber literal must be finite");
    }
    return { kind: "Literal", value };
  }
  if (isBoundValue(value)) {
    return { kind: "Bound", ...value.bind };
  }
  throw new Error("Invalid UiNumber value");
}

export function lowerUiSeries(value: UiSeries): Bind {
  if (isBoundValue(value)) {
    return value.bind;
  }
  throw new Error("Invalid UiSeries value");
}

const nodeDraftSymbol: unique symbol = Symbol("NodeHandle.draft");
const onRenameSymbol: unique symbol = Symbol("NodeHandle.onRename");

export class NodeHandle {
  readonly [nodeDraftSymbol]: NodeCommonDraft;
  readonly #coordinator: IdCoordinator;
  [onRenameSymbol]?: (newId: string) => void;

  constructor(draft: NodeCommonDraft, coordinator: IdCoordinator) {
    this[nodeDraftSymbol] = draft;
    this.#coordinator = coordinator;
  }

  get id(): string {
    return this[nodeDraftSymbol].id;
  }

  withId(newId: string): this {
    if (this.#coordinator.isFinalized()) {
      throw new Error("Cannot mutate NodeHandle after surface build is finalized");
    }
    if (typeof newId !== "string" || newId.length === 0) {
      throw new Error("Node id must be non-empty");
    }
    this.#coordinator.renameExplicit(this, newId);
    notifyRenameHook(this, newId);
    return this;
  }

  visible(value: UiBool): this {
    if (this.#coordinator.isFinalized()) {
      throw new Error("Cannot mutate NodeHandle after surface build is finalized");
    }
    this[nodeDraftSymbol].visible = lowerUiBool(value);
    return this;
  }

  a11y(label: UiText | null): this {
    if (this.#coordinator.isFinalized()) {
      throw new Error("Cannot mutate NodeHandle after surface build is finalized");
    }
    this[nodeDraftSymbol].a11yLabel = label === null ? null : lowerUiText(label);
    return this;
  }

  hitMode(mode: HitMode | HitMode["kind"]): this {
    if (this.#coordinator.isFinalized()) {
      throw new Error("Cannot mutate NodeHandle after surface build is finalized");
    }
    this[nodeDraftSymbol].hitMode = typeof mode === "string" ? { kind: mode } : mode;
    return this;
  }
}

export function attachRenameHook(handle: NodeHandle, hook: (newId: string) => void): void {
  handle[onRenameSymbol] = hook;
}

export function notifyRenameHook(handle: NodeHandle, newId: string): void {
  handle[onRenameSymbol]?.(newId);
}

export function getNodeCommonDraft(handle: NodeHandle): NodeCommonDraft {
  return handle[nodeDraftSymbol];
}

declare const inputTypeBrand: unique symbol;

export interface InputHandleOptions {
  readonly inputKind: InputValueKind;
  readonly allowedChoices?: ReadonlySet<string> | null;
}

export class InputHandle<T> extends NodeHandle {
  declare readonly [inputTypeBrand]?: T;
  readonly inputKind: InputValueKind;
  readonly allowedChoices: ReadonlySet<string> | null;

  constructor(draft: NodeCommonDraft, coordinator: IdCoordinator, opts: InputHandleOptions) {
    super(draft, coordinator);
    this.inputKind = opts.inputKind;
    this.allowedChoices = opts.allowedChoices ?? null;
  }
}

export interface CommandHandle {
  readonly commandId: string;
  readonly payloadSchema: string;
  readonly confirm: string | null;
  readonly node?: NodeHandle;
}

export interface CommandScope<TKeys extends readonly string[] = readonly string[]> {
  readonly invocation: CommandInvocation;
  readonly source: NodeId;
  readonly client: string;
  readonly issuedAt: string;
  readonly delegation: string | null;
  readonly items: TKeys;
  readonly itemKey: TKeys extends readonly [...string[], infer Last extends string] ? Last : undefined;
}

export type CapturedValue<THandle> = THandle extends InputHandle<infer TValue> ? TValue : never;

export type CapturedValues<THandles extends readonly InputHandle<any>[]> = {
  -readonly [K in keyof THandles]: CapturedValue<THandles[K]>;
};

const commandReplyBrand: unique symbol = Symbol("CommandReply");

type ReplyPayload =
  | {
      readonly kind: "Pending";
      readonly seq: number;
      readonly message: string;
    }
  | {
      readonly kind: "Completed";
      readonly seq: number;
      readonly sourceVersion: number | bigint | null;
      readonly clearDrafts: boolean;
      readonly effect: Effect | null;
    }
  | {
      readonly kind: "Denied";
      readonly seq: number;
      readonly reason: string;
      readonly target: NodeHandle | string | null;
    }
  | {
      readonly kind: "Failed";
      readonly seq: number;
      readonly reason: string;
    };

export interface CommandReply {
  readonly [commandReplyBrand]: true;
  readonly payload: ReplyPayload;
}

export interface CompletedReplyOptions {
  readonly sourceVersion?: number | bigint | null;
  readonly clearDrafts?: boolean;
  readonly effect?: Effect | null;
  readonly seq?: number;
}

export interface SeqOptions {
  readonly seq?: number;
}

function makeReply(payload: ReplyPayload): CommandReply {
  return Object.freeze({
    [commandReplyBrand]: true as const,
    payload: Object.freeze(payload),
  });
}

function checkWebUrl(url: string): string {
  if (typeof url !== "string" || url.length === 0) {
    throw new Error("OpenExternal url must be non-empty");
  }
  for (let i = 0; i < url.length; i++) {
    const code = url.charCodeAt(i);
    if (code <= 0x20 || code === 0x7f) {
      throw new Error("OpenExternal url must not contain whitespace or control characters");
    }
  }
  const sep = url.indexOf("://");
  if (sep < 0) {
    throw new Error("OpenExternal url must be an absolute http or https URL");
  }
  const scheme = url.slice(0, sep).toLowerCase();
  const rest = url.slice(sep + 3);
  if (
    (scheme !== "http" && scheme !== "https") ||
    rest.length === 0 ||
    rest.startsWith("/") ||
    rest.startsWith("?") ||
    rest.startsWith("#")
  ) {
    throw new Error("OpenExternal url must be an absolute http or https URL");
  }
  return url;
}

export const Reply = Object.freeze({
  ok(opts?: CompletedReplyOptions): CommandReply {
    return makeReply({
      kind: "Completed",
      seq: seqDomain.encode(opts?.seq ?? 1),
      sourceVersion: opts?.sourceVersion ?? null,
      clearDrafts: opts?.clearDrafts ?? true,
      effect: opts?.effect ?? null,
    });
  },

  completed(opts?: CompletedReplyOptions): CommandReply {
    return Reply.ok(opts);
  },

  pending(message: string, opts?: SeqOptions): CommandReply {
    return makeReply({
      kind: "Pending",
      seq: seqDomain.encode(opts?.seq ?? 1),
      message,
    });
  },

  deny(reason: string, target: NodeHandle | string | null = null, opts?: SeqOptions): CommandReply {
    return makeReply({
      kind: "Denied",
      seq: seqDomain.encode(opts?.seq ?? 1),
      reason,
      target,
    });
  },

  fail(reason: string, opts?: SeqOptions): CommandReply {
    return makeReply({
      kind: "Failed",
      seq: seqDomain.encode(opts?.seq ?? 1),
      reason,
    });
  },

  failed(reason: string, opts?: SeqOptions): CommandReply {
    return Reply.fail(reason, opts);
  },

  openSurface(
    target: string | { readonly providerId: string; readonly label: string },
    opts?: Omit<CompletedReplyOptions, "effect">,
  ): CommandReply {
    const key = typeof target === "string" ? target : buildSurfaceKey(target.providerId, target.label);
    if (!key.startsWith("thing:surface:")) {
      throw new Error("OpenSurface key must start with 'thing:surface:'");
    }
    return makeReply({
      kind: "Completed",
      seq: seqDomain.encode(opts?.seq ?? 1),
      sourceVersion: opts?.sourceVersion ?? null,
      clearDrafts: opts?.clearDrafts ?? true,
      effect: { kind: "OpenSurface", key },
    });
  },

  openExternal(
    url: string,
    resume: CommandHandle | string,
    opts?: Omit<CompletedReplyOptions, "effect">,
  ): CommandReply {
    const validatedUrl = checkWebUrl(url);
    const resumeId = typeof resume === "string" ? resume : resume.commandId;
    if (typeof resumeId !== "string" || resumeId.length === 0) {
      throw new Error("OpenExternal resume command must be non-empty");
    }
    return makeReply({
      kind: "Completed",
      seq: seqDomain.encode(opts?.seq ?? 1),
      sourceVersion: opts?.sourceVersion ?? null,
      clearDrafts: opts?.clearDrafts ?? true,
      effect: {
        kind: "OpenExternal",
        url: validatedUrl,
        resume: { kind: "Id", id: resumeId },
      },
    });
  },
});

export function isCommandReply(value: unknown): value is CommandReply {
  return (
    typeof value === "object" &&
    value !== null &&
    (value as { readonly [commandReplyBrand]?: boolean })[commandReplyBrand] === true
  );
}

export function lowerCommandReply(
  invocation: CommandInvocation,
  reply: CommandReply | CommandResult,
  declaredCommands?: ReadonlySet<string>,
): CommandResult {
  if (CommandResult.isResult(reply)) {
    return reply;
  }
  if (!isCommandReply(reply)) {
    throw new Error("Command handler must return a Reply or CommandResult");
  }
  const p = reply.payload;
  switch (p.kind) {
    case "Pending":
      return CommandResult.pending(invocation, p.seq, p.message);
    case "Completed": {
      if (p.effect?.kind === "OpenExternal" && p.effect.resume.kind === "Id" && declaredCommands) {
        if (!declaredCommands.has(p.effect.resume.id)) {
          return CommandResult.failed(invocation, p.seq, "OpenExternal resume command is not declared on surface");
        }
      }
      return CommandResult.completed(invocation, p.seq, p.sourceVersion, p.clearDrafts, p.effect);
    }
    case "Denied": {
      const nodeId = p.target === null ? null : typeof p.target === "string" ? p.target : p.target.id;
      return CommandResult.denied(invocation, p.seq, p.reason, nodeId);
    }
    case "Failed":
      return CommandResult.failed(invocation, p.seq, p.reason);
  }
}

export type CaptureExtractionResult =
  | { readonly ok: true; readonly values: readonly unknown[] }
  | { readonly ok: false; readonly node: NodeId; readonly reason: string };

export function extractCapturedValues(
  captured: readonly CapturedInput[],
  handles: readonly InputHandle<any>[],
): CaptureExtractionResult {
  const values: unknown[] = [];
  for (const handle of handles) {
    const id = handle.id;
    const entry = Array.isArray(captured)
      ? captured.find((item) => typeof item === "object" && item !== null && item.node === id)
      : undefined;
    if (!entry) {
      return { ok: false, node: id, reason: "Missing captured input for control" };
    }
    const val = entry.value;
    if (typeof val !== "object" || val === null) {
      return { ok: false, node: id, reason: "Captured input value is malformed" };
    }
    if (val.kind !== handle.inputKind) {
      return {
        ok: false,
        node: id,
        reason: `Captured input kind mismatch: expected ${handle.inputKind}`,
      };
    }
    switch (handle.inputKind) {
      case "Text":
        if (typeof val.value !== "string") {
          return { ok: false, node: id, reason: "Captured text value is invalid" };
        }
        values.push(val.value);
        break;
      case "Number":
        if (typeof val.value !== "number" || !Number.isFinite(val.value)) {
          return { ok: false, node: id, reason: "Captured number value must be finite" };
        }
        values.push(val.value);
        break;
      case "Bool":
        if (typeof val.value !== "boolean") {
          return { ok: false, node: id, reason: "Captured boolean value is invalid" };
        }
        values.push(val.value);
        break;
      case "Choice":
        if (typeof val.value !== "string") {
          return { ok: false, node: id, reason: "Captured choice value is invalid" };
        }
        if (handle.allowedChoices !== null && !handle.allowedChoices.has(val.value)) {
          return { ok: false, node: id, reason: "Captured choice is not a declared option" };
        }
        values.push(val.value);
        break;
    }
  }
  return { ok: true, values };
}
