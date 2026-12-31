// One codec per type of crates/thing-contract, built from cultcache-ts's slots, union, nullable and lazy at the crate's
// slot and arm keys. Nothing here encodes or decodes by hand, declares a slot default, or checks an arm: the library's
// codecs refuse an unknown arm or a missing slot, domain.ts holds the five domains and the presence of a slot.
//
// Presence follows the Rust types: a slot is nullable exactly where the Rust member is an Option, and every other string,
// bytes, record, list and union slot refuses nil on decode and null or undefined on encode (`present`). The vector that
// proves it is crates/thing-contract/tests/goldens/nil-positions.tsv.
//
// Every slots and union codec is named GameCult.Thing.Contract.<C# name>, the reference's full type name, because a
// store's schema catalog carries the type name of each document slot and the reference compares them. The C# package
// owns the names (tests/thing-contract-parity/type-names.txt): where C# flattens a Rust type into its arms, there is one
// codec per arm.
//
// Definition order is dependency order. The one cycle is Node (through Box, Button, Overlay, Repeat and Slot), and it
// closes at slot level with `lazy`, never inside a union's arm table.
import {
  codecs,
  decodeDocumentPayload,
  defineDocumentType,
  documentPayloadBytes,
  documentPayloadFromBytes,
  encodeDocumentPayload,
} from "@gamecult/cultcache-ts";
import type { Codec } from "@gamecult/cultcache-ts";

import {
  channel,
  charKeyScalar,
  count,
  finiteFloat64,
  fontTag,
  functionKeyNumber,
  present,
  segment,
  text,
  version,
} from "./domain.js";
import type * as T from "./types.js";

const { string, boolean, float64, int64, bytes, nullable, lazy, unit, list: sequence } = codecs;

const named = (name: string): string => `GameCult.Thing.Contract.${name}`;

const blob = present(bytes);

// The C# member type of a list slot is ImmutableArray<T>, a whole-value holder; cultcache-ts names only List<T>
// (a stopgap, until thing2:follow_up:cultcache-ts-readonly-list-name lands). A list slot is required.
const readOnlyList = <TItem>(item: Codec<TItem>): Codec<TItem[]> => {
  const inner = sequence(item);
  const readOnly: Codec<TItem[]> = {
    get typeName() {
      return item.typeName === undefined ? undefined : `System.Collections.Immutable.ImmutableArray<${item.typeName}>`;
    },
    encode: (value) => inner.encode(value),
    decode: (raw) => inner.decode(raw),
  };
  return present(readOnly);
};

// source.rs
export const paramName = present(codecs.slots<T.ParamName>({ 0: ["name", text] }, named("ParamName")));
export const textSourceParam = present(codecs.slots<T.ParamName>({ 0: ["name", text] }, named("TextSourceParam")));
export const numberSourceParam = present(codecs.slots<T.ParamName>({ 0: ["name", text] }, named("NumberSourceParam")));
export const boolSourceParam = present(codecs.slots<T.ParamName>({ 0: ["name", text] }, named("BoolSourceParam")));
export const collectionSourceParam = present(codecs.slots<T.ParamName>({ 0: ["name", text] }, named("CollectionSourceParam")));
export const commandRefParam = present(codecs.slots<T.ParamName>({ 0: ["name", text] }, named("CommandRefParam")));
export const textLiteral = present(codecs.slots<T.TextLiteral>({ 0: ["value", text] }, named("TextLiteral")));
export const numberLiteral = present(codecs.slots<T.NumberLiteral>({ 0: ["value", float64] }, named("NumberLiteral")));
export const boolLiteral = present(codecs.slots<T.BoolLiteral>({ 0: ["value", boolean] }, named("BoolLiteral")));

export const memberName = present(codecs.slots<T.MemberName>({ 0: ["name", text] }, named("MemberName")));
export const memberIndex = present(codecs.slots<T.MemberIndex>({ 0: ["index", count] }, named("MemberIndex")));
export const memberStep = present(
  codecs.union<T.MemberStep>("MemberStep", { 0: ["Name", memberName], 1: ["Index", memberIndex] }, named("MemberStep")),
);
export const memberPath = present(codecs.slots<T.MemberPath>({ 0: ["steps", readOnlyList(memberStep)] }, named("MemberPath")));

export const numberFormat = present(codecs.slots<T.NumberFormat>(
  { 0: ["precision", count], 1: ["percent", boolean], 2: ["unit", nullable(string)] },
  named("NumberFormat"),
));
export const affixFormat = present(codecs.slots<T.AffixFormat>({ 0: ["prefix", text], 1: ["suffix", text] }, named("AffixFormat")));
const formatRaw = codecs.union<T.Format>(
    "Format",
    { 0: ["Number", numberFormat], 1: ["Duration", unit], 2: ["Timestamp", unit], 3: ["Affix", affixFormat] },
    named("Format"),
);
export const format = present(formatRaw);

