# 2. Build a Provider

To put a screen on a Thing host, you write a **Provider** that publishes `SurfaceDocument`s, updates state records, and answers user commands. This guide walks through those steps in Rust (`thing-contract`) and C# (`GameCult.Thing.Contract`), followed by a TypeScript (`@gamecult/thing-contract`) example.

## Wire rules every provider follows

The contract libraries enforce these rules on both object construction and MessagePack decoding:

- **Keys follow fixed prefixes:**
  - Surface: `thing:surface:<providerId>.<label>` (`SurfaceDocument::record_key` / `RecordKey`)
  - Composition: `thing:composition:<publisher>.<name>.v<version>`
  - Command invocation: `thing:invocation:<invocationId>`
  - Command result: `thing:result:<invocationId>.<seq>`
  - Asset catalog: `thing:asset_catalog:<providerId>.<catalogId>`
- **`Segment` names (`label`, `name`, `catalog_id`) must be non-empty and contain no `.` character.** Provider IDs may contain dots (such as `"game.chars"`), so keeping dots out of the trailing segment makes every record key split unambiguously at the final dot.
- **`Version` and `Count` are signed 64-bit / 32-bit integers that must be `>= 0`.**
- **`Seq` on `CommandResult` must be `>= 1`.** Each reply for a single invocation increments `seq` (`1`, `2`, `3`, ...).
- **Infallible ID wrappers vs. checked domain values:** `ProviderId::new`, `SchemaId::new`, `RecordKey::new`, `NodeId::new`, and `CommandId::new` are unchecked string wrappers, while `Segment::new`, `Version::new`, `Count::new`, and `Seq::new` validate their inputs at runtime and return `Result<_, DomainError>` (which is why Rust code uses `?` on them).
- **`CommandResult` can only be constructed through its four factories** (`pending`, `completed`, `denied`, `failed`), preventing invalid string statuses.

Thing's wire layer delegates MessagePack framing and schema registration to `CultCache` (from `CultLib`). `CultCache` encodes records into positional MessagePack arrays, refuses payloads nested deeper than 256 containers, and exports field-slot catalogs so hosts can decode your state records without sharing compiled Rust or C# structs.

## Step 1: Define your state record

Live values (names, numbers, flags, lists) live in your own state records so changing a value updates only that small record without republishing the full UI tree.

A state record has one requirement: **its CultCache entry `type` and `schema` strings must be identical**, because `thing-state` identifies a record's schema from its CultCache entry type.

### Rust (`cultcache-rs`)

```rust
use cultcache_rs::DatabaseEntry;

#[derive(Clone, Debug, PartialEq, DatabaseEntry)]
#[cultcache(type = "game.chars.profile.v1", schema = "game.chars.profile.v1")]
pub struct CharacterProfile {
    #[cultcache(key = 0)]
    pub name: String,
    #[cultcache(key = 1)]
    pub class: String,
    #[cultcache(key = 2)]
    pub level: i64,
}
```

Note on member names: `#[derive(DatabaseEntry)]` publishes Rust `snake_case` field names into the CultCache schema catalog in `PascalCase` (`"Name"`, `"Class"`, `"Level"`). Your `Bind` paths must match those catalog names with exact casing.

### C# (`GameCult.Caching`)

```csharp
using GameCult.Caching;
using MessagePack;

[CultDocument("game.chars.profile.v1", "game.chars.profile.v1")]
[MessagePackObject]
public sealed class CharacterProfile
{
    [Key(0)] public string Name { get; }
    [Key(1)] public string Class { get; }
    [Key(2)] public long Level { get; }

    public CharacterProfile(string name, string @class, long level)
    {
        Name = name;
        Class = @class;
        Level = level;
    }
}
```

