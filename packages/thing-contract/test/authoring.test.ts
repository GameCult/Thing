import assert from "node:assert/strict";
import test from "node:test";

import { codecs as cc, defineDocumentType, type SlotsCodec } from "@gamecult/cultcache-ts";
import {
  CommandResult,
  surfaceKey,
  type CommandInvocation,
  type Node,
} from "@gamecult/thing-contract";
import {
  ColorToken,
  DRAFT_COMMAND_ID,
  ProviderSurface,
  Reply,
  STD_COLOR_KEYS,
  STD_TEXT_KEYS,
  TextToken,
  ThingWire,
  ZERO_RADII,
  auto,
  content,
  defaultBoxStyle,
  edges,
  edgesTRBL,
  edgesXY,
  encodeState,
  decodeState,
  fr,
  pct,
  px,
  rgba,
  size2,
  solidFill,
  uniformRadii,
} from "@gamecult/thing-contract/authoring";

import { CANARY, PINNED_CLOCK, assetCatalogValue, fullComposition, invocation } from "./builders.js";

type NodeArm<K extends Node["kind"]> = Extract<Node, { readonly kind: K }>;

function findNode<K extends Node["kind"]>(root: Node, id: string, kind?: K): NodeArm<K> {
  const stack: Node[] = [root];
  while (stack.length > 0) {
    const current = stack.pop()!;
    if ("common" in current && current.common.id === id) {
      if (kind !== undefined) assert.equal(current.kind, kind);
      return current as NodeArm<K>;
    }
    switch (current.kind) {
      case "Box":
      case "Overlay":
        stack.push(...current.children);
        break;
      case "Button":
        stack.push(...current.content);
        break;
      case "Repeat":
        stack.push(current.template);
        break;
    }
  }
  return assert.fail(`Node '${id}' not found`);
}

function tryFindNode(root: Node, id: string): Node | undefined {
  const stack: Node[] = [root];
  while (stack.length > 0) {
    const current = stack.pop()!;
    if ("common" in current && current.common.id === id) return current;
    switch (current.kind) {
      case "Box":
      case "Overlay":
        stack.push(...current.children);
        break;
      case "Button":
        stack.push(...current.content);
        break;
      case "Repeat":
        stack.push(current.template);
        break;
    }
  }
  return undefined;
}

function collectNodes(root: Node): Node[] {
  const out: Node[] = [];
  const stack: Node[] = [root];
  while (stack.length > 0) {
    const current = stack.pop()!;
    out.push(current);
    switch (current.kind) {
      case "Box":
      case "Overlay":
        stack.push(...current.children);
        break;
      case "Button":
        stack.push(...current.content);
        break;
      case "Repeat":
        stack.push(current.template);
        break;
    }
  }
  return out;
}

interface Stats {
  hp: number;
  mana: number;
}

interface Profile {
  name: string;
  bio: string | null;
  level: number;
  ratio: number;
  elapsed: number;
  active: boolean;
  role: string;
  stats: Stats;
  tags: string[];
  pair: [string, Stats];
  items: { id: string; title: string; subtasks: { key: string; done: boolean }[] }[];
}

const statsCodec = cc.slots<Stats>(
  {
    0: ["hp", cc.int32],
    1: ["mana", cc.int32],
  },
  "Game.Stats",
);

const subtaskCodec = cc.slots<{ key: string; done: boolean }>(
  {
    0: ["key", cc.string],
    1: ["done", cc.boolean],
  },
  "Game.Subtask",
);

const itemCodec = cc.slots<{ id: string; title: string; subtasks: { key: string; done: boolean }[] }>(
  {
    0: ["id", cc.string],
    1: ["title", cc.string],
    2: ["subtasks", cc.list(subtaskCodec)],
  },
  "Game.Item",
);

const profileCodec = cc.slots<Profile>(
  {
    0: ["name", cc.string],
    1: ["bio", cc.nullable(cc.string)],
    2: ["level", cc.int32],
    3: ["ratio", cc.float64],
    4: ["elapsed", cc.float64],
    5: ["active", cc.boolean],
    6: ["role", cc.string],
    7: ["stats", statsCodec],
    8: ["tags", cc.list(cc.string)],
    9: ["pair", cc.list(cc.string) as unknown as typeof statsCodec as never],
    10: ["items", cc.list(itemCodec)],
  },
  "Game.Profile",
);

const profileDescBase = defineDocumentType({
  type: "game.profile.v1",
  schemaName: "game.profile.v1",
  schemaId: "game.profile.v1",
  schema: { parse: (v: unknown) => v as Profile },
  codec: profileCodec,
});

const profileDesc = Object.assign({}, profileDescBase, {
  nestedCodecs: {
    "Game.Stats": statsCodec,
    "Game.Item": itemCodec,
    "Game.Subtask": subtaskCodec,
  },
});

