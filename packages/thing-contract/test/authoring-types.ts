// Compile-time authoring type tests, compiled by tsconfig.test.json: every @ts-expect-error line must fail to
// compile, or the build fails.
import { codecs as cc, defineDocumentType } from "@gamecult/cultcache-ts";
import type { CommandInvocation } from "@gamecult/thing-contract";
import {
  ProviderSurface,
  Reply,
  TextToken,
  type BoundValue,
  type CultDocumentDescriptor,
  type FieldPath,
  type FormattedBind,
  type PathValue,
} from "@gamecult/thing-contract/authoring";

interface Deep5 {
  a: {
    b: {
      c: {
        d: {
          e: string;
        };
      };
    };
  };
}

// D=4 compiles at 1..4 steps and fails at 5 steps.
export const d1: FieldPath<Deep5> = "a";
export const d2: FieldPath<Deep5> = "a.b";
export const d3: FieldPath<Deep5> = "a.b.c";
export const d4: FieldPath<Deep5> = "a.b.c.d";
// @ts-expect-error depth 5 exceeds D=4 cap
export const d5: FieldPath<Deep5> = "a.b.c.d.e";

// Cyclic and mutually cyclic interfaces compile without TS2589.
interface TreeNode {
  label: string;
  parent?: TreeNode | null;
  children: TreeNode[];
}

interface CycleA {
  val: number;
  b?: CycleB;
}

interface CycleB {
  text: string;
  a?: CycleA;
}

export const treeLabel: FieldPath<TreeNode> = "label";
export const treeParent: FieldPath<TreeNode> = "parent";
export const treeParentLabel: FieldPath<TreeNode> = "parent.label";
export const treeChildLabel: FieldPath<TreeNode> = "children.0.label";
// @ts-expect-error cycle guard stops self-recursion past second hop
export const treeParentParentLabel: FieldPath<TreeNode> = "parent.parent.label";

export const mutualA: FieldPath<CycleA> = "b.a.val";
// @ts-expect-error cycle guard stops mutual cycle past seen type
export const mutualCycle: FieldPath<CycleA> = "b.a.b.a";

// BuiltinLeaf guards prevent prototype property leakage.
interface WithBuiltins {
  blob: Uint8Array;
  createdAt: Date;
  pattern: RegExp;
  err: Error;
  map: Map<string, number>;
  set: Set<string>;
  fn: () => void;
  pair: [string, { score: number }];
  opt?: { flag: boolean | null };
}

export const bBlob: FieldPath<WithBuiltins> = "blob";
export const bDate: FieldPath<WithBuiltins> = "createdAt";
export const bPair0: FieldPath<WithBuiltins> = "pair.0";
export const bPair1Score: FieldPath<WithBuiltins> = "pair.1.score";
export const bOptFlag: FieldPath<WithBuiltins> = "opt.flag";

// @ts-expect-error Uint8Array is a BuiltinLeaf
export const badBlobProp: FieldPath<WithBuiltins> = "blob.byteLength";
// @ts-expect-error Date is a BuiltinLeaf
export const badDateProp: FieldPath<WithBuiltins> = "createdAt.getTime";
// @ts-expect-error Map is a BuiltinLeaf
export const badMapProp: FieldPath<WithBuiltins> = "map.size";
// @ts-expect-error function property is excluded
export const badFnProp: FieldPath<WithBuiltins> = "fn";
// @ts-expect-error tuple index out of bounds
export const badTupleIdx: FieldPath<WithBuiltins> = "pair.2";
// @ts-expect-error nonexistent property
export const badMissingProp: FieldPath<WithBuiltins> = "doesNotExist";

// PathValue preserves exact leaf types including null/undefined.
export const pvPair0: PathValue<WithBuiltins, "pair.0"> = "ok";
export const pvOptFlagNull: PathValue<WithBuiltins, "opt.flag"> = null;
export const pvOptFlagUndef: PathValue<WithBuiltins, "opt.flag"> = undefined;
// @ts-expect-error number is not assignable to string leaf
export const badPv: PathValue<WithBuiltins, "pair.0"> = 123;

interface HeroState {
  name: string;
  nickname: string | null;
  level: number;
  elapsed: bigint;
  active: boolean;
  items: { id: string; title: string }[];
}