export const stateRef = present(codecs.slots<T.StateRef>(
  { 0: ["provider", nullable(string)], 1: ["schema", text], 2: ["key", text] },
  named("StateRef"),
));
export const stateSource = present(
  codecs.union<T.StateSource>("StateSource", { 0: ["Record", stateRef], 1: ["Item", unit] }, named("StateSource")),
);
export const bind = present(codecs.slots<T.Bind>(
  { 0: ["source", stateSource], 1: ["member", memberPath], 2: ["format", nullable(formatRaw)] },
  named("Bind"),
));

const textSourceRaw = codecs.union<T.TextSource>(
    "TextSource",
    { 0: ["Literal", textLiteral], 1: ["Bound", bind], 2: ["Param", textSourceParam] },
    named("TextSource"),
);
export const textSource = present(textSourceRaw);
export const numberSource = present(
  codecs.union<T.NumberSource>(
    "NumberSource",
    { 0: ["Literal", numberLiteral], 1: ["Bound", bind], 2: ["Param", numberSourceParam] },
    named("NumberSource"),
  ),
);
const boolSourceRaw = codecs.union<T.BoolSource>(
  "BoolSource",
  { 0: ["Literal", boolLiteral], 1: ["Bound", bind], 2: ["Param", boolSourceParam] },
  named("BoolSource"),
);
export const boolSource = present(boolSourceRaw);

export const recordsSource = present(codecs.slots<T.RecordsSource>(
  { 0: ["provider", nullable(string)], 1: ["schema", text], 2: ["keyPrefix", text] },
  named("RecordsSource"),
));
export const collectionSource = present(
  codecs.union<T.CollectionSource>(
    "CollectionSource",
    { 0: ["Records", recordsSource], 1: ["Member", bind], 2: ["Param", collectionSourceParam] },
    named("CollectionSource"),
  ),
);

