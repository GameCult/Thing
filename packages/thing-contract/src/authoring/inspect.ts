import type { CultCacheSchemaCatalogMember, SlotsCodec } from "@gamecult/cultcache-ts";

import { count } from "../domain.js";
import type { MemberPath, MemberStep, SelectOption, StateSource } from "../types.js";
import {
  createBoundValue,
  findNestedSlotsCodec,
  mergeNestedCodecs,
  toPascalCase,
  unwrapListElementTypeName,
  unwrapNullableTypeName,
  type BoundValue,
  type ItemStateHandle,
  type StateHandle,
  type UiText,
} from "./binding.js";
import type { FieldOptions } from "./builder.js";
import type { InputHandle, NodeHandle } from "./controls.js";
import { px, size2, TextToken, type LayoutStyle, type TextToken as TextTokenType } from "./tokens.js";

export interface InspectMemberSpec {
  readonly label?: string;
  readonly order?: number;
  readonly hidden?: boolean;
  readonly readOnly?: boolean;
  readonly min?: number;
  readonly max?: number;
  readonly step?: number;
  readonly precision?: number;
  readonly percent?: boolean;
  readonly unit?: string | null;
  readonly choices?: readonly SelectOption[];
  readonly placeholder?: string;
}

export type InspectSpec<T = any> = Partial<Record<keyof T & string, InspectMemberSpec>> & {
  readonly [memberOrPath: string]: InspectMemberSpec | undefined;
};

export interface InspectOptions {
  readonly id?: string;
  readonly readOnly?: boolean;
  readonly nestedCodecs?: Readonly<Record<string, SlotsCodec<any>>>;
  readonly maxDepth?: number;
  readonly style?: LayoutStyle;
}

export interface InspectBuilderHost {
  column(
    optsOrChildren: (LayoutStyle & { readonly id?: string; readonly idHint?: string }) | ((b: InspectBuilderHost) => void),
    childrenFn?: (b: InspectBuilderHost) => void,
  ): NodeHandle;
  row(
    optsOrChildren: (LayoutStyle & { readonly id?: string; readonly idHint?: string }) | ((b: InspectBuilderHost) => void),
    childrenFn?: (b: InspectBuilderHost) => void,
  ): NodeHandle;
  text(content: UiText, opts?: { readonly id?: string; readonly idHint?: string; readonly style?: TextTokenType }): NodeHandle;
  emitFieldFromBound(
    bound: BoundValue<any>,
    typeName: string,
    opts?: FieldOptions,
  ): InputHandle<any>;
}

const INTEGER_TYPES = new Set([
  "System.Byte",
  "System.SByte",
  "System.Int16",
  "System.UInt16",
  "System.Int32",
  "System.UInt32",
  "System.Int64",
  "System.UInt64",
]);

const NUMERIC_TYPES = new Set([
  ...INTEGER_TYPES,
  "System.Single",
  "System.Double",
  "System.Decimal",
]);

export function isIntegerTypeName(typeName: string): boolean {
  return INTEGER_TYPES.has(unwrapNullableTypeName(typeName));
}

export function isNumericTypeName(typeName: string): boolean {
  return NUMERIC_TYPES.has(unwrapNullableTypeName(typeName));
}

function isStateHandle(handle: StateHandle<any> | ItemStateHandle<any>): handle is StateHandle<any> {
  return "ref" in handle;
}

function lookupMemberSpec(
  spec: InspectSpec<any> | undefined,
  member: CultCacheSchemaCatalogMember,
  dotPath: string,
  codec?: SlotsCodec<any>,
): InspectMemberSpec | undefined {
  if (!spec) return undefined;
  if (spec[dotPath]) return spec[dotPath];
  const sep = dotPath.lastIndexOf(".");
  const isNested = sep >= 0;
  const prefix = isNested ? dotPath.slice(0, sep + 1) : "";
  if (codec) {
    const slotIdx = codec.members.findIndex((m) => m.slot === member.slot);
    if (slotIdx >= 0 && codec.names[slotIdx] && spec[`${prefix}${codec.names[slotIdx]}`]) {
      return spec[`${prefix}${codec.names[slotIdx]}`];
    }
  }
  if (!isNested) {
    if (spec[member.memberName]) return spec[member.memberName];
    const lowerFirst = member.memberName[0].toLowerCase() + member.memberName.slice(1);
    if (spec[lowerFirst]) return spec[lowerFirst];
    for (const [key, value] of Object.entries(spec)) {
      if (value && !key.includes(".") && toPascalCase(key) === member.memberName) {
        return value;
      }
    }
  } else {
    for (const [key, value] of Object.entries(spec)) {
      if (value && key.includes(".") && key.split(".").map(toPascalCase).join(".") === dotPath) {
        return value;
      }
    }
  }
  return undefined;
}