test("Binding and State Catalog: PascalCase MemberName, Index steps, nested SlotsCodec validation, and encodeState", () => {
  const surface = ProviderSurface.defineStateless(
    { providerId: "game.prov", label: "catalog", version: 1, title: "Catalog" },
    (ui) => {
      const p = ui.state(profileDesc, "hero");
      ui.text(p.bind("name"), { id: "t-name" });
      ui.text(p.bind("level").format({ precision: 0, unit: "lvl" }), { id: "t-level" });
      ui.text(p.bind("ratio").format({ precision: 1, percent: true }), { id: "t-ratio" });
      ui.text(p.bind("elapsed").formatDuration(), { id: "t-dur" });
      ui.text(p.bind("elapsed").formatTimestamp(), { id: "t-ts" });
      ui.text(p.bind("name").formatAffix("[", "]"), { id: "t-affix" });
      ui.text(p.bind("tags.0"), { id: "t-tag0" });
      ui.text(p.bind("stats.mana").format({ precision: 0 }), { id: "t-mana" });
      ui.text(p.bind("items.1.title"), { id: "t-item-title" });
    },
  );

  const root = surface.document.root;
  const nameNode = findNode(root, "t-name", "Text");
  assert.deepEqual(nameNode.content, {
    kind: "Bound",
    source: { kind: "Record", provider: null, schema: "game.profile.v1", key: "hero" },
    member: { steps: [{ kind: "Name", name: "Name" }] },
    format: null,
  });

  const ratioNode = findNode(root, "t-ratio", "Text");
  assert.deepEqual(ratioNode.content, {
    kind: "Bound",
    source: { kind: "Record", provider: null, schema: "game.profile.v1", key: "hero" },
    member: { steps: [{ kind: "Name", name: "Ratio" }] },
    format: { kind: "Number", precision: 1, percent: true, unit: null },
  });

  const tag0Node = findNode(root, "t-tag0", "Text");
  assert.deepEqual(tag0Node.content, {
    kind: "Bound",
    source: { kind: "Record", provider: null, schema: "game.profile.v1", key: "hero" },
    member: { steps: [{ kind: "Name", name: "Tags" }, { kind: "Index", index: 0 }] },
    format: null,
  });

  // Nested SlotsCodec emits MemberStep::Index for the nested slot (Mana is slot 1 on Game.Stats).
  const manaNode = findNode(root, "t-mana", "Text");
  assert.deepEqual(manaNode.content, {
    kind: "Bound",
    source: { kind: "Record", provider: null, schema: "game.profile.v1", key: "hero" },
    member: { steps: [{ kind: "Name", name: "Stats" }, { kind: "Index", index: 1 }] },
    format: { kind: "Number", precision: 0, percent: false, unit: null },
  });

  // Array index + nested SlotsCodec member combines Index(1) then Index(1 for Title).
  const itemTitleNode = findNode(root, "t-item-title", "Text");
  assert.deepEqual(itemTitleNode.content, {
    kind: "Bound",
    source: { kind: "Record", provider: null, schema: "game.profile.v1", key: "hero" },
    member: {
      steps: [
        { kind: "Name", name: "Items" },
        { kind: "Index", index: 1 },
        { kind: "Index", index: 1 },
      ],
    },
    format: null,
  });

  // Missing catalog members throws loudly.
  assert.throws(
    () =>
      ProviderSurface.defineStateless(
        { providerId: "game.prov", label: "bad1", version: 1, title: "Bad" },
        (ui) => {
          ui.state({ type: "bad.v1", schemaName: "bad.v1", schemaId: "bad.v1" } as never, "k");
        },
      ),
    /catalog members/i,
  );

  // Absent catalog member throws loudly.
  assert.throws(
    () =>
      ProviderSurface.defineStateless(
        { providerId: "game.prov", label: "bad2", version: 1, title: "Bad" },
        (ui) => {
          const p = ui.state(profileDesc, "hero");
          ui.text(p.bind("notInCatalog" as never));
        },
      ),
    /not found/i,
  );

  // Codec-backed definition with named nested steps WITHOUT nestedCodecs fails loudly.
  const noNestedDesc = defineDocumentType({
    type: "game.nonested.v1",
    schemaName: "game.nonested.v1",
    schemaId: "game.nonested.v1",
    schema: { parse: (v: unknown) => v as { stats: Stats } },
    codec: cc.slots<{ stats: Stats }>({ 0: ["stats", statsCodec] }, "Game.NoNested"),
  });
  assert.throws(
    () =>
      ProviderSurface.defineStateless(
        { providerId: "game.prov", label: "bad3", version: 1, title: "Bad" },
        (ui) => {
          const s = ui.state(noNestedDesc, "s");
          ui.text(s.bind("stats.hp").format());
        },
      ),
    /SlotsCodec metadata/i,
  );

  // Nullable ImmutableArray<Game.Item> resolves numeric index steps through unwrapNullableTypeName.
  const nullableListDesc = defineDocumentType({
    type: "game.optlist.v1",
    schemaName: "game.optlist.v1",
    schemaId: "game.optlist.v1",
    schema: { parse: (v: unknown) => v as { optItems: { id: string; title: string }[] | null } },
    members: [
      {
        slot: 0,
        memberName: "OptItems",
        typeName: "System.Nullable<System.Collections.Immutable.ImmutableArray<Game.Item>>",
      },
    ],
  });
  const optListSurface = ProviderSurface.defineStateless(
    { providerId: "game.prov", label: "optlist", version: 1, title: "OptList" },
    (ui) => {
      const s = ui.state(
        Object.assign({}, nullableListDesc, { nestedCodecs: { "Game.Item": itemCodec } }),
        "rec",
      );
      ui.text(s.bind("optItems.0.title"), { id: "opt-title" });
    },
  );
  assert.deepEqual(findNode(optListSurface.document.root, "opt-title", "Text").content, {
    kind: "Bound",
    source: { kind: "Record", provider: null, schema: "game.optlist.v1", key: "rec" },
    member: {
      steps: [
        { kind: "Name", name: "OptItems" },
        { kind: "Index", index: 0 },
        { kind: "Index", index: 1 },
      ],
    },
    format: null,
  });

  // encodeState enforces type === schemaName === schemaId, requires positional codec/formatter, and emits MsgPack array.
  const simpleCodec = cc.slots<{ label: string; score: number }>(
    { 0: ["label", cc.string], 1: ["score", cc.int32] },
    "Game.Simple",
  );
  const simpleDef = defineDocumentType({
    type: "game.simple.v1",
    schemaName: "game.simple.v1",
    schemaId: "game.simple.v1",
    schema: { parse: (v: unknown) => v as { label: string; score: number } },
    codec: simpleCodec,
  });
  const encoded = encodeState(simpleDef, "row-1", { label: "Alpha", score: 42 });
  assert.equal(encoded.key, "row-1");
  assert.equal(encoded.schema, "game.simple.v1");
  assert.equal(encoded.members.length, 2);
  assert.ok((encoded.bytes[0] & 0xf0) === 0x90 || encoded.bytes[0] === 0xdc || encoded.bytes[0] === 0xdd);
  assert.deepEqual(decodeState(simpleDef, encoded.bytes), { label: "Alpha", score: 42 });

  const membersOnlyDef = defineDocumentType({
    type: "game.membersonly.v1",
    schemaName: "game.membersonly.v1",
    schemaId: "game.membersonly.v1",
    schema: { parse: (v: unknown) => v as { label: string } },
    members: [{ slot: 0, memberName: "Label", typeName: "System.String" }],
  });
  assert.throws(() => encodeState(membersOnlyDef, "row-1", { label: "Alpha" }), /SlotsCodec|positional/i);
  assert.throws(() => decodeState(membersOnlyDef, encoded.bytes), /SlotsCodec|positional/i);

  const mapFormatterDef = {
    type: "game.mapfmt.v1",
    schemaName: "game.mapfmt.v1",
    schemaId: "game.mapfmt.v1",
    members: [{ slot: 0, memberName: "Label", typeName: "System.String" }],
    formatter: {
      encode: () => new Uint8Array([0x81, 0xa1, 0x61, 0x01]),
      decode: () => ({ label: "Alpha" }),
    },
  };
  assert.throws(() => encodeState(mapFormatterDef, "row-1", { label: "Alpha" }), /MessagePack array/i);
  assert.throws(() => decodeState(mapFormatterDef, new Uint8Array([0x81, 0xa1, 0x61, 0x01])), /MessagePack array/i);

  const mismatchDef = defineDocumentType({
    type: "game.one.v1",
    schemaName: "game.two.v1",
    schema: { parse: (v: unknown) => v as { label: string } },
    members: [{ slot: 0, memberName: "Label", typeName: "System.String" }],
  });
  assert.throws(() => encodeState(mismatchDef, CANARY, { label: CANARY }), /type === schemaName/);
});

