import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";

import {
  codecs,
  decodeDocumentPayload,
  documentPayloadBytes,
  documentPayloadFromBytes,
  encodeDocumentPayload,
} from "@gamecult/cultcache-ts";

import {
  ASSET_CATALOG_DOCUMENT_TYPE,
  ASSET_CATALOG_SCHEMA_NAME,
  ASSET_CATALOG_SCHEMA_VERSION,
  COMMAND_INVOCATION_DOCUMENT_TYPE,
  COMMAND_INVOCATION_SCHEMA_NAME,
  COMMAND_INVOCATION_SCHEMA_VERSION,
  CommandResult,
  COMPOSITION_DOCUMENT_DOCUMENT_TYPE,
  COMPOSITION_DOCUMENT_SCHEMA_NAME,
  COMPOSITION_DOCUMENT_SCHEMA_VERSION,
  EMPTY_PAYLOAD_SCHEMA,
  POINTER_EVENT_SCHEMA,
  SURFACE_DOCUMENT_DOCUMENT_TYPE,
  SURFACE_DOCUMENT_SCHEMA_NAME,
  SURFACE_DOCUMENT_SCHEMA_VERSION,
  WHEEL_EVENT_SCHEMA,
  WIDGET_MANIFEST_DOCUMENT_TYPE,
  WIDGET_MANIFEST_SCHEMA_NAME,
  WIDGET_MANIFEST_SCHEMA_VERSION,
  assetCatalogDocument,
  assetCatalogKey,
  assertChannel,
  assertCharKey,
  assertCount,
  assertFiniteF64,
  assertFontTag,
  assertFunctionKeyNumber,
  assertNonNegF64,
  assertOpacity,
  assertSegment,
  assertSeq,
  assertSpanDim,
  assertVersion,
  commandInvocationDocument,
  commandResultCodec,
  commandResultDocument,
  compositionDocumentDocument,
  compositionKey,
  decodePointerEvent,
  decodeWheelEvent,
  encodePointerEvent,
  encodeWheelEvent,
  inputKindCodec,
  invocationKey,
  nonNullImmutableArray,
  nonNullList,
  providerOfSurfaceKey,
  resultKey,
  surfaceDocumentDocument,
  surfaceKey,
  textInputNodeCodec,
  thingContract,
  widgetManifestDocument,
  type AssetCatalog,
  type Bind,
  type BoxStyle,
  type CommandInvocation,
  type CompositionDocument,
  type CursorIcon,
  type DimensionVal,
  type HitMode,
  type NodeCommon,
  type Paint,
  type SurfaceDocument,
  type WidgetManifest,
} from "../src/index";
import { bind, ui } from "../src/authoring/index";

function resolveVectorsDir(): string {
  if (process.env.THING3_VECTORS_DIR) {
    return process.env.THING3_VECTORS_DIR;
  }
  return path.resolve(__dirname, "../../../../contracts/thing3/vectors");
}

function sampleBind(field: string): Bind {
  return {
    source: { kind: "Record", provider: null, schema: "ygg.metrics.v1", key: "metrics:main" },
    member: {
      steps: [
        { kind: "Name", name: field },
        { kind: "Index", index: 0 },
      ],
    },
    format: { kind: "Number", precision: 2, percent: false, unit: "%" },
    transform: null,
  };
}

function dimPx(value: number): DimensionVal {
  return { kind: "Px", value: { kind: "Const", value } };
}

function commonFull(id: string, cursor: CursorIcon, hitMode: HitMode): NodeCommon {
  return {
    id,
    visible: { kind: "Const", value: true },
    opacity: { kind: "Const", value: 0.95 },
    a11yLabel: { kind: "Const", value: `a11y:${id}` },
    tooltip: {
      kind: "Bind",
      source: { kind: "Record", provider: "ygg.dash", schema: "ygg.metrics.v1", key: "metrics:main" },
      member: { steps: [{ kind: "Name", name: "summary" }] },
      format: null,
      transform: null,
    },
    hitMode,
    cursor,
    states: {
      hover: {
        background: { kind: "Solid", color: { kind: "Rgba", r: 30, g: 40, b: 60, a: 255 } },
        border: { fill: { kind: "Solid", color: { kind: "Token", name: "thing.accent" } }, width: 1.5 },
        radii: { tl: 4.0, tr: 4.0, br: 4.0, bl: 4.0 },
        shadow: { offsetX: 0.0, offsetY: 2.0, blurPx: 8.0, color: { kind: "Rgba", r: 0, g: 0, b: 0, a: 128 } },
        opacity: 0.85,
        textColor: { kind: "Token", name: "thing.text.hover" },
        pathFill: { kind: "Solid", color: { kind: "Rgba", r: 255, g: 200, b: 80, a: 255 } },
        pathStrokePaint: { kind: "Solid", color: { kind: "Token", name: "thing.stroke.hover" } },
        cursor: { kind: "Grabbing" },
      },
      active: {
        background: null,
        border: null,
        radii: null,
        shadow: null,
        opacity: 0.75,
        textColor: null,
        pathFill: null,
        pathStrokePaint: null,
        cursor: { kind: "Pointer" },
      },
      focus: {
        background: null,
        border: null,
        radii: null,
        shadow: null,
        opacity: null,
        textColor: { kind: "Rgba", r: 240, g: 240, b: 255, a: 255 },
        pathFill: null,
        pathStrokePaint: null,
        cursor: null,
      },
      disabled: {
        background: null,
        border: null,
        radii: null,
        shadow: null,
        opacity: 0.4,
        textColor: null,
        pathFill: null,
        pathStrokePaint: null,
        cursor: { kind: "NotAllowed" },
      },
      dragOver: {
        background: {
          kind: "Gradient",
          gradientKind: { kind: "Linear", startX: 0.0, startY: 0.0, endX: 1.0, endY: 1.0, units: null },
          stops: [
            { offset: 0.0, color: { kind: "Token", name: "thing.drag.0" } },
            { offset: 1.0, color: { kind: "Token", name: "thing.drag.1" } },
          ],
        },
        border: null,
        radii: null,
        shadow: null,
        opacity: null,
        textColor: null,
        pathFill: null,
        pathStrokePaint: null,
        cursor: { kind: "Move" },
      },
      dragging: null,
      selected: null,
    },
    translate: null,
    zOrder: null,
    drag: null,
    selected: null,
    styleClass: null,
  };
}

