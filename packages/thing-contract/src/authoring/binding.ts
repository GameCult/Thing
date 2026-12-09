import type { CultCacheSchema, CultCacheSchemaCatalogMember, SlotsCodec } from "@gamecult/cultcache-ts";

import { count } from "../domain.js";
import type {
  AffixFormat,
  Bind,
  CollectionSource,
  Format,
  MemberPath,
  MemberStep,
  NumberFormat,
  StateRef,
  StateSource,
} from "../types.js";

type PrevDepth = [never, 0, 1, 2, 3];

type BuiltinLeaf =
  | string
  | number
  | boolean
  | bigint
  | symbol
  | null
  | undefined
  | Uint8Array
  | ArrayBuffer
  | Date
  | RegExp
  | Error
  | Map<any, any>
  | Set<any>
  | ((...args: any[]) => any);

type IsAny<T> = 0 extends 1 & T ? true : false;

type IsEqual<T1, T2> = (<G>() => G extends T1 ? 1 : 2) extends (<G>() => G extends T2 ? 1 : 2) ? true : false;

type AnyIsEqual<TStack, TValue> = TStack extends unknown
  ? IsEqual<TStack, TValue> extends true
    ? true
    : never
  : never;

type IsTuple<T extends readonly any[]> = number extends T["length"] ? false : true;
type TupleKeys<T extends readonly any[]> = Exclude<keyof T, keyof any[]>;

type PathStep<K extends string, V, D extends 0 | 1 | 2 | 3 | 4, Seen> =
  NonNullable<V> extends (...args: any[]) => any
    ? never
    : NonNullable<V> extends infer U
      ? U extends BuiltinLeaf
        ? K
        : true extends AnyIsEqual<Seen, U>
          ? K
          : [PrevDepth[D]] extends [never]
            ? K
            : K | `${K}.${FieldPathImpl<U, PrevDepth[D], Seen | U>}`
      : never;

type FieldPathImpl<T, D extends 0 | 1 | 2 | 3 | 4, Seen> = D extends 0
  ? never
  : T extends BuiltinLeaf
    ? never
    : T extends readonly (infer E)[]
      ? IsTuple<T> extends true
        ? {
            [K in TupleKeys<T> & string]: PathStep<K, T[K], D, Seen>;
          }[TupleKeys<T> & string]
        : PathStep<`${number}`, E, D, Seen>
      : T extends object
        ? {
            [K in keyof T & string]: PathStep<K, T[K], D, Seen>;
          }[keyof T & string]
        : never;

export type FieldPath<T, D extends 0 | 1 | 2 | 3 | 4 = 4> = IsAny<T> extends true
  ? string
  : FieldPathImpl<NonNullable<T>, D, never>;

type StepValue<T, K extends string> = T extends null | undefined
  ? T
  : T extends readonly unknown[]
    ? K extends `${infer I extends number}`
      ? I extends keyof T
        ? T[I]
        : number extends T["length"]
          ? T[number]
          : never
      : never
    : K extends keyof T
      ? T[K]
      : never;

export type PathValue<T, P extends string> = P extends `${infer Head}.${infer Tail}`
  ? PathValue<StepValue<T, Head>, Tail>
  : StepValue<T, P>;

export interface CultDocumentDescriptor<T extends object = any> {
  readonly type?: string;
  readonly schemaId?: string;
  readonly schemaName?: string;
  readonly schemaVersion?: string;
  readonly members?: readonly CultCacheSchemaCatalogMember[];
  readonly codec?: SlotsCodec<T>;
  readonly schema?: CultCacheSchema<T>;
  readonly formatter?: { encode(value: T): Uint8Array; decode(payload: Uint8Array): T };
  readonly nestedCodecs?: Readonly<Record<string, SlotsCodec<any>>>;
}

export type InferDescriptorState<TDesc> = TDesc extends { readonly schema: CultCacheSchema<infer TValue> }
  ? TValue extends object
    ? TValue
    : never
  : TDesc extends CultDocumentDescriptor<infer TValue>
    ? TValue
    : never;