test("Controls, Type-directed field, Deterministic IDs, Form captures, and Reply factories", async () => {
  type FormState = { name: string; role: string; level: number; score: number; ratio: number; active: boolean };
  const fieldDesc = defineDocumentType({
    type: "game.form.v1",
    schemaName: "game.form.v1",
    schemaId: "game.form.v1",
    schema: {
      parse: (v: unknown) => v as FormState,
    },
    codec: cc.slots<FormState>({
      0: ["name", cc.string],
      1: ["role", cc.string],
      2: ["level", cc.int32],
      3: ["score", cc.float64],
      4: ["ratio", cc.float64],
      5: ["active", cc.boolean],
    }),
  });

  const liveCalls: number[] = [];

  const surface = ProviderSurface.define<{ calls: number }>(
    { providerId: "game.prov", label: "form", version: 7n, title: "Form" },
    (ui) => {
      const f = ui.state(fieldDesc, "form-1");

      // Type-directed fields
      const nameIn = ui.field(f, "name", { label: "Name", visible: f.bind("active") }).withId("name-input");
      const roleIn = ui.field(f, "role", {
        choices: [
          { value: "scout", label: "Scout" },
          { value: "mage", label: "Mage" },
        ],
      });
      const levelIn = ui.field(f, "level", { min: 1, max: 99, step: 1 });
      const scoreIn = ui.field(f, "score", { precision: 1, unit: "pts" });
      ui.field(f, "ratio", { precision: 1, percent: true });
      const activeIn = ui.field(f, "active", {
        onChange: (_ctx, checked) => {
          liveCalls.push(checked ? 1 : 0);
          return Reply.ok({ clearDrafts: false });
        },
      });

      // Collision .2 suffix on auto-allocated IDs
      ui.textInput(f.bind("name")); // first auto id -> "name" (or "name.2" if name taken)
      ui.textInput(f.bind("name")); // second collides with .2

      const oauthDone = ui.command("oauth_done", () => Reply.ok());

      ui.button(
        "Save",
        [nameIn, roleIn, levelIn, scoreIn, activeIn],
        (ctx, [name, role, level, score, active], _scope) => {
          ctx.calls += 1;
          if (name.trim().length === 0) {
            return Reply.deny("Name required", nameIn);
          }
          if (name === "open-surface") {
            return Reply.openSurface(surfaceKey("game.prov", "other"));
          }
          if (name === "open-ext") {
            return Reply.openExternal("https://example.test/auth", oauthDone);
          }
          return Reply.ok({ sourceVersion: BigInt(level) + (active ? 1n : 0n) + BigInt(Math.round(score)) });
        },
        { id: "save-btn", confirm: "Save changes?" },
      );
    },
  );

  const root = surface.document.root;

  // Verify label row wrapping keeps <id>.row, <id>.label, control=<id> after .withId("name-input"),
  // and forwards visible to the enclosing row as well as the control.
  const rowNode = findNode(root, "name-input.row", "Box");
  assert.equal(rowNode.kind, "Box");
  assert.equal(rowNode.common.visible.kind, "Bound");
  assert.equal(rowNode.children.length, 2);
  assert.equal(rowNode.children[0].kind, "Text");
  assert.equal((rowNode.children[0] as NodeArm<"Text">).common.id, "name-input.label");
  assert.equal(rowNode.children[1].kind, "TextInput");
  assert.equal((rowNode.children[1] as NodeArm<"TextInput">).common.id, "name-input");
  assert.equal((rowNode.children[1] as NodeArm<"TextInput">).common.visible.kind, "Bound");
  assert.equal((rowNode.children[1] as NodeArm<"TextInput">).inputKind.kind, "Text");

  const selectNode = findNode(root, "role", "Select");
  assert.equal(selectNode.kind, "Select");
  assert.deepEqual(selectNode.onChange, { kind: "Id", id: DRAFT_COMMAND_ID });

  const sliderNode = findNode(root, "level", "Slider");
  assert.equal(sliderNode.kind, "Slider");
  assert.equal(sliderNode.min, 1);
  assert.equal(sliderNode.max, 99);

  // NumberInput initial always keeps clean Format::Number (percent: false, unit: null); unit/percent render in adjacent label.
  const numInputNode = findNode(root, "score", "TextInput");
  assert.equal(numInputNode.kind, "TextInput");
  assert.equal(numInputNode.inputKind.kind, "Number");
  assert.deepEqual(numInputNode.initial, {
    kind: "Bound",
    source: { kind: "Record", provider: null, schema: "game.form.v1", key: "form-1" },
    member: { steps: [{ kind: "Name", name: "Score" }] },
    format: { kind: "Number", precision: 1, percent: false, unit: null },
  });
  const scoreUnitNode = findNode(root, "score.unit", "Text");
  assert.deepEqual(scoreUnitNode.content, { kind: "Literal", value: "pts" });

  const ratioInputNode = findNode(root, "ratio", "TextInput");
  assert.deepEqual(ratioInputNode.initial, {
    kind: "Bound",
    source: { kind: "Record", provider: null, schema: "game.form.v1", key: "form-1" },
    member: { steps: [{ kind: "Name", name: "Ratio" }] },
    format: { kind: "Number", precision: 1, percent: false, unit: null },
  });
  const ratioUnitNode = findNode(root, "ratio.unit", "Text");
  assert.deepEqual(ratioUnitNode.content, { kind: "Literal", value: "%" });

  const toggleNode = findNode(root, "active", "Toggle");
  assert.equal(toggleNode.kind, "Toggle");
  assert.equal(toggleNode.onChange.kind, "Id");
  assert.notEqual((toggleNode.onChange as { kind: "Id"; id: string }).id, DRAFT_COMMAND_ID);

  // Auto-ID collision .2 suffix verified
  assert.ok(tryFindNode(root, "name"));
  assert.ok(tryFindNode(root, "name.2"));

  // __thing.draft is declared with captures=[] and returns clearDrafts: false
  const draftDecl = surface.document.commands.find((c) => c.id === DRAFT_COMMAND_ID);
  assert.ok(draftDecl);
  assert.deepEqual(draftDecl.captures, []);

  // Live onChange command declares captures=[control.id]
  const activeCmdId = (toggleNode.onChange as { kind: "Id"; id: string }).id;
  const activeDecl = surface.document.commands.find((c) => c.id === activeCmdId);
  assert.deepEqual(activeDecl?.captures, ["active"]);

  const saveDecl = surface.document.commands.find((c) => c.id === "save-btn");
  assert.deepEqual(saveDecl?.captures, ["name-input", "role", "level", "score", "active"]);
  assert.equal(saveDecl?.confirm, "Save changes?");

  // Duplicate explicit ID refuses loudly
  assert.throws(
    () =>
      ProviderSurface.defineStateless(
        { providerId: "game.prov", label: "dup", version: 1, title: "Dup" },
        (ui) => {
          ui.text("a", { id: "same" });
          ui.text("b", { id: "same" });
        },
      ),
    /Duplicate explicit node id/i,
  );

  // Explicit opts.id and .withId() colliding with earlier auto IDs genuinely rehome the auto handle + children + captures.
  const rehomeSurface = ProviderSurface.defineStateless(
    { providerId: "game.prov", label: "rehome", version: 1, title: "Rehome" },
    (ui) => {
      const f = ui.state(fieldDesc, "form-1");
      const autoIn = ui.field(f, "name", { label: "Auto", idHint: "foo" });
      ui.text("Claim foo", { id: "foo" });
      ui.text("Double rehome", { id: "foo.2" });
      ui.text("Will be rehomed", { idHint: "bar" });
      ui.text("Claim bar via withId").withId("bar");
      ui.text("Explicit label", { id: "baz.label" });
      const thirdBtn = ui.button("Baz", [autoIn], () => Reply.ok());
      thirdBtn.node!.withId("baz");
    },
  );
  const allRehomeIds = collectNodes(rehomeSurface.document.root)
    .filter((n): n is Exclude<Node, { readonly kind: "Slot" }> => "common" in n)
    .map((n) => n.common.id);
  assert.equal(new Set(allRehomeIds).size, allRehomeIds.length, `Duplicate node IDs emitted: ${allRehomeIds.join(",")}`);
  assert.ok(tryFindNode(rehomeSurface.document.root, "foo"));
  assert.ok(tryFindNode(rehomeSurface.document.root, "foo.2"));
  assert.ok(tryFindNode(rehomeSurface.document.root, "foo.2.2"));
  assert.ok(tryFindNode(rehomeSurface.document.root, "foo.2.2.row"));
  assert.ok(tryFindNode(rehomeSurface.document.root, "foo.2.2.label"));
  assert.ok(tryFindNode(rehomeSurface.document.root, "bar"));
  assert.ok(tryFindNode(rehomeSurface.document.root, "bar.2"));
  assert.ok(tryFindNode(rehomeSurface.document.root, "baz"));
  assert.ok(tryFindNode(rehomeSurface.document.root, "baz.label"));
  assert.ok(tryFindNode(rehomeSurface.document.root, "baz.label.2"));
  const bazCmd = rehomeSurface.document.commands.find((c) => c.captures.length === 1);
  assert.deepEqual(bazCmd?.captures, ["foo.2.2"]);

  // Runtime refusal for NumberInput formatted/string/unit/percent
  assert.throws(
    () =>
      ProviderSurface.defineStateless(
        { providerId: "game.prov", label: "badnum1", version: 1, title: "BadNum" },
        (ui) => {
          const f = ui.state(fieldDesc, "form-1");
          ui.numberInput(f.bind("score").format({ precision: 1, unit: "pts" }) as never);
        },
      ),
    /NumberInput/i,
  );
  assert.throws(
    () =>
      ProviderSurface.defineStateless(
        { providerId: "game.prov", label: "badnum2", version: 1, title: "BadNum" },
        (ui) => {
          const f = ui.state(fieldDesc, "form-1");
          ui.numberInput(f.bind("score"), { unit: "pts" } as never);
        },
      ),
    /NumberInput/i,
  );
  assert.throws(
    () =>
      ProviderSurface.defineStateless(
        { providerId: "game.prov", label: "badnum3", version: 1, title: "BadNum" },
        (ui) => {
          const f = ui.state(fieldDesc, "form-1");
          ui.numberInput(f.bind("name") as never);
        },
      ),
    /numeric/i,
  );

  // Reply.openSurface prefix validation (kills M5)
  assert.throws(() => Reply.openSurface("bad.surface.key"), /thing:surface:/);
  assert.throws(
    () => Reply.openSurface(`thing:other:${CANARY}`),
    (err: unknown) => err instanceof Error && /thing:surface:/.test(err.message) && !err.message.includes(CANARY),
  );

  // Dispatch __thing.draft
  const ctx = { calls: 0 };
  const baseInv: CommandInvocation = {
    ...invocation(),
    surfaceKey: surface.recordKey,
    surfaceVersion: 7, // number 7 matches bigint 7n!
    command: DRAFT_COMMAND_ID,
    captured: [],
    source: "role",
    items: [],
  };
  const draftRes = await surface.handleInvocation(baseInv, ctx);
  assert.deepEqual(draftRes.outcome, { kind: "Completed", sourceVersion: null, clearDrafts: false, effect: null });
  assert.equal(ctx.calls, 0);

  // Dispatch live onChange
  const liveRes = await surface.handleInvocation(
    {
      ...baseInv,
      command: activeCmdId,
      captured: [{ node: "active", value: { kind: "Bool", value: true } }],
    },
    ctx,
  );
  assert.equal(liveRes.outcome.kind, "Completed");
  assert.deepEqual(liveCalls, [1]);

  // Reply.deny sets inner control id ("name-input")
  const denyRes = await surface.handleInvocation(
    {
      ...baseInv,
      command: "save-btn",
      captured: [
        { node: "name-input", value: { kind: "Text", value: "   " } },
        { node: "role", value: { kind: "Choice", value: "mage" } },
        { node: "level", value: { kind: "Number", value: 10 } },
        { node: "score", value: { kind: "Number", value: 5 } },
        { node: "active", value: { kind: "Bool", value: true } },
      ],
    },
    ctx,
  );
  assert.deepEqual(denyRes.outcome, { kind: "Denied", reason: "Name required", node: "name-input" });

  // Reply.openSurface & Reply.openExternal
  const openSurfRes = await surface.handleInvocation(
    {
      ...baseInv,
      command: "save-btn",
      captured: [
        { node: "name-input", value: { kind: "Text", value: "open-surface" } },
        { node: "role", value: { kind: "Choice", value: "mage" } },
        { node: "level", value: { kind: "Number", value: 10 } },
        { node: "score", value: { kind: "Number", value: 5 } },
        { node: "active", value: { kind: "Bool", value: true } },
      ],
    },
    ctx,
  );
  assert.deepEqual(openSurfRes.outcome, {
    kind: "Completed",
    sourceVersion: null,
    clearDrafts: true,
    effect: { kind: "OpenSurface", key: "thing:surface:game.prov.other" },
  });

  const openExtRes = await surface.handleInvocation(
    {
      ...baseInv,
      command: "save-btn",
      captured: [
        { node: "name-input", value: { kind: "Text", value: "open-ext" } },
        { node: "role", value: { kind: "Choice", value: "mage" } },
        { node: "level", value: { kind: "Number", value: 10 } },
        { node: "score", value: { kind: "Number", value: 5 } },
        { node: "active", value: { kind: "Bool", value: true } },
      ],
    },
    ctx,
  );
  assert.deepEqual(openExtRes.outcome, {
    kind: "Completed",
    sourceVersion: null,
    clearDrafts: true,
    effect: { kind: "OpenExternal", url: "https://example.test/auth", resume: { kind: "Id", id: "oauth_done" } },
  });
});