function commonMin(id: string): NodeCommon {
  return {
    id,
    visible: { kind: "Const", value: true },
    opacity: { kind: "Const", value: 1.0 },
    a11yLabel: null,
    tooltip: null,
    hitMode: { kind: "Auto" },
    cursor: { kind: "Default" },
    states: null,
    translate: null,
    zOrder: null,
    drag: null,
    selected: null,
    styleClass: null,
  };
}

function boxStyleDefault(): BoxStyle {
  const zeroEdges = { top: dimPx(0.0), right: dimPx(0.0), bottom: dimPx(0.0), left: dimPx(0.0) };
  const autoSize = { width: { kind: "Auto" } as DimensionVal, height: { kind: "Auto" } as DimensionVal };
  return {
    display: { kind: "Flex" },
    direction: { kind: "Column" },
    wrap: { kind: "NoWrap" },
    gap: { width: dimPx(8.0), height: dimPx(8.0) },
    padding: zeroEdges,
    margin: zeroEdges,
    size: autoSize,
    minSize: autoSize,
    maxSize: autoSize,
    position: { kind: "Relative" },
    inset: {
      top: { kind: "Px", value: { kind: "Bind", ...sampleBind("y") } },
      right: null,
      bottom: null,
      left: { kind: "Percent", value: { kind: "Const", value: -12.5 } },
    },
    overflow: { kind: "Clip" },
    alignItems: { kind: "Stretch" },
    alignSelf: { kind: "Auto" },
    alignContent: { kind: "Start" },
    justifyContent: { kind: "SpaceBetween" },
    grow: 1.0,
    shrink: 0.0,
    basis: { kind: "Content" },
    gridColumns: [{ kind: "Fr", value: { kind: "Const", value: 1.0 } }],
    gridRows: [],
    gridAutoFlow: { kind: "Row" },
    gridAutoRows: { kind: "Auto" },
    gridAutoFillMin: { kind: "Auto" },
    gridColumnSpan: 1,
    gridRowSpan: 1,
  };
}

function paintDefault(): Paint {
  return {
    background: {
      kind: "Gradient",
      gradientKind: { kind: "Radial", cx: 0.5, cy: 0.5, radius: 1.0, units: null },
      stops: [
        { offset: 0.0, color: { kind: "Token", name: "thing.bg.0" } },
        { offset: 1.0, color: { kind: "Bind", ...sampleBind("accent") } },
      ],
    },
    border: {
      fill: { kind: "Solid", color: { kind: "Rgba", r: 80, g: 90, b: 120, a: 255 } },
      width: { kind: "Const", value: 1.0 },
    },
    radii: {
      tl: { kind: "Const", value: 8.0 },
      tr: { kind: "Const", value: 8.0 },
      br: { kind: "Const", value: 8.0 },
      bl: { kind: "Const", value: 8.0 },
    },
    shadow: {
      offsetX: { kind: "Const", value: 0.0 },
      offsetY: { kind: "Const", value: 4.0 },
      blurPx: { kind: "Const", value: 12.0 },
      color: { kind: "Rgba", r: 0, g: 0, b: 0, a: 100 },
    },
  };
}