declare const boundValueBrand: unique symbol;
const formattedBindBrand: unique symbol = Symbol("FormattedBind");

export interface NumberFormatOptions {
  readonly precision?: number;
  readonly percent?: boolean;
  readonly unit?: string | null;
}

export interface FormattedBind {
  readonly [formattedBindBrand]: true;
  readonly bind: Bind;
  readonly pathText: string;
  readonly memberMeta?: CultCacheSchemaCatalogMember;
}

export interface BoundValue<out TVal = unknown> {
  readonly [boundValueBrand]?: TVal;
  readonly bind: Bind;
  readonly pathText: string;
  readonly memberMeta?: CultCacheSchemaCatalogMember;
  format(this: BoundValue<number | bigint | null | undefined>, opts?: NumberFormatOptions): FormattedBind;
  formatDuration(this: BoundValue<number | bigint | null | undefined>): FormattedBind;
  formatTimestamp(this: BoundValue<number | bigint | string | null | undefined>): FormattedBind;
  formatAffix(this: BoundValue<string | null | undefined>, prefix: string, suffix?: string): FormattedBind;
}

export type UiText = string | BoundValue<string | null | undefined> | FormattedBind;
export type UiBool = boolean | BoundValue<boolean | null | undefined>;
export type UiNumber = number | BoundValue<number | bigint | null | undefined>;
export type UiSeries = BoundValue<readonly (number | bigint)[] | null | undefined>;

export interface StateOptions {
  readonly provider?: string | null;
  readonly nestedCodecs?: Readonly<Record<string, SlotsCodec<any>>>;
}

export interface CollectionOptions {
  readonly itemCodec?: SlotsCodec<any>;
  readonly nestedCodecs?: Readonly<Record<string, SlotsCodec<any>>>;
}

export interface RecordsOptions {
  readonly provider?: string | null;
  readonly nestedCodecs?: Readonly<Record<string, SlotsCodec<any>>>;
}

export interface CollectionRef<TItem = unknown> {
  readonly source: CollectionSource;
  readonly isTopLevelRecord: boolean;
  readonly members?: readonly CultCacheSchemaCatalogMember[];
  readonly itemCodec?: SlotsCodec<any>;
  readonly itemTypeName?: string;
  readonly nestedCodecs?: Readonly<Record<string, SlotsCodec<any>>>;
  readonly labelHint: string;
  readonly __itemType?: TItem;
}

export interface StateHandle<T extends object> {
  readonly schemaId: string;
  readonly key: string;
  readonly provider: string | null;
  readonly ref: StateRef;
  readonly members: readonly CultCacheSchemaCatalogMember[];
  readonly codec?: SlotsCodec<T>;
  readonly nestedCodecs?: Readonly<Record<string, SlotsCodec<any>>>;
  bind<P extends FieldPath<T> & string>(path: P): BoundValue<PathValue<T, P>>;
  collection<P extends FieldPath<T> & string>(
    path: P,
    opts?: CollectionOptions,
  ): NonNullable<PathValue<T, P>> extends readonly (infer TItem)[] ? CollectionRef<TItem> : never;
}

export interface ItemStateHandle<T> {
  readonly isTopLevelRecord: boolean;
  readonly members?: readonly CultCacheSchemaCatalogMember[];
  readonly codec?: SlotsCodec<any>;
  readonly itemTypeName?: string;
  readonly nestedCodecs?: Readonly<Record<string, SlotsCodec<any>>>;
  bind<P extends FieldPath<T> & string>(path: P): BoundValue<PathValue<T, P>>;
  collection<P extends FieldPath<T> & string>(
    path: P,
    opts?: CollectionOptions,
  ): NonNullable<PathValue<T, P>> extends readonly (infer TItem)[] ? CollectionRef<TItem> : never;
}

export function isBoundValue(value: unknown): value is BoundValue<unknown> {
  return typeof value === "object" && value !== null && "bind" in value && !isFormattedBind(value);
}

export function isFormattedBind(value: unknown): value is FormattedBind {
  return (
    typeof value === "object" &&
    value !== null &&
    "bind" in value &&
    (value as { readonly [formattedBindBrand]?: boolean })[formattedBindBrand] === true
  );
}