function emitPlaceholderRow(
  host: InspectBuilderHost,
  rowId: string,
  label: string,
  placeholderText: string,
): void {
  host.row({ idHint: `${rowId}.row`, gap: size2(px(8), px(0)), alignItems: "Center" }, (r) => {
    r.text(label, { idHint: `${rowId}.label`, style: TextToken.Text });
    r.text(placeholderText, { idHint: `${rowId}.value`, style: TextToken.Placeholder });
  });
}

function inspectMembers(
  host: InspectBuilderHost,
  source: StateSource,
  members: readonly CultCacheSchemaCatalogMember[],
  codec: SlotsCodec<any> | undefined,
  isTopLevelRecord: boolean,
  prefixSteps: readonly MemberStep[],
  prefixDotPath: string,
  prefixNodeId: string,
  spec: InspectSpec<any> | undefined,
  opts: InspectOptions | undefined,
  nestedCodecs: Readonly<Record<string, SlotsCodec<any>>> | undefined,
  visitedTypes: ReadonlySet<string>,
  depth: number,
  maxDepth: number,
): void {
  const ordered = members
    .map((member) => {
      const dotPath = prefixDotPath.length > 0 ? `${prefixDotPath}.${member.memberName}` : member.memberName;
      const memberSpec = lookupMemberSpec(spec, member, dotPath, codec);
      return {
        member,
        dotPath,
        memberSpec,
        order: memberSpec?.order ?? 0,
      };
    })
    .filter((entry) => entry.memberSpec?.hidden !== true)
    .sort((a, b) => (a.order !== b.order ? a.order - b.order : a.member.slot - b.member.slot));

  for (const entry of ordered) {
    const { member, dotPath, memberSpec } = entry;
    const label = memberSpec?.label ?? member.memberName;
    const step: MemberStep =
      isTopLevelRecord && prefixSteps.length === 0
        ? Object.freeze({ kind: "Name", name: member.memberName })
        : Object.freeze({ kind: "Index", index: count.encode(member.slot) });
    const nextSteps: readonly MemberStep[] = Object.freeze([...prefixSteps, step]);
    const memberPath: MemberPath = Object.freeze({ steps: nextSteps });
    const nodeId = `${prefixNodeId}.${member.memberName}`;
    const baseType = unwrapNullableTypeName(member.typeName);

    if (member.isReference) {
      emitPlaceholderRow(host, nodeId, label, "[ref]");
      continue;
    }

    if (member.isMany || unwrapListElementTypeName(baseType) !== undefined) {
      emitPlaceholderRow(host, nodeId, label, "[list]");
      continue;
    }

    if (baseType === "System.Byte[]") {
      emitPlaceholderRow(host, nodeId, label, "[bytes]");
      continue;
    }

    const nestedCodec = findNestedSlotsCodec(baseType, member.memberName, nestedCodecs);
    if (nestedCodec) {
      const typeKey = nestedCodec.typeName ?? baseType;
      if (visitedTypes.has(typeKey) || depth >= maxDepth) {
        emitPlaceholderRow(host, nodeId, label, "[cycle]");
        continue;
      }
      const nextVisited = new Set(visitedTypes);
      nextVisited.add(typeKey);
      host.column({ idHint: `${nodeId}.section`, gap: size2(px(0), px(4)) }, (sub) => {
        sub.text(label, { idHint: `${nodeId}.heading`, style: TextToken.Title });
        inspectMembers(
          sub,
          source,
          nestedCodec.members,
          nestedCodec,
          false,
          nextSteps,
          dotPath,
          nodeId,
          spec,
          opts,
          nestedCodecs,
          nextVisited,
          depth + 1,
          maxDepth,
        );
      });
      continue;
    }

    const isReadOnly = memberSpec?.readOnly ?? opts?.readOnly ?? false;

    if (baseType === "System.Boolean") {
      if (isReadOnly) {
        // Want::Text in thing-core rejects Bool binds; emit a safe literal TextNode placeholder.
        emitPlaceholderRow(host, nodeId, label, "[bool]");
      } else {
        const bound = createBoundValue<boolean>(source, memberPath, dotPath, member);
        host.emitFieldFromBound(bound, member.typeName, {
          idHint: nodeId,
          label,
        });
      }
      continue;
    }

    if (isNumericTypeName(baseType)) {
      const bound = createBoundValue<number>(source, memberPath, dotPath, member);
      if (isReadOnly) {
        const formatted = bound.format({
          precision: memberSpec?.precision ?? (isIntegerTypeName(baseType) ? 0 : 2),
          percent: memberSpec?.percent ?? false,
          unit: memberSpec?.unit ?? null,
        });
        host.row({ idHint: `${nodeId}.row`, gap: size2(px(8), px(0)), alignItems: "Center" }, (r) => {
          r.text(label, { idHint: `${nodeId}.label`, style: TextToken.Text });
          r.text(formatted, { idHint: `${nodeId}.value`, style: TextToken.Body });
        });
      } else {
        host.emitFieldFromBound(bound, member.typeName, {
          idHint: nodeId,
          label,
          min: memberSpec?.min,
          max: memberSpec?.max,
          step: memberSpec?.step,
          precision: memberSpec?.precision,
          percent: memberSpec?.percent,
          unit: memberSpec?.unit,
          placeholder: memberSpec?.placeholder,
        });
      }
      continue;
    }

    if (baseType === "System.String") {
      const bound = createBoundValue<string>(source, memberPath, dotPath, member);
      if (isReadOnly) {
        host.row({ idHint: `${nodeId}.row`, gap: size2(px(8), px(0)), alignItems: "Center" }, (r) => {
          r.text(label, { idHint: `${nodeId}.label`, style: TextToken.Text });
          r.text(bound, { idHint: `${nodeId}.value`, style: TextToken.Body });
        });
      } else {
        host.emitFieldFromBound(bound, member.typeName, {
          idHint: nodeId,
          label,
          choices: memberSpec?.choices,
          placeholder: memberSpec?.placeholder,
        });
      }
      continue;
    }

    emitPlaceholderRow(host, nodeId, label, "[unsupported]");
  }
}