function buildCanonicalSurface(): SurfaceDocument {
  const cmdId = { kind: "Id", id: "act" } as const;
  return {
    providerId: "ygg.dash",
    label: "main",
    version: 3,
    title: "Thing 3 Parity Surface",
    root: {
      kind: "Box",
      common: commonFull("root", { kind: "Grab" }, { kind: "DropTarget" }),
      style: boxStyleDefault(),
      paint: paintDefault(),
      role: { kind: "Region" },
      children: [
        {
          kind: "Text",
          common: commonMin("title"),
          content: { kind: "Bind", ...sampleBind("title") },
          styleToken: "thing.heading",
          wrap: true,
          maxLines: 2,
          selectable: false,
          axes: [{ tag: "wght", value: 600.0 }],
          features: [{ tag: "tnum", value: 1, start: 0, end: null }],
          palette: 0,
          ellipsis: null,
          spans: null,
        },
        {
          kind: "Image",
          common: commonMin("img"),
          catalog: "icons",
          asset: "logo",
          fit: { kind: "Contain" },
          alt: { kind: "Const", value: "Logo" },
          tooltipNode: null,
        },
        {
          kind: "Button",
          common: commonMin("btn"),
          content: [
            {
              kind: "Text",
              common: commonMin("btn_lbl"),
              content: { kind: "Const", value: "Run" },
              styleToken: "thing.button",
              wrap: false,
              maxLines: null,
              selectable: false,
              axes: [],
              features: [],
              palette: null,
              ellipsis: null,
              spans: null,
            },
          ],
          onActivate: cmdId,
          enabled: { kind: "Const", value: true },
          active: { kind: "Bind", ...sampleBind("active") },
          tooltipNode: null,
          arg: null,
        },
        {
          kind: "Toggle",
          common: commonMin("tog"),
          checked: { kind: "Bind", ...sampleBind("enabled") },
          onChange: cmdId,
          enabled: null,
        },
        {
          kind: "Slider",
          common: commonMin("sld"),
          min: 0.0,
          max: 100.0,
          step: 0.5,
          value: { kind: "Bind", ...sampleBind("slider") },
          commit: cmdId,
          onScrub: null,
          enabled: null,
        },
        {
          kind: "TextInput",
          common: commonMin("inp"),
          multiline: false,
          inputKind: { kind: "Text" },
          placeholder: { kind: "Const", value: "Search" },
          initial: { kind: "Const", value: "" },
          submit: cmdId,
          onChange: null,
          enabled: null,
          readOnly: null,
          maxLength: null,
        },
        {
          kind: "Select",
          common: commonMin("sel"),
          options: { kind: "Literal", options: [{ value: "a", label: "Alpha" }] },
          value: sampleBind("choice"),
          onChange: cmdId,
          enabled: null,
        },
        {
          kind: "Repeat",
          common: commonMin("rep"),
          collection: { kind: "Records", provider: null, schema: "ygg.row.v1", keyPrefix: "row:" },
          keyMember: { steps: [{ kind: "Name", name: "id" }] },
          template: {
            kind: "Text",
            common: commonMin("rep_item"),
            content: {
              kind: "Bind",
              source: { kind: "Item" },
              member: { steps: [{ kind: "Name", name: "name" }] },
              format: { kind: "Duration" },
              transform: null,
            },
            styleToken: "thing.body",
            wrap: false,
            maxLines: null,
            selectable: false,
            axes: [],
            features: [],
            palette: null,
            ellipsis: null,
            spans: null,
          },
        },
        {
          kind: "Overlay",
          common: commonMin("ovl"),
          anchor: { kind: "Node", node: "btn" },
          modal: true,
          dismiss: cmdId,
          children: [],
        },
        {
          kind: "Plot",
          common: commonMin("plt"),
          series: sampleBind("series"),
          mark: { kind: "Area" },
          xMin: 0.0,
          xMax: 60.0,
          yMin: null,
          yMax: null,
          width: dimPx(200.0),
          height: { kind: "Percent", value: { kind: "Const", value: 100.0 } },
          onPointer: null,
          onWheel: cmdId,
          strokePaint: null,
          fillPaint: null,
          strokeWidth: null,
          glow: null,
          guideColor: null,
          peakMarker: null,
          extraSeries: null,
        },
        {
          kind: "Embed",
          common: commonMin("emb"),
          slotKind: "viewport3d",
          slotId: "scene",
          width: 320.0,
          height: 240.0,
        },
        {
          kind: "Use",
          common: commonMin("use_card"),
          composition: { publisher: "ygg.dash", name: "card", version: 1 },
          args: [
            { name: "t", value: { kind: "Text", value: "hi" } },
            { name: "n", value: { kind: "Number", value: 42.0 } },
            { name: "b", value: { kind: "Bool", value: true } },
            { name: "d", value: { kind: "Bind", ...sampleBind("bound") } },
            { name: "c", value: { kind: "Collection", source: { kind: "Member", ...sampleBind("list") } } },
            { name: "cmd", value: { kind: "Command", command: cmdId } },
            { name: "slot", value: { kind: "Slot", nodes: [] } },
            { name: "col", value: { kind: "Color", value: { kind: "Token", name: "thing.accent" } } },
            { name: "dim", value: { kind: "Dimension", value: dimPx(16.0) } },
            { name: "op", value: { kind: "Opacity", value: 0.75 } },
          ],
        },
        {
          kind: "Path",
          common: commonFull("gauge", { kind: "Crosshair" }, { kind: "Ignore" }),
          width: 120.0,
          height: 120.0,
          ops: [
            { kind: "MoveTo", x: 0.0, y: 0.0 },
            { kind: "LineTo", x: 10.0, y: 10.0 },
            { kind: "QuadTo", cx: 20.0, cy: 0.0, x: 30.0, y: 10.0 },
            { kind: "CubicTo", c1x: 10.0, c1y: 20.0, c2x: 20.0, c2y: 20.0, x: 30.0, y: 30.0 },
            { kind: "Close" },
            { kind: "Line", x0: 0.0, y0: 50.0, w0: 2.0, x1: 100.0, y1: 50.0, w1: 2.0, cap: { kind: "Round" } },
            { kind: "Rect", x: 4.0, y: 4.0, w: 20.0, h: 10.0, strokeWidth: 1.0 },
            { kind: "Circle", cx: 60.0, cy: 60.0, r: 24.0, strokeWidth: null },
            {
              kind: "RoundedRect",
              x: 10.0,
              y: 10.0,
              w: 40.0,
              h: 20.0,
              radii: {
                tl: { kind: "Const", value: 4.0 },
                tr: { kind: "Const", value: 4.0 },
                br: { kind: "Const", value: 4.0 },
                bl: { kind: "Const", value: 4.0 },
              },
              strokeWidth: null,
            },
            {
              kind: "Arc",
              cx: 60.0,
              cy: 60.0,
              radius: 42.0,
              startRad: -1.5707963267948966,
              endRad: { kind: "Bind", ...sampleBind("arc_end") },
              strokeWidth: { kind: "Const", value: 6.0 },
            },
          ],
          cacheKey: null,
          fill: { kind: "Solid", color: { kind: "Rgba", r: 16, g: 24, b: 48, a: 200 } },
          stroke: { width: 3.0, cap: { kind: "Round" }, join: { kind: "Miter" }, miterLimit: 4.0 },
          strokePaint: { kind: "Solid", color: { kind: "Token", name: "thing.gauge.stroke" } },
          shadow: null,
          onPointer: cmdId,
          onWheel: null,
          tooltipNode: null,
        },
      ],
      onPointer: cmdId,
      onWheel: null,
      tooltipNode: null,
    },
    commands: [{ id: "act", payloadSchema: EMPTY_PAYLOAD_SCHEMA, captures: ["inp"], confirm: "Proceed?" }],
    shortcuts: [
      { key: { kind: "Space" }, modifiers: { shift: false, ctrl: false, alt: false, meta: false }, command: "act", allowRepeat: false },
      { key: { kind: "F", number: 12 }, modifiers: { shift: true, ctrl: true, alt: false, meta: false }, command: "act", allowRepeat: true },
      { key: { kind: "Char", ch: "k" }, modifiers: { shift: false, ctrl: false, alt: false, meta: false }, command: "act", allowRepeat: false },
    ],
    styles: null,
  };
}

