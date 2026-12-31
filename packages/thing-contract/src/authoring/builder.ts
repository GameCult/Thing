import { count, fontTag } from "../domain.js";
import type {
  Anchor,
  Arg,
  CommandDecl,
  CommandRef,
  CompositionRef,
  Dimension,
  DropShadow,
  FillPaint,
  FontAxis,
  FontFeature,
  HitMode,
  ImageFit,
  MemberPath,
  Node,
  NodeCommon,
  PathOp,
  PlotMark,
  SelectOption,
  StrokeStyle,
  TextSource,
} from "../types.js";
import {
  createBoundValue,
  createItemStateHandle,
  createRecordsCollection,
  createStateHandle,
  isBoundValue,
  isFormattedBind,
  unwrapNullableTypeName,
  type BoundValue,
  type CollectionRef,
  type CultDocumentDescriptor,
  type FieldPath,
  type InferDescriptorState,
  type ItemStateHandle,
  type PathValue,
  type RecordsOptions,
  type StateHandle,
  type StateOptions,
  type UiBool,
  type UiNumber,
  type UiSeries,
  type UiText,
} from "./binding.js";
import {
  attachRenameHook,
  getNodeCommonDraft,
  InputHandle,
  lowerUiBool,
  lowerUiNumber,
  lowerUiSeries,
  lowerUiText,
  NodeHandle,
  notifyRenameHook,
  type CapturedValues,
  type CommandHandle,
  type CommandReply,
  type CommandScope,
  type IdCoordinator,
  type InputValueKind,
  type NodeCommonDraft,
} from "./controls.js";
import {
  buildInspect,
  isIntegerTypeName,
  isNumericTypeName,
  type InspectBuilderHost,
  type InspectOptions,
  type InspectSpec,
} from "./inspect.js";
import {
  resolveBoxStyle,
  resolvePaint,
  resolveRole,
  size2,
  px,
  TextToken,
  type LayoutStyle,
  type TextToken as TextTokenType,
} from "./tokens.js";
import type { CommandResult } from "../result.js";

export const DRAFT_COMMAND_ID = "__thing.draft";

export interface NodeOptions {
  readonly id?: string;
  readonly idHint?: string;
  readonly visible?: UiBool;
  readonly a11y?: UiText | null;
  readonly hitMode?: HitMode | HitMode["kind"];
}

export interface ContainerOptions extends LayoutStyle, NodeOptions {}

export interface BentoOptions extends ContainerOptions {
  readonly minColPx: number;
  readonly rowHeightPx: number;
}

export interface TextOptions extends NodeOptions {
  readonly style?: TextTokenType;
  readonly wrap?: boolean;
  readonly maxLines?: number | null;
  readonly selectable?: boolean;
  readonly axes?: readonly FontAxis[];
  readonly features?: readonly FontFeature[];
  readonly palette?: number | null;
}

export interface PathOptions extends NodeOptions {
  readonly cacheKey?: number | bigint | null;
  readonly fill?: FillPaint | null;
  readonly stroke?: StrokeStyle | null;
  readonly shadow?: DropShadow | null;
}

export interface ImageOptions extends NodeOptions {
  readonly fit?: ImageFit["kind"] | ImageFit;
  readonly alt?: UiText;
}

export interface PlotOptions extends NodeOptions {
  readonly mark?: PlotMark["kind"] | PlotMark;
  readonly xMin?: number | null;
  readonly xMax?: number | null;
  readonly yMin?: number | null;
  readonly yMax?: number | null;
  readonly width?: Dimension | null;
  readonly height?: Dimension | null;
}

export interface OverlayOptions<TContext, TKeys extends readonly string[]> extends NodeOptions {
  readonly anchor?: Anchor | NodeHandle | "Viewport";
  readonly modal?: boolean;
  readonly dismiss?:
    | CommandHandle
    | ((ctx: TContext, scope: CommandScope<TKeys>) => CommandReply | CommandResult | Promise<CommandReply | CommandResult>);
}

export interface CommandOptions {
  readonly payloadSchema?: string;
  readonly confirm?: string | null;
}

export interface ButtonOptions extends NodeOptions, CommandOptions {
  readonly commandId?: string;
  readonly enabled?: UiBool;
  readonly active?: UiBool | null;
}

export interface ToggleOptions<TContext, TKeys extends readonly string[]> extends NodeOptions, CommandOptions {
  readonly commandId?: string;
  readonly onChange?: (
    ctx: TContext,
    checked: boolean,
    scope: CommandScope<TKeys>,
  ) => CommandReply | CommandResult | Promise<CommandReply | CommandResult>;
}

export interface SliderOptions<TContext, TKeys extends readonly string[]> extends NodeOptions, CommandOptions {
  readonly min: number;
  readonly max: number;
  readonly step?: number;
  readonly commandId?: string;
  readonly onChange?: (
    ctx: TContext,
    value: number,
    scope: CommandScope<TKeys>,
  ) => CommandReply | CommandResult | Promise<CommandReply | CommandResult>;
}

export interface TextInputOptions<TContext, TKeys extends readonly string[]> extends NodeOptions, CommandOptions {
  readonly placeholder?: UiText;
  readonly multiline?: boolean;
  readonly commandId?: string;
  readonly onSubmit?: (
    ctx: TContext,
    value: string,
    scope: CommandScope<TKeys>,
  ) => CommandReply | CommandResult | Promise<CommandReply | CommandResult>;
}

export interface NumberInputOptions<TContext, TKeys extends readonly string[]> extends NodeOptions, CommandOptions {
  readonly placeholder?: UiText;
  readonly multiline?: boolean;
  readonly precision?: number;
  readonly commandId?: string;
  readonly onSubmit?: (
    ctx: TContext,
    value: number,
    scope: CommandScope<TKeys>,
  ) => CommandReply | CommandResult | Promise<CommandReply | CommandResult>;
}

export interface BoundSelectOptions<TItem = unknown> {
  readonly collection: CollectionRef<TItem>;
  readonly valueMember: FieldPath<TItem> & string;
  readonly labelMember: FieldPath<TItem> & string;
}

export type SelectOptionsConfig<TItem = unknown> = readonly SelectOption[] | BoundSelectOptions<TItem>;

export interface SelectOptions<TContext, TKeys extends readonly string[]> extends NodeOptions, CommandOptions {
  readonly commandId?: string;
  readonly onChange?: (
    ctx: TContext,
    value: string,
    scope: CommandScope<TKeys>,
  ) => CommandReply | CommandResult | Promise<CommandReply | CommandResult>;
}