const heroDesc = defineDocumentType({
  type: "game.hero.v1",
  schemaName: "game.hero.v1",
  schemaId: "game.hero.v1",
  schema: { parse: (v: unknown) => v as HeroState },
  members: [
    { slot: 0, memberName: "Name", typeName: "System.String" },
    { slot: 1, memberName: "Nickname", typeName: "System.String" },
    { slot: 2, memberName: "Level", typeName: "System.Int32" },
    { slot: 3, memberName: "Elapsed", typeName: "System.Int64" },
    { slot: 4, memberName: "Active", typeName: "System.Boolean" },
    { slot: 5, memberName: "Items", typeName: "System.Collections.Generic.List<Game.Item>" },
  ],
});

interface AppCtx {
  readonly userId: string;
}

declare const inv: CommandInvocation;
declare const numBind: BoundValue<number>;
declare const strBind: BoundValue<string>;
declare const boolBind: BoundValue<boolean>;
declare const formattedBind: FormattedBind;

// Format method this-type constraints.
export const okNumFmt: FormattedBind = numBind.format({ precision: 1 });
export const okDurFmt: FormattedBind = numBind.formatDuration();
export const okTsNumFmt: FormattedBind = numBind.formatTimestamp();
export const okTsStrFmt: FormattedBind = strBind.formatTimestamp();
export const okAffixFmt: FormattedBind = strBind.formatAffix("[", "]");

// @ts-expect-error string BoundValue cannot call .format()
export const badStrNumFmt = strBind.format();
// @ts-expect-error number BoundValue cannot call .formatAffix()
export const badNumAffixFmt = numBind.formatAffix("$");
// @ts-expect-error boolean BoundValue cannot call .format()
export const badBoolFmt = boolBind.format();
// @ts-expect-error boolean BoundValue cannot call .formatDuration()
export const badBoolDur = boolBind.formatDuration();

const itemCodec = cc.slots<{ id: string; title: string }>(
  { 0: ["id", cc.string], 1: ["title", cc.string] },
  "Game.Item",
);