function buildCanonicalComposition(): CompositionDocument {
  return {
    publisher: "ygg.dash",
    name: "card",
    version: 1,
    params: [
      { name: "t", kind: { kind: "Text" } },
      { name: "n", kind: { kind: "Number" } },
      { name: "b", kind: { kind: "Bool" } },
      { name: "d", kind: { kind: "Bind" } },
      { name: "c", kind: { kind: "Collection" } },
      { name: "cmd", kind: { kind: "Command" } },
      { name: "slot", kind: { kind: "Slot" } },
      { name: "col", kind: { kind: "Color" } },
      { name: "dim", kind: { kind: "Dimension" } },
      { name: "op", kind: { kind: "Opacity" } },
    ],
    body: {
      kind: "Box",
      common: {
        id: "comp_root",
        visible: { kind: "Param", name: "b" },
        opacity: { kind: "Param", name: "op" },
        a11yLabel: null,
        tooltip: { kind: "Param", name: "t" },
        hitMode: { kind: "Auto" },
        cursor: { kind: "NeswResize" },
        states: null,
        translate: null,
        zOrder: null,
        drag: null,
        selected: null,
        styleClass: null,
      },
      style: boxStyleDefault(),
      paint: {
        background: { kind: "Solid", color: { kind: "Param", name: "col" } },
        border: null,
        radii: {
          tl: { kind: "Param", name: "n" },
          tr: { kind: "Const", value: 0.0 },
          br: { kind: "Const", value: 0.0 },
          bl: { kind: "Const", value: 0.0 },
        },
        shadow: null,
      },
      role: { kind: "Group" },
      children: [{ kind: "Slot", param: { name: "slot" } }],
      onPointer: { kind: "Param", name: "cmd" },
      onWheel: null,
      tooltipNode: null,
    },
  };
}

function buildCanonicalInvocation(): CommandInvocation {
  return {
    invocationId: "3f2b8c1e-5d44-4a6b-9a07-1c2d3e4f5a6b",
    surfaceKey: "thing:surface:ygg.dash.main",
    surfaceVersion: 3,
    command: "act",
    payload: { schema: EMPTY_PAYLOAD_SCHEMA, bytes: new Uint8Array([0x90]) },
    captured: [
      { node: "t", value: { kind: "Text", value: "hi" } },
      { node: "n", value: { kind: "Number", value: 1.5 } },
      { node: "b", value: { kind: "Bool", value: true } },
      { node: "c", value: { kind: "Choice", value: "a" } },
    ],
    client: "native-host",
    issuedAt: "2026-12-31T17:00:00Z",
    delegation: "delegate.ops",
    source: "btn",
    items: ["row-0", "row-1"],
    arg: null,
  };
}

function buildCanonicalResult(): CommandResult {
  return CommandResult.completed(
    buildCanonicalInvocation(),
    2,
    3,
    true,
    { kind: "OpenExternal", url: "https://eureka.gamecult.org/", resume: { kind: "Id", id: "resumed" } },
  );
}

function buildCanonicalAssetCatalog(): AssetCatalog {
  return {
    providerId: "ygg.dash",
    catalogId: "icons",
    version: 1,
    assets: [
      {
        id: "logo",
        mediaType: "image/png",
        uri: "https://assets.gamecult.org/logo.png",
        width: 64,
        height: 64,
      },
    ],
  };
}

function buildCanonicalWidgetManifest(): WidgetManifest {
  return {
    manifestVersion: 1,
    providerId: "ygg.dash",
    displayName: "Yggdrasil Dashboard",
    widgets: [
      {
        id: "traffic",
        title: "Website Traffic",
        surfaceKey: "thing:surface:ygg.dash.traffic",
        span: { cols: 2, rows: 2 },
        order: 0,
      },
      {
        id: "host",
        title: "Host & Services",
        surfaceKey: "thing:surface:ygg.dash.host",
        span: { cols: 1, rows: 1 },
        order: 1,
      },
    ],
    allowedModalKeys: ["thing:surface:ygg.dash.inspector"],
  };
}

test("document identity triples and auxiliary schema constants match Thing 3 Option A", () => {
  assert.equal(SURFACE_DOCUMENT_DOCUMENT_TYPE, "gamecult.thing3.surface");
  assert.equal(SURFACE_DOCUMENT_SCHEMA_NAME, "gamecult.thing3.surface");
  assert.equal(SURFACE_DOCUMENT_SCHEMA_VERSION, "gamecult.thing3.surface.v1");

  assert.equal(COMPOSITION_DOCUMENT_DOCUMENT_TYPE, "gamecult.thing3.composition");
  assert.equal(COMPOSITION_DOCUMENT_SCHEMA_NAME, "gamecult.thing3.composition");
  assert.equal(COMPOSITION_DOCUMENT_SCHEMA_VERSION, "gamecult.thing3.composition.v1");

  assert.equal(COMMAND_INVOCATION_DOCUMENT_TYPE, "gamecult.thing3.command_invocation");
  assert.equal(COMMAND_INVOCATION_SCHEMA_NAME, "gamecult.thing3.command_invocation");
  assert.equal(COMMAND_INVOCATION_SCHEMA_VERSION, "gamecult.thing3.command_invocation.v1");

  assert.equal(CommandResult.DOCUMENT_TYPE, "gamecult.thing3.command_result");
  assert.equal(CommandResult.SCHEMA_NAME, "gamecult.thing3.command_result");
  assert.equal(CommandResult.SCHEMA_VERSION, "gamecult.thing3.command_result.v1");

  assert.equal(ASSET_CATALOG_DOCUMENT_TYPE, "gamecult.thing3.asset_catalog");
  assert.equal(ASSET_CATALOG_SCHEMA_NAME, "gamecult.thing3.asset_catalog");
  assert.equal(ASSET_CATALOG_SCHEMA_VERSION, "gamecult.thing3.asset_catalog.v1");

  assert.equal(WIDGET_MANIFEST_DOCUMENT_TYPE, "gamecult.thing3.widget_manifest.v1");
  assert.equal(WIDGET_MANIFEST_SCHEMA_NAME, "gamecult.thing3.widget_manifest.v1");
  assert.equal(WIDGET_MANIFEST_SCHEMA_VERSION, "gamecult.thing3.widget_manifest.v1");

  assert.equal(EMPTY_PAYLOAD_SCHEMA, "gamecult.thing3.empty.v1");
  assert.equal(POINTER_EVENT_SCHEMA, "gamecult.thing3.pointer_event.v1");
  assert.equal(WHEEL_EVENT_SCHEMA, "gamecult.thing3.wheel_event.v1");

  assert.equal(thingContract.definitions.length, 5);
});