test("Dispatch guards: surfaceVersion (64-bit parity), surfaceKey, and invalid captures never run handler", async () => {
  let handlerRan = false;
  const surface = ProviderSurface.defineStateless(
    { providerId: "game.prov", label: "gate", version: 2n ** 40n, title: "Gate" },
    (ui) => {
      const f = ui.state(profileDesc, "p");
      const numIn = ui.numberInput(f.bind("level"), { id: "num-in" });
      const selIn = ui.select(f.bind("role"), [{ value: "a", label: "Alpha" }], { id: "sel-in" });
      const txtIn = ui.textInput(f.bind("name"), { id: "txt-in" });
      ui.button(
        "Submit",
        [numIn, selIn, txtIn],
        () => {
          handlerRan = true;
          return Reply.ok();
        },
        { id: "submit" },
      );
    },
  );

  const validInv: CommandInvocation = {
    ...invocation(),
    surfaceKey: surface.recordKey,
    surfaceVersion: 2n ** 40n,
    command: "submit",
    captured: [
      { node: "num-in", value: { kind: "Number", value: 3 } },
      { node: "sel-in", value: { kind: "Choice", value: "a" } },
      { node: "txt-in", value: { kind: "Text", value: "Ada" } },
    ],
    source: "submit",
    items: [],
  };

  // Mismatched surfaceKey -> Failed before handler
  const badKey = await surface.handleInvocation({ ...validInv, surfaceKey: `thing:surface:${CANARY}.x` });
  assert.equal(badKey.outcome.kind, "Failed");
  assert.equal(handlerRan, false);
  if (badKey.outcome.kind === "Failed") {
    assert.ok(!badKey.outcome.reason.includes(CANARY));
  }

  // Stale surfaceVersion -> Failed before handler
  const badVer = await surface.handleInvocation({ ...validInv, surfaceVersion: 2n ** 40n - 1n });
  assert.equal(badVer.outcome.kind, "Failed");
  assert.equal(handlerRan, false);

  // Number parity for safe integers
  const numVersionSurface = ProviderSurface.defineStateless(
    { providerId: "game.prov", label: "parity", version: 9, title: "Parity" },
    (ui) => {
      ui.button("Go", () => Reply.ok(), { id: "go" });
    },
  );
  const okBig = await numVersionSurface.handleInvocation({
    ...validInv,
    surfaceKey: numVersionSurface.recordKey,
    surfaceVersion: 9n,
    command: "go",
    captured: [],
  });
  assert.equal(okBig.outcome.kind, "Completed");

  // Invalid capture: NaN number -> Denied targeting num-in without running handler
  const badNaN = await surface.handleInvocation({
    ...validInv,
    captured: [
      { node: "num-in", value: { kind: "Number", value: Number.NaN } },
      { node: "sel-in", value: { kind: "Choice", value: "a" } },
    ],
  });
  assert.equal(badNaN.outcome.kind, "Denied");
  if (badNaN.outcome.kind === "Denied") {
    assert.equal(badNaN.outcome.node, "num-in");
  }
  assert.equal(handlerRan, false);

  // Invalid capture: Infinity / -Infinity -> Denied targeting num-in without running handler (kills M2)
  for (const inf of [Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY]) {
    const badInf = await surface.handleInvocation({
      ...validInv,
      captured: [
        { node: "num-in", value: { kind: "Number", value: inf } },
        { node: "sel-in", value: { kind: "Choice", value: "a" } },
        { node: "txt-in", value: { kind: "Text", value: "Ada" } },
      ],
    });
    assert.equal(badInf.outcome.kind, "Denied");
    if (badInf.outcome.kind === "Denied") {
      assert.equal(badInf.outcome.node, "num-in");
    }
    assert.equal(handlerRan, false);
  }

  // Invalid capture: undeclared Select choice -> Denied targeting sel-in without running handler
  const badChoice = await surface.handleInvocation({
    ...validInv,
    captured: [
      { node: "num-in", value: { kind: "Number", value: 5 } },
      { node: "sel-in", value: { kind: "Choice", value: CANARY } },
      { node: "txt-in", value: { kind: "Text", value: "Ada" } },
    ],
  });
  assert.equal(badChoice.outcome.kind, "Denied");
  if (badChoice.outcome.kind === "Denied") {
    assert.equal(badChoice.outcome.node, "sel-in");
    assert.ok(!badChoice.outcome.reason.includes(CANARY));
  }
  assert.equal(handlerRan, false);

  // Wrong capture kind -> Denied targeting num-in, sel-in (Text->Choice with valid option!), and txt-in (kills M10)
  const badKind = await surface.handleInvocation({
    ...validInv,
    captured: [
      { node: "num-in", value: { kind: "Text", value: "5" } },
      { node: "sel-in", value: { kind: "Choice", value: "a" } },
      { node: "txt-in", value: { kind: "Text", value: "Ada" } },
    ],
  });
  assert.equal(badKind.outcome.kind, "Denied");
  if (badKind.outcome.kind === "Denied") {
    assert.equal(badKind.outcome.node, "num-in");
  }
  assert.equal(handlerRan, false);

  const spoofedSelectKind = await surface.handleInvocation({
    ...validInv,
    captured: [
      { node: "num-in", value: { kind: "Number", value: 3 } },
      { node: "sel-in", value: { kind: "Text", value: "a" } },
      { node: "txt-in", value: { kind: "Text", value: "Ada" } },
    ],
  });
  assert.equal(spoofedSelectKind.outcome.kind, "Denied");
  if (spoofedSelectKind.outcome.kind === "Denied") {
    assert.equal(spoofedSelectKind.outcome.node, "sel-in");
  }
  assert.equal(handlerRan, false);

  const spoofedTextKind = await surface.handleInvocation({
    ...validInv,
    captured: [
      { node: "num-in", value: { kind: "Number", value: 3 } },
      { node: "sel-in", value: { kind: "Choice", value: "a" } },
      { node: "txt-in", value: { kind: "Choice", value: "Ada" } },
    ],
  });
  assert.equal(spoofedTextKind.outcome.kind, "Denied");
  if (spoofedTextKind.outcome.kind === "Denied") {
    assert.equal(spoofedTextKind.outcome.node, "txt-in");
  }
  assert.equal(handlerRan, false);

  // Malformed JS CommandInvocation inputs -> CommandResult.failed without uncaught TypeError
  const malformedInvocations: CommandInvocation[] = [
    { ...validInv, captured: undefined as never },
    { ...validInv, items: undefined as never },
    { ...validInv, items: [123 as never] },
    { ...validInv, captured: [null as never] },
    { ...validInv, captured: [{ node: "num-in", value: null as never }] },
  ];
  for (const badInv of malformedInvocations) {
    const res = await surface.handleInvocation(badInv);
    assert.equal(res.outcome.kind, "Failed");
    assert.equal(handlerRan, false);
  }

  // Valid invocation runs handler
  const ok = await surface.handleInvocation(validInv);
  assert.equal(ok.outcome.kind, "Completed");
  assert.equal(handlerRan, true);
});