export interface FieldOptions<TContext = any, TKeys extends readonly string[] = readonly string[]>
  extends NodeOptions,
    CommandOptions {
  readonly label?: UiText;
  readonly min?: number;
  readonly max?: number;
  readonly step?: number;
  readonly precision?: number;
  readonly percent?: boolean;
  readonly unit?: string | null;
  readonly choices?: readonly SelectOption[];
  readonly placeholder?: UiText;
  readonly multiline?: boolean;
  readonly commandId?: string;
  readonly onChange?: (
    ctx: TContext,
    value: any,
    scope: CommandScope<TKeys>,
  ) => CommandReply | CommandResult | Promise<CommandReply | CommandResult>;
}

export interface RepeatOptions extends NodeOptions {}

export type FieldInputValue<TVal> = NonNullable<TVal> extends boolean
  ? boolean
  : NonNullable<TVal> extends number | bigint
    ? number
    : NonNullable<TVal> extends string
      ? string
      : never;

export type CommandHandlerFn<TContext, TValues extends readonly unknown[], TKeys extends readonly string[]> = (
  ctx: TContext,
  values: TValues,
  scope: CommandScope<TKeys>,
) => CommandReply | CommandResult | Promise<CommandReply | CommandResult>;

export interface RegisteredCommand<TContext> {
  readonly id: string;
  readonly payloadSchema: string;
  readonly captures: readonly InputHandle<any>[];
  readonly confirm: string | null;
  readonly repeatDepth: number;
  readonly handler: (
    ctx: TContext,
    values: readonly unknown[],
    scope: CommandScope<any>,
  ) => CommandReply | CommandResult | Promise<CommandReply | CommandResult>;
}

type NodeBuilderEntry = {
  readonly handle: NodeHandle;
  readonly materialize: () => Node;
};

function sanitizeIdPart(raw: string): string {
  const cleaned = raw
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9._-]+/gu, "-")
    .replace(/^-+|-+$/gu, "");
  return cleaned.length > 0 ? cleaned : "node";
}

function freezeCommon(draft: NodeCommonDraft): NodeCommon {
  return Object.freeze({
    id: draft.id,
    visible: draft.visible,
    a11yLabel: draft.a11yLabel,
    hitMode: draft.hitMode,
  });
}

export class SurfaceBuildRegistry implements IdCoordinator {
  #finalized = false;
  readonly #explicitIds = new Set<string>();
  readonly #allIds = new Set<string>();
  readonly #autoHandlesById = new Map<string, NodeHandle>();
  readonly #attachedHandles = new Set<NodeHandle>();
  readonly #commands: RegisteredCommand<any>[] = [];
  readonly #commandIds = new Set<string>();
  #draftCommandUsed = false;

  isFinalized = (): boolean => this.#finalized;

  markFinalized(): void {
    this.#finalized = true;
  }

  markAttached(handle: NodeHandle): void {
    this.#attachedHandles.add(handle);
  }

  isAttached(handle: NodeHandle): boolean {
    return this.#attachedHandles.has(handle);
  }