test("all six canonical Thing 3 vectors construct from scratch and decode byte-identically", () => {
  const dir = resolveVectorsDir();
  const cases = [
    { file: "surface.msgpack", def: surfaceDocumentDocument, built: buildCanonicalSurface() },
    { file: "composition.msgpack", def: compositionDocumentDocument, built: buildCanonicalComposition() },
    { file: "invocation.msgpack", def: commandInvocationDocument, built: buildCanonicalInvocation() },
    { file: "result.msgpack", def: commandResultDocument, built: buildCanonicalResult() },
    { file: "asset_catalog.msgpack", def: assetCatalogDocument, built: buildCanonicalAssetCatalog() },
    { file: "widget_manifest.msgpack", def: widgetManifestDocument, built: buildCanonicalWidgetManifest() },
  ] as const;

  for (const { file, def, built } of cases) {
    const raw = new Uint8Array(fs.readFileSync(path.join(dir, file)));
    const fromScratch = documentPayloadBytes(encodeDocumentPayload(def as never, built as never));
    assert.deepEqual(fromScratch, raw, `${file} from-scratch TS encode must match Rust vector byte-for-byte`);

    const decoded = decodeDocumentPayload(def as never, documentPayloadFromBytes(raw));
    const reEncoded = documentPayloadBytes(encodeDocumentPayload(def as never, decoded as never));
    assert.deepEqual(reEncoded, raw, `${file} round-trip bytes must match Rust vector`);
  }

  // Verify decoded CommandResult from result.msgpack preserves #brand and frozen immutability
  const rawResult = new Uint8Array(fs.readFileSync(path.join(dir, "result.msgpack")));
  const decodedResult = decodeDocumentPayload(commandResultDocument, documentPayloadFromBytes(rawResult));
  assert.equal(CommandResult.isCommandResult(decodedResult), true);
  assert.equal(Object.isFrozen(decodedResult), true);
  assert.equal(Object.isFrozen(decodedResult.outcome), true);
  assert.equal(decodedResult.seq, 2);
});

test("CommandResult #brand refuses plain objects, spreads, clones, and prototype spoofing", () => {
  const inv = buildCanonicalInvocation();
  const real = CommandResult.failed(inv, 1, "refused");
  assert.equal(CommandResult.isCommandResult(real), true);
  assert.equal(Object.isFrozen(real), true);

  const plain = {
    invocationId: inv.invocationId,
    seq: 1,
    outcome: { kind: "Failed", reason: "spoofed" },
  };
  const spread = { ...real };
  const cloned = structuredClone(plain);
  const protoFake = Object.assign(Object.create(CommandResult.prototype), plain);

  for (const fake of [plain, spread, cloned, protoFake, null, undefined, "completed"]) {
    assert.equal(CommandResult.isCommandResult(fake), false);
    assert.throws(() => commandResultCodec.encode(fake as CommandResult));
    assert.throws(() => commandResultDocument.schema.parse(fake));
    assert.throws(() => encodeDocumentPayload(commandResultDocument, fake as CommandResult));
  }

  assert.throws(() => CommandResult.failed(inv, 0, "bad seq"));
  assert.throws(() => CommandResult.failed(inv, -1, "bad seq"));
  assert.throws(() => CommandResult.pending(null as never, 1, "missing inv"));
});

test("nonNullList and nonNullImmutableArray refuse null/undefined containers and items", () => {
  const listCodec = nonNullList(codecs.string);
  const immCodec = nonNullImmutableArray(codecs.string);

  assert.deepEqual(listCodec.decode(listCodec.encode(["a", "b"])), ["a", "b"]);
  assert.deepEqual(immCodec.decode(immCodec.encode(["a", "b"])), ["a", "b"]);

  for (const bad of [null, undefined, ["a", null], ["a", undefined]]) {
    assert.throws(() => listCodec.encode(bad as never));
    assert.throws(() => immCodec.encode(bad as never));
  }
  assert.throws(() => listCodec.decode(null));
  assert.throws(() => listCodec.decode(["a", null]));
  assert.throws(() => immCodec.decode(null));
  assert.throws(() => immCodec.decode(["a", null]));
});

