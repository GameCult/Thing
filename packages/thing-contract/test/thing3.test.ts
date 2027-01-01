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
  invocationKey,
  nonNullImmutableArray,
  nonNullList,
  providerOfSurfaceKey,
  resultKey,
  surfaceDocumentDocument,
  surfaceKey,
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
        },
        {
          kind: "Select",
          common: commonMin("sel"),
          options: { kind: "Literal", options: [{ value: "a", label: "Alpha" }] },
          value: sampleBind("choice"),
          onChange: cmdId,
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
  assert.throws(() => assertCount(-1));
  assert.throws(() => assertCount(1.5));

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
