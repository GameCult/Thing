import { decodeDocumentPayload, encodeDocumentPayload } from "@gamecult/cultcache-ts";

import { surfaceDocument } from "../documents.js";
import { segment, version } from "../domain.js";
import { surfaceKey } from "../keys.js";
import { CommandResult } from "../result.js";
import type { CommandInvocation, Node, SurfaceDocument } from "../types.js";
import {
  DRAFT_COMMAND_ID,
  SurfaceBuildRegistry,
  UiBuilder,
  type RegisteredCommand,
} from "./builder.js";
import {
  extractCapturedValues,
  lowerCommandReply,
  type CommandScope,
} from "./controls.js";
import { defaultBoxStyle, defaultPaint } from "./tokens.js";
import { ThingWire, type EncodedDocument } from "./wire.js";

export interface SurfaceSpec {
  readonly providerId: string;
  readonly label: string;
  readonly version: number | bigint;
  readonly title: string;
}

export interface WireInvocationReply {
  readonly key: string;
  readonly bytes: Uint8Array;
  readonly result: CommandResult;
}

function freezeDeep<T>(value: T): T {
  if (typeof value === "object" && value !== null && !(value instanceof Uint8Array)) {
    for (const member of Object.values(value)) {
      freezeDeep(member);
    }
    Object.freeze(value);
  }
  return value;
}

function toBigIntVersion(value: number | bigint): bigint | null {
  try {
    if (typeof value === "bigint") return value;
    if (typeof value === "number" && Number.isInteger(value)) return BigInt(value);
    return null;
  } catch {
    return null;
  }
}

export class ProviderSurface<TContext = void> {
  readonly document: SurfaceDocument;
  readonly recordKey: string;
  readonly #expectedVersion: bigint;
  readonly #handlers: ReadonlyMap<string, RegisteredCommand<TContext>>;
  readonly #declaredCommandIds: ReadonlySet<string>;
  readonly #draftCommandUsed: boolean;

  private constructor(
    document: SurfaceDocument,
    recordKey: string,
    expectedVersion: bigint,
    handlers: ReadonlyMap<string, RegisteredCommand<TContext>>,
    declaredCommandIds: ReadonlySet<string>,
    draftCommandUsed: boolean,
  ) {
    this.document = document;
    this.recordKey = recordKey;
    this.#expectedVersion = expectedVersion;
    this.#handlers = handlers;
    this.#declaredCommandIds = declaredCommandIds;
    this.#draftCommandUsed = draftCommandUsed;
    Object.freeze(this);
  }

  static define<TContext = void>(
    spec: SurfaceSpec,
    build: (ui: UiBuilder<TContext>) => void,
  ): ProviderSurface<TContext> {
    if (typeof spec.providerId !== "string" || spec.providerId.length === 0) {
      throw new Error("Surface providerId must be non-empty");
    }
    const checkedLabel = segment.encode(spec.label);
    const checkedVersion = version.encode(spec.version);
    if (typeof spec.title !== "string") {
      throw new Error("Surface title must be a string");
    }

    const registry = new SurfaceBuildRegistry();
    const builder = new UiBuilder<TContext>(registry, 0);
    build(builder);

    const children = builder.materializeChildren();
    if (children.length === 0) {
      throw new Error("Surface build must emit at least one root node");
    }

    let root: Node;
    if (children.length === 1) {
      root = children[0];
    } else {
      const { draft } = registry.allocateDraft(undefined, "root");
      root = {
        kind: "Box",
        common: { id: draft.id, visible: draft.visible, a11yLabel: draft.a11yLabel, hitMode: draft.hitMode },
        style: defaultBoxStyle(),
        paint: defaultPaint(),
        role: { kind: "Group" },
        children,
        onPointer: null,
        onWheel: null,
      };
    }

    const { decls, handlers } = registry.finalizeCommands();
    registry.markFinalized();

    const rawDoc: SurfaceDocument = {
      providerId: spec.providerId,
      label: checkedLabel,
      version: checkedVersion,
      title: spec.title,
      root,
      commands: decls,
      shortcuts: [],
    };

    // Validate through the authoritative contract codec and keep the decoded/checked document.
    const encoded = encodeDocumentPayload(surfaceDocument, rawDoc);
    const validatedDoc = freezeDeep(decodeDocumentPayload(surfaceDocument, encoded));
    const recordKey = surfaceKey(validatedDoc.providerId, validatedDoc.label);
    const declaredCommandIds = new Set(validatedDoc.commands.map((c) => c.id));

    return new ProviderSurface<TContext>(
      validatedDoc,
      recordKey,
      BigInt(checkedVersion),
      handlers as ReadonlyMap<string, RegisteredCommand<TContext>>,
      declaredCommandIds,
      registry.isDraftCommandUsed(),
    );
  }