// style.rs
export const dimensionPx = present(codecs.slots<T.Scalar>({ 0: ["value", float64] }, named("DimensionPx")));
export const dimensionPercent = present(codecs.slots<T.Scalar>({ 0: ["value", float64] }, named("DimensionPercent")));
export const dimensionFr = present(codecs.slots<T.Scalar>({ 0: ["value", float64] }, named("DimensionFr")));
const dimensionRaw = codecs.union<T.Dimension>(
  "Dimension",
  { 0: ["Px", dimensionPx], 1: ["Percent", dimensionPercent], 2: ["Fr", dimensionFr], 3: ["Auto", unit], 4: ["Content", unit] },
  named("Dimension"),
);
export const dimension = present(dimensionRaw);
export const size2 = present(codecs.slots<T.Size2>({ 0: ["width", dimension], 1: ["height", dimension] }, named("Size2")));
export const edges = present(codecs.slots<T.Edges>(
  { 0: ["top", dimension], 1: ["right", dimension], 2: ["bottom", dimension], 3: ["left", dimension] },
  named("Edges"),
));
export const display = present(
  codecs.union<T.Display>("Display", { 0: ["Flex", unit], 1: ["Grid", unit], 2: ["Block", unit] }, named("Display")),
);
export const direction = present(
  codecs.union<T.Direction>(
    "Direction",
    { 0: ["Row", unit], 1: ["Column", unit], 2: ["RowReverse", unit], 3: ["ColumnReverse", unit] },
    named("Direction"),
  ),
);
export const wrap = present(
  codecs.union<T.Wrap>("Wrap", { 0: ["NoWrap", unit], 1: ["Wrap", unit], 2: ["WrapReverse", unit] }, named("Wrap")),
);
export const position = present(
  codecs.union<T.Position>("Position", { 0: ["Relative", unit], 1: ["Absolute", unit] }, named("Position")),
);
export const overflow = present(
  codecs.union<T.Overflow>("Overflow", { 0: ["Visible", unit], 1: ["Clip", unit], 2: ["Scroll", unit] }, named("Overflow")),
);
export const itemAlign = present(
  codecs.union<T.ItemAlign>(
    "ItemAlign",
    {
      0: ["Auto", unit],
      1: ["Start", unit],
      2: ["End", unit],
      3: ["Center", unit],
      4: ["Stretch", unit],
      5: ["Baseline", unit],
    },
    named("ItemAlign"),
  ),
);
export const contentAlign = present(
  codecs.union<T.ContentAlign>(
    "ContentAlign",
    {
      0: ["Auto", unit],
      1: ["Start", unit],
      2: ["End", unit],
      3: ["Center", unit],
      4: ["Stretch", unit],
      5: ["SpaceBetween", unit],
      6: ["SpaceAround", unit],
      7: ["SpaceEvenly", unit],
    },
    named("ContentAlign"),
  ),
);
export const gridAutoFlow = present(
  codecs.union<T.GridAutoFlow>(
    "GridAutoFlow",
    { 0: ["Row", unit], 1: ["Column", unit], 2: ["RowDense", unit], 3: ["ColumnDense", unit] },
    named("GridAutoFlow"),
  ),
);
export const boxStyle = present(codecs.slots<T.BoxStyle>(
  {
    0: ["display", display],
    1: ["direction", direction],
    2: ["wrap", wrap],
    3: ["gap", size2],
    4: ["padding", edges],
    5: ["margin", edges],
    6: ["size", size2],
    7: ["minSize", size2],
    8: ["maxSize", size2],
    9: ["position", position],
    10: ["inset", edges],
    11: ["overflow", overflow],
    12: ["alignItems", itemAlign],
    13: ["alignSelf", itemAlign],
    14: ["alignContent", contentAlign],
    15: ["justifyContent", contentAlign],
    16: ["grow", float64],
    17: ["shrink", float64],
    18: ["basis", dimension],
    19: ["gridColumns", readOnlyList(dimension)],
    20: ["gridRows", readOnlyList(dimension)],
    21: ["gridAutoFlow", gridAutoFlow],
    22: ["gridAutoRows", dimension],
    23: ["gridAutoFillMin", dimension],
    24: ["gridColumnSpan", count],
    25: ["gridRowSpan", count],
  },
  named("BoxStyle"),
));
export const themeToken = present(codecs.slots<T.ThemeToken>({ 0: ["name", text] }, named("ThemeToken")));
export const rgba = present(codecs.slots<T.Rgba>(
  { 0: ["r", channel], 1: ["g", channel], 2: ["b", channel], 3: ["a", channel] },
  named("Rgba"),
));
const colorRefRaw = codecs.union<T.ColorRef>("ColorRef", { 0: ["Token", themeToken], 1: ["Rgba", rgba] }, named("ColorRef"));
export const colorRef = present(colorRefRaw);
export const cornerRadii = present(codecs.slots<T.CornerRadii>(
  { 0: ["tl", float64], 1: ["tr", float64], 2: ["br", float64], 3: ["bl", float64] },
  named("CornerRadii"),
));
const dropShadowRaw = codecs.slots<T.DropShadow>(
  { 0: ["offsetX", float64], 1: ["offsetY", float64], 2: ["blurPx", float64], 3: ["color", colorRef] },
  named("DropShadow"),
);
export const dropShadow = present(dropShadowRaw);
export const strokeCap = present(
  codecs.union<T.StrokeCap>("StrokeCap", { 0: ["Butt", unit], 1: ["Square", unit], 2: ["Round", unit] }, named("StrokeCap")),
);
export const strokeJoin = present(
  codecs.union<T.StrokeJoin>("StrokeJoin", { 0: ["Miter", unit], 1: ["Round", unit], 2: ["Bevel", unit] }, named("StrokeJoin")),
);
const strokeStyleRaw = codecs.slots<T.StrokeStyle>(
  { 0: ["width", float64], 1: ["cap", strokeCap], 2: ["join", strokeJoin], 3: ["miterLimit", float64] },
  named("StrokeStyle"),
);
export const strokeStyle = present(strokeStyleRaw);
export const linearGradient = present(codecs.slots<T.LinearGradient>(
  { 0: ["startX", float64], 1: ["startY", float64], 2: ["endX", float64], 3: ["endY", float64] },
  named("LinearGradient"),
));
export const radialGradient = present(codecs.slots<T.RadialGradient>(
  { 0: ["cx", float64], 1: ["cy", float64], 2: ["radius", float64] },
  named("RadialGradient"),
));
export const gradientKind = present(
  codecs.union<T.GradientKind>(
    "GradientKind",
    { 0: ["Linear", linearGradient], 1: ["Radial", radialGradient] },
    named("GradientKind"),
  ),
);
export const gradientStop = present(codecs.slots<T.GradientStop>(
  { 0: ["offset", float64], 1: ["color", colorRef] },
  named("GradientStop"),
));
export const gradient = present(codecs.slots<T.Gradient>(
  { 0: ["gradientKind", gradientKind], 1: ["stops", readOnlyList(gradientStop)] },
  named("Gradient"),
));
export const solidFill = present(codecs.slots<T.SolidFill>({ 0: ["color", colorRef] }, named("SolidFill")));
const fillPaintRaw = codecs.union<T.FillPaint>(
  "FillPaint",
  { 0: ["Solid", solidFill], 1: ["Gradient", gradient] },
  named("FillPaint"),
);
export const fillPaint = present(fillPaintRaw);
const borderRaw = codecs.slots<T.Border>({ 0: ["fill", fillPaint], 1: ["width", float64] }, named("Border"));
export const border = present(borderRaw);
export const paint = present(codecs.slots<T.Paint>(
  {
    0: ["background", nullable(fillPaintRaw)],
    1: ["border", nullable(borderRaw)],
    2: ["radii", cornerRadii],
    3: ["shadow", nullable(dropShadowRaw)],
  },
  named("Paint"),
));
export const fontAxis = present(codecs.slots<T.FontAxis>({ 0: ["tag", fontTag], 1: ["value", float64] }, named("FontAxis")));
export const fontFeature = present(codecs.slots<T.FontFeature>(
  { 0: ["tag", fontTag], 1: ["value", count], 2: ["start", count], 3: ["end", nullable(count)] },
  named("FontFeature"),
));
export const role = present(
  codecs.union<T.Role>(
    "Role",
    {
      0: ["Group", unit],
      1: ["Region", unit],
      2: ["List", unit],
      3: ["ListItem", unit],
      4: ["Heading", unit],
      5: ["Dialog", unit],
      6: ["Toolbar", unit],
    },
    named("Role"),
  ),
);