Before sending state bytes to a host, serialize your state record with `CultCache` and export its field-slot list (`SchemaCatalogMember` in Rust, `DeclaredMembers` in C#) so hosts know which array slot holds `"Name"`, `"Class"`, and `"Level"`:

```rust
// Rust: encode state payload and export its schema member rows
use cultcache_rs::{CultCache, DatabaseEntry, SchemaCatalogMember};

pub fn encode_profile(key: &str, profile: &CharacterProfile) -> anyhow::Result<Vec<u8>> {
    let mut cache = CultCache::new();
    cache.register_entry_type::<CharacterProfile>()?;
    let (envelope, _) = cache.prepare_entry(key, profile)?;
    Ok(envelope.payload)
}

pub fn profile_schema_members() -> Vec<SchemaCatalogMember> {
    CharacterProfile::schema_members()
}
```

```csharp
// C#: encode state payload and export its schema member descriptors
using System.Collections.Generic;
using GameCult.Caching;
using GameCult.Caching.MessagePack;

var stateRegistry = CultDocumentRegistry.ForTypes(new[] { typeof(CharacterProfile) });
var profile = new CharacterProfile("Aria", "scout", 5);
byte[] stateBytes = CultDocumentMessagePackSerialization.SerializeUntyped(
    profile, typeof(CharacterProfile), stateRegistry);

IReadOnlyList<CultDocumentMemberView> stateMembers =
    stateRegistry.GetRequired<CharacterProfile>().DeclaredMembers;
```

## Step 2: Build and publish a `SurfaceDocument`

Let's build the "Rename Character" surface from [Mental Model](01-mental-model.md): a vertical box showing the current level (bound with a number format), a `TextInput` for the character's name, a `Select` dropdown for the character's class, and a `Button` that asks for confirmation and captures both inputs.

Four shared building blocks appear throughout the code below:
- **`NodeCommon`** attaches to every `Node` and sets its unique `id`, a `BoolSource` visibility expression (`BoolSource::Literal` or a `Bind`), and an optional accessibility label (`a11y_label`).
- **`TextSource` and `BoolSource`** let a field hold either a constant `Literal` string/boolean, a `Bound` pointer into a state record, or a `Param` placeholder inside a reusable composition.

Two structures connect nodes to live state and user actions:
- **`Bind`** points a node field at `(provider, schema, key)`, a `MemberPath` (`"Name"`, `"Class"`, `"Level"`), and an optional `Format` such as `Format::Number` for numbers or timestamps.
- **`CommandDecl`** sits in `SurfaceDocument.commands` and defines each command `id`, the list of input node IDs to snapshot (`captures`), and an optional `confirm` prompt string shown before sending.

### Rust (`thing_contract`)

```rust
use cultcache_rs::{CultCache, CultCacheRegistry};
use thing_contract::*;

fn px(v: f64) -> Dimension {
    Dimension::Px(Scalar { value: v })
}

fn edges(all: Dimension) -> Edges {
    Edges { top: all.clone(), right: all.clone(), bottom: all.clone(), left: all }
}

fn common(id: &str) -> NodeCommon {
    NodeCommon {
        id: NodeId::new(id),
        visible: BoolSource::Literal(BoolLiteral { value: true }),
        a11y_label: None,
    }
}

fn default_box_style(width: Dimension, height: Dimension) -> BoxStyle {
    BoxStyle {
        display: Display::Flex,
        direction: Direction::Column,
        wrap: Wrap::NoWrap,
        gap: Size2 { width: px(8.0), height: px(8.0) },
        padding: edges(px(12.0)),
        margin: edges(px(0.0)),
        size: Size2 { width, height },
        min_size: Size2 { width: px(0.0), height: px(0.0) },
        max_size: Size2 { width: Dimension::Auto, height: Dimension::Auto },
        position: Position::Relative,
        inset: edges(Dimension::Auto),
        overflow: Overflow::Visible,
        align_items: ItemAlign::Stretch,
        align_self: ItemAlign::Auto,
        align_content: ContentAlign::Start,
        justify_content: ContentAlign::Start,
        grow: 0.0,
        shrink: 1.0,
        basis: Dimension::Auto,
        grid_columns: vec![],
        grid_rows: vec![],
    }
}

pub fn build_profile_surface() -> Result<SurfaceDocument, DomainError> {
    let profile_ref = |member: &str, format: Option<Format>| Bind {
        source: StateSource::Record(StateRef {
            provider: None, // Defaults to this surface's provider_id ("game.chars").
            schema: SchemaId::new("game.chars.profile.v1"),
            key: RecordKey::new("hero-1"),
        }),
        member: MemberPath {
            steps: vec![MemberStep::Name(MemberName { name: member.into() })],
        },
        format,
    };

    let heading = Node::Text(TextNode {
        common: common("title"),
        content: TextSource::Literal(TextLiteral { value: "Rename Character".into() }),
        style_token: "title".into(),
        wrap: false,
        max_lines: Some(Count::new(1)?),
        selectable: false,
    });

    // Numeric fields bound to Text MUST carry a Format (Thing never coerces types).
    let level_label = Node::Text(TextNode {
        common: common("level-text"),
        content: TextSource::Bound(profile_ref(
            "Level",
            Some(Format::Number(NumberFormat {
                precision: Count::new(0)?,
                percent: false,
                unit: Some("lvl".into()),
            })),
        )),
        style_token: "body".into(),
        wrap: false,
        max_lines: Some(Count::new(1)?),
        selectable: false,
    });

    let name_input = Node::TextInput(TextInputNode {
        common: common("name-input"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: TextSource::Literal(TextLiteral { value: "Enter name".into() }),
        initial: TextSource::Bound(profile_ref("Name", None)),
        submit: CommandRef::Id(CommandIdRef { id: CommandId::new("save_profile") }),
    });

    let class_select = Node::Select(SelectNode {
        common: common("class-select"),
        options: OptionList::Literal(LiteralOptions {
            options: vec![
                SelectOption { value: "scout".into(), label: "Scout".into() },
                SelectOption { value: "engineer".into(), label: "Engineer".into() },
            ],
        }),
        value: profile_ref("Class", None),
        on_change: CommandRef::Id(CommandIdRef { id: CommandId::new("pick_class") }),
    });

    let save_btn = Node::Button(ButtonNode {
        common: common("save-btn"),
        content: vec![Node::Text(TextNode {
            common: common("save-btn-label"),
            content: TextSource::Literal(TextLiteral { value: "Save".into() }),
            style_token: "thing.text".into(),
            wrap: false,
            max_lines: Some(Count::new(1)?),
            selectable: false,
        })],
        on_activate: CommandRef::Id(CommandIdRef { id: CommandId::new("save_profile") }),
        enabled: BoolSource::Literal(BoolLiteral { value: true }),
    });

    let root = Node::Box(BoxNode {
        common: common("root"),
        style: default_box_style(Dimension::Percent(Scalar { value: 100.0 }), Dimension::Content),
        paint: Paint {
            background: Some(ColorRef::Token(ThemeToken { name: "thing.surface".into() })),
            border: None,
            radius: 8.0,
        },
        role: Role::Group,
        children: vec![heading, level_label, name_input, class_select, save_btn],
    });

    Ok(SurfaceDocument {
        provider_id: ProviderId::new("game.chars"),
        label: Segment::new("profile")?,
        version: Version::new(1)?,
        title: "Character Profile".into(),
        root,
        commands: vec![
            CommandDecl {
                id: CommandId::new("pick_class"),
                // `payload_schema` is currently a placeholder tag; captured inputs arrive in `invocation.captured`.
                payload_schema: SchemaId::new("game.chars.pick_class.v1"),
                captures: vec![NodeId::new("class-select")],
                confirm: None,
            },
            CommandDecl {
                id: CommandId::new("save_profile"),
                payload_schema: SchemaId::new("game.chars.save.v1"),
                captures: vec![NodeId::new("name-input"), NodeId::new("class-select")],
                confirm: Some("Save character changes?".into()),
            },
        ],
    })
}

pub fn encode_surface(doc: &SurfaceDocument) -> anyhow::Result<(String, Vec<u8>)> {
    let mut cache = CultCache::new();
    ThingContract.register_entries(&mut cache)?;
    let (envelope, _) = cache.prepare_entry(&doc.record_key(), doc)?;
    Ok((envelope.key, envelope.payload))
}
```

### C# (`GameCult.Thing.Contract`)

```csharp
using System.Collections.Generic;
using GameCult.Caching;
using GameCult.Caching.MessagePack;
using GameCult.Thing.Contract;

public static class ProfileSurfaceBuilder
{
    private static Dimension Px(double v) => new DimensionPx(v);
    private static Edges AllEdges(Dimension d) => new(d, d, d, d);
    private static NodeCommon Common(string id) => new(id, new BoolLiteral(true), null);

    private static BoxStyle DefaultBoxStyle(Dimension w, Dimension h) => new(
        new DisplayFlex(),
        new DirectionColumn(),
        new WrapNoWrap(),
        new Size2(Px(8), Px(8)),
        AllEdges(Px(12)),
        AllEdges(Px(0)),
        new Size2(w, h),
        new Size2(Px(0), Px(0)),
        new Size2(new DimensionAuto(), new DimensionAuto()),
        new PositionRelative(),
        AllEdges(new DimensionAuto()),
        new OverflowVisible(),
        new ItemAlignStretch(),
        new ItemAlignAuto(),
        new ContentAlignStart(),
        new ContentAlignStart(),
        0.0,
        1.0,
        new DimensionAuto(),
        new List<Dimension>(),
        new List<Dimension>());

    public static SurfaceDocument BuildProfileSurface()
    {
        static MemberPath Member(string name) => new(new List<MemberStep> { new MemberName(name) });
        var stateRef = new StateRef(null, "game.chars.profile.v1", "hero-1");

        var heading = new TextNode(
            Common("title"),
            new TextLiteral("Rename Character"),
            "title",
            false,
            1,
            false);

        var levelLabel = new TextNode(
            Common("level-text"),
            new TextSourceBound(stateRef, Member("Level"), new NumberFormat(0, false, "lvl")),
            "body",
            false,
            1,
            false);

        var nameInput = new TextInputNode(
            Common("name-input"),
            false,
            new InputKindText(),
            new TextLiteral("Enter name"),
            new TextSourceBound(stateRef, Member("Name"), null),
            new CommandIdRef("save_profile"));

        var classSelect = new SelectNode(
            Common("class-select"),
            new LiteralOptions(new List<SelectOption>
            {
                new("scout", "Scout"),
                new("engineer", "Engineer"),
            }),
            new Bind(stateRef, Member("Class"), null),
            new CommandIdRef("pick_class"));

        var saveBtn = new ButtonNode(
            Common("save-btn"),
            new List<Node>
            {
                new TextNode(Common("save-btn-label"), new TextLiteral("Save"), "thing.text", false, 1, false),
            },
            new CommandIdRef("save_profile"),
            new BoolLiteral(true));

        var root = new BoxNode(
            Common("root"),
            DefaultBoxStyle(new DimensionPercent(100), new DimensionContent()),
            new Paint(new ThemeToken("thing.surface"), null, 8.0),
            new RoleGroup(),
            new List<Node> { heading, levelLabel, nameInput, classSelect, saveBtn });

        var commands = new List<CommandDecl>
        {
            // Second argument is a placeholder `payload_schema` tag; inputs arrive in `Captured`.
            new("pick_class", "game.chars.pick_class.v1", new[] { "class-select" }, null),
            new("save_profile", "game.chars.save.v1", new[] { "name-input", "class-select" }, "Save character changes?"),
        };

        return new SurfaceDocument("game.chars", "profile", 1, "Character Profile", root, commands);
    }

    public static (string Key, byte[] Payload) EncodeSurface(SurfaceDocument doc)
    {
        var registry = CultDocumentRegistry.ForTypes(new[]
        {
            typeof(SurfaceDocument),
            typeof(CompositionDocument),
            typeof(CommandInvocation),
            typeof(CommandResult),
            typeof(AssetCatalog),
            typeof(CharacterProfile),
        });
        byte[] payload = CultDocumentMessagePackSerialization.SerializeUntyped(
            doc, typeof(SurfaceDocument), registry);
        return (doc.RecordKey, payload);
    }
}
```

### When to bump `version`

Core tracks the highest `version` seen per surface key. If you republish a `SurfaceDocument` with the same or lower `version`, Core ignores it and emits `Code::StaleVersionIgnored`. Only increment `version` (`version + 1`) when nodes, layout styles, bindings, or `commands` change. Live data updates go solely into your state records (`CharacterProfile`).

## Step 3: Handle `CommandInvocation` and return `CommandResult`

When a user triggers a control, Core emits a `CommandInvocation` into `FrameOutput.outbound`.

Important details of `CommandInvocation`:
- **`command` (`Command`):** matches `CommandDecl.id` (`"save_profile"` or `"pick_class"`).
- **`captured` (`Captured`):** holds one `CapturedInput` entry per node listed in `CommandDecl.captures`, in declared order. Each entry carries the declared node ID and an `InputValue` (`Text`, `Number`, `Bool`, or `Choice`). Note that `payload.bytes` currently carries an empty MessagePack array `[0x90]` tagged with `CommandDecl.payload_schema`; user inputs arrive in `captured`.
- **`source` (`Source`) and `items` (`Items`):** if the button or input lives inside a `RepeatNode` list, `source` is the template's declared node ID and `items` lists the enclosing `Repeat` item keys from outermost to innermost. Outside any `Repeat`, `items` is empty.
- **`client` (`Client`) and `issued_at` (`IssuedAt`):** host kind string (for example `"renderer.tui"`) and UTC RFC 3339 timestamp set by Core.

### Answering with `CommandResult`

You always construct a `CommandResult` from the incoming `CommandInvocation` using one of four factories:

1. **`Pending(invocation, seq, message)`** — non-terminal progress update. Core resets the invocation's timeout clock (default `15_000` ms) and shows pending status on the issuing node. If you send `Pending` at `seq = 1`, send your final outcome at `seq = 2`.
2. **`Completed(invocation, seq, source_version, clear_drafts, effect)`** — terminal success.
   - `source_version`: optional wire field (`Some(version)` in Rust, `long?` in C#, `number | null` in TypeScript) recording the provider state revision produced by handling the command (pass `None` / `null` when no state record changed; `thing-core` currently ignores it and never inspects or emits it).
   - `clear_drafts: true` clears captured drafts in Core that still match what was sent (newer keystrokes typed while waiting stay intact).
   - `effect` optionally triggers a host navigation:
     - `OpenSurface { key }`: asks the host to open another surface (`key` must start with `"thing:surface:"`).
     - `OpenExternal { url, resume }`: asks the host to open an external `http://` or `https://` URL (for example, an OAuth sign-in page) and invoke `resume` (which must be a `CommandRef::Id` declared on the same surface) once the user returns.
3. **`Denied(invocation, seq, reason, node)`** — terminal refusal (bad user input or insufficient permission). If `node` is `Some(NodeId)` matching a node in the surface, Core attaches the error mark to that node (leaving the button unmarked); Core preserves drafts so the user can fix their input.
4. **`Failed(invocation, seq, reason)`** — terminal unexpected failure (database unavailable, internal error).

### Rust handler example

```rust
use cultcache_rs::{CultCache, CultCacheRegistry};
use thing_contract::*;

pub fn handle_command(
    invocation: &CommandInvocation,
    profile: &mut CharacterProfile,
    state_version: &mut i64,
) -> Result<CommandResult, DomainError> {
    match invocation.command.as_str() {
        "pick_class" => {
            Ok(CommandResult::completed(invocation, Seq::FIRST, None, false, None))
        }
        "save_profile" => {
            let mut new_name = None;
            let mut new_class = None;
            for item in &invocation.captured {
                match (item.node.as_str(), &item.value) {
                    ("name-input", InputValue::Text(t)) => new_name = Some(t.value.trim()),
                    ("class-select", InputValue::Choice(c)) => new_class = Some(c.value.as_str()),
                    _ => {}
                }
            }
            let Some(name) = new_name.filter(|s| !s.is_empty()) else {
                return Ok(CommandResult::denied(
                    invocation,
                    Seq::FIRST,
                    "Character name cannot be empty",
                    Some(NodeId::new("name-input")),
                ));
            };
            profile.name = name.to_string();
            if let Some(class) = new_class {
                profile.class = class.to_string();
            }
            *state_version += 1;
            Ok(CommandResult::completed(
                invocation,
                Seq::FIRST,
                Some(Version::new(*state_version)?),
                true,
                None,
            ))
        }
        _ => Ok(CommandResult::failed(invocation, Seq::FIRST, "Unknown command")),
    }
}

pub fn handle_wire_invocation(
    invocation_bytes: &[u8],
    profile: &mut CharacterProfile,
    state_version: &mut i64,
) -> anyhow::Result<(String, Vec<u8>)> {
    let invocation = cultcache_rs::decode_payload::<CommandInvocation>(invocation_bytes)?;
    let result = handle_command(&invocation, profile, state_version)?;
    let mut cache = CultCache::new();
    ThingContract.register_entries(&mut cache)?;
    let (envelope, _) = cache.prepare_entry(&result.record_key(), &result)?;
    // Send `envelope.key` ("thing:result:<invocationId>.<seq>") and `envelope.payload` back to the host.
    Ok((envelope.key, envelope.payload))
}
```

### C# handler example

```csharp
using System;
using GameCult.Caching;
using GameCult.Caching.MessagePack;
using GameCult.Thing.Contract;

public static class ProfileCommandHandler
{
    public static CommandResult HandleCommand(
        CommandInvocation invocation,
        ref CharacterProfile profile,
        ref long stateVersion)
    {
        if (invocation.Command == "pick_class")
        {
            return CommandResult.Completed(invocation, 1, null, clearDrafts: false, effect: null);
        }

        if (invocation.Command != "save_profile")
        {
            return CommandResult.Failed(invocation, 1, "Unknown command");
        }

        string? newName = null;
        string? newClass = null;
        foreach (var cap in invocation.Captured)
        {
            if (cap.Node == "name-input" && cap.Value is TextValue tv)
                newName = tv.Value.Trim();
            else if (cap.Node == "class-select" && cap.Value is ChoiceValue cv)
                newClass = cv.Value;
        }

        if (string.IsNullOrEmpty(newName))
        {
            return CommandResult.Denied(
                invocation,
                1,
                "Character name cannot be empty",
                node: "name-input");
        }

        profile = new CharacterProfile(newName, newClass ?? profile.Class, profile.Level);
        stateVersion += 1;
        return CommandResult.Completed(
            invocation,
            1,
            sourceVersion: stateVersion,
            clearDrafts: true,
            effect: null);
    }

    public static (string Key, byte[] Payload) HandleWireInvocation(
        byte[] invocationBytes,
        ref CharacterProfile profile,
        ref long stateVersion)
    {
        var registry = CultDocumentRegistry.ForTypes(new[]
        {
            typeof(CommandInvocation),
            typeof(CommandResult),
        });
        var invocation = (CommandInvocation)CultDocumentMessagePackSerialization.DeserializeUntyped(
            typeof(CommandInvocation), invocationBytes, registry);
        CommandResult result = HandleCommand(invocation, ref profile, ref stateVersion);
        byte[] payload = CultDocumentMessagePackSerialization.SerializeUntyped(
            result, typeof(CommandResult), registry);
        return (result.RecordKey, payload);
    }
}
```

### TypeScript providers (`@gamecult/thing-contract`)

If your provider runs in Node.js or TypeScript, every union uses a `kind` field matching the Rust variant name (`{ kind: "Text", ... }`), and `@gamecult/cultcache-ts` provides `encodeDocumentPayload` and `decodeDocumentPayload`:

```ts
import { documentPayloadBytes, documentPayloadFromBytes, encodeDocumentPayload, decodeDocumentPayload } from "@gamecult/cultcache-ts";
import { CommandResult, commandInvocationDocument, commandResultDocument, resultKey, surfaceDocument, surfaceKey, type SurfaceDocument } from "@gamecult/thing-contract";

const doc: SurfaceDocument = {
  providerId: "game.chars",
  label: "hello",
  version: 1,
  title: "Hello",
  root: {
    kind: "Text",
    common: { id: "greeting", visible: { kind: "Literal", value: true }, a11yLabel: null },
    content: { kind: "Literal", value: "Hello from TypeScript" },
    styleToken: "body",
    wrap: true,
    maxLines: null,
    selectable: false,
  },
  commands: [{ id: "save_profile", payloadSchema: "game.chars.save.v1", captures: [], confirm: null }],
};
const surfaceBytes: Uint8Array = documentPayloadBytes(encodeDocumentPayload(surfaceDocument, doc));
const surfaceRecordKey = surfaceKey(doc.providerId, doc.label);

// Decode an incoming CommandInvocation and encode a Completed reply:
export function handleWireInvocation(incomingBytes: Uint8Array): {
  replyKey: string;
  resultBytes: Uint8Array;
} {
  const inv = decodeDocumentPayload(commandInvocationDocument, documentPayloadFromBytes(incomingBytes));
  const res = CommandResult.completed(inv, 1, null, true, null);
  const resultBytes = documentPayloadBytes(encodeDocumentPayload(commandResultDocument, res));
  return { replyKey: resultKey(res.invocationId, res.seq), resultBytes };
}
```

See [`packages/thing-contract/src/`](../../packages/thing-contract/src/), [`packages/thing-contract/test/store.test.ts`](../../packages/thing-contract/test/store.test.ts), and [`packages/thing-contract/test/builders.ts`](../../packages/thing-contract/test/builders.ts) for full `SurfaceDocument`, `CommandInvocation`, and `AssetCatalog` TypeScript builders.

## Step 4: Dynamic lists (`Repeat`), reusable compositions (`Use`), and images (`AssetCatalog`)

- **Dynamic lists (`RepeatNode`):** Point `collection` at either a `RecordsSource` (all records of a schema matching `key_prefix`) or a `CollectionSource::Member` (a list field inside a state record). Inside `template`, bind fields using `StateSource::Item`. Every item must produce a unique string or integer key at `key_member`. Working source examples: `swarm_dashboard()` in [`crates/thing-testkit/src/fixture.rs`](../../crates/thing-testkit/src/fixture.rs) and `fullSurface()` in [`packages/thing-contract/test/builders.ts`](../../packages/thing-contract/test/builders.ts).
- **Reusable subtrees (`CompositionDocument` and `UseNode`):** Core compiles in two standard compositions under publisher `"thing.std"` at version `1`: `stat` (parameters `label: Text`, `value: Bind`) and `card` (parameters `title: Text`, `body: Slot`). You can also publish your own `CompositionDocument`s containing `ParamDecl` parameters and `SlotNode` insertion points; `thing-core` expands `Use` nodes by substituting parameters and prefixing child node IDs as `<use-id>/<body-node-id>` (nodes passed inside a `SlotArg` keep their caller IDs). Compositions cannot declare their own commands: pass a `CommandRef` parameter so the outer surface declares and handles the command. Working source examples: `composition_stack()` and `stack_card()` in [`crates/thing-testkit/src/fixture.rs`](../../crates/thing-testkit/src/fixture.rs).
- **Images (`AssetCatalog`):** Publish an `AssetCatalog` mapping asset IDs to `uri`, `media_type`, `width`, and `height`, then point an `ImageNode` at `(catalog_id, asset_id)`. Core uses `width` and `height` during layout before the host loads or draws the texture at `uri`. Working source example: `input_target()` in [`crates/thing-testkit/src/fixture.rs`](../../crates/thing-testkit/src/fixture.rs).