  private nextAutoId(base: string): string {
    const clean = sanitizeIdPart(base);
    if (!this.#allIds.has(clean)) return clean;
    let suffix = 2;
    while (this.#allIds.has(`${clean}.${suffix}`)) {
      suffix++;
    }
    return `${clean}.${suffix}`;
  }

  private rehomeAutoHandle(existing: NodeHandle, oldId: string): void {
    this.#autoHandlesById.delete(oldId);
    const nextId = this.nextAutoId(oldId);
    getNodeCommonDraft(existing).id = nextId;
    this.#allIds.add(nextId);
    this.#autoHandlesById.set(nextId, existing);
    notifyRenameHook(existing, nextId);
  }

  allocateDraft(opts: NodeOptions | undefined, fallbackHint: string): {
    readonly draft: NodeCommonDraft;
    readonly explicit: boolean;
  } {
    if (this.#finalized) {
      throw new Error("Cannot add nodes after surface build is finalized");
    }
    const visible = opts?.visible !== undefined ? lowerUiBool(opts.visible) : ({ kind: "Literal", value: true } as const);
    const a11yLabel = opts?.a11y !== undefined && opts.a11y !== null ? lowerUiText(opts.a11y) : null;
    const hitMode: HitMode =
      opts?.hitMode === undefined
        ? { kind: "Auto" }
        : typeof opts.hitMode === "string"
          ? { kind: opts.hitMode }
          : opts.hitMode;

    if (opts?.id !== undefined) {
      if (typeof opts.id !== "string" || opts.id.length === 0) {
        throw new Error("Explicit node id must be non-empty");
      }
      if (this.#explicitIds.has(opts.id)) {
        throw new Error(`Duplicate explicit node id '${opts.id}'`);
      }
      const existingAuto = this.#autoHandlesById.get(opts.id);
      this.#explicitIds.add(opts.id);
      this.#allIds.add(opts.id);
      if (existingAuto) {
        this.rehomeAutoHandle(existingAuto, opts.id);
      }
      return {
        draft: { id: opts.id, visible, a11yLabel, hitMode },
        explicit: true,
      };
    }

    const hint = opts?.idHint ?? fallbackHint;
    const allocated = this.nextAutoId(hint);
    this.#allIds.add(allocated);
    return {
      draft: { id: allocated, visible, a11yLabel, hitMode },
      explicit: false,
    };
  }

  registerAutoHandle(handle: NodeHandle, explicit: boolean): void {
    if (!explicit) {
      this.#autoHandlesById.set(handle.id, handle);
    }
  }

  renameExplicit(handle: NodeHandle, newId: string): void {
    if (this.#finalized) {
      throw new Error("Cannot rename NodeHandle after surface build is finalized");
    }
    const oldId = handle.id;
    if (oldId === newId && this.#explicitIds.has(newId)) {
      return;
    }
    if (this.#explicitIds.has(newId)) {
      throw new Error(`Duplicate explicit node id '${newId}'`);
    }
    this.#allIds.delete(oldId);
    this.#explicitIds.delete(oldId);
    this.#autoHandlesById.delete(oldId);

    const existingAuto = this.#autoHandlesById.get(newId);
    this.#explicitIds.add(newId);
    this.#allIds.add(newId);
    if (existingAuto) {
      this.rehomeAutoHandle(existingAuto, newId);
    }

    getNodeCommonDraft(handle).id = newId;
  }

  renameLinkedAuto(handle: NodeHandle, targetBaseId: string): void {
    if (this.#finalized) {
      throw new Error("Cannot rename linked NodeHandle after surface build is finalized");
    }
    const oldId = handle.id;
    if (oldId === targetBaseId) return;
    this.#allIds.delete(oldId);
    this.#explicitIds.delete(oldId);
    this.#autoHandlesById.delete(oldId);

    const nextId = this.nextAutoId(targetBaseId);
    getNodeCommonDraft(handle).id = nextId;
    this.#allIds.add(nextId);
    this.#autoHandlesById.set(nextId, handle);
  }

  useDraftCommand(): CommandRef {
    this.#draftCommandUsed = true;
    return Object.freeze({ kind: "Id", id: DRAFT_COMMAND_ID });
  }

  registerCommand(spec: {
    readonly explicitId?: string;
    readonly idHint: string;
    readonly payloadSchema?: string;
    readonly captures: readonly InputHandle<any>[];
    readonly confirm?: string | null;
    readonly repeatDepth: number;
    readonly handler: (
      ctx: any,
      values: readonly unknown[],
      scope: CommandScope<any>,
    ) => CommandReply | CommandResult | Promise<CommandReply | CommandResult>;
    readonly node?: NodeHandle;
  }): CommandHandle {
    if (this.#finalized) {
      throw new Error("Cannot register command after surface build is finalized");
    }
    let commandId: string;
    if (spec.explicitId !== undefined) {
      if (typeof spec.explicitId !== "string" || spec.explicitId.length === 0) {
        throw new Error("Command id must be non-empty");
      }
      if (spec.explicitId === DRAFT_COMMAND_ID || this.#commandIds.has(spec.explicitId)) {
        throw new Error(`Duplicate command id '${spec.explicitId}'`);
      }
      commandId = spec.explicitId;
    } else {
      const base = sanitizeIdPart(spec.idHint);
      commandId = base;
      if (commandId === DRAFT_COMMAND_ID || this.#commandIds.has(commandId)) {
        let suffix = 2;
        while (`${base}.${suffix}` === DRAFT_COMMAND_ID || this.#commandIds.has(`${base}.${suffix}`)) {
          suffix++;
        }
        commandId = `${base}.${suffix}`;
      }
    }
    this.#commandIds.add(commandId);
    const payloadSchema = spec.payloadSchema ?? "";
    const confirm = spec.confirm ?? null;
    this.#commands.push({
      id: commandId,
      payloadSchema,
      captures: [...spec.captures],
      confirm,
      repeatDepth: spec.repeatDepth,
      handler: spec.handler,
    });
    return Object.freeze({
      commandId,
      payloadSchema,
      confirm,
      node: spec.node,
    });
  }

  finalizeCommands(): {
    readonly decls: readonly CommandDecl[];
    readonly handlers: ReadonlyMap<string, RegisteredCommand<any>>;
  } {
    const decls: CommandDecl[] = [];
    const handlers = new Map<string, RegisteredCommand<any>>();

    for (const cmd of this.#commands) {
      for (const cap of cmd.captures) {
        if (!this.#attachedHandles.has(cap)) {
          throw new Error(`Command '${cmd.id}' captures control '${cap.id}' which is not attached to this surface`);
        }
      }
      decls.push(
        Object.freeze({
          id: cmd.id,
          payloadSchema: cmd.payloadSchema,
          captures: Object.freeze(cmd.captures.map((h) => h.id)),
          confirm: cmd.confirm,
        }),
      );
      handlers.set(cmd.id, cmd);
    }

    if (this.#draftCommandUsed) {
      decls.push(
        Object.freeze({
          id: DRAFT_COMMAND_ID,
          payloadSchema: "",
          captures: Object.freeze([]),
          confirm: null,
        }),
      );
    }

    return { decls: Object.freeze(decls), handlers };
  }

  isDraftCommandUsed(): boolean {
    return this.#draftCommandUsed;
  }
}