export function toPascalCase(name: string): string {
  return name
    .split(/[^A-Za-z0-9]/u)
    .filter((part) => part.length > 0)
    .map((part) => part[0].toUpperCase() + part.slice(1))
    .join("");
}

export function unwrapNullableTypeName(typeName: string): string {
  const match = /^System\.Nullable<(.+)>$/u.exec(typeName);
  return match ? match[1] : typeName;
}

export function unwrapListElementTypeName(typeName: string): string | undefined {
  const generic =
    /^System\.Collections\.(?:Generic\.(?:List|IReadOnlyList|IEnumerable)|Immutable\.ImmutableArray)<(.+)>$/u.exec(
      typeName,
    );
  if (generic) return generic[1];
  if (typeName === "System.Byte[]") return undefined;
  const array = /^(.+)\[\]$/u.exec(typeName);
  return array ? array[1] : undefined;
}

export function resolveCatalogMembers(desc: CultDocumentDescriptor<any>): readonly CultCacheSchemaCatalogMember[] {
  const members = desc.members ?? desc.codec?.members;
  if (!members || members.length === 0) {
    throw new Error("State schema descriptor has no catalog members");
  }
  return members;
}

export function resolveSchemaIdentity(desc: CultDocumentDescriptor<any>): {
  schemaId: string;
  schemaName: string;
  schemaVersion: string;
  members: readonly CultCacheSchemaCatalogMember[];
} {
  const members = resolveCatalogMembers(desc);
  const entryType = desc.type ?? desc.schemaName ?? desc.schemaId;
  if (typeof entryType !== "string" || entryType.trim().length === 0) {
    throw new Error("State schema descriptor must declare a non-empty type/schemaName");
  }
  const schemaName = desc.schemaName ?? entryType;
  const schemaId = desc.schemaId ?? schemaName;
  if (desc.type !== undefined && desc.type !== schemaName) {
    throw new Error(`State schema contract requires type === schemaName (${desc.type} !== ${schemaName})`);
  }
  if (schemaId !== schemaName) {
    throw new Error(`State schema contract requires schemaId === schemaName (${schemaId} !== ${schemaName})`);
  }
  return {
    schemaId,
    schemaName,
    schemaVersion: desc.schemaVersion ?? `${schemaName}.v1`,
    members,
  };
}

function findCatalogMember(
  members: readonly CultCacheSchemaCatalogMember[],
  step: string,
  codec?: SlotsCodec<any>,
): CultCacheSchemaCatalogMember | undefined {
  const exact = members.find((m) => m.memberName === step);
  if (exact) return exact;
  const pascal = toPascalCase(step);
  const byPascal = members.find((m) => m.memberName === pascal);
  if (byPascal) return byPascal;
  if (codec) {
    const idx = codec.names.indexOf(step);
    if (idx >= 0) {
      const targetPascal = toPascalCase(codec.names[idx]);
      return members.find((m) => m.memberName === targetPascal);
    }
  }
  return undefined;
}

export function findNestedSlotsCodec(
  typeName: string | undefined,
  memberName: string | undefined,
  nestedCodecs?: Readonly<Record<string, SlotsCodec<any>>>,
): SlotsCodec<any> | undefined {
  if (!nestedCodecs) return undefined;
  if (typeName !== undefined) {
    if (nestedCodecs[typeName]) return nestedCodecs[typeName];
    const unwrapped = unwrapNullableTypeName(typeName);
    if (nestedCodecs[unwrapped]) return nestedCodecs[unwrapped];
    const sep = Math.max(unwrapped.lastIndexOf("."), unwrapped.lastIndexOf("+"));
    if (sep >= 0) {
      const simple = unwrapped.slice(sep + 1);
      if (nestedCodecs[simple]) return nestedCodecs[simple];
    }
  }
  if (memberName !== undefined && nestedCodecs[memberName]) {
    return nestedCodecs[memberName];
  }
  return undefined;
}