test("all twelve domain validators (including integer guards, FunctionKeyNumber, and CharKey), key helpers, and pointer/wheel codecs enforce bounds", () => {
  assert.equal(assertSeq(1), 1);
  assert.throws(() => assertSeq(0));
  assert.throws(() => assertSeq(1.5));

  assert.equal(assertVersion(0), 0);
  assert.throws(() => assertVersion(-1));

  assert.equal(assertCount(0), 0);
  assert.equal(assertCount(2147483647), 2147483647);
  assert.throws(() => assertCount(-1));
  assert.throws(() => assertCount(1.5));
  assert.throws(() => assertCount(2147483648));
  assert.throws(() => assertCount(4294967295));
  assert.throws(() => assertCount(Number.MAX_SAFE_INTEGER));

  assert.equal(assertSegment("main"), "main");
  assert.throws(() => assertSegment(""));
  assert.throws(() => assertSegment("a.b"));

  assert.equal(assertFontTag("wght"), "wght");
  assert.throws(() => assertFontTag("wgt"));

  assert.equal(assertCharKey("k"), "k");
  assert.equal(assertCharKey("🎉"), "🎉");
  for (const badChar of ["", "ab", " ", "\0", "\n", "\r", "\t", "\x1b", "\x7f", "\u0085", "\ud800"]) {
    assert.throws(() => assertCharKey(badChar), `CharKey must refuse ${JSON.stringify(badChar)}`);
  }

  assert.equal(assertFunctionKeyNumber(1), 1);
  assert.equal(assertFunctionKeyNumber(24), 24);
  assert.throws(() => assertFunctionKeyNumber(0));
  assert.throws(() => assertFunctionKeyNumber(25));
  assert.throws(() => assertFunctionKeyNumber(1.5));

  assert.equal(assertFiniteF64(-12.5), -12.5);
  assert.throws(() => assertFiniteF64(Number.NaN));
  assert.throws(() => assertFiniteF64(Number.POSITIVE_INFINITY));

  assert.equal(assertNonNegF64(0), 0);
  assert.throws(() => assertNonNegF64(-0.01));

  assert.equal(assertOpacity(0.5), 0.5);
  assert.throws(() => assertOpacity(-0.1));
  assert.throws(() => assertOpacity(1.1));

  assert.equal(assertChannel(255), 255);
  assert.throws(() => assertChannel(256));

  assert.equal(assertSpanDim(6), 6);
  assert.throws(() => assertSpanDim(0));
  assert.throws(() => assertSpanDim(7));
  assert.throws(() => assertSpanDim(1.5));

  assert.equal(surfaceKey("org.p", "main"), "thing:surface:org.p.main");
  assert.equal(providerOfSurfaceKey("thing:surface:org.p.main"), "org.p");
  assert.equal(compositionKey("org.p", "card", 2), "thing:composition:org.p.card.v2");
  assert.equal(invocationKey("inv-1"), "thing:invocation:inv-1");
  assert.equal(resultKey("inv-1", 3), "thing:result:inv-1.3");
  assert.equal(assetCatalogKey("org.p", "icons"), "thing:asset_catalog:org.p.icons");

  const ptr = encodePointerEvent({
    phase: { kind: "Down" },
    button: { kind: "Primary" },
    x: 1,
    y: 2,
    localX: 1,
    localY: 2,
    width: 100,
    height: 40,
    modifiers: { shift: false, ctrl: false, alt: false, meta: false },
    surfaceX: 1,
    surfaceY: 2,
    overSurface: true,
    target: null,
  });
  assert.equal(ptr.schema, POINTER_EVENT_SCHEMA);
  assert.equal(decodePointerEvent(ptr).overSurface, true);
  assert.throws(() => decodePointerEvent({ schema: "wrong", bytes: ptr.bytes }));

  const whl = encodeWheelEvent({
    x: 1,
    y: 2,
    localX: 1,
    localY: 2,
    width: 100,
    height: 40,
    deltaX: 0,
    deltaY: -12,
    unit: { kind: "Units" },
    modifiers: { shift: false, ctrl: false, alt: false, meta: false },
  });
  assert.equal(whl.schema, WHEEL_EVENT_SCHEMA);
  assert.equal(decodeWheelEvent(whl).deltaY, -12);
});