// command.rs
export const commandDecl = present(codecs.slots<T.CommandDecl>(
  { 0: ["id", text], 1: ["payloadSchema", text], 2: ["captures", readOnlyList(string)], 3: ["confirm", nullable(string)] },
  named("CommandDecl"),
));
export const commandIdRef = present(codecs.slots<T.CommandIdRef>({ 0: ["id", text] }, named("CommandIdRef")));
const commandRefRaw = codecs.union<T.CommandRef>(
  "CommandRef",
  { 0: ["Id", commandIdRef], 1: ["Param", commandRefParam] },
  named("CommandRef"),
);
export const commandRef = present(commandRefRaw);
export const recordPayload = present(codecs.slots<T.RecordPayload>(
  { 0: ["schema", text], 1: ["bytes", blob] },
  named("RecordPayload"),
));
export const textValue = present(codecs.slots<T.TextValue>({ 0: ["value", text] }, named("TextValue")));
export const numberValue = present(codecs.slots<T.NumberValue>({ 0: ["value", float64] }, named("NumberValue")));
export const boolValue = present(codecs.slots<T.BoolValue>({ 0: ["value", boolean] }, named("BoolValue")));
export const choiceValue = present(codecs.slots<T.ChoiceValue>({ 0: ["value", text] }, named("ChoiceValue")));
export const inputValue = present(
  codecs.union<T.InputValue>(
    "InputValue",
    { 0: ["Text", textValue], 1: ["Number", numberValue], 2: ["Bool", boolValue], 3: ["Choice", choiceValue] },
    named("InputValue"),
  ),
);
export const capturedInput = present(codecs.slots<T.CapturedInput>(
  { 0: ["node", text], 1: ["value", inputValue] },
  named("CapturedInput"),
));
export const commandInvocation = codecs.slots<T.CommandInvocation>(
  {
    0: ["invocationId", text],
    1: ["surfaceKey", text],
    2: ["surfaceVersion", version],
    3: ["command", text],
    4: ["payload", recordPayload],
    5: ["captured", readOnlyList(capturedInput)],
    6: ["client", text],
    7: ["issuedAt", text],
    8: ["delegation", nullable(string)],
    9: ["source", text],
    10: ["items", readOnlyList(string)],
  },
  named("CommandInvocation"),
);

// result.rs
export const pendingOutcome = present(codecs.slots<T.PendingOutcome>({ 0: ["message", text] }, named("PendingOutcome")));
export const openSurfaceEffect = present(codecs.slots<T.OpenSurfaceEffect>({ 0: ["key", text] }, named("OpenSurfaceEffect")));
export const openExternalEffect = present(codecs.slots<T.OpenExternalEffect>(
  { 0: ["url", text], 1: ["resume", commandRef] },
  named("OpenExternalEffect"),
));
const effectRaw = codecs.union<T.Effect>(
    "Effect",
    { 0: ["OpenSurface", openSurfaceEffect], 1: ["OpenExternal", openExternalEffect] },
    named("Effect"),
);
export const effect = present(effectRaw);
export const completedOutcome = present(codecs.slots<T.CompletedOutcome>(
  { 0: ["sourceVersion", nullable(version)], 1: ["clearDrafts", boolean], 2: ["effect", nullable(effectRaw)] },
  named("CompletedOutcome"),
));
export const deniedOutcome = present(codecs.slots<T.DeniedOutcome>(
  { 0: ["reason", text], 1: ["node", nullable(string)] },
  named("DeniedOutcome"),
));
export const failedOutcome = present(codecs.slots<T.FailedOutcome>({ 0: ["reason", text] }, named("FailedOutcome")));
export const outcome = present(
  codecs.union<T.Outcome>(
    "Outcome",
    { 0: ["Pending", pendingOutcome], 1: ["Completed", completedOutcome], 2: ["Denied", deniedOutcome], 3: ["Failed", failedOutcome] },
    named("Outcome"),
  ),
);