interface ResolvePathOptions {
  readonly topLevel: boolean;
  readonly members?: readonly CultCacheSchemaCatalogMember[];
  readonly rootCodec?: SlotsCodec<any>;
  readonly rootItemTypeName?: string;
  readonly nestedCodecs?: Readonly<Record<string, SlotsCodec<any>>>;
  readonly prefixSteps?: readonly MemberStep[];
}

export interface ResolvedMemberPath {
  readonly memberPath: MemberPath;
  readonly memberMeta?: CultCacheSchemaCatalogMember;
}

export function resolveMemberPath(path: string, opts: ResolvePathOptions): ResolvedMemberPath {
  if (typeof path !== "string" || path.length === 0) {
    throw new Error("Binding path must be non-empty");
  }
  const segments = path.split(".");
  if (segments.some((s) => s.length === 0)) {
    throw new Error(`Invalid binding path '${path}'`);
  }

  const steps: MemberStep[] = [...(opts.prefixSteps ?? [])];
  let atRecordRoot = opts.topLevel && steps.length === 0;
  let currentTypeName: string | undefined = opts.rootItemTypeName;
  let currentCodec: SlotsCodec<any> | undefined = opts.rootCodec;
  let lastMember: CultCacheSchemaCatalogMember | undefined;

  for (let i = 0; i < segments.length; i++) {
    const seg = segments[i];
    const isNumeric = /^(0|[1-9][0-9]*)$/u.test(seg);

    if (atRecordRoot) {
      if (isNumeric) {
        throw new Error(`Top-level record binding '${path}' cannot start with a numeric index`);
      }
      if (!opts.members || opts.members.length === 0) {
        throw new Error(`Catalog members are required to resolve top-level path '${path}'`);
      }
      const member = findCatalogMember(opts.members, seg, currentCodec);
      if (!member) {
        throw new Error(`Catalog member '${seg}' not found for path '${path}'`);
      }
      steps.push(Object.freeze({ kind: "Name", name: member.memberName }));
      atRecordRoot = false;
      currentTypeName = member.typeName;
      lastMember = member;
      currentCodec = findNestedSlotsCodec(currentTypeName, member.memberName, opts.nestedCodecs);
    } else if (isNumeric) {
      const index = count.encode(Number(seg));
      steps.push(Object.freeze({ kind: "Index", index }));
      const elementType = currentTypeName ? unwrapListElementTypeName(currentTypeName) : undefined;
      if (elementType !== undefined) {
        currentTypeName = elementType;
        currentCodec = findNestedSlotsCodec(currentTypeName, undefined, opts.nestedCodecs);
        lastMember = undefined;
      } else if (currentCodec) {
        const slotMember = currentCodec.members.find((m) => m.slot === index);
        if (slotMember) {
          currentTypeName = slotMember.typeName;
          lastMember = slotMember;
          currentCodec = findNestedSlotsCodec(currentTypeName, slotMember.memberName, opts.nestedCodecs);
        } else {
          currentTypeName = undefined;
          currentCodec = undefined;
          lastMember = undefined;
        }
      } else {
        currentTypeName = undefined;
        currentCodec = undefined;
        lastMember = undefined;
      }
    } else {
      const codec =
        currentCodec ?? findNestedSlotsCodec(currentTypeName, lastMember?.memberName, opts.nestedCodecs);
      if (!codec) {
        throw new Error(
          `Named nested step '${seg}' in path '${path}' requires nested SlotsCodec metadata (nested records use MemberStep::Index)`,
        );
      }
      const nestedMember = findCatalogMember(codec.members, seg, codec);
      if (!nestedMember) {
        throw new Error(`Nested catalog member '${seg}' not found in '${codec.typeName ?? "SlotsCodec"}'`);
      }
      steps.push(Object.freeze({ kind: "Index", index: count.encode(nestedMember.slot) }));
      currentTypeName = nestedMember.typeName;
      lastMember = nestedMember;
      currentCodec = findNestedSlotsCodec(currentTypeName, nestedMember.memberName, opts.nestedCodecs);
    }
  }

  return {
    memberPath: Object.freeze({ steps: Object.freeze(steps) }),
    memberMeta: lastMember,
  };
}