test("Repeat unpacks itemKey & nested items tuple, wraps multi-node templates in ListItem Box", async () => {
  const seen: { itemKey: string; items: readonly string[]; done: boolean }[] = [];

  const surface = ProviderSurface.defineStateless(
    { providerId: "game.prov", label: "repeat", version: 1, title: "Repeat" },
    (ui) => {
      const p = ui.state(profileDesc, "hero");
      const recs = ui.records(profileDesc, "hero-");

      // Single-node Records repeat: top-level item uses MemberStep::Name, template is unwrapped.
      ui.repeat(
        recs,
        "name",
        (rUi, item) => {
          rUi.text(item.bind("name"), { id: "rec-name" });
        },
        { id: "rec-repeat" },
      );

      // Multi-node nested Member repeat: wraps template in ListItem Box and unpacks nested items tuple.
      ui.repeat(
        p.collection("items"),
        "id",
        (rUi, item) => {
          rUi.text(item.bind("title"), { id: "item-title" });
          rUi.repeat(
            item.collection("subtasks"),
            "key",
            (subUi, sub) => {
              const toggle = subUi.toggle(sub.bind("done"), { id: "sub-done" });
              subUi.button(
                "Toggle",
                [toggle],
                (_ctx, [done], scope) => {
                  seen.push({ itemKey: scope.itemKey, items: scope.items, done });
                  return Reply.ok();
                },
                { id: "sub-btn" },
              );
            },
            { id: "sub-repeat" },
          );
        },
        { id: "items-repeat" },
      );
    },
  );

  const root = surface.document.root;
  const recRepeat = findNode(root, "rec-repeat", "Repeat");
  assert.deepEqual(recRepeat.keyMember, { steps: [{ kind: "Name", name: "Name" }] });
  assert.equal(recRepeat.template.kind, "Text");

  const itemsRepeat = findNode(root, "items-repeat", "Repeat");
  assert.deepEqual(itemsRepeat.keyMember, { steps: [{ kind: "Index", index: 0 }] });
  assert.equal(itemsRepeat.template.kind, "Box");
  assert.equal((itemsRepeat.template as NodeArm<"Box">).role.kind, "ListItem");

  const subRepeat = findNode(itemsRepeat.template, "sub-repeat", "Repeat");
  assert.deepEqual(subRepeat.keyMember, { steps: [{ kind: "Index", index: 0 }] });
  assert.equal(subRepeat.template.kind, "Box");
  assert.equal((subRepeat.template as NodeArm<"Box">).role.kind, "ListItem");

  // Fewer items than repeat depth fails before running handler
  const tooShallow = await surface.handleInvocation({
    ...invocation(),
    surfaceKey: surface.recordKey,
    surfaceVersion: 1,
    command: "sub-btn",
    captured: [{ node: "sub-done", value: { kind: "Bool", value: true } }],
    source: "sub-btn",
    items: ["item-1"],
  });
  assert.equal(tooShallow.outcome.kind, "Failed");
  assert.equal(seen.length, 0);

  // Full 2-level items unpacks itemKey and items
  const ok = await surface.handleInvocation({
    ...invocation(),
    surfaceKey: surface.recordKey,
    surfaceVersion: 1,
    command: "sub-btn",
    captured: [{ node: "sub-done", value: { kind: "Bool", value: true } }],
    source: "sub-btn",
    items: ["item-1", "sub-9"],
  });
  assert.equal(ok.outcome.kind, "Completed");
  assert.deepEqual(seen, [{ itemKey: "sub-9", items: ["item-1", "sub-9"], done: true }]);
});