// interaction.rs
export const keyModifiers = present(codecs.slots<T.KeyModifiers>(
  { 0: ["shift", boolean], 1: ["ctrl", boolean], 2: ["alt", boolean], 3: ["meta", boolean] },
  named("KeyModifiers"),
));
export const pointerPhase = present(
  codecs.union<T.PointerPhase>(
    "PointerPhase",
    { 0: ["Down", unit], 1: ["Move", unit], 2: ["Up", unit], 3: ["Cancel", unit] },
    named("PointerPhase"),
  ),
);
export const pointerButton = present(
  codecs.union<T.PointerButton>(
    "PointerButton",
    { 0: ["Primary", unit], 1: ["Secondary", unit], 2: ["Middle", unit] },
    named("PointerButton"),
  ),
);
export const hitMode = present(
  codecs.union<T.HitMode>(
    "HitMode",
    { 0: ["Auto", unit], 1: ["Ignore", unit], 2: ["DropTarget", unit] },
    named("HitMode"),
  ),
);
export const wheelUnit = present(
  codecs.union<T.WheelUnit>("WheelUnit", { 0: ["Units", unit], 1: ["Lines", unit] }, named("WheelUnit")),
);
const pointerHitTargetRaw = codecs.slots<T.PointerHitTarget>(
  {
    0: ["node", text],
    1: ["items", readOnlyList(string)],
    2: ["x", finiteFloat64],
    3: ["y", finiteFloat64],
    4: ["localX", finiteFloat64],
    5: ["localY", finiteFloat64],
    6: ["width", finiteFloat64],
    7: ["height", finiteFloat64],
  },
  named("PointerHitTarget"),
);
export const pointerHitTarget = present(pointerHitTargetRaw);
export const pointerEventPayload = present(codecs.slots<T.PointerEventPayload>(
  {
    0: ["phase", pointerPhase],
    1: ["button", pointerButton],
    2: ["x", finiteFloat64],
    3: ["y", finiteFloat64],
    4: ["localX", finiteFloat64],
    5: ["localY", finiteFloat64],
    6: ["width", finiteFloat64],
    7: ["height", finiteFloat64],
    8: ["modifiers", keyModifiers],
    9: ["surfaceX", finiteFloat64],
    10: ["surfaceY", finiteFloat64],
    11: ["overSurface", boolean],
    12: ["target", nullable(pointerHitTargetRaw)],
  },
  named("PointerEventPayload"),
));
export const wheelEventPayload = present(codecs.slots<T.WheelEventPayload>(
  {
    0: ["x", finiteFloat64],
    1: ["y", finiteFloat64],
    2: ["localX", finiteFloat64],
    3: ["localY", finiteFloat64],
    4: ["width", finiteFloat64],
    5: ["height", finiteFloat64],
    6: ["deltaX", finiteFloat64],
    7: ["deltaY", finiteFloat64],
    8: ["unit", wheelUnit],
    9: ["modifiers", keyModifiers],
  },
  named("WheelEventPayload"),
));
export const charKey = present(codecs.slots<T.CharKey>({ 0: ["ch", charKeyScalar] }, named("CharKey")));
export const functionKey = present(codecs.slots<T.FunctionKey>({ 0: ["number", functionKeyNumber] }, named("FunctionKey")));
export const shortcutKey = present(
  codecs.union<T.ShortcutKey>(
    "ShortcutKey",
    {
      0: ["Space", unit],
      1: ["Enter", unit],
      2: ["Escape", unit],
      3: ["Left", unit],
      4: ["Right", unit],
      5: ["Up", unit],
      6: ["Down", unit],
      7: ["Home", unit],
      8: ["End", unit],
      9: ["PageUp", unit],
      10: ["PageDown", unit],
      11: ["Backspace", unit],
      12: ["Delete", unit],
      13: ["Insert", unit],
      14: ["Tab", unit],
      15: ["F", functionKey],
      16: ["Char", charKey],
    },
    named("ShortcutKey"),
  ),
);
export const shortcutDecl = present(codecs.slots<T.ShortcutDecl>(
  { 0: ["key", shortcutKey], 1: ["modifiers", keyModifiers], 2: ["command", text], 3: ["allowRepeat", boolean] },
  named("ShortcutDecl"),
));

export const POINTER_EVENT_SCHEMA = "gamecult.thing.pointer_event.v1";
export const WHEEL_EVENT_SCHEMA = "gamecult.thing.wheel_event.v1";

const pointerEventRawDef = defineDocumentType({
  type: POINTER_EVENT_SCHEMA,
  schemaName: POINTER_EVENT_SCHEMA,
  schemaVersion: POINTER_EVENT_SCHEMA,
  schema: { parse: (input: unknown) => input as T.PointerEventPayload },
  codec: pointerEventPayload,
});

const wheelEventRawDef = defineDocumentType({
  type: WHEEL_EVENT_SCHEMA,
  schemaName: WHEEL_EVENT_SCHEMA,
  schemaVersion: WHEEL_EVENT_SCHEMA,
  schema: { parse: (input: unknown) => input as T.WheelEventPayload },
  codec: wheelEventPayload,
});

export function encodePointerEvent(payload: T.PointerEventPayload): T.RecordPayload {
  const bytes = documentPayloadBytes(encodeDocumentPayload(pointerEventRawDef, payload));
  return { schema: POINTER_EVENT_SCHEMA, bytes };
}

export function decodePointerEvent(payload: T.RecordPayload): T.PointerEventPayload {
  if (payload === null || typeof payload !== "object") {
    throw new Error("PointerEventPayload RecordPayload must be present");
  }
  if (payload.schema !== POINTER_EVENT_SCHEMA) {
    throw new Error(
      `PointerEventPayload schema mismatch: got ${JSON.stringify(payload.schema)}, expected ${JSON.stringify(POINTER_EVENT_SCHEMA)}`,
    );
  }
  if (!(payload.bytes instanceof Uint8Array) || payload.bytes.length === 0) {
    throw new Error("PointerEventPayload bytes must be a non-empty Uint8Array");
  }
  return decodeDocumentPayload(pointerEventRawDef, documentPayloadFromBytes(payload.bytes));
}