export class UiBuilder<TContext = void, TKeys extends readonly string[] = readonly []>
  implements InspectBuilderHost
{
  readonly #registry: SurfaceBuildRegistry;
  readonly #repeatDepth: number;
  readonly #entries: NodeBuilderEntry[] = [];

  constructor(registry: SurfaceBuildRegistry, repeatDepth = 0) {
    this.#registry = registry;
    this.#repeatDepth = repeatDepth;
  }

  private createNodeHandle(opts: NodeOptions | undefined, hint: string, attach = true): NodeHandle {
    const { draft, explicit } = this.#registry.allocateDraft(opts, hint);
    const handle = new NodeHandle(draft, this.#registry);
    this.#registry.registerAutoHandle(handle, explicit);
    if (attach) this.#registry.markAttached(handle);
    return handle;
  }

  private createInputHandle<T>(
    opts: NodeOptions | undefined,
    hint: string,
    inputKind: InputValueKind,
    allowedChoices: ReadonlySet<string> | null = null,
    attach = true,
  ): InputHandle<T> {
    const { draft, explicit } = this.#registry.allocateDraft(opts, hint);
    const handle = new InputHandle<T>(draft, this.#registry, { inputKind, allowedChoices });
    this.#registry.registerAutoHandle(handle, explicit);
    if (attach) this.#registry.markAttached(handle);
    return handle;
  }

  private childBuilder(depthDelta = 0): UiBuilder<TContext, TKeys> {
    return new UiBuilder<TContext, TKeys>(this.#registry, this.#repeatDepth + depthDelta);
  }

  /** @internal */
  materializeChildren(): Node[] {
    return this.#entries.map((entry) => entry.materialize());
  }

  state<TDesc>(
    desc: TDesc & CultDocumentDescriptor<any>,
    key: string,
    opts?: StateOptions,
  ): StateHandle<InferDescriptorState<TDesc>> {
    return createStateHandle<InferDescriptorState<TDesc>>(desc as CultDocumentDescriptor<InferDescriptorState<TDesc>>, key, opts);
  }

  records<TDesc>(
    desc: TDesc & CultDocumentDescriptor<any>,
    keyPrefix = "",
    opts?: RecordsOptions,
  ): CollectionRef<InferDescriptorState<TDesc>> {
    return createRecordsCollection<InferDescriptorState<TDesc>>(
      desc as CultDocumentDescriptor<InferDescriptorState<TDesc>>,
      keyPrefix,
      opts,
    );
  }

  private buildBoxNode(
    defaults: Partial<LayoutStyle>,
    optsOrChildren?: ContainerOptions | ((b: UiBuilder<TContext, TKeys>) => void),
    childrenFn?: (b: UiBuilder<TContext, TKeys>) => void,
    fallbackHint = "box",
  ): NodeHandle {
    const hasOpts = typeof optsOrChildren !== "function";
    const opts = hasOpts ? optsOrChildren : undefined;
    const buildChildren = hasOpts ? childrenFn : optsOrChildren;
    const mergedStyle: LayoutStyle = { ...defaults, ...(opts ?? {}) };
    const handle = this.createNodeHandle(opts, fallbackHint);
    const childBuilder = this.childBuilder();
    buildChildren?.(childBuilder);
    const style = resolveBoxStyle(mergedStyle);
    const paint = resolvePaint(mergedStyle);
    const role = resolveRole(mergedStyle.role, "Group");

    this.#entries.push({
      handle,
      materialize: () => ({
        kind: "Box",
        common: freezeCommon(getNodeCommonDraft(handle)),
        style,
        paint,
        role,
        children: childBuilder.materializeChildren(),
        onPointer: null,
        onWheel: null,
      }),
    });
    return handle;
  }

  box(
    optsOrChildren?: ContainerOptions | ((b: UiBuilder<TContext, TKeys>) => void),
    childrenFn?: (b: UiBuilder<TContext, TKeys>) => void,
  ): NodeHandle {
    return this.buildBoxNode({}, optsOrChildren, childrenFn, "box");
  }

  column(
    optsOrChildren?: ContainerOptions | ((b: UiBuilder<TContext, TKeys>) => void),
    childrenFn?: (b: UiBuilder<TContext, TKeys>) => void,
  ): NodeHandle {
    return this.buildBoxNode({ display: "Flex", direction: "Column" }, optsOrChildren, childrenFn, "column");
  }

  row(
    optsOrChildren?: ContainerOptions | ((b: UiBuilder<TContext, TKeys>) => void),
    childrenFn?: (b: UiBuilder<TContext, TKeys>) => void,
  ): NodeHandle {
    return this.buildBoxNode({ display: "Flex", direction: "Row" }, optsOrChildren, childrenFn, "row");
  }

  grid(
    optsOrChildren?: ContainerOptions | ((b: UiBuilder<TContext, TKeys>) => void),
    childrenFn?: (b: UiBuilder<TContext, TKeys>) => void,
  ): NodeHandle {
    return this.buildBoxNode({ display: "Grid" }, optsOrChildren, childrenFn, "grid");
  }

  bento(
    opts: BentoOptions,
    childrenFn?: (b: UiBuilder<TContext, TKeys>) => void,
  ): NodeHandle {
    return this.buildBoxNode(
      {
        gridAutoFillMin: px(opts.minColPx),
        gridAutoRows: px(opts.rowHeightPx),
        gap: opts.gap ?? size2(px(8)),
      },
      { ...opts, display: "Grid", gridAutoFlow: "RowDense" },
      childrenFn,
      "bento",
    );
  }

  overlay(
    optsOrChildren?: OverlayOptions<TContext, TKeys> | ((b: UiBuilder<TContext, TKeys>) => void),
    childrenFn?: (b: UiBuilder<TContext, TKeys>) => void,
  ): NodeHandle {
    const hasOpts = typeof optsOrChildren !== "function";
    const opts = hasOpts ? optsOrChildren : undefined;
    const buildChildren = hasOpts ? childrenFn : optsOrChildren;
    const handle = this.createNodeHandle(opts, "overlay");
    const childBuilder = this.childBuilder();
    buildChildren?.(childBuilder);

    const anchorOpt = opts?.anchor ?? "Viewport";
    let anchor: Anchor;
    if (anchorOpt === "Viewport") {
      anchor = { kind: "Viewport" };
    } else if (anchorOpt instanceof NodeHandle) {
      anchor = { kind: "Node", node: anchorOpt.id };
    } else {
      anchor = anchorOpt;
    }

    let dismissRef: CommandRef;
    if (!opts?.dismiss) {
      dismissRef = this.#registry.useDraftCommand();
    } else if (typeof opts.dismiss === "function") {
      const fn = opts.dismiss;
      const cmd = this.#registry.registerCommand({
        idHint: `${handle.id}.dismiss`,
        captures: [],
        repeatDepth: this.#repeatDepth,
        handler: (ctx, _vals, scope) => fn(ctx, scope),
      });
      dismissRef = { kind: "Id", id: cmd.commandId };
    } else {
      dismissRef = { kind: "Id", id: opts.dismiss.commandId };
    }

    const modal = opts?.modal ?? false;
    this.#entries.push({
      handle,
      materialize: () => ({
        kind: "Overlay",
        common: freezeCommon(getNodeCommonDraft(handle)),
        anchor: anchorOpt instanceof NodeHandle ? { kind: "Node", node: anchorOpt.id } : anchor,
        modal,
        dismiss: dismissRef,
        children: childBuilder.materializeChildren(),
      }),
    });
    return handle;
  }

  text(content: UiText, opts?: TextOptions): NodeHandle {
    const hint = isFormattedBind(content) || isBoundValue(content) ? content.pathText : "text";
    const handle = this.createNodeHandle(opts, hint);
    const loweredContent = lowerUiText(content);
    const styleToken = opts?.style ?? TextToken.Body;
    const wrap = opts?.wrap ?? true;
    const maxLines = opts?.maxLines !== undefined && opts.maxLines !== null ? count.encode(opts.maxLines) : null;
    const selectable = opts?.selectable ?? false;
    const axes: FontAxis[] = (opts?.axes ?? []).map((axis) => ({ tag: fontTag.encode(axis.tag), value: axis.value }));
    const features: FontFeature[] = (opts?.features ?? []).map((feature) => ({
      tag: fontTag.encode(feature.tag),
      value: count.encode(feature.value),
      start: count.encode(feature.start),
      end: feature.end !== undefined && feature.end !== null ? count.encode(feature.end) : null,
    }));
    const palette = opts?.palette !== undefined && opts.palette !== null ? count.encode(opts.palette) : null;

    this.#entries.push({
      handle,
      materialize: () => ({
        kind: "Text",
        common: freezeCommon(getNodeCommonDraft(handle)),
        content: loweredContent,
        styleToken,
        wrap,
        maxLines,
        selectable,
        axes,
        features,
        palette,
      }),
    });
    return handle;
  }

  path(width: number, height: number, ops: readonly PathOp[], opts?: PathOptions): NodeHandle {
    const handle = this.createNodeHandle(opts, "path");
    const copiedOps = [...ops];
    const cacheKey = opts?.cacheKey ?? null;
    const fill = opts?.fill ?? null;
    const stroke = opts?.stroke ?? null;
    const shadow = opts?.shadow ?? null;

    this.#entries.push({
      handle,
      materialize: () => ({
        kind: "Path",
        common: freezeCommon(getNodeCommonDraft(handle)),
        width,
        height,
        ops: copiedOps,
        cacheKey,
        fill,
        stroke,
        shadow,
        onPointer: null,
        onWheel: null,
      }),
    });
    return handle;
  }

  heading(content: UiText, opts?: TextOptions): NodeHandle {
    return this.text(content, { ...opts, style: opts?.style ?? TextToken.Title });
  }

  image(catalog: string, asset: string, opts?: ImageOptions): NodeHandle {
    if (typeof catalog !== "string" || catalog.length === 0) {
      throw new Error("Image catalog must be non-empty");
    }
    if (typeof asset !== "string" || asset.length === 0) {
      throw new Error("Image asset must be non-empty");
    }
    const handle = this.createNodeHandle(opts, `${catalog}.${asset}`);
    const fitOpt = opts?.fit ?? "Contain";
    const fit: ImageFit = typeof fitOpt === "string" ? { kind: fitOpt } : fitOpt;
    const alt = opts?.alt !== undefined ? lowerUiText(opts.alt) : ({ kind: "Literal", value: "" } as const);

    this.#entries.push({
      handle,
      materialize: () => ({
        kind: "Image",
        common: freezeCommon(getNodeCommonDraft(handle)),
        catalog,
        asset,
        fit,
        alt,
      }),
    });
    return handle;
  }

  plot(series: UiSeries, opts?: PlotOptions): NodeHandle {
    const handle = this.createNodeHandle(opts, series.pathText);
    const loweredSeries = lowerUiSeries(series);
    const markOpt = opts?.mark ?? "Line";
    const mark: PlotMark = typeof markOpt === "string" ? { kind: markOpt } : markOpt;
    this.#entries.push({
      handle,
      materialize: () => ({
        kind: "Plot",
        common: freezeCommon(getNodeCommonDraft(handle)),
        series: loweredSeries,
        mark,
        xMin: opts?.xMin ?? null,
        xMax: opts?.xMax ?? null,
        yMin: opts?.yMin ?? null,
        yMax: opts?.yMax ?? null,
        width: opts?.width ?? null,
        height: opts?.height ?? null,
        onPointer: null,
        onWheel: null,
      }),
    });
    return handle;
  }

  embed(slotKind: string, slotId: string, width: number, height: number, opts?: NodeOptions): NodeHandle {
    if (!Number.isFinite(width) || !Number.isFinite(height) || width < 0 || height < 0) {
      throw new Error("Embed width and height must be finite non-negative numbers");
    }
    const handle = this.createNodeHandle(opts, `${slotKind}.${slotId}`);
    this.#entries.push({
      handle,
      materialize: () => ({
        kind: "Embed",
        common: freezeCommon(getNodeCommonDraft(handle)),
        slotKind,
        slotId,
        width,
        height,
      }),
    });
    return handle;
  }

  use(composition: CompositionRef, args: readonly Arg[] = [], opts?: NodeOptions): NodeHandle {
    const handle = this.createNodeHandle(opts, `${composition.publisher}.${composition.name}`);
    this.#entries.push({
      handle,
      materialize: () => ({
        kind: "Use",
        common: freezeCommon(getNodeCommonDraft(handle)),
        composition: { ...composition },
        args: [...args],
      }),
    });
    return handle;
  }

  private registerControlCommand<TVal>(
    prefix: string,
    handle: InputHandle<TVal>,
    opts: (CommandOptions & { readonly commandId?: string }) | undefined,
    callback:
      | ((
          ctx: TContext,
          value: TVal,
          scope: CommandScope<TKeys>,
        ) => CommandReply | CommandResult | Promise<CommandReply | CommandResult>)
      | undefined,
  ): CommandRef {
    if (!callback) {
      return this.#registry.useDraftCommand();
    }
    const cmd = this.#registry.registerCommand({
      explicitId: opts?.commandId,
      idHint: `${prefix}.${handle.id}`,
      payloadSchema: opts?.payloadSchema,
      captures: [handle],
      confirm: opts?.confirm,
      repeatDepth: this.#repeatDepth,
      handler: (ctx, values, scope) => callback(ctx, values[0] as TVal, scope),
    });
    return { kind: "Id", id: cmd.commandId };
  }

  private buildToggleInternal(
    checked: UiBool,
    opts: ToggleOptions<TContext, TKeys> | undefined,
    attachEntry: boolean,
  ): { readonly handle: InputHandle<boolean>; readonly entry: NodeBuilderEntry } {
    const hint = isBoundValue(checked) ? checked.pathText : "toggle";
    const handle = this.createInputHandle<boolean>(opts, hint, "Bool", null, true);
    const loweredChecked = lowerUiBool(checked);
    const onChangeRef = this.registerControlCommand("toggle", handle, opts, opts?.onChange);

    const entry: NodeBuilderEntry = {
      handle,
      materialize: () => ({
        kind: "Toggle",
        common: freezeCommon(getNodeCommonDraft(handle)),
        checked: loweredChecked,
        onChange: onChangeRef,
      }),
    };
    if (attachEntry) this.#entries.push(entry);
    return { handle, entry };
  }

  toggle(checked: UiBool, opts?: ToggleOptions<TContext, TKeys>): InputHandle<boolean> {
    return this.buildToggleInternal(checked, opts, true).handle;
  }

  private buildSliderInternal(
    value: UiNumber,
    opts: SliderOptions<TContext, TKeys>,
    attachEntry: boolean,
  ): { readonly handle: InputHandle<number>; readonly entry: NodeBuilderEntry } {
    const step = opts.step ?? 1;
    if (!Number.isFinite(opts.min) || !Number.isFinite(opts.max) || !Number.isFinite(step) || step <= 0 || opts.min > opts.max) {
      throw new Error("Slider requires finite min <= max and positive step");
    }
    const hint = isBoundValue(value) ? value.pathText : "slider";
    const handle = this.createInputHandle<number>(opts, hint, "Number", null, true);
    const loweredValue = lowerUiNumber(value);
    const commitRef = this.registerControlCommand("slider", handle, opts, opts.onChange);

    const entry: NodeBuilderEntry = {
      handle,
      materialize: () => ({
        kind: "Slider",
        common: freezeCommon(getNodeCommonDraft(handle)),
        min: opts.min,
        max: opts.max,
        step,
        value: loweredValue,
        commit: commitRef,
      }),
    };
    if (attachEntry) this.#entries.push(entry);
    return { handle, entry };
  }

  slider(value: UiNumber, opts: SliderOptions<TContext, TKeys>): InputHandle<number> {
    return this.buildSliderInternal(value, opts, true).handle;
  }

  private buildTextInputInternal(
    initial: UiText,
    opts: TextInputOptions<TContext, TKeys> | undefined,
    attachEntry: boolean,
  ): { readonly handle: InputHandle<string>; readonly entry: NodeBuilderEntry } {
    const hint = isFormattedBind(initial) || isBoundValue(initial) ? initial.pathText : "text-input";
    const handle = this.createInputHandle<string>(opts, hint, "Text", null, true);
    const loweredInitial = lowerUiText(initial);
    const placeholder =
      opts?.placeholder !== undefined ? lowerUiText(opts.placeholder) : ({ kind: "Literal", value: "" } as const);
    const multiline = opts?.multiline ?? false;
    const submitRef = this.registerControlCommand("text-input", handle, opts, opts?.onSubmit);

    const entry: NodeBuilderEntry = {
      handle,
      materialize: () => ({
        kind: "TextInput",
        common: freezeCommon(getNodeCommonDraft(handle)),
        multiline,
        inputKind: { kind: "Text" },
        placeholder,
        initial: loweredInitial,
        submit: submitRef,
      }),
    };
    if (attachEntry) this.#entries.push(entry);
    return { handle, entry };
  }

  textInput(initial: UiText, opts?: TextInputOptions<TContext, TKeys>): InputHandle<string> {
    return this.buildTextInputInternal(initial, opts, true).handle;
  }

  private buildNumberInputInternal(
    initial: UiNumber,
    opts: NumberInputOptions<TContext, TKeys> | undefined,
    attachEntry: boolean,
  ): { readonly handle: InputHandle<number>; readonly entry: NodeBuilderEntry } {
    const rawOpts = opts as { readonly percent?: unknown; readonly unit?: unknown } | undefined;
    if (rawOpts?.percent === true || (rawOpts?.unit !== undefined && rawOpts.unit !== null)) {
      throw new Error(
        "NumberInput does not allow percent or unit in initial format; render units separately or use ui.field",
      );
    }
    let loweredInitial: TextSource;
    let hint = "number-input";
    if (typeof initial === "number") {
      if (!Number.isFinite(initial)) {
        throw new Error("NumberInput literal initial must be finite");
      }
      loweredInitial = { kind: "Literal", value: String(initial) };
    } else if (isBoundValue(initial)) {
      const baseType = initial.memberMeta ? unwrapNullableTypeName(initial.memberMeta.typeName) : undefined;
      if (baseType !== undefined && !isNumericTypeName(baseType)) {
        throw new Error(`NumberInput initial binding '${initial.pathText}' must be numeric, got '${baseType}'`);
      }
      hint = initial.pathText;
      const precision = count.encode(opts?.precision ?? 0);
      loweredInitial = {
        kind: "Bound",
        source: initial.bind.source,
        member: initial.bind.member,
        format: {
          kind: "Number",
          precision,
          percent: false,
          unit: null,
        },
      };
    } else {
      throw new Error("NumberInput initial must be a finite number or unformatted numeric BoundValue");
    }

    const handle = this.createInputHandle<number>(opts, hint, "Number", null, true);
    const placeholder =
      opts?.placeholder !== undefined ? lowerUiText(opts.placeholder) : ({ kind: "Literal", value: "" } as const);
    const multiline = opts?.multiline ?? false;
    const submitRef = this.registerControlCommand("number-input", handle, opts, opts?.onSubmit);

    const entry: NodeBuilderEntry = {
      handle,
      materialize: () => ({
        kind: "TextInput",
        common: freezeCommon(getNodeCommonDraft(handle)),
        multiline,
        inputKind: { kind: "Number" },
        placeholder,
        initial: loweredInitial,
        submit: submitRef,
      }),
    };
    if (attachEntry) this.#entries.push(entry);
    return { handle, entry };
  }

  numberInput(initial: UiNumber, opts?: NumberInputOptions<TContext, TKeys>): InputHandle<number> {
    return this.buildNumberInputInternal(initial, opts, true).handle;
  }

  private buildSelectInternal<TItem>(
    value: BoundValue<string | null | undefined>,
    options: SelectOptionsConfig<TItem>,
    opts: SelectOptions<TContext, TKeys> | undefined,
    attachEntry: boolean,
  ): { readonly handle: InputHandle<string>; readonly entry: NodeBuilderEntry } {
    if (!isBoundValue(value)) {
      throw new Error("Select value must be a BoundValue<string>");
    }
    const isLiteral = Array.isArray(options);
    const allowedChoices = isLiteral ? new Set((options as readonly SelectOption[]).map((o) => o.value)) : null;
    const handle = this.createInputHandle<string>(opts, value.pathText, "Choice", allowedChoices, true);

    const loweredOptions = isLiteral
      ? ({
          kind: "Literal",
          options: (options as readonly SelectOption[]).map((o) => ({ value: o.value, label: o.label })),
        } as const)
      : (() => {
          const boundOpts = options as BoundSelectOptions<TItem>;
          const item = createItemStateHandle(boundOpts.collection);
          return {
            kind: "Bound",
            collection: boundOpts.collection.source,
            valueMember: item.bind(boundOpts.valueMember).bind.member,
            labelMember: item.bind(boundOpts.labelMember).bind.member,
          } as const;
        })();

    const onChangeRef = this.registerControlCommand("select", handle, opts, opts?.onChange);

    const entry: NodeBuilderEntry = {
      handle,
      materialize: () => ({
        kind: "Select",
        common: freezeCommon(getNodeCommonDraft(handle)),
        options: loweredOptions,
        value: value.bind,
        onChange: onChangeRef,
      }),
    };
    if (attachEntry) this.#entries.push(entry);
    return { handle, entry };
  }

  select<TItem = never>(
    value: BoundValue<string | null | undefined>,
    options: SelectOptionsConfig<TItem>,
    opts?: SelectOptions<TContext, TKeys>,
  ): InputHandle<string> {
    return this.buildSelectInternal(value, options, opts, true).handle;
  }

  /** @internal */
  emitFieldFromBound(
    bound: BoundValue<any>,
    typeName: string | undefined,
    opts?: FieldOptions<TContext, TKeys>,
  ): InputHandle<any> {
    if (!typeName) {
      throw new Error(`Cannot build type-directed field for '${bound.pathText}' without catalog typeName`);
    }
    const baseType = unwrapNullableTypeName(typeName);
    const hasLabel = opts?.label !== undefined;
    const isNumeric = isNumericTypeName(baseType);
    const unitSuffix = isNumeric
      ? opts?.percent
        ? opts.unit
          ? `% ${opts.unit}`
          : "%"
        : typeof opts?.unit === "string" && opts.unit.length > 0
          ? opts.unit
          : undefined
      : undefined;
    const hasRow = hasLabel || unitSuffix !== undefined;
    const attachDirectly = !hasRow;
    const controlNodeOpts: NodeOptions = {
      id: opts?.id,
      idHint: opts?.idHint ?? bound.pathText,
      visible: opts?.visible,
      a11y: opts?.a11y,
    };

    let built: { readonly handle: InputHandle<any>; readonly entry: NodeBuilderEntry };

    if (baseType === "System.Boolean") {
      built = this.buildToggleInternal(
        bound as BoundValue<boolean>,
        {
          ...controlNodeOpts,
          commandId: opts?.commandId,
          payloadSchema: opts?.payloadSchema,
          confirm: opts?.confirm,
          onChange: opts?.onChange,
        },
        attachDirectly,
      );
    } else if (isNumeric) {
      if (opts?.min !== undefined || opts?.max !== undefined) {
        if (opts.min === undefined || opts.max === undefined) {
          throw new Error("Slider field requires both min and max");
        }
        built = this.buildSliderInternal(
          bound as BoundValue<number>,
          {
            ...controlNodeOpts,
            min: opts.min,
            max: opts.max,
            step: opts.step,
            commandId: opts.commandId,
            payloadSchema: opts.payloadSchema,
            confirm: opts.confirm,
            onChange: opts?.onChange,
          },
          attachDirectly,
        );
      } else {
        const defaultPrecision = isIntegerTypeName(baseType) ? 0 : 2;
        built = this.buildNumberInputInternal(
          bound as BoundValue<number>,
          {
            ...controlNodeOpts,
            placeholder: opts?.placeholder,
            multiline: opts?.multiline,
            precision: opts?.precision ?? defaultPrecision,
            commandId: opts?.commandId,
            payloadSchema: opts?.payloadSchema,
            confirm: opts?.confirm,
            onSubmit: opts?.onChange,
          },
          attachDirectly,
        );
      }
    } else if (baseType === "System.String") {
      if (opts?.choices) {
        built = this.buildSelectInternal(
          bound as BoundValue<string>,
          opts.choices,
          {
            ...controlNodeOpts,
            commandId: opts?.commandId,
            payloadSchema: opts?.payloadSchema,
            confirm: opts?.confirm,
            onChange: opts?.onChange,
          },
          attachDirectly,
        );
      } else {
        built = this.buildTextInputInternal(
          bound as BoundValue<string>,
          {
            ...controlNodeOpts,
            placeholder: opts?.placeholder,
            multiline: opts?.multiline,
            commandId: opts?.commandId,
            payloadSchema: opts?.payloadSchema,
            confirm: opts?.confirm,
            onSubmit: opts?.onChange,
          },
          attachDirectly,
        );
      }
    } else {
      throw new Error(`Unsupported catalog member type '${typeName}' for ui.field`);
    }

    if (hasRow) {
      const controlHandle = built.handle;
      const rowHandle = this.createNodeHandle(
        { idHint: `${controlHandle.id}.row`, visible: opts?.visible },
        `${controlHandle.id}.row`,
      );
      const labelHandle = hasLabel
        ? this.createNodeHandle({ idHint: `${controlHandle.id}.label` }, `${controlHandle.id}.label`)
        : undefined;
      const unitHandle =
        unitSuffix !== undefined
          ? this.createNodeHandle({ idHint: `${controlHandle.id}.unit` }, `${controlHandle.id}.unit`)
          : undefined;
      const labelSource = hasLabel ? lowerUiText(opts!.label!) : undefined;

      attachRenameHook(controlHandle, (newId) => {
        this.#registry.renameLinkedAuto(rowHandle, `${newId}.row`);
        if (labelHandle) this.#registry.renameLinkedAuto(labelHandle, `${newId}.label`);
        if (unitHandle) this.#registry.renameLinkedAuto(unitHandle, `${newId}.unit`);
      });

      const rowStyle = resolveBoxStyle({
        display: "Flex",
        direction: "Row",
        gap: size2(px(8), px(0)),
        alignItems: "Center",
      });
      const rowPaint = resolvePaint();
      const rowRole = resolveRole("Group");

      this.#entries.push({
        handle: rowHandle,
        materialize: () => {
          const children: Node[] = [];
          if (labelHandle && labelSource) {
            children.push({
              kind: "Text",
              common: freezeCommon(getNodeCommonDraft(labelHandle)),
              content: labelSource,
              styleToken: TextToken.Text,
              wrap: true,
              maxLines: null,
              selectable: false,
              axes: [],
              features: [],
              palette: null,
            });
          }
          children.push(built.entry.materialize());
          if (unitHandle && unitSuffix !== undefined) {
            children.push({
              kind: "Text",
              common: freezeCommon(getNodeCommonDraft(unitHandle)),
              content: { kind: "Literal", value: unitSuffix },
              styleToken: TextToken.Text,
              wrap: false,
              maxLines: null,
              selectable: false,
              axes: [],
              features: [],
              palette: null,
            });
          }
          return {
            kind: "Box",
            common: freezeCommon(getNodeCommonDraft(rowHandle)),
            style: rowStyle,
            paint: rowPaint,
            role: rowRole,
            children,
            onPointer: null,
            onWheel: null,
          };
        },
      });
    }

    return built.handle;
  }

  field<T extends object, P extends FieldPath<T> & string>(
    handle: StateHandle<T> | ItemStateHandle<T>,
    path: P,
    opts?: FieldOptions<TContext, TKeys>,
  ): InputHandle<FieldInputValue<PathValue<T, P>>> {
    const bound = handle.bind(path);
    return this.emitFieldFromBound(bound, bound.memberMeta?.typeName, {
      ...opts,
      idHint: opts?.idHint ?? path,
    }) as InputHandle<FieldInputValue<PathValue<T, P>>>;
  }

  command(
    id: string,
    handler: (
      ctx: TContext,
      scope: CommandScope<TKeys>,
    ) => CommandReply | CommandResult | Promise<CommandReply | CommandResult>,
    opts?: CommandOptions,
  ): CommandHandle {
    return this.#registry.registerCommand({
      explicitId: id,
      idHint: id,
      payloadSchema: opts?.payloadSchema,
      captures: [],
      confirm: opts?.confirm,
      repeatDepth: this.#repeatDepth,
      handler: (ctx, _vals, scope) => handler(ctx, scope),
    });
  }

  button(
    label: UiText,
    handler: (
      ctx: TContext,
      scope: CommandScope<TKeys>,
    ) => CommandReply | CommandResult | Promise<CommandReply | CommandResult>,
    opts?: ButtonOptions,
  ): CommandHandle;
  button<THandles extends readonly InputHandle<any>[]>(
    label: UiText,
    captures: readonly [...THandles],
    handler: CommandHandlerFn<TContext, CapturedValues<THandles>, TKeys>,
    opts?: ButtonOptions,
  ): CommandHandle;
  button(
    label: UiText,
    capturesOrHandler:
      | readonly InputHandle<any>[]
      | ((
          ctx: TContext,
          scope: CommandScope<TKeys>,
        ) => CommandReply | CommandResult | Promise<CommandReply | CommandResult>),
    handlerOrOpts?:
      | CommandHandlerFn<TContext, any, TKeys>
      | ButtonOptions,
    maybeOpts?: ButtonOptions,
  ): CommandHandle {
    const hasCaptures = Array.isArray(capturesOrHandler);
    const captures = hasCaptures ? (capturesOrHandler as readonly InputHandle<any>[]) : [];
    const handler = hasCaptures
      ? (handlerOrOpts as CommandHandlerFn<TContext, any, TKeys>)
      : (capturesOrHandler as (
          ctx: TContext,
          scope: CommandScope<TKeys>,
        ) => CommandReply | CommandResult | Promise<CommandReply | CommandResult>);
    const opts = hasCaptures ? maybeOpts : (handlerOrOpts as ButtonOptions | undefined);

    const hint = typeof label === "string" ? `btn.${label}` : `btn.${label.pathText}`;
    const btnHandle = this.createNodeHandle(opts, hint);
    const labelHandle = this.createNodeHandle({ idHint: `${btnHandle.id}.label` }, `${btnHandle.id}.label`);
    attachRenameHook(btnHandle, (newId) => {
      this.#registry.renameLinkedAuto(labelHandle, `${newId}.label`);
    });

    const cmd = this.#registry.registerCommand({
      explicitId: opts?.commandId,
      idHint: opts?.id ?? (typeof label === "string" ? label : "action"),
      payloadSchema: opts?.payloadSchema,
      captures,
      confirm: opts?.confirm,
      repeatDepth: this.#repeatDepth,
      handler: hasCaptures
        ? (ctx, values, scope) => (handler as CommandHandlerFn<TContext, any, TKeys>)(ctx, values, scope)
        : (ctx, _values, scope) =>
            (handler as (ctx: TContext, scope: CommandScope<TKeys>) => CommandReply | CommandResult | Promise<CommandReply | CommandResult>)(
              ctx,
              scope,
            ),
      node: btnHandle,
    });

    const loweredLabel = lowerUiText(label);
    const enabled = opts?.enabled !== undefined ? lowerUiBool(opts.enabled) : ({ kind: "Literal", value: true } as const);
    const active = opts?.active !== undefined && opts.active !== null ? lowerUiBool(opts.active) : null;

    this.#entries.push({
      handle: btnHandle,
      materialize: () => ({
        kind: "Button",
        common: freezeCommon(getNodeCommonDraft(btnHandle)),
        content: [
          {
            kind: "Text",
            common: freezeCommon(getNodeCommonDraft(labelHandle)),
            content: loweredLabel,
            styleToken: TextToken.Text,
            wrap: true,
            maxLines: null,
            selectable: false,
            axes: [],
            features: [],
            palette: null,
          },
        ],
        onActivate: { kind: "Id", id: cmd.commandId },
        enabled,
        active,
      }),
    });

    return cmd;
  }

  repeat<TItem>(
    collection: CollectionRef<TItem>,
    keyPath: FieldPath<TItem> & string,
    buildTemplate: (
      rUi: RepeatUiBuilder<TContext, readonly [...TKeys, string]>,
      item: ItemStateHandle<TItem>,
    ) => void,
    opts?: RepeatOptions,
  ): NodeHandle {
    const repeatHandle = this.createNodeHandle(opts, `repeat.${collection.labelHint}`);
    const item = createItemStateHandle(collection);
    const keyMember: MemberPath = item.bind(keyPath).bind.member;
    const rUi = new UiBuilder<TContext, readonly [...TKeys, string]>(this.#registry, this.#repeatDepth + 1);
    buildTemplate(rUi, item);

    if (rUi.#entries.length === 0) {
      throw new Error("ui.repeat template must emit at least one node");
    }

    let itemWrapperHandle: NodeHandle | undefined;
    if (rUi.#entries.length > 1) {
      itemWrapperHandle = this.createNodeHandle({ idHint: `${repeatHandle.id}.item` }, `${repeatHandle.id}.item`);
      const wrapper = itemWrapperHandle;
      attachRenameHook(repeatHandle, (newId) => {
        this.#registry.renameLinkedAuto(wrapper, `${newId}.item`);
      });
    }

    const wrapperStyle = resolveBoxStyle({ display: "Flex", direction: "Column" });
    const wrapperPaint = resolvePaint();
    const wrapperRole = resolveRole("ListItem");

    this.#entries.push({
      handle: repeatHandle,
      materialize: () => {
        const children = rUi.materializeChildren();
        const template: Node =
          children.length === 1
            ? children[0]
            : {
                kind: "Box",
                common: freezeCommon(getNodeCommonDraft(itemWrapperHandle!)),
                style: wrapperStyle,
                paint: wrapperPaint,
                role: wrapperRole,
                children,
                onPointer: null,
                onWheel: null,
              };
        return {
          kind: "Repeat",
          common: freezeCommon(getNodeCommonDraft(repeatHandle)),
          collection: collection.source,
          keyMember,
          template,
        };
      },
    });

    return repeatHandle;
  }

  inspect<T>(
    handle: StateHandle<T & object> | ItemStateHandle<T>,
    spec?: InspectSpec<T>,
    opts?: InspectOptions,
  ): NodeHandle {
    return buildInspect(this, handle, spec, opts);
  }
}

export type RepeatUiBuilder<
  TContext = void,
  TKeys extends readonly string[] = readonly [string],
> = UiBuilder<TContext, TKeys>;