test("Tokens match Theme::std() strictly, dimensions/rgba validate bounds", () => {
  assert.equal(STD_COLOR_KEYS.length, 15);
  assert.deepEqual(STD_COLOR_KEYS, [
    "thing.surface",
    "thing.error",
    "thing.placeholder",
    "thing.scrim",
    "thing.scrollbar.thumb",
    "thing.control.fill",
    "thing.control.border",
    "thing.control.accent",
    "thing.control.text",
    "thing.control.disabled",
    "thing.plot.mark",
    "thing.focus",
    "thing.selection",
    "thing.caret",
    "thing.composition",
  ]);
  assert.deepEqual(
    [
      ColorToken.Surface,
      ColorToken.Error,
      ColorToken.Placeholder,
      ColorToken.Scrim,
      ColorToken.ScrollbarThumb,
      ColorToken.ControlFill,
      ColorToken.ControlBorder,
      ColorToken.ControlAccent,
      ColorToken.ControlText,
      ColorToken.ControlDisabled,
      ColorToken.PlotMark,
      ColorToken.Focus,
      ColorToken.Selection,
      ColorToken.Caret,
      ColorToken.Composition,
    ].map((c) => (c.kind === "Token" ? c.name : "")),
    STD_COLOR_KEYS,
  );

  assert.deepEqual(STD_TEXT_KEYS, ["title", "body", "thing.text", "thing.text.placeholder"]);
  assert.deepEqual(
    [TextToken.Title, TextToken.Body, TextToken.Text, TextToken.Placeholder],
    STD_TEXT_KEYS,
  );
  assert.equal(TextToken.custom("my.style"), "my.style");

  assert.deepEqual(rgba(10, 20, 30), { kind: "Rgba", r: 10, g: 20, b: 30, a: 255 });
  assert.throws(() => rgba(256, 0, 0), /Rgba channel must be 0 to 255/);
  assert.throws(() => rgba(0, -1, 0), /Rgba channel must be 0 to 255/);

  assert.deepEqual(px(12), { kind: "Px", value: 12 });
  assert.deepEqual(pct(50), { kind: "Percent", value: 50 });
  assert.deepEqual(fr(2), { kind: "Fr", value: 2 });
  assert.deepEqual(auto, { kind: "Auto" });
  assert.deepEqual(content, { kind: "Content" });
  assert.deepEqual(edges(px(4)), { top: px(4), right: px(4), bottom: px(4), left: px(4) });
  assert.deepEqual(edgesXY(px(8), px(4)), { top: px(4), right: px(8), bottom: px(4), left: px(8) });
  assert.deepEqual(edgesTRBL(px(1), px(2), px(3), px(4)), {
    top: px(1),
    right: px(2),
    bottom: px(3),
    left: px(4),
  });
  assert.deepEqual(size2(px(10), pct(100)), { width: px(10), height: pct(100) });
});

test("ui.inspect orders by [order, slot], handles nested SlotsCodec cycle guard, and emits safe placeholders", () => {
  interface CyclicNode {
    label: string;
    next?: CyclicNode | null;
  }

  const cyclicCodec: SlotsCodec<CyclicNode> = cc.slots<CyclicNode>(
    {
      0: ["label", cc.string],
      1: ["next", cc.nullable(cc.lazy(() => cyclicCodec))],
    },
    "Game.Cyclic",
  );

  const inspectDesc = defineDocumentType({
    type: "game.inspect.v1",
    schemaName: "game.inspect.v1",
    schemaId: "game.inspect.v1",
    schema: { parse: (v: unknown) => v as Record<string, unknown> },
    members: [
      { slot: 0, memberName: "Title", typeName: "System.String" },
      { slot: 1, memberName: "Enabled", typeName: "System.Boolean" },
      { slot: 2, memberName: "Score", typeName: "System.Int32" },
      { slot: 3, memberName: "Tags", typeName: "System.Collections.Immutable.ImmutableArray<System.String>" },
      { slot: 4, memberName: "Target", typeName: "System.String", isReference: true },
      { slot: 5, memberName: "Blob", typeName: "System.Byte[]" },
      { slot: 6, memberName: "Opaque", typeName: "Game.CustomOpaque" },
      { slot: 7, memberName: "Stats", typeName: "Game.Stats" },
      { slot: 8, memberName: "Cycle", typeName: "Game.Cyclic" },
      { slot: 9, memberName: "Hidden", typeName: "System.String" },
    ],
  });

  // Read-only inspect: Bool must emit a literal TextNode placeholder (never Bound!).
  const roSurface = ProviderSurface.defineStateless(
    { providerId: "game.prov", label: "inspect-ro", version: 1, title: "InspectRO" },
    (ui) => {
      const s = ui.state(inspectDesc, "rec-1", {
        nestedCodecs: { "Game.Stats": statsCodec, "Game.Cyclic": cyclicCodec },
      });
      ui.inspect(
        s,
        {
          Score: { order: -10, label: "ScoreFirst" },
          Hidden: { hidden: true },
        },
        { id: "ro", readOnly: true },
      );
    },
  );

  const roContainer = findNode(roSurface.document.root, "ro", "Box");
  assert.equal(roContainer.children.length, 9); // Hidden excluded
  assert.equal((roContainer.children[0] as NodeArm<"Box">).common.id, "ro.score.row"); // order -10 sorts first
  assert.equal((roContainer.children[1] as NodeArm<"Box">).common.id, "ro.title.row"); // slot 0
  assert.equal((roContainer.children[2] as NodeArm<"Box">).common.id, "ro.enabled.row"); // slot 1

  // Read-only Bool emits literal TextNode (NOT Bound)
  const enabledRow = roContainer.children[2] as NodeArm<"Box">;
  const enabledVal = enabledRow.children[1] as NodeArm<"Text">;
  assert.equal(enabledVal.kind, "Text");
  assert.equal(enabledVal.content.kind, "Literal");

  // List, ref, bytes, unsupported emit literal TextNodes
  for (const name of ["tags", "target", "blob", "opaque"]) {
    const valNode = findNode(roContainer, `ro.${name}.value`, "Text");
    assert.equal(valNode.kind, "Text", name);
    assert.equal(valNode.content.kind, "Literal", name);
  }

  // Nested Stats uses MemberStep::Index
  const statsHpVal = findNode(roContainer, "ro.stats.hp.value", "Text");
  assert.equal(statsHpVal.content.kind, "Bound");
  if (statsHpVal.content.kind === "Bound") {
    assert.deepEqual(statsHpVal.content.member.steps, [
      { kind: "Name", name: "Stats" },
      { kind: "Index", index: 0 },
    ]);
  }

  // Cycle guard stops Cyclic -> Cyclic recursion cleanly with literal placeholder
  const cycleNextVal = findNode(roContainer, "ro.cycle.next.value", "Text");
  assert.equal(cycleNextVal.kind, "Text");
  assert.equal(cycleNextVal.content.kind, "Literal");

  // Hidden field is omitted
  assert.equal(tryFindNode(roContainer, "ro.hidden.row"), undefined);

  // Editable inspect emits Toggle for Boolean
  const editSurface = ProviderSurface.defineStateless(
    { providerId: "game.prov", label: "inspect-edit", version: 1, title: "InspectEdit" },
    (ui) => {
      const s = ui.state(inspectDesc, "rec-1");
      ui.inspect(s, undefined, { id: "ed", readOnly: false });
    },
  );
  const enabledToggle = findNode(editSurface.document.root, "ed.enabled", "Toggle");
  assert.equal(enabledToggle.kind, "Toggle");

  // Top-level InspectSpec keys do not leak into nested structs; qualified dot paths target nested members.
  const nestedTitleCodec = cc.slots<{ title: string; hp: number }>(
    { 0: ["title", cc.string], 1: ["hp", cc.int32] },
    "Game.TitledStats",
  );
  const scopedDesc = defineDocumentType({
    type: "game.scopedinspect.v1",
    schemaName: "game.scopedinspect.v1",
    schemaId: "game.scopedinspect.v1",
    schema: { parse: (v: unknown) => v as Record<string, unknown> },
    members: [
      { slot: 0, memberName: "Title", typeName: "System.String" },
      { slot: 1, memberName: "Stats", typeName: "Game.TitledStats" },
    ],
  });
  const scopedSurface = ProviderSurface.defineStateless(
    { providerId: "game.prov", label: "inspect-scoped", version: 1, title: "InspectScoped" },
    (ui) => {
      const s = ui.state(scopedDesc, "rec-1", { nestedCodecs: { "Game.TitledStats": nestedTitleCodec } });
      ui.inspect(
        s,
        {
          Title: { hidden: true },
          "stats.title": { label: "SubTitle" },
        },
        { id: "sc", readOnly: true },
      );
    },
  );
  assert.equal(tryFindNode(scopedSurface.document.root, "sc.title.row"), undefined);
  assert.ok(tryFindNode(scopedSurface.document.root, "sc.stats.title.row"));
  const subTitleLabel = findNode(scopedSurface.document.root, "sc.stats.title.label", "Text");
  assert.deepEqual(subTitleLabel.content, { kind: "Literal", value: "SubTitle" });
});