test("pre-H15 surface.msgpack decodes cleanly with defaulted optional slots", () => {
  const preH15SurfaceHex =
    "98a87967672e64617368a46d61696e03b65468696e6720332050617269747920537572666163659200989da4726f6f74920091c3920091cb3fee666666666666920091a9613131793a726f6f74920194920093a87967672e64617368ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a773756d6d617279c0c092029092059097999200919201941e283cccff92920091920091ac7468696e672e616363656e74cb3ff800000000000094cb4010000000000000cb4010000000000000cb4010000000000000cb401000000000000094cb0000000000000000cb4000000000000000cb4020000000000000920194000000cc80cb3feb333333333333920091b07468696e672e746578742e686f766572920091920194ccffccc850ccff920091920091b27468696e672e7374726f6b652e686f76657292069099c0c0c0c0cb3fe8000000000000c0c0c092019099c0c0c0c0c0920194ccf0ccf0ccffccffc0c0c099c0c0c0c0cb3fd999999999999ac0c0c092089099920192920095cb0000000000000000cb0000000000000000cb3ff0000000000000cb3ff0000000000000c09292cb0000000000000000920091ac7468696e672e647261672e3092cb3ff0000000000000920091ac7468696e672e647261672e31c0c0c0c0c0c0c0920790c0c0c0c0c0c0c0dc001a92009092019092009092920091920091cb4020000000000000920091920091cb402000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920390920390929203909203909292039092039092009094920091920194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a1799201910092009302c2a125c0c0c0920191920091cbc029000000000000920190920490920090920190920590cb3ff0000000000000cb000000000000000092049091920291920091cb3ff000000000000090920090920390920390010194920192920194cb3fe0000000000000cb3fe0000000000000cb3ff0000000000000c09292cb0000000000000000920091aa7468696e672e62672e3092cb3ff0000000000000920294920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a6616363656e749201910092009302c2a125c092920091920194505a78ccff920091cb3ff000000000000094920091cb4020000000000000920091cb4020000000000000920091cb4020000000000000920091cb402000000000000094920091cb0000000000000000920091cb4010000000000000920091cb4028000000000000920194000000649201909d92019b9da57469746c65920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a57469746c659201910092009302c2a125c0ad7468696e672e68656164696e67c302c29192a477676874cb4082c000000000009194a4746e756d0100c000c0c09202969da3696d67920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0a569636f6e73a46c6f676f920090920091a44c6f676fc09203979da362746e920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c09192019b9da762746e5f6c626c920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920091a352756eac7468696e672e627574746f6ec2c0c29090c0c0c0920091a3616374920091c3920194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a66163746976659201910092009302c2a125c0c0c09204939da3746f67920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a7656e61626c65649201910092009302c2a125c0920091a36163749205979da3736c64920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0cb0000000000000000cb4059000000000000cb3fe0000000000000920194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a6736c696465729201910092009302c2a125c0920091a3616374c09206979da3696e70920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0c2920090920091a6536561726368920091a0920091a3616374c09207949da373656c920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c09200919192a161a5416c70686194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a663686f6963659201910092009302c2a125c0920091a36163749208949da3726570920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920093c0aa7967672e726f772e7631a4726f773a9191920091a2696492019b9da87265705f6974656d920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c09201949201909191920091a46e616d65920190c0aa7468696e672e626f6479c2c0c29090c0c0c09209959da36f766c920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920191a362746ec3920091a361637490920adc00129da3706c74920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c094920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a67365726965739201910092009302c2a125c0920290cb0000000000000000cb404e000000000000c0c0920091920091cb4069000000000000920191920091cb4059000000000000c0920091a3616374c0c0c0c0c0c0c0920b959da3656d62920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0aa76696577706f72743364a57363656e65cb4074000000000000cb406e000000000000920c939da87573655f63617264920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c093a87967672e64617368a463617264019a92a174920091a2686992a16e920191cb404500000000000092a162920291c392a164920394920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a5626f756e649201910092009302c2a125c092a163920491920194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a46c6973749201910092009302c2a125c092a3636d64920591920091a361637492a4736c6f749206919092a3636f6c920791920091ac7468696e672e616363656e7492a364696d920891920091920091cb403000000000000092a26f70920991cb3fe8000000000000920e9c9da56761756765920091c3920091cb3fee666666666666920091aa613131793a6761756765920194920093a87967672e64617368ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a773756d6d617279c0c092019092099097999200919201941e283cccff92920091920091ac7468696e672e616363656e74cb3ff800000000000094cb4010000000000000cb4010000000000000cb4010000000000000cb401000000000000094cb0000000000000000cb4000000000000000cb4020000000000000920194000000cc80cb3feb333333333333920091b07468696e672e746578742e686f766572920091920194ccffccc850ccff920091920091b27468696e672e7374726f6b652e686f76657292069099c0c0c0c0cb3fe8000000000000c0c0c092019099c0c0c0c0c0920194ccf0ccf0ccffccffc0c0c099c0c0c0c0cb3fd999999999999ac0c0c092089099920192920095cb0000000000000000cb0000000000000000cb3ff0000000000000cb3ff0000000000000c09292cb0000000000000000920091ac7468696e672e647261672e3092cb3ff0000000000000920091ac7468696e672e647261672e31c0c0c0c0c0c0c0920790c0c0c0c0c0c0c0cb405e000000000000cb405e0000000000009a920092cb0000000000000000cb0000000000000000920192cb4024000000000000cb4024000000000000920294cb4034000000000000cb0000000000000000cb403e000000000000cb4024000000000000920396cb4024000000000000cb4034000000000000cb4034000000000000cb4034000000000000cb403e000000000000cb403e000000000000920490920597cb0000000000000000cb4049000000000000cb4000000000000000cb4059000000000000cb4049000000000000cb4000000000000000920290920695cb4010000000000000cb4010000000000000cb4034000000000000cb4024000000000000cb3ff0000000000000920794cb404e000000000000cb404e000000000000cb4038000000000000c0920896cb4024000000000000cb4024000000000000cb4044000000000000cb403400000000000094920091cb4010000000000000920091cb4010000000000000920091cb4010000000000000920091cb4010000000000000c0920996cb404e000000000000cb404e000000000000cb4045000000000000cbbff921fb54442d18920194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a76172635f656e649201910092009302c2a125c0920091cb4018000000000000c0920091920194101830ccc894cb4008000000000000920290920090cb4010000000000000920091920091b27468696e672e67617567652e7374726f6b65c0920091a3616374c0c0920091a3616374c0c09194a3616374b867616d6563756c742e7468696e67332e656d7074792e763191a3696e70a850726f636565643f939492009094c2c2c2c2a3616374c294920f910c94c3c3c2c2a3616374c394921091a16b94c2c2c2c2a3616374c2c0";
  const preBytes = new Uint8Array(Buffer.from(preH15SurfaceHex, "hex"));
  const decoded = decodeDocumentPayload(surfaceDocumentDocument, documentPayloadFromBytes(preBytes));
  assert.deepEqual(decoded, buildCanonicalSurface());
  assert.equal(decoded.root.kind, "Box");
  if (decoded.root.kind === "Box") {
    const tog = decoded.root.children[3];
    assert.equal(tog.kind, "Toggle");
    if (tog.kind === "Toggle") assert.equal(tog.enabled, null);

    const sld = decoded.root.children[4];
    assert.equal(sld.kind, "Slider");
    if (sld.kind === "Slider") assert.equal(sld.enabled, null);

    const inp = decoded.root.children[5];
    assert.equal(inp.kind, "TextInput");
    if (inp.kind === "TextInput") {
      assert.equal(inp.enabled, null);
      assert.equal(inp.readOnly, null);
      assert.equal(inp.maxLength, null);
    }

    const sel = decoded.root.children[6];
    assert.equal(sel.kind, "Select");
    if (sel.kind === "Select") assert.equal(sel.enabled, null);
  }
});

interface H15aFormState {
  readonly CanEdit: boolean;
  readonly Volume: number;
  readonly Choice: string;
}