export function encodeWheelEvent(payload: T.WheelEventPayload): T.RecordPayload {
  const bytes = documentPayloadBytes(encodeDocumentPayload(wheelEventRawDef, payload));
  return { schema: WHEEL_EVENT_SCHEMA, bytes };
}

export function decodeWheelEvent(payload: T.RecordPayload): T.WheelEventPayload {
  if (payload === null || typeof payload !== "object") {
    throw new Error("WheelEventPayload RecordPayload must be present");
  }
  if (payload.schema !== WHEEL_EVENT_SCHEMA) {
    throw new Error(
      `WheelEventPayload schema mismatch: got ${JSON.stringify(payload.schema)}, expected ${JSON.stringify(WHEEL_EVENT_SCHEMA)}`,
    );
  }
  if (!(payload.bytes instanceof Uint8Array) || payload.bytes.length === 0) {
    throw new Error("WheelEventPayload bytes must be a non-empty Uint8Array");
  }
  return decodeDocumentPayload(wheelEventRawDef, documentPayloadFromBytes(payload.bytes));
}

// node.rs
export const nodeCommon = present(codecs.slots<T.NodeCommon>(
  { 0: ["id", text], 1: ["visible", boolSource], 2: ["a11yLabel", nullable(textSourceRaw)], 3: ["hitMode", hitMode] },
  named("NodeCommon"),
));

// Node closes its own cycle here and nowhere else.
export const node: Codec<T.Node> = lazy(() => nodeUnion);