const contextSurface = ProviderSurface.define<AppCtx>(
  { providerId: "test.prov", label: "main", version: 1, title: "Hero" },
  (ui) => {
    const hero = ui.state(heroDesc, "hero", { nestedCodecs: { "Game.Item": itemCodec } });

    // Valid UiText binds: string literal, BoundValue<string>, BoundValue<string | null>, FormattedBind.
    ui.text("Static");
    ui.text(hero.bind("name"));
    ui.text(hero.bind("nickname"));
    ui.text(hero.bind("level").format({ precision: 0 }));
    ui.text(hero.bind("elapsed").formatDuration());
    ui.text(hero.bind("name").formatAffix("> ", " <"));

    // @ts-expect-error invalid field path rejected
    hero.bind("missingField");

    // @ts-expect-error unformatted number BoundValue rejected by ui.text
    ui.text(hero.bind("level"));
    // @ts-expect-error unformatted bigint BoundValue rejected by ui.text
    ui.text(hero.bind("elapsed"));
    // @ts-expect-error unformatted boolean BoundValue rejected by ui.text
    ui.text(hero.bind("active"));

    // @ts-expect-error arbitrary string rejected as TextToken
    ui.text("Bad token", { style: "not-a-std-token" });
    ui.text("Custom token", { style: TextToken.custom("app.badge") });

    // @ts-expect-error FormattedBind rejected by slider
    ui.slider(formattedBind, { min: 0, max: 100 });
    // @ts-expect-error FormattedBind rejected by toggle
    ui.toggle(formattedBind);
    // @ts-expect-error BoundValue<string> rejected by slider
    ui.slider(hero.bind("name"), { min: 0, max: 100 });
    // @ts-expect-error BoundValue<number> rejected by toggle
    ui.toggle(hero.bind("level"));

    // Variadic tuple capture inference without casts.
    const nameIn = ui.textInput(hero.bind("name"));
    const levelIn = ui.slider(hero.bind("level"), { min: 1, max: 99 });
    const activeIn = ui.toggle(hero.bind("active"));
    const classIn = ui.select(hero.bind("name"), [{ value: "a", label: "A" }]);
    const numDirectIn = ui.numberInput(hero.bind("level"), { precision: 1 });
    const numLitIn = ui.numberInput(42);
    const boundSelectIn = ui.select(hero.bind("name"), {
      collection: hero.collection("items"),
      valueMember: "id",
      labelMember: "title",
    });
    void [numDirectIn, numLitIn, boundSelectIn];

    // NumberInput rejects non-numeric / formatted initials and unit/percent options.
    // @ts-expect-error literal string rejected by numberInput
    ui.numberInput("42");
    // @ts-expect-error string BoundValue rejected by numberInput
    ui.numberInput(hero.bind("name"));
    // @ts-expect-error formatDuration FormattedBind rejected by numberInput
    ui.numberInput(hero.bind("elapsed").formatDuration());
    // @ts-expect-error formatAffix FormattedBind rejected by numberInput
    ui.numberInput(hero.bind("name").formatAffix("$"));
    // @ts-expect-error FormattedBind with unit rejected by numberInput
    ui.numberInput(hero.bind("level").format({ precision: 1, unit: "pts" }));
    // @ts-expect-error unit option rejected on numberInput
    ui.numberInput(hero.bind("level"), { unit: "pts" });
    // @ts-expect-error percent option rejected on numberInput
    ui.numberInput(hero.bind("level"), { percent: true });

    // BoundSelectOptions preserves FieldPath<TItem> on valueMember and labelMember.
    ui.select(hero.bind("name"), {
      collection: hero.collection("items"),
      // @ts-expect-error invalid valueMember rejected at compile time
      valueMember: "nonexistentValue",
      labelMember: "title",
    });
    ui.select(hero.bind("name"), {
      collection: hero.collection("items"),
      valueMember: "id",
      // @ts-expect-error invalid labelMember rejected at compile time
      labelMember: "nonexistentLabel",
    });

    ui.button("Save", [nameIn, levelIn, activeIn, classIn], (ctx, [n, l, a, c], scope) => {
      const checkUser: string = ctx.userId;
      const checkName: string = n;
      const checkLevel: number = l;
      const checkActive: boolean = a;
      const checkClass: string = c;
      const checkTopItems: readonly [] = scope.items;
      const checkTopKey: undefined = scope.itemKey;
      // @ts-expect-error number is not assignable to inferred string capture
      const badCapture: number = n;
      void [checkUser, checkName, checkLevel, checkActive, checkClass, checkTopItems, checkTopKey, badCapture];
      return Reply.ok();
    });

    ui.repeat(hero.collection("items"), "id", (rUi, item) => {
      rUi.text(item.bind("title"));
      rUi.button("Pick", [], (ctx, [], scope) => {
        const key: string = scope.itemKey;
        const keys: readonly [string] = scope.items;
        // @ts-expect-error 1-level repeat does not have a 2-tuple of items
        const twoKeys: readonly [string, string] = scope.items;
        void [ctx, key, keys, twoKeys];
        return Reply.ok();
      });
    });
  },
);

const statelessSurface = ProviderSurface.defineStateless(
  { providerId: "test.prov", label: "stateless", version: 1, title: "Stateless" },
  (ui) => {
    ui.text("Ready");
    ui.button("Ping", (_ctx, scope) => {
      void scope;
      return Reply.ok();
    });
  },
);

// Context surface requires ctx; stateless forbids extra ctx.
export const ctxCall = contextSurface.handleInvocation(inv, { userId: "u1" });
// @ts-expect-error context surface requires ctx argument
export const badMissingCtx = contextSurface.handleInvocation(inv);

export const statelessCall = statelessSurface.handleInvocation(inv);
// @ts-expect-error stateless surface takes no ctx argument
export const badExtraCtx = statelessSurface.handleInvocation(inv, { userId: "u1" });

// Descriptor without explicit schema uses explicit type arg cleanly.
export const descCheck: CultDocumentDescriptor<{ count: number }> = {
  type: "test.count.v1",
  schemaName: "test.count.v1",
  schemaId: "test.count.v1",
  members: [{ slot: 0, memberName: "Count", typeName: "System.Int32" }],
};