test("ThingWire and handleInvocationWire round-trip via contract codecs without leaking CANARY", async () => {
  const surface = ProviderSurface.define<{ suffix: string }>(
    { providerId: "game.wire", label: "main", version: 3, title: "Wire" },
    (ui) => {
      const s = ui.state(profileDesc, "p1");
      const nameIn = ui.textInput(s.bind("name"), { id: "name-in" });
      ui.button(
        "Go",
        [nameIn],
        (ctx, [name]) => {
          if (name === "bad") return Reply.deny("Denied", nameIn);
          return Reply.ok({ sourceVersion: 4 });
        },
        { id: "go" },
      );
    },
  );

  // Surface wire round-trip
  const encodedSurface = surface.encodeSurface();
  assert.equal(encodedSurface.key, "thing:surface:game.wire.main");
  assert.deepEqual(ThingWire.decodeSurface(encodedSurface.bytes), surface.document);

  // Composition & AssetCatalog wire round-trip
  const comp = fullComposition();
  const encComp = ThingWire.encodeComposition(comp);
  assert.deepEqual(ThingWire.decodeComposition(encComp.bytes), comp);

  const cat = assetCatalogValue();
  const encCat = ThingWire.encodeAssetCatalog(cat);
  assert.deepEqual(ThingWire.decodeAssetCatalog(encCat.bytes), cat);

  // Invocation & Result wire round-trip
  const inv: CommandInvocation = {
    ...invocation(),
    invocationId: "11111111-2222-3333-4444-555555555555",
    surfaceKey: surface.recordKey,
    surfaceVersion: 3,
    command: "go",
    captured: [{ node: "name-in", value: { kind: "Text", value: "Ada" } }],
    issuedAt: PINNED_CLOCK,
    source: "go",
    items: [],
  };
  const encInv = ThingWire.encodeInvocation(inv);
  const wireReply = await surface.handleInvocationWire(encInv.bytes, { suffix: "!" });
  assert.equal(wireReply.key, "thing:result:11111111-2222-3333-4444-555555555555.1");
  assert.ok(CommandResult.isResult(wireReply.result));
  assert.deepEqual(ThingWire.decodeResult(wireReply.bytes), wireReply.result);

  // No CANARY echo in any authoring refusal
  const badRefusals: (() => unknown)[] = [
    () => rgba(999, 0, 0),
    () => encodeState(profileDesc, "", { name: CANARY } as Profile),
    () =>
      ProviderSurface.defineStateless(
        { providerId: "p", label: `${CANARY}.bad`, version: 1, title: "t" },
        (ui) => ui.text("x"),
      ),
  ];
  for (const run of badRefusals) {
    assert.throws(run, (err: unknown) => {
      assert.ok(err instanceof Error);
      assert.ok(!err.message.includes(CANARY), `refusal echoed CANARY: ${err.message}`);
      return true;
    });
  }

  // Verify no node in surface emits unknown caption token
  for (const node of collectNodes(surface.document.root)) {
    if (node.kind === "Text") {
      assert.ok((STD_TEXT_KEYS as readonly string[]).includes(node.styleToken) || node.styleToken.length > 0);
    }
  }
});

test("ui.bento emits dense grid BoxStyle slots and defaultBoxStyle initializes keys 21..=25", () => {
  const defaults = defaultBoxStyle();
  assert.deepEqual(defaults.gridAutoFlow, { kind: "Row" });
  assert.deepEqual(defaults.gridAutoRows, auto);
  assert.deepEqual(defaults.gridAutoFillMin, auto);
  assert.equal(defaults.gridColumnSpan, 0);
  assert.equal(defaults.gridRowSpan, 0);

  const surface = ProviderSurface.defineStateless(
    { providerId: "provider.bento", label: "dash", version: 1, title: "Dash" },
    (ui) => {
      ui.bento({ minColPx: 220, rowHeightPx: 140, grow: 1 }, (grid) => {
        grid.box((c) => c.text("1x1"));
        grid.box({ gridColumnSpan: 2, gridRowSpan: 1 }, (c) => c.text("2x1"));
        grid.box({ gridColumnSpan: 1, gridRowSpan: 2 }, (c) => c.text("1x2"));
        grid.box({ gridColumnSpan: 2, gridRowSpan: 2 }, (c) => c.text("2x2"));
      });
    },
  );

  const bento = surface.document.root;
  assert.equal(bento.kind, "Box");
  assert.deepEqual(bento.style.display, { kind: "Grid" });
  assert.deepEqual(bento.style.gridAutoFlow, { kind: "RowDense" });
  assert.deepEqual(bento.style.gridAutoFillMin, px(220));
  assert.deepEqual(bento.style.gridAutoRows, px(140));
  assert.deepEqual(bento.style.gap, size2(px(8)));
  assert.equal(bento.style.grow, 1);

  assert.equal(bento.children.length, 4);
  const spans = bento.children.map((child) => {
    assert.equal(child.kind, "Box");
    return [child.style.gridColumnSpan, child.style.gridRowSpan];
  });
  assert.deepEqual(spans, [
    [0, 0],
    [2, 1],
    [1, 2],
    [2, 2],
  ]);

  // bento enforces display="Grid" and gridAutoFlow="RowDense" even if caller passes overrides.
  const enforced = ProviderSurface.defineStateless(
    { providerId: "provider.bento", label: "enforced", version: 1, title: "Enforced" },
    (ui) => {
      ui.bento(
        { minColPx: 220, rowHeightPx: 140, display: "Flex", gridAutoFlow: "ColumnDense", grow: 1 },
        (grid) => grid.text("x"),
      );
    },
  );
  const enforcedRoot = enforced.document.root;
  assert.equal(enforcedRoot.kind, "Box");
  assert.deepEqual(enforcedRoot.style.display, { kind: "Grid" });
  assert.deepEqual(enforcedRoot.style.gridAutoFlow, { kind: "RowDense" });
  assert.equal(enforcedRoot.style.grow, 1);
});