export const boxNode = present(codecs.slots<T.BoxNode>(
  {
    0: ["common", nodeCommon],
    1: ["style", boxStyle],
    2: ["paint", paint],
    3: ["role", role],
    4: ["children", readOnlyList(node)],
    5: ["onPointer", nullable(commandRefRaw)],
    6: ["onWheel", nullable(commandRefRaw)],
  },
  named("BoxNode"),
));
export const textNode = present(codecs.slots<T.TextNode>(
  {
    0: ["common", nodeCommon],
    1: ["content", textSource],
    2: ["styleToken", text],
    3: ["wrap", boolean],
    4: ["maxLines", nullable(count)],
    5: ["selectable", boolean],
    6: ["axes", readOnlyList(fontAxis)],
    7: ["features", readOnlyList(fontFeature)],
    8: ["palette", nullable(count)],
  },
  named("TextNode"),
));
export const pathMoveTo = present(codecs.slots<T.PathMoveTo>({ 0: ["x", float64], 1: ["y", float64] }, named("PathMoveTo")));
export const pathLineTo = present(codecs.slots<T.PathLineTo>({ 0: ["x", float64], 1: ["y", float64] }, named("PathLineTo")));
export const pathQuadTo = present(codecs.slots<T.PathQuadTo>(
  { 0: ["cx", float64], 1: ["cy", float64], 2: ["x", float64], 3: ["y", float64] },
  named("PathQuadTo"),
));
export const pathCubicTo = present(codecs.slots<T.PathCubicTo>(
  { 0: ["c1x", float64], 1: ["c1y", float64], 2: ["c2x", float64], 3: ["c2y", float64], 4: ["x", float64], 5: ["y", float64] },
  named("PathCubicTo"),
));
export const pathLine = present(codecs.slots<T.PathLine>(
  { 0: ["x0", float64], 1: ["y0", float64], 2: ["w0", float64], 3: ["x1", float64], 4: ["y1", float64], 5: ["w1", float64], 6: ["cap", strokeCap] },
  named("PathLine"),
));
export const pathRect = present(codecs.slots<T.PathRect>(
  { 0: ["x", float64], 1: ["y", float64], 2: ["w", float64], 3: ["h", float64], 4: ["strokeWidth", nullable(float64)] },
  named("PathRect"),
));
export const pathCircle = present(codecs.slots<T.PathCircle>(
  { 0: ["cx", float64], 1: ["cy", float64], 2: ["r", float64], 3: ["strokeWidth", nullable(float64)] },
  named("PathCircle"),
));
export const pathRoundedRect = present(codecs.slots<T.PathRoundedRect>(
  { 0: ["x", float64], 1: ["y", float64], 2: ["w", float64], 3: ["h", float64], 4: ["radii", cornerRadii], 5: ["strokeWidth", nullable(float64)] },
  named("PathRoundedRect"),
));
export const pathArc = present(codecs.slots<T.PathArc>(
  { 0: ["cx", float64], 1: ["cy", float64], 2: ["radius", float64], 3: ["startRad", float64], 4: ["endRad", float64], 5: ["strokeWidth", float64] },
  named("PathArc"),
));
export const pathOp = present(
  codecs.union<T.PathOp>(
    "PathOp",
    {
      0: ["MoveTo", pathMoveTo],
      1: ["LineTo", pathLineTo],
      2: ["QuadTo", pathQuadTo],
      3: ["CubicTo", pathCubicTo],
      4: ["Close", unit],
      5: ["Line", pathLine],
      6: ["Rect", pathRect],
      7: ["Circle", pathCircle],
      8: ["RoundedRect", pathRoundedRect],
      9: ["Arc", pathArc],
    },
    named("PathOp"),
  ),
);
export const pathNode = present(codecs.slots<T.PathNode>(
  {
    0: ["common", nodeCommon],
    1: ["width", float64],
    2: ["height", float64],
    3: ["ops", readOnlyList(pathOp)],
    4: ["cacheKey", nullable(int64)],
    5: ["fill", nullable(fillPaintRaw)],
    6: ["stroke", nullable(strokeStyleRaw)],
    7: ["shadow", nullable(dropShadowRaw)],
    8: ["onPointer", nullable(commandRefRaw)],
    9: ["onWheel", nullable(commandRefRaw)],
  },
  named("PathNode"),
));
export const imageFit = present(
  codecs.union<T.ImageFit>(
    "ImageFit",
    { 0: ["Contain", unit], 1: ["Cover", unit], 2: ["Fill", unit], 3: ["Unscaled", unit] },
    named("ImageFit"),
  ),
);
export const imageNode = present(codecs.slots<T.ImageNode>(
  { 0: ["common", nodeCommon], 1: ["catalog", text], 2: ["asset", text], 3: ["fit", imageFit], 4: ["alt", textSource] },
  named("ImageNode"),
));
export const buttonNode = present(codecs.slots<T.ButtonNode>(
  {
    0: ["common", nodeCommon],
    1: ["content", readOnlyList(node)],
    2: ["onActivate", commandRef],
    3: ["enabled", boolSource],
    4: ["active", nullable(boolSourceRaw)],
  },
  named("ButtonNode"),
));
export const toggleNode = present(codecs.slots<T.ToggleNode>(
  { 0: ["common", nodeCommon], 1: ["checked", boolSource], 2: ["onChange", commandRef] },
  named("ToggleNode"),
));
export const sliderNode = present(codecs.slots<T.SliderNode>(
  {
    0: ["common", nodeCommon],
    1: ["min", float64],
    2: ["max", float64],
    3: ["step", float64],
    4: ["value", numberSource],
    5: ["commit", commandRef],
  },
  named("SliderNode"),
));
export const inputKind = present(
  codecs.union<T.InputKind>("InputKind", { 0: ["Text", unit], 1: ["Number", unit] }, named("InputKind")),
);
export const textInputNode = present(codecs.slots<T.TextInputNode>(
  {
    0: ["common", nodeCommon],
    1: ["multiline", boolean],
    2: ["inputKind", inputKind],
    3: ["placeholder", textSource],
    4: ["initial", textSource],
    5: ["submit", commandRef],
  },
  named("TextInputNode"),
));
export const selectOption = present(codecs.slots<T.SelectOption>({ 0: ["value", text], 1: ["label", text] }, named("SelectOption")));
export const literalOptions = present(codecs.slots<T.LiteralOptions>({ 0: ["options", readOnlyList(selectOption)] }, named("LiteralOptions")));
export const boundOptions = present(codecs.slots<T.BoundOptions>(
  { 0: ["collection", collectionSource], 1: ["valueMember", memberPath], 2: ["labelMember", memberPath] },
  named("BoundOptions"),
));
export const optionList = present(
  codecs.union<T.OptionList>("OptionList", { 0: ["Literal", literalOptions], 1: ["Bound", boundOptions] }, named("OptionList")),
);
export const selectNode = present(codecs.slots<T.SelectNode>(
  { 0: ["common", nodeCommon], 1: ["options", optionList], 2: ["value", bind], 3: ["onChange", commandRef] },
  named("SelectNode"),
));
export const repeatNode = present(codecs.slots<T.RepeatNode>(
  { 0: ["common", nodeCommon], 1: ["collection", collectionSource], 2: ["keyMember", memberPath], 3: ["template", node] },
  named("RepeatNode"),
));
export const anchorNode = present(codecs.slots<T.AnchorNode>({ 0: ["node", text] }, named("AnchorNode")));
export const anchor = present(
  codecs.union<T.Anchor>("Anchor", { 0: ["Viewport", unit], 1: ["Node", anchorNode] }, named("Anchor")),
);
export const overlayNode = present(codecs.slots<T.OverlayNode>(
  {
    0: ["common", nodeCommon],
    1: ["anchor", anchor],
    2: ["modal", boolean],
    3: ["dismiss", commandRef],
    4: ["children", readOnlyList(node)],
  },
  named("OverlayNode"),
));
export const plotMark = present(
  codecs.union<T.PlotMark>("PlotMark", { 0: ["Line", unit], 1: ["Bar", unit], 2: ["Area", unit] }, named("PlotMark")),
);
export const plotNode = present(codecs.slots<T.PlotNode>(
  {
    0: ["common", nodeCommon],
    1: ["series", bind],
    2: ["mark", plotMark],
    3: ["xMin", nullable(float64)],
    4: ["xMax", nullable(float64)],
    5: ["yMin", nullable(float64)],
    6: ["yMax", nullable(float64)],
    7: ["width", nullable(dimensionRaw)],
    8: ["height", nullable(dimensionRaw)],
    9: ["onPointer", nullable(commandRefRaw)],
    10: ["onWheel", nullable(commandRefRaw)],
  },
  named("PlotNode"),
));
export const embedNode = present(codecs.slots<T.EmbedNode>(
  {
    0: ["common", nodeCommon],
    1: ["slotKind", text],
    2: ["slotId", text],
    3: ["width", float64],
    4: ["height", float64],
  },
  named("EmbedNode"),
));
export const compositionRef = present(codecs.slots<T.CompositionRef>(
  { 0: ["publisher", text], 1: ["name", segment], 2: ["version", version] },
  named("CompositionRef"),
));
export const textArg = present(codecs.slots<T.TextArg>({ 0: ["value", text] }, named("TextArg")));
export const numberArg = present(codecs.slots<T.NumberArg>({ 0: ["value", float64] }, named("NumberArg")));
export const boolArg = present(codecs.slots<T.BoolArg>({ 0: ["value", boolean] }, named("BoolArg")));
export const collectionArg = present(codecs.slots<T.CollectionArg>({ 0: ["source", collectionSource] }, named("CollectionArg")));
export const commandArg = present(codecs.slots<T.CommandArg>({ 0: ["command", commandRef] }, named("CommandArg")));
export const slotArg = present(codecs.slots<T.SlotArg>({ 0: ["nodes", readOnlyList(node)] }, named("SlotArg")));
export const argValue = present(
  codecs.union<T.ArgValue>(
    "ArgValue",
    {
      0: ["Text", textArg],
      1: ["Number", numberArg],
      2: ["Bool", boolArg],
      3: ["Bind", bind],
      4: ["Collection", collectionArg],
      5: ["Command", commandArg],
      6: ["Slot", slotArg],
    },
    named("ArgValue"),
  ),
);
export const arg = present(codecs.slots<T.Arg>({ 0: ["name", text], 1: ["value", argValue] }, named("Arg")));
export const useNode = present(codecs.slots<T.UseNode>(
  { 0: ["common", nodeCommon], 1: ["composition", compositionRef], 2: ["args", readOnlyList(arg)] },
  named("UseNode"),
));