test("H15a form controls authoring and cross-language parity round-trip", () => {
  const form = ui.state<H15aFormState>("ygg.h15a_form.v1", "form:main", { provider: "ygg.dash" });
  const surface = ui.surface({
    providerId: "ygg.dash",
    label: "h15a_parity",
    version: 1,
    title: "H15a Parity",
    commands: ["tog.change", "sld.commit", "pw.submit", "sel.change"],
    root: ui.col([
      ui.toggle(false, "tog.change", { enabled: false }),
      ui.slider({
        min: 0.0,
        max: 100.0,
        step: 1.0,
        value: bind(form, "Volume"),
        commit: "sld.commit",
        enabled: bind(form, "CanEdit"),
      }),
      ui.textInput({
        submit: "pw.submit",
        password: true,
        readOnly: true,
        maxLength: 32,
        enabled: true,
      }),
      ui.select({
        options: [
          { value: "a", label: "Alpha" },
          { value: "b", label: "Beta" },
        ],
        value: bind(form, "Choice"),
        onChange: "sel.change",
        enabled: false,
      }),
    ]),
  });

  const payload = encodeDocumentPayload(surfaceDocumentDocument, surface);
  const actualHex = Buffer.from(documentPayloadBytes(payload)).toString("hex");
  const expectedH15aParityHex =
    "98a87967672e64617368ab683135615f70617269747901ab48313561205061726974799200989da26e30920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0dc001a92009092019092009092920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920390920390929203909203909292039092039092009094c0c0c0c0920090920490920090920090920190cb0000000000000000cb3ff00000000000009203909090920090920390920390010194c0c094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c0920090949204949da26e31920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920091c2920091aa746f672e6368616e6765920091c29205989da26e32920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0cb0000000000000000cb4059000000000000cb3ff0000000000000920194920093a87967672e64617368b07967672e683135615f666f726d2e7631a9666f726d3a6d61696e9191920091a6566f6c756d65c0c0920091aa736c642e636f6d6d6974c0920194920093a87967672e64617368b07967672e683135615f666f726d2e7631a9666f726d3a6d61696e9191920091a743616e45646974c0c092069a9da26e33920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0c2920290920091a0920091a0920091a970772e7375626d6974c0920091c3c3209207959da26e34920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c09200919292a161a5416c70686192a162a44265746194920093a87967672e64617368b07967672e683135615f666f726d2e7631a9666f726d3a6d61696e9191920091a643686f696365c0c0920091aa73656c2e6368616e6765920091c2c0c0c09494aa746f672e6368616e6765b867616d6563756c742e7468696e67332e656d7074792e763190c094aa736c642e636f6d6d6974b867616d6563756c742e7468696e67332e656d7074792e763190c094a970772e7375626d6974b867616d6563756c742e7468696e67332e656d7074792e763190c094aa73656c2e6368616e6765b867616d6563756c742e7468696e67332e656d7074792e763190c090c0";
  assert.equal(actualHex, expectedH15aParityHex);
  const decoded = decodeDocumentPayload(surfaceDocumentDocument, payload);
  assert.deepEqual(decoded, surface);
  assert.equal(decoded.root.kind, "Box");
  if (decoded.root.kind === "Box") {
    const tog = decoded.root.children[0];
    assert.equal(tog.kind, "Toggle");
    if (tog.kind === "Toggle") assert.deepEqual(tog.enabled, { kind: "Const", value: false });

    const sld = decoded.root.children[1];
    assert.equal(sld.kind, "Slider");
    if (sld.kind === "Slider") assert.equal(sld.enabled?.kind, "Bind");

    const inp = decoded.root.children[2];
    assert.equal(inp.kind, "TextInput");
    if (inp.kind === "TextInput") {
      assert.deepEqual(inp.inputKind, { kind: "Password" });
      assert.equal(inp.readOnly, true);
      assert.equal(inp.maxLength, 32);
      assert.deepEqual(inp.enabled, { kind: "Const", value: true });
    }

    const sel = decoded.root.children[3];
    assert.equal(sel.kind, "Select");
    if (sel.kind === "Select") assert.deepEqual(sel.enabled, { kind: "Const", value: false });
  }

  // Also exercise explicit inputKind: "Password", maxLength boundary/rejections, and symmetric password/inputKind guards
  const explicitPw = ui.textInput({ submit: "pw.submit", inputKind: "Password", maxLength: 0 });
  assert.equal(explicitPw.kind, "TextInput");
  if (explicitPw.kind === "TextInput") {
    assert.deepEqual(explicitPw.inputKind, { kind: "Password" });
    assert.equal(explicitPw.maxLength, 0);
  }
  const maxI32Pw = ui.textInput({ submit: "pw.submit", maxLength: 2147483647 });
  if (maxI32Pw.kind === "TextInput") assert.equal(maxI32Pw.maxLength, 2147483647);

  for (const badLen of [-1, 1.5, 2147483648, 4294967295, Number.MAX_SAFE_INTEGER]) {
    assert.throws(() => ui.textInput({ submit: "pw.submit", maxLength: badLen }), `maxLength=${badLen} must throw`);
  }
  assert.throws(() => ui.textInput({ submit: "pw.submit", password: true, inputKind: "Number" }));
  assert.throws(() => ui.textInput({ submit: "pw.submit", password: true, inputKind: "Text" }));
  assert.throws(() => ui.textInput({ submit: "pw.submit", password: false, inputKind: "Password" }));

  // Wire decode rejection for unknown InputKind(3) and negative maxLength = -1
  assert.throws(() => inputKindCodec.decode([3, []]));
  const minimalSurface = ui.surface({
    providerId: "p",
    label: "s",
    version: 1,
    title: "t",
    root: ui.textInput({ submit: "go", password: true, maxLength: 32 }),
  });
  const validBytes = documentPayloadBytes(encodeDocumentPayload(surfaceDocumentDocument, minimalSurface));

  const ikOffsets: number[] = [];
  for (let i = 0; i <= validBytes.length - 3; i++) {
    if (validBytes[i] === 0x92 && validBytes[i + 1] === 0x02 && validBytes[i + 2] === 0x90) {
      ikOffsets.push(i);
    }
  }
  assert.equal(ikOffsets.length, 1);
  const badIkBytes = validBytes.slice();
  badIkBytes[ikOffsets[0] + 1] = 0x03;
  assert.throws(() => decodeDocumentPayload(surfaceDocumentDocument, documentPayloadFromBytes(badIkBytes)));

  assert.deepEqual(Array.from(validBytes.slice(-4)), [0x20, 0x90, 0x90, 0xc0]);
  const badMaxLenBytes = validBytes.slice();
  badMaxLenBytes[badMaxLenBytes.length - 4] = 0xff;
  assert.throws(() => decodeDocumentPayload(surfaceDocumentDocument, documentPayloadFromBytes(badMaxLenBytes)));

  assert.equal(minimalSurface.root.kind, "TextInput");
  if (minimalSurface.root.kind !== "TextInput") throw new Error("expected TextInput");
  const rawTextInputSlots = [
    minimalSurface.root.common,
    false,
    [2, []],
    { kind: "Const", value: "" },
    { kind: "Const", value: "" },
    { kind: "Id", id: "go" },
    null,
    null,
    null,
    -1,
  ];
  assert.throws(() => textInputNodeCodec.decode(rawTextInputSlots as never));
});