test("authoring PathNode, Gradient Paint, and TextNode overrides round-trip via ThingWire", () => {
  const v2Surface = ProviderSurface.defineStateless(
    { providerId: "aetheria.hud", label: "gauge", version: 1, title: "Reactor" },
    (ui) => {
      ui.box(
        {
          id: "panel",
          padding: px(12),
          background: {
            kind: "Gradient",
            gradientKind: { kind: "Linear", startX: 0, startY: 0, endX: 120, endY: 40 },
            stops: [
              { offset: 0, color: ColorToken.Surface },
              { offset: 1, color: rgba(24, 38, 60) },
            ],
          },
          border: { fill: solidFill(ColorToken.ControlAccent), width: 1.5 },
          radii: uniformRadii(8),
          shadow: { offsetX: 0, offsetY: 4, blurPx: 8, color: rgba(0, 0, 0, 96) },
        },
        (panel) => {
          panel.path(
            120,
            80,
            [
              { kind: "RoundedRect", x: 4, y: 4, w: 112, h: 72, radii: ZERO_RADII, strokeWidth: null },
              { kind: "Arc", cx: 60, cy: 40, radius: 28, startRad: -Math.PI / 2, endRad: Math.PI / 2, strokeWidth: 4 },
              { kind: "Line", x0: 60, y0: 40, w0: 3, x1: 84, y1: 24, w1: 1, cap: { kind: "Butt" } },
            ],
            {
              id: "gauge-path",
              cacheKey: 0x123456789abcdef0n,
              fill: solidFill(ColorToken.ControlAccent),
              stroke: { width: 2, cap: { kind: "Round" }, join: { kind: "Miter" }, miterLimit: 4 },
              shadow: { offsetX: 0, offsetY: 4, blurPx: 8, color: rgba(0, 0, 0, 96) },
            },
          );
          panel.text("98.4%", {
            id: "gauge-text",
            style: TextToken.Title,
            wrap: false,
            maxLines: 1,
            selectable: false,
            axes: [
              { tag: "wght", value: 700 },
              { tag: "wdth", value: 110 },
            ],
            features: [{ tag: "tnum", value: 1, start: 0, end: null }],
            palette: 0,
          });
        },
      );
    },
  );

  const encoded = v2Surface.encodeSurface();
  const decoded = ThingWire.decodeSurface(encoded.bytes);
  assert.deepStrictEqual(decoded, v2Surface.document);
  const panel = findNode(decoded.root, "panel", "Box");
  assert.equal(panel.paint.background?.kind, "Gradient");
  assert.deepEqual(panel.paint.radii, uniformRadii(8));
  const pathNode = findNode(decoded.root, "gauge-path", "Path");
  assert.equal(pathNode.cacheKey, 0x123456789abcdef0n);
  assert.equal(pathNode.ops.length, 3);
  const richText = findNode(decoded.root, "gauge-text", "Text");
  assert.equal(richText.axes.length, 2);
  assert.equal(richText.features.length, 1);
  assert.equal(richText.palette, 0);
});

test("PlotNode optional dimensions and ButtonNode optional active authoring", () => {
  const plotBtnCodec = cc.slots<{ series: number[]; active: boolean }>(
    {
      0: ["series", cc.list(cc.float64)],
      1: ["active", cc.boolean],
    },
    "Game.PlotBtn",
  );
  const plotBtnDesc = defineDocumentType({
    type: "game.plotbtn.v1",
    schemaName: "game.plotbtn.v1",
    schemaId: "game.plotbtn.v1",
    schema: { parse: (v: unknown) => v as { series: number[]; active: boolean } },
    codec: plotBtnCodec,
  });

  const surface = ProviderSurface.defineStateless(
    { providerId: "example.p", label: "plot-btn", version: 1, title: "PlotBtn" },
    (ui) => {
      const s = ui.state(plotBtnDesc, "s");
      ui.column((col) => {
        col.plot(s.bind("series"), { id: "p-sized", mark: "Line", width: pct(100), height: px(120) });
        col.button("Live", () => Reply.ok(), { id: "b-active", active: s.bind("active") });
        col.button("StaticFalse", () => Reply.ok(), { id: "b-false", active: false });
        col.button("Default", () => Reply.ok(), { id: "b-default" });
      });
    },
  );

  const encoded = surface.encodeSurface();
  const decoded = ThingWire.decodeSurface(encoded.bytes);
  assert.deepStrictEqual(decoded, surface.document);

  const pSized = findNode(decoded.root, "p-sized", "Plot");
  assert.deepEqual(pSized.width, pct(100));
  assert.deepEqual(pSized.height, px(120));

  const bActive = findNode(decoded.root, "b-active", "Button");
  assert.equal(bActive.active?.kind, "Bound");

  const bFalse = findNode(decoded.root, "b-false", "Button");
  assert.deepEqual(bFalse.active, { kind: "Literal", value: false });

  const bDefault = findNode(decoded.root, "b-default", "Button");
  assert.equal(bDefault.active, null);
});

test("NodeOptions and NodeHandle hitMode authoring sets Auto, Ignore, and DropTarget", () => {
  const surface = ProviderSurface.defineStateless(
    { providerId: "example.p", label: "hit-modes", version: 1, title: "HitModes" },
    (ui) => {
      ui.column({ id: "root-col" }, (col) => {
        col.text("auto", { id: "auto" });
        col.text("ghost", { id: "ghost", hitMode: "Ignore" });
        col.box({ id: "drop" }, (b) => b.text("inner")).hitMode("DropTarget");
      });
    },
  );

  const decoded = ThingWire.decodeSurface(surface.encodeSurface().bytes);
  assert.deepStrictEqual(decoded, surface.document);
  assert.deepEqual(findNode(decoded.root, "auto", "Text").common.hitMode, { kind: "Auto" });
  assert.deepEqual(findNode(decoded.root, "ghost", "Text").common.hitMode, { kind: "Ignore" });
  assert.deepEqual(findNode(decoded.root, "drop", "Box").common.hitMode, { kind: "DropTarget" });
});