export const slotNode = present(codecs.slots<T.SlotNode>({ 0: ["param", paramName] }, named("SlotNode")));

const nodeUnion = present(
  codecs.union<T.Node>(
    "Node",
    {
      0: ["Box", boxNode],
      1: ["Text", textNode],
      2: ["Image", imageNode],
      3: ["Button", buttonNode],
      4: ["Toggle", toggleNode],
      5: ["Slider", sliderNode],
      6: ["TextInput", textInputNode],
      7: ["Select", selectNode],
      8: ["Repeat", repeatNode],
      9: ["Overlay", overlayNode],
      10: ["Plot", plotNode],
      11: ["Embed", embedNode],
      12: ["Use", useNode],
      13: ["Slot", slotNode],
      14: ["Path", pathNode],
    },
    named("Node"),
  ),
);

export const paramKind = present(
  codecs.union<T.ParamKind>(
    "ParamKind",
    {
      0: ["Text", unit],
      1: ["Number", unit],
      2: ["Bool", unit],
      3: ["Bind", unit],
      4: ["Collection", unit],
      5: ["Command", unit],
      6: ["Slot", unit],
    },
    named("ParamKind"),
  ),
);
export const paramDecl = present(codecs.slots<T.ParamDecl>({ 0: ["name", text], 1: ["kind", paramKind] }, named("ParamDecl")));

// The documents' slot records. CommandResult's is in result.ts: it is the one that mints an instance.
export const surfaceDocument = codecs.slots<T.SurfaceDocument>(
  {
    0: ["providerId", text],
    1: ["label", segment],
    2: ["version", version],
    3: ["title", text],
    4: ["root", node],
    5: ["commands", readOnlyList(commandDecl)],
    6: ["shortcuts", readOnlyList(shortcutDecl)],
  },
  named("SurfaceDocument"),
);
export const compositionDocument = codecs.slots<T.CompositionDocument>(
  {
    0: ["publisher", text],
    1: ["name", segment],
    2: ["version", version],
    3: ["params", readOnlyList(paramDecl)],
    4: ["body", node],
  },
  named("CompositionDocument"),
);
export const assetEntry = present(codecs.slots<T.AssetEntry>(
  { 0: ["id", text], 1: ["mediaType", text], 2: ["uri", text], 3: ["width", count], 4: ["height", count] },
  named("AssetEntry"),
));
export const assetCatalog = codecs.slots<T.AssetCatalog>(
  { 0: ["providerId", text], 1: ["catalogId", segment], 2: ["version", version], 3: ["assets", readOnlyList(assetEntry)] },
  named("AssetCatalog"),
);