function makeFormattedBind(
  bind: Bind,
  format: Format,
  pathText: string,
  memberMeta?: CultCacheSchemaCatalogMember,
): FormattedBind {
  const formatted: Bind = Object.freeze({
    source: bind.source,
    member: bind.member,
    format: Object.freeze(format),
  });
  return Object.freeze({
    [formattedBindBrand]: true as const,
    bind: formatted,
    pathText,
    memberMeta,
  });
}

export function createBoundValue<TVal>(
  source: StateSource,
  memberPath: MemberPath,
  pathText: string,
  memberMeta?: CultCacheSchemaCatalogMember,
): BoundValue<TVal> {
  const bind: Bind = Object.freeze({
    source,
    member: memberPath,
    format: null,
  });

  const handle: BoundValue<TVal> = {
    bind,
    pathText,
    memberMeta,
    format(opts?: NumberFormatOptions): FormattedBind {
      const precision = count.encode(opts?.precision ?? 0);
      const numberFormat: NumberFormat = Object.freeze({
        precision,
        percent: opts?.percent ?? false,
        unit: opts?.unit ?? null,
      });
      return makeFormattedBind(bind, { kind: "Number", ...numberFormat }, pathText, memberMeta);
    },
    formatDuration(): FormattedBind {
      return makeFormattedBind(bind, { kind: "Duration" }, pathText, memberMeta);
    },
    formatTimestamp(): FormattedBind {
      return makeFormattedBind(bind, { kind: "Timestamp" }, pathText, memberMeta);
    },
    formatAffix(prefix: string, suffix = ""): FormattedBind {
      if (typeof prefix !== "string" || typeof suffix !== "string") {
        throw new Error("Affix prefix and suffix must be strings");
      }
      const affix: AffixFormat = Object.freeze({ prefix, suffix });
      return makeFormattedBind(bind, { kind: "Affix", ...affix }, pathText, memberMeta);
    },
  };

  return Object.freeze(handle);
}

export function createStateHandle<T extends object>(
  desc: CultDocumentDescriptor<T>,
  key: string,
  opts?: StateOptions,
): StateHandle<T> {
  if (typeof key !== "string" || key.length === 0) {
    throw new Error("State key must be non-empty");
  }
  const { schemaId, members } = resolveSchemaIdentity(desc);
  const provider = opts?.provider ?? null;
  if (provider !== null && provider.length === 0) {
    throw new Error("State provider override must be null or non-empty");
  }
  const nestedCodecs = {
    ...(desc.nestedCodecs ?? {}),
    ...(opts?.nestedCodecs ?? {}),
  };
  const hasNested = Object.keys(nestedCodecs).length > 0 ? nestedCodecs : undefined;
  const ref: StateRef = Object.freeze({ provider, schema: schemaId, key });
  const source: StateSource = Object.freeze({ kind: "Record", ...ref });

  return Object.freeze({
    schemaId,
    key,
    provider,
    ref,
    members,
    codec: desc.codec,
    nestedCodecs: hasNested,
    bind<P extends FieldPath<T> & string>(path: P): BoundValue<PathValue<T, P>> {
      const resolved = resolveMemberPath(path, {
        topLevel: true,
        members,
        rootCodec: desc.codec,
        nestedCodecs: hasNested,
      });
      return createBoundValue<PathValue<T, P>>(source, resolved.memberPath, path, resolved.memberMeta);
    },
    collection<P extends FieldPath<T> & string>(path: P, colOpts?: CollectionOptions) {
      const resolved = resolveMemberPath(path, {
        topLevel: true,
        members,
        rootCodec: desc.codec,
        nestedCodecs: hasNested,
      });
      const mergedNested = {
        ...(hasNested ?? {}),
        ...(colOpts?.nestedCodecs ?? {}),
      };
      const elemTypeName = resolved.memberMeta
        ? unwrapListElementTypeName(unwrapNullableTypeName(resolved.memberMeta.typeName))
        : undefined;
      const itemCodec =
        colOpts?.itemCodec ??
        findNestedSlotsCodec(elemTypeName, resolved.memberMeta?.memberName, mergedNested);
      const colSource: CollectionSource = Object.freeze({
        kind: "Member",
        source,
        member: resolved.memberPath,
        format: null,
      });
      return Object.freeze({
        source: colSource,
        isTopLevelRecord: false,
        itemCodec,
        itemTypeName: elemTypeName,
        nestedCodecs: Object.keys(mergedNested).length > 0 ? mergedNested : undefined,
        labelHint: path,
      }) as unknown as NonNullable<PathValue<T, P>> extends readonly (infer TItem)[] ? CollectionRef<TItem> : never;
    },
  });
}