export function buildInspect<T>(
  host: InspectBuilderHost,
  handle: StateHandle<T & object> | ItemStateHandle<T>,
  spec?: InspectSpec<T>,
  opts?: InspectOptions,
): NodeHandle {
  const members = handle.members ?? handle.codec?.members;
  if (!members || members.length === 0) {
    throw new Error("ui.inspect requires catalog members on the state handle");
  }
  const isTopLevelRecord = isStateHandle(handle) ? true : (handle as ItemStateHandle<T>).isTopLevelRecord;
  const source: StateSource = isStateHandle(handle)
    ? Object.freeze({ kind: "Record", ...handle.ref })
    : Object.freeze({ kind: "Item" });
  const nestedCodecs = mergeNestedCodecs(handle.nestedCodecs, opts?.nestedCodecs);
  const maxDepth = opts?.maxDepth ?? 4;
  const rootHint = isStateHandle(handle) ? `inspect.${handle.key}` : "inspect.item";
  const initialVisited = new Set<string>();
  if (handle.codec?.typeName) {
    initialVisited.add(handle.codec.typeName);
  }
  const containerHandle = host.column(
    {
      ...(opts?.style ?? {}),
      gap: opts?.style?.gap ?? size2(px(0), px(6)),
      id: opts?.id,
      idHint: rootHint,
    },
    (container) => {
      inspectMembers(
        container,
        source,
        members,
        handle.codec,
        isTopLevelRecord,
        [],
        "",
        opts?.id ?? rootHint,
        spec,
        opts,
        nestedCodecs,
        initialVisited,
        0,
        maxDepth,
      );
    },
  );
  return containerHandle;
}