  static defineStateless(
    spec: SurfaceSpec,
    build: (ui: UiBuilder<void>) => void,
  ): ProviderSurface<void> {
    return ProviderSurface.define<void>(spec, build);
  }

  encodeSurface(): EncodedDocument {
    return ThingWire.encodeSurface(this.document);
  }

  async handleInvocation(
    invocation: CommandInvocation,
    ...args: [TContext] extends [void] ? [] : [ctx: TContext]
  ): Promise<CommandResult> {
    if (invocation.surfaceKey !== this.recordKey) {
      return CommandResult.failed(invocation, 1, "Surface key mismatch");
    }
    const invVersion = toBigIntVersion(invocation.surfaceVersion);
    if (invVersion === null || invVersion !== this.#expectedVersion) {
      return CommandResult.failed(invocation, 1, "Surface version mismatch");
    }
    if (!Array.isArray(invocation.items) || invocation.items.some((item) => typeof item !== "string")) {
      return CommandResult.failed(invocation, 1, "Malformed invocation items");
    }
    if (
      !Array.isArray(invocation.captured) ||
      invocation.captured.some(
        (item) =>
          typeof item !== "object" ||
          item === null ||
          typeof item.node !== "string" ||
          typeof item.value !== "object" ||
          item.value === null,
      )
    ) {
      return CommandResult.failed(invocation, 1, "Malformed invocation captured inputs");
    }
    if (invocation.command === DRAFT_COMMAND_ID && this.#draftCommandUsed) {
      return CommandResult.completed(invocation, 1, null, false, null);
    }
    const entry = this.#handlers.get(invocation.command);
    if (!entry) {
      return CommandResult.failed(invocation, 1, "Unknown command");
    }
    if (invocation.items.length < entry.repeatDepth) {
      return CommandResult.failed(invocation, 1, "Missing repeat item keys for command");
    }
    const extracted = extractCapturedValues(invocation.captured, entry.captures);
    if (!extracted.ok) {
      return CommandResult.denied(invocation, 1, extracted.reason, extracted.node);
    }

    const scope: CommandScope<any> = Object.freeze({
      invocation,
      source: invocation.source,
      client: invocation.client,
      issuedAt: invocation.issuedAt,
      delegation: invocation.delegation,
      items: Object.freeze([...invocation.items]),
      itemKey: entry.repeatDepth > 0 ? invocation.items[invocation.items.length - 1] : undefined,
    });
    const ctx = args[0] as TContext;
    const reply = await entry.handler(ctx, extracted.values, scope);
    return lowerCommandReply(invocation, reply, this.#declaredCommandIds);
  }

  async handleInvocationWire(
    bytes: Uint8Array,
    ...args: [TContext] extends [void] ? [] : [ctx: TContext]
  ): Promise<WireInvocationReply> {
    const invocation = ThingWire.decodeInvocation(bytes);
    const result = await this.handleInvocation(invocation, ...args);
    const encoded = ThingWire.encodeResult(result);
    return {
      key: encoded.key,
      bytes: encoded.bytes,
      result,
    };
  }
}