export function createRecordsCollection<T extends object>(
  desc: CultDocumentDescriptor<T>,
  keyPrefix = "",
  opts?: RecordsOptions,
): CollectionRef<T> {
  const { schemaId, members } = resolveSchemaIdentity(desc);
  const provider = opts?.provider ?? null;
  if (provider !== null && provider.length === 0) {
    throw new Error("Records provider override must be null or non-empty");
  }
  const nestedCodecs = {
    ...(desc.nestedCodecs ?? {}),
    ...(opts?.nestedCodecs ?? {}),
  };
  const hasNested = Object.keys(nestedCodecs).length > 0 ? nestedCodecs : undefined;
  const colSource: CollectionSource = Object.freeze({
    kind: "Records",
    provider,
    schema: schemaId,
    keyPrefix,
  });
  return Object.freeze({
    source: colSource,
    isTopLevelRecord: true,
    members,
    itemCodec: desc.codec,
    nestedCodecs: hasNested,
    labelHint: keyPrefix.length > 0 ? keyPrefix.replace(/\.+$/u, "") : schemaId,
  });
}

export function createItemStateHandle<T>(collection: CollectionRef<T>): ItemStateHandle<T> {
  const source: StateSource = Object.freeze({ kind: "Item" });
  return Object.freeze({
    isTopLevelRecord: collection.isTopLevelRecord,
    members: collection.members,
    codec: collection.itemCodec,
    itemTypeName: collection.itemTypeName,
    nestedCodecs: collection.nestedCodecs,
    bind<P extends FieldPath<T> & string>(path: P): BoundValue<PathValue<T, P>> {
      const resolved = resolveMemberPath(path, {
        topLevel: collection.isTopLevelRecord,
        members: collection.members,
        rootCodec: collection.itemCodec,
        rootItemTypeName: collection.itemTypeName,
        nestedCodecs: collection.nestedCodecs,
      });
      return createBoundValue<PathValue<T, P>>(source, resolved.memberPath, path, resolved.memberMeta);
    },
    collection<P extends FieldPath<T> & string>(path: P, colOpts?: CollectionOptions) {
      const resolved = resolveMemberPath(path, {
        topLevel: collection.isTopLevelRecord,
        members: collection.members,
        rootCodec: collection.itemCodec,
        rootItemTypeName: collection.itemTypeName,
        nestedCodecs: collection.nestedCodecs,
      });
      const mergedNested = {
        ...(collection.nestedCodecs ?? {}),
        ...(colOpts?.nestedCodecs ?? {}),
      };
      const elemTypeName = resolved.memberMeta
        ? unwrapListElementTypeName(unwrapNullableTypeName(resolved.memberMeta.typeName))
        : undefined;
      const itemCodec =
        colOpts?.itemCodec ??
        findNestedSlotsCodec(elemTypeName, resolved.memberMeta?.memberName, mergedNested);
      const colSource: CollectionSource = Object.freeze({
        kind: "Member",
        source,
        member: resolved.memberPath,
        format: null,
      });
      return Object.freeze({
        source: colSource,
        isTopLevelRecord: false,
        itemCodec,
        itemTypeName: elemTypeName,
        nestedCodecs: Object.keys(mergedNested).length > 0 ? mergedNested : undefined,
        labelHint: path,
      }) as unknown as NonNullable<PathValue<T, P>> extends readonly (infer TItem)[] ? CollectionRef<TItem> : never;
    },
  });
}
