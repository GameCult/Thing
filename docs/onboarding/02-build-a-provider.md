# 2. Build a Provider

A Thing **Provider** defines state types, lays out UI surfaces against those state records, and handles typed user commands. You can write providers in C# (`GameCult.Thing.Contract.Authoring`), Rust (`thing-contract`, which re-exports derive macros from `thing-contract-derive`), or TypeScript (`@gamecult/thing-contract/authoring`), sharing the same binary MessagePack wire format across all three runtimes. See [Dependencies and CultLib](../../README.md#dependencies-and-cultlib) for project setup and `Cargo.toml` entries.

## Quick start: defining and encoding a surface in 20 lines

You define a plain state class or struct once, bind fields directly with compiler checking, and attach handlers to controls. `ProviderSurface` builds the retained tree, allocates deterministic node IDs, declares commands, and encodes the surface record.

Here is a minimal C# surface with a bound heading, a text input, and a button that captures the edited text:

```csharp
using GameCult.Caching;
using GameCult.Thing.Contract.Authoring;
using MessagePack;

[CultDocument("game.audio.status.v1", "game.audio.status.v1")]
[MessagePackObject]
public sealed class AudioStatus
{
    [Key(0)] public string Preset { get; set; } = "Default";
}

var surface = ProviderSurface.Define("game.audio", "status", 1, "Audio Status", ui =>
{
    var state = ui.State<AudioStatus>("main");
    ui.Column(col =>
    {
        col.Text(state.Bind(s => s.Preset), TextToken.Title);
        col.Field(state.Bind(s => s.Preset), out var presetInput);
        col.Button("Save", presetInput, (_, nextPreset) => Reply.Complete());
    });
});

var (surfaceKey, surfaceBytes) = surface.EncodeSurface();
```

`state.Bind(s => s.Preset)` checks the member name against the `CultDocument` schema, `col.Field(...)` creates a labeled row with a `TextInput` and returns an `InputHandle<string>`, and `col.Button(...)` receives `nextPreset` already unpacked as a `string`. `EncodeSurface()` produces the `SurfaceDocument` bytes for the host; pair this with `ThingWire.EncodeState`, schema registration, and `HandleInvocationWire` in [Commands, replies, and `ThingWire`](#commands-replies-and-thingwire) to feed live values and handle clicks.

## Walkthrough: an audio mixer panel

The examples below build the same `"game.audio.mixer"` screen in C#, Rust, and TypeScript. Each panel includes:

- A formatted readout (`MasterVolume` as a percentage)
- A text field (`ProfileName`) with a placeholder
- A slider (`MasterVolume`, `0.0` to `1.0`, step `0.05`)
- A numeric input field (`MaxVoices`)
- A choice selector (`OutputMode`)
- A live toggle (`Muted`) that runs an `onChange` handler immediately
- An `"Apply"` button with confirmation that captures four inputs into a typed callback
- A `Repeat` list over `Buses` (`AudioBus` items) with a per-row `"Reset"` button

### State record requirement

Every Thing state record needs identical type and schema version strings (for example `"game.audio.mixer.v1"`), because `thing-state` resolves a record's field catalog from its CultCache entry type.

### Record keys, `TContext`, and passive vs. live `Field` inputs

The string passed to `ui.State<AudioMixerState>("main")` (C#), `StateHandle::<AudioMixerState>::new("main")` (Rust), or `ui.state(mixerDesc, "main")` (TypeScript) is the **state record key** Thing embeds in every binding on that screen. Pass that same key to `wire.EncodeState` (C#), `wire::encode_state` (Rust), or `ThingWire.encodeState` (TypeScript) so the host's store locates the record.

`ProviderSurface<AudioStore>` holds no application data of its own: you pass your `AudioStore` into `HandleInvocation` (C#), `handle_invocation` (Rust), or `handleInvocation` (TypeScript) on each incoming command, while each state handle declares the read-only key and schema that UI nodes bind to on the wire. For stateless surfaces, C#'s non-generic `ProviderSurface.Define` drops the store parameter from callbacks (`call => ...`), TypeScript's `ProviderSurface.defineStateless` sets `TContext` to `void` so callbacks still take a leading placeholder (`(_, scope) => ...`), and Rust uses `ProviderSurface::<()>::build` (`|_| ...`) with `handle` / `handle_wire`.

A `Field` that omits `onChange` (or uses `ui.field` / `ui.field_labeled` in Rust) is a **passive input**: Core keeps typed characters, slider drags, and selection picks in local drafts (exchanging an internal draft acknowledgement with `ProviderSurface`) until a button captures those values via `InputHandle`. A `Field` with an `onChange` callback (or `ui.field_on_change` in Rust) invokes that handler immediately on each edit.

### C# (`GameCult.Thing.Contract.Authoring`)

In C#, annotate your state class with `[CultDocument]` and `[MessagePackObject]`, and annotate any nested list item classes with `[MessagePackObject]` and integer `[Key(n)]` slots. Member selectors (`s => s.MasterVolume`, `b => b.Gain`) inspect the expression tree and reject unkeyed or `[IgnoreMember]` fields. Callbacks on `ProviderSurface<AudioStore>` receive `(store, call, ...capturedValues)`, where `store` is your `AudioStore` and `call` (`CommandCall<AudioStore>`) carries metadata such as `call.ItemKey` inside `Repeat` rows (`_` discards unused metadata parameters).

```csharp
using System.Collections.Immutable;
using GameCult.Caching;
using GameCult.Thing.Contract;
using GameCult.Thing.Contract.Authoring;
using MessagePack;

public enum OutputMode
{
    Stereo = 0,
    Headphones = 1,
    [CultInspectorLabel("Surround 5.1")]
    Surround = 2,
}

[MessagePackObject]
public sealed class AudioBus
{
    [Key(0)] public string Id { get; set; } = string.Empty;
    [Key(1)] public string Label { get; set; } = string.Empty;
    [Key(2)] public double Gain { get; set; } = 1.0;
}

[CultDocument("game.audio.mixer.v1", "game.audio.mixer.v1")]
[MessagePackObject]
public sealed class AudioMixerState
{
    [Key(0)] public string ProfileName { get; set; } = "Default";
    [Key(1)] public double MasterVolume { get; set; } = 0.8;
    [Key(2)] public bool Muted { get; set; }
    [Key(3)] public int MaxVoices { get; set; } = 64;
    [Key(4)] public OutputMode OutputMode { get; set; } = OutputMode.Stereo;
    [Key(5)] public ImmutableArray<AudioBus> Buses { get; set; } = ImmutableArray<AudioBus>.Empty;
}

public sealed class AudioStore
{
    public AudioMixerState Mixer { get; } = new()
    {
        Buses = ImmutableArray.Create(
            new AudioBus { Id = "music", Label = "Music", Gain = 0.85 },
            new AudioBus { Id = "sfx", Label = "Effects", Gain = 1.0 }
        ),
    };

    public long Version { get; set; } = 1;
}

public static class MixerSurface
{
    public static ProviderSurface<AudioStore> Build() =>
        ProviderSurface<AudioStore>.Define("game.audio", "mixer", 1, "Audio Mixer", ui =>
        {
            var mixer = ui.State<AudioMixerState>("main");

            ui.Column(col =>
            {
                col.Text("Audio Mixer", TextToken.Title);
                col.Readout("Volume", mixer.Bind(s => s.MasterVolume).Format(precision: 0, percent: true));

                col.Field(mixer.Bind(s => s.ProfileName), out var nameInput, label: "Profile", placeholder: "Preset name");
                col.Field(mixer.Bind(s => s.MasterVolume), 0.0, 1.0, out var volumeSlider, step: 0.05, label: "Master Volume");
                col.Field(mixer.Bind(s => s.MaxVoices), out var voicesInput, label: "Max Voices");
                col.Field(mixer.Bind(s => s.OutputMode), out var modeSelect, label: "Output");

                col.Field(mixer.Bind(s => s.Muted), (store, _, muted) =>
                {
                    store.Mixer.Muted = muted;
                    return Reply.Complete();
                }, label: "Muted");

                col.Button(
                    "Apply",
                    nameInput, volumeSlider, voicesInput, modeSelect,
                    (store, _, name, volume, voices, mode) =>
                    {
                        var trimmed = name.Trim();
                        if (string.IsNullOrEmpty(trimmed))
                        {
                            return Reply.Deny("Profile name cannot be empty", target: nameInput);
                        }
                        if (voices < 1 || voices > 256)
                        {
                            return Reply.Deny("Max voices must be between 1 and 256", target: voicesInput);
                        }

                        store.Mixer.ProfileName = trimmed;
                        store.Mixer.MasterVolume = volume;
                        store.Mixer.MaxVoices = voices;
                        store.Mixer.OutputMode = mode;
                        store.Version++;
                        return Reply.Complete(sourceVersion: store.Version);
                    },
                    confirm: "Apply audio settings?");

                col.Repeat(mixer.Collection(s => s.Buses), b => b.Id, (rowUi, bus) =>
                {
                    rowUi.Row(row =>
                    {
                        row.Text(bus.Bind(b => b.Label));
                        row.Text(bus.Bind(b => b.Gain).Format(precision: 2));
                        row.Button("Reset", (store, call) =>
                        {
                            AudioBus? target = null;
                            foreach (var candidate in store.Mixer.Buses)
                            {
                                if (candidate.Id == call.ItemKey)
                                {
                                    target = candidate;
                                    break;
                                }
                            }
                            if (target is null)
                            {
                                return Reply.Fail("Unknown audio bus");
                            }

                            target.Gain = 1.0;
                            return Reply.Complete();
                        });
                    });
                });
            }, new LayoutStyle { Padding = Pad.All(12), Gap = 8 });
        });
}
```

### Rust (`thing_contract::authoring` and `thing-contract-derive`)

Add `thing-contract`, `cultcache-rs`, and `serde = "1"` to `[dependencies]` in `Cargo.toml`—`thing-contract` re-exports `ThingFields` and `ThingChoice` from `thing-contract-derive`, while `cultcache-rs` macros emit `serde::` trait implementations (see [Dependencies and CultLib](../../README.md#dependencies-and-cultlib) for the exact snippet).

`#[derive(ThingFields)]` generates compile-time `FieldRef` constants (`AudioMixerState::PROFILE_NAME`, `AudioBus::GAIN`) matching the `PascalCase` names exported by `#[derive(DatabaseEntry)]` and the slot indexes on `#[derive(CultSlots)]` nested structs. `#[derive(ThingChoice)]` turns a unit enum into a closed wire-string choice type that renders as a `Select` dropdown.

`InputHandle<T>` implements `Copy`, so you can pass handles into `button_with` and reuse them inside a `move` callback for `Reply::deny_node`. Handlers receive `&mut AudioStore` first: `field_on_change` takes `|store, value|`, captured buttons take `|store, value|` for a single `InputHandle` or `|store, (a, b, ...)|` for a tuple of handles, and `ui.repeat` button callbacks take `|store, key|` where `key: &str` is the current item key.

```rust
use cultcache_rs::{CultSlots, DatabaseEntry};
use thing_contract::authoring::{ButtonOptions, ProviderSurface, Reply, StateHandle, edges, px, size2};
use thing_contract::{
    BoxStyle, DomainError, NumberFormat, ProviderId, Segment, ThingChoice, ThingFields, Version,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, ThingChoice)]
enum OutputMode {
    Stereo,
    Headphones,
    #[thing(wire = "surround", label = "Surround 5.1")]
    Surround,
}

#[derive(Clone, Debug, PartialEq, CultSlots, ThingFields)]
struct AudioBus {
    #[cultcache(key = 0)]
    id: String,
    #[cultcache(key = 1)]
    label: String,
    #[cultcache(key = 2)]
    gain: f64,
}

#[derive(Clone, Debug, PartialEq, DatabaseEntry, ThingFields)]
#[cultcache(type = "game.audio.mixer.v1", schema = "game.audio.mixer.v1")]
struct AudioMixerState {
    #[cultcache(key = 0)]
    #[thing(label = "Profile", placeholder = "Preset name")]
    profile_name: String,

    #[cultcache(key = 1)]
    #[thing(label = "Master Volume", range = 0.0..=1.0, step = 0.05)]
    master_volume: f64,

    #[cultcache(key = 2)]
    #[thing(label = "Muted")]
    muted: bool,

    #[cultcache(key = 3)]
    #[thing(label = "Max Voices")]
    max_voices: i64,

    #[cultcache(key = 4)]
    #[thing(label = "Output", choice)]
    output_mode: OutputMode,

    #[cultcache(key = 5)]
    #[thing(no_inspect)] // Vec<T> fields are skipped when auto-generating panels; see Inspect below.
    buses: Vec<AudioBus>,
}

struct AudioStore {
    mixer: AudioMixerState,
    version: i64,
}

impl Default for AudioStore {
    fn default() -> Self {
        Self {
            mixer: AudioMixerState {
                profile_name: "Default".into(),
                master_volume: 0.8,
                muted: false,
                max_voices: 64,
                output_mode: OutputMode::Stereo,
                buses: vec![
                    AudioBus { id: "music".into(), label: "Music".into(), gain: 0.85 },
                    AudioBus { id: "sfx".into(), label: "Effects".into(), gain: 1.0 },
                ],
            },
            version: 1,
        }
    }
}

fn build_mixer_surface() -> Result<ProviderSurface<AudioStore>, DomainError> {
    let mixer = StateHandle::<AudioMixerState>::new("main");

    Ok(ProviderSurface::<AudioStore>::build(
        ProviderId::new("game.audio"),
        Segment::new("mixer")?,
        Version::new(1)?,
        "Audio Mixer",
        |ui| {
            let style = BoxStyle {
                padding: edges(px(12.0)),
                gap: size2(px(0.0), px(8.0)),
                ..BoxStyle::default()
            };
            ui.column_styled(style, Default::default(), |ui| {
                ui.title("Audio Mixer");
                ui.text(mixer.field(AudioMixerState::MASTER_VOLUME).format(NumberFormat::percent(0)));

                let name_in = ui.field_labeled(mixer.field(AudioMixerState::PROFILE_NAME));
                let vol_in = ui.field_labeled(mixer.field(AudioMixerState::MASTER_VOLUME));
                let voices_in = ui.field_labeled(mixer.field(AudioMixerState::MAX_VOICES));
                let mode_in = ui.field_labeled(mixer.field(AudioMixerState::OUTPUT_MODE));

                ui.row(|ui| {
                    ui.text("Muted");
                    // field_on_change emits only the toggle control, so wrap it in ui.row with a label.
                    ui.field_on_change(mixer.field(AudioMixerState::MUTED), |store, muted| {
                        store.mixer.muted = muted;
                        Reply::ok()
                    });
                });

                ui.button_with(
                    ButtonOptions::new("Apply").confirm("Apply audio settings?"),
                    (name_in, vol_in, voices_in, mode_in),
                    move |store, (name, volume, voices, mode)| {
                        let trimmed = name.trim();
                        if trimmed.is_empty() {
                            return Reply::deny_node(name_in, "Profile name cannot be empty");
                        }
                        if !(1..=256).contains(&voices) {
                            return Reply::deny_node(voices_in, "Max voices must be between 1 and 256");
                        }
                        store.mixer.profile_name = trimmed.to_string();
                        store.mixer.master_volume = volume;
                        store.mixer.max_voices = voices;
                        store.mixer.output_mode = mode;
                        store.version += 1;
                        let Ok(ver) = Version::new(store.version) else {
                            return Reply::fail("Invalid state version");
                        };
                        Reply::completed(ver)
                    },
                );

                ui.repeat(mixer.collection(AudioMixerState::BUSES), AudioBus::ID, |ui, bus| {
                    ui.row(|ui| {
                        ui.text(bus.field(AudioBus::LABEL));
                        ui.text(bus.field(AudioBus::GAIN).format(NumberFormat::fixed(2)));
                        ui.button("Reset", |store, key| {
                            let Some(target) = store.mixer.buses.iter_mut().find(|b| b.id == key) else {
                                return Reply::fail("Unknown audio bus");
                            };
                            target.gain = 1.0;
                            Reply::ok()
                        });
                    });
                });
            });
        },
    ))
}
```

### TypeScript (`@gamecult/thing-contract/authoring`)

In TypeScript, define positional slots with `codecs.slots` from `@gamecult/cultcache-ts` and pass the descriptor to `defineDocumentType`. Setting `type`, `schemaName`, and `schemaId` to `"game.audio.mixer.v1"` keeps CultCache registration aligned with Thing's `Bind` targets, and `schema: { parse }` casts or validates decoded records (plug in a Zod schema for untrusted payloads). Because `cc.list(busCodec)` stores only the type tag `"Game.AudioBus"` in schema metadata, `ui.state(..., { nestedCodecs: { "Game.AudioBus": busCodec } })` supplies `AudioBus`'s slot layout for `Repeat` bindings.

Callbacks on `ProviderSurface.define<AudioStore>` receive `store` first: uncaptured buttons pass `(store, scope)` (with `scope.itemKey` holding the `Repeat` row key), captured buttons pass `(store, [values...], scope)`, and `onChange` fields pass `(store, nextValue, scope)`.

```ts
import { codecs as cc, defineDocumentType } from "@gamecult/cultcache-ts";
import { ProviderSurface, Reply, TextToken, edges, px, size2 } from "@gamecult/thing-contract/authoring";

export interface AudioBus {
  readonly id: string;
  readonly label: string;
  gain: number;
}

export interface AudioMixerState {
  profileName: string;
  masterVolume: number;
  muted: boolean;
  maxVoices: number;
  outputMode: string;
  buses: AudioBus[];
}

const busCodec = cc.slots<AudioBus>(
  {
    0: ["id", cc.string],
    1: ["label", cc.string],
    2: ["gain", cc.float64],
  },
  "Game.AudioBus",
);

const mixerCodec = cc.slots<AudioMixerState>(
  {
    0: ["profileName", cc.string],
    1: ["masterVolume", cc.float64],
    2: ["muted", cc.boolean],
    3: ["maxVoices", cc.int32],
    4: ["outputMode", cc.string],
    5: ["buses", cc.list(busCodec)],
  },
  "Game.AudioMixerState",
);

export const mixerDesc = defineDocumentType({
  type: "game.audio.mixer.v1",
  schemaName: "game.audio.mixer.v1",
  schemaId: "game.audio.mixer.v1",
  schema: { parse: (v: unknown) => v as AudioMixerState },
  codec: mixerCodec,
});

export interface AudioStore {
  readonly mixer: AudioMixerState;
  version: number;
}

export function buildMixerSurface(): ProviderSurface<AudioStore> {
  return ProviderSurface.define<AudioStore>(
    { providerId: "game.audio", label: "mixer", version: 1, title: "Audio Mixer" },
    (ui) => {
      const mixer = ui.state(mixerDesc, "main", {
        nestedCodecs: { "Game.AudioBus": busCodec },
      });

      ui.column({ padding: edges(px(12)), gap: size2(px(0), px(8)) }, (col) => {
        col.heading("Audio Mixer");
        col.text(mixer.bind("masterVolume").format({ precision: 0, percent: true }), {
          style: TextToken.Body,
        });

        const nameIn = col.field(mixer, "profileName", {
          label: "Profile",
          placeholder: "Preset name",
        });
        const volumeIn = col.field(mixer, "masterVolume", {
          label: "Master Volume",
          min: 0,
          max: 1,
          step: 0.05,
        });
        const voicesIn = col.field(mixer, "maxVoices", { label: "Max Voices" });
        const modeIn = col.field(mixer, "outputMode", {
          label: "Output",
          choices: [
            { value: "stereo", label: "Stereo" },
            { value: "headphones", label: "Headphones" },
            { value: "surround", label: "Surround 5.1" },
          ],
        });

        col.field(mixer, "muted", {
          label: "Muted",
          onChange: (store, checked: boolean) => {
            store.mixer.muted = checked;
            return Reply.ok();
          },
        });

        col.button(
          "Apply",
          [nameIn, volumeIn, voicesIn, modeIn],
          (store, [name, volume, voices, mode]) => {
            const trimmed = name.trim();
            if (trimmed.length === 0) {
              return Reply.deny("Profile name cannot be empty", nameIn);
            }
            if (!Number.isInteger(voices) || voices < 1 || voices > 256) {
              return Reply.deny("Max voices must be an integer between 1 and 256", voicesIn);
            }
            store.mixer.profileName = trimmed;
            store.mixer.masterVolume = volume;
            store.mixer.maxVoices = voices;
            store.mixer.outputMode = mode;
            store.version += 1;
            return Reply.ok({ sourceVersion: store.version });
          },
          { confirm: "Apply audio settings?" },
        );

        col.repeat(mixer.collection("buses"), "id", (rUi, bus) => {
          rUi.row({ gap: size2(px(8), px(0)), alignItems: "Center" }, (row) => {
            row.text(bus.bind("label"));
            row.text(bus.bind("gain").format({ precision: 2 }));
            row.button("Reset", (store, scope) => {
              const target = store.mixer.buses.find((b) => b.id === scope.itemKey);
              if (!target) {
                return Reply.fail("Unknown audio bus");
              }
              target.gain = 1.0;
              return Reply.ok();
            });
          });
        });
      });
    },
  );
}
```

## One-line auto-inspectors (`Inspect`)

When you want an editor or debug panel straight from your state model, call `Inspect` (C#), `inspect` / `inspect_readonly` (Rust), or `inspect` (TypeScript). Each emits a vertical `Box` of labeled rows, so you can mix it freely alongside manual headings, `Repeat` lists, or buttons inside the same container.

### C#: `CultInspector` attributes and `ui.Inspect`

C# reads `CultInspectorModel` metadata directly from `GameCult.Caching` attributes:

- `[CultInspectorLabel("...")]` sets the row label (and enum option labels)
- `[CultInspectorRange(min, max)]` turns a numeric property into a `Slider`
- `[CultInspectorTextArea]` enables multiline editing on a `string`
- `[CultInspectorOrder(n)]` sorts lower numbers first
- `[CultInspectorReadOnly]` forces a read-only readout
- `[CultInspectorHidden]` omits the property from the panel

```csharp
[CultDocument("game.audio.device.v1", "game.audio.device.v1")]
[MessagePackObject]
public sealed class AudioDeviceConfig
{
    [Key(0)]
    [CultInspectorOrder(0)]
    [CultInspectorLabel("Device Name")]
    public string Name { get; set; } = "Studio Headphones";

    [Key(1)]
    [CultInspectorOrder(1)]
    [CultInspectorRange(0f, 1f)]
    public double Gain { get; set; } = 0.85;

    [Key(2)]
    [CultInspectorOrder(2)]
    [CultInspectorTextArea]
    public string Notes { get; set; } = "";

    [Key(3)]
    [CultInspectorOrder(3)]
    [CultInspectorReadOnly]
    public string DriverVersion { get; set; } = "2.4.0";

    [Key(4)]
    [CultInspectorHidden]
    public string InternalGuid { get; set; } = "";
}

var surface = ProviderSurface<AudioDeviceConfig>.Define("game.audio", "device", 1, "Device Config", ui =>
{
    var device = ui.State<AudioDeviceConfig>("default");
    ui.Column(col =>
    {
        col.Text("Audio Device", TextToken.Title);
        var insp = col.Inspect(device, (model, _, change) =>
        {
            switch (change.MemberName)
            {
                case nameof(AudioDeviceConfig.Name):
                    model.Name = change.Get<string>();
                    break;
                case nameof(AudioDeviceConfig.Gain):
                    model.Gain = change.Get<double>();
                    break;
                case nameof(AudioDeviceConfig.Notes):
                    model.Notes = change.Get<string>();
                    break;
            }
            return Reply.Complete();
        });
        insp.Members["Name"].WithId("device-name"); // Pin a stable node ID for tests or external lookups
        col.Button("Refresh", (_, _) => Reply.Complete());
    });
});
```

Omit the `onChange` callback (`col.Inspect(device)`) to emit passive inputs (Core keeps edits in local drafts until a button captures them) while keeping `[CultInspectorReadOnly]` and get-only properties non-editable. Pass `includeGetOnlyEditable: true` if an immutable constructor-initialized class should still emit editable controls. Nested `[MessagePackObject]` properties expand recursively with `MemberIndex` bindings, and collection, union, `[Flags]`, or cyclic members render safe literal placeholders.

### Rust: `#[thing(...)]` attributes, `ui.inspect`, and `ui.inspect_readonly`

`#[derive(ThingFields)]` reads `#[thing(...)]` attributes, validates numeric bounds and steps at compile time, implements `ThingInspect`, and generates an `<Struct>Edit` enum containing only the visible, editable fields.

Supported `#[thing(...)]` field attributes:

- `label = "..."`, `placeholder = "..."`
- `range = lo..=hi` (requires finite `lo < hi` on numeric fields; emits a `Slider`)
- `step = s` (requires finite `s > 0`; rejects fractional steps on integer fields at compile time)
- `precision = n` (sets fixed-point decimal places for numeric `TextInput` and read-only numeric text)
- `multiline`, `readonly`, `hidden`, `no_inspect`, `order = n`, `choice`

Fields that do not implement `ThingInspect` (`Vec<T>`, `Vec<u8>`, or nested structs) need `#[thing(no_inspect)]` or `#[thing(hidden)]` on the field, or `#[thing(no_inspect)]` on the struct itself.

```rust
#[derive(Clone, Debug, PartialEq, DatabaseEntry, ThingFields)]
#[cultcache(type = "game.audio.device.v1", schema = "game.audio.device.v1")]
struct AudioDeviceConfig {
    #[cultcache(key = 0)]
    #[thing(label = "Device Name", order = 0)]
    name: String,

    #[cultcache(key = 1)]
    #[thing(label = "Gain", range = 0.0..=1.0, step = 0.05, order = 1)]
    gain: f64,

    #[cultcache(key = 2)]
    #[thing(label = "Latency (ms)", precision = 3, order = 2)]
    latency_ms: f64,

    #[cultcache(key = 3)]
    #[thing(multiline, order = 3)]
    notes: String,

    #[cultcache(key = 4)]
    #[thing(label = "Driver", readonly, order = 4)]
    driver_version: String,

    #[cultcache(key = 5)]
    #[thing(hidden)]
    internal_guid: String,
}

let device = StateHandle::<AudioDeviceConfig>::new("default");
let surface = ProviderSurface::<AudioDeviceConfig>::build(
    ProviderId::new("game.audio"),
    Segment::new("device")?,
    Version::new(1)?,
    "Device Config",
    |ui| {
        ui.column(|ui| {
            ui.title("Audio Device");
            ui.inspect(&device, |model, edit| {
                match edit {
                    AudioDeviceConfigEdit::Name(v) => model.name = v,
                    AudioDeviceConfigEdit::Gain(v) => model.gain = v,
                    AudioDeviceConfigEdit::LatencyMs(v) => model.latency_ms = v,
                    AudioDeviceConfigEdit::Notes(v) => model.notes = v,
                }
                Reply::ok()
            });
            ui.button("Refresh", |_| Reply::ok());
        });
    },
);
```

For a read-only panel with no edit handlers or draft commands, call `ui.inspect_readonly(&device)`. Both `ui.inspect` and `ui.inspect_readonly` accept a `StateHandle`, a `Repeat` `ItemHandle`, or a nested `BoundValue`.

### TypeScript: `InspectSpec` and `ui.inspect`

TypeScript passes per-field configuration (`label`, `order`, `hidden`, `readOnly`, `min`, `max`, `step`, `precision`, `percent`, `unit`, `choices`, `placeholder`) as an `InspectSpec` object alongside `InspectOptions` (`{ id?, readOnly?, nestedCodecs?, maxDepth?, style? }`):

```ts
const deviceCodec = cc.slots<{
  name: string;
  gain: number;
  latencyMs: number;
  driverVersion: string;
  internalGuid: string;
}>(
  {
    0: ["name", cc.string],
    1: ["gain", cc.float64],
    2: ["latencyMs", cc.float64],
    3: ["driverVersion", cc.string],
    4: ["internalGuid", cc.string],
  },
  "Game.AudioDeviceConfig",
);

const deviceDesc = defineDocumentType({
  type: "game.audio.device.v1",
  schemaName: "game.audio.device.v1",
  schemaId: "game.audio.device.v1",
  schema: {
    parse: (v: unknown) =>
      v as { name: string; gain: number; latencyMs: number; driverVersion: string; internalGuid: string },
  },
  codec: deviceCodec,
});

const surface = ProviderSurface.defineStateless(
  { providerId: "game.audio", label: "device", version: 1, title: "Device Config" },
  (ui) => {
    const device = ui.state(deviceDesc, "default");
    ui.column((col) => {
      col.heading("Audio Device");
      col.inspect(
        device,
        {
          name: { label: "Device Name", order: 0 },
          gain: { label: "Gain", min: 0, max: 1, step: 0.05, order: 1 },
          latencyMs: { label: "Latency", precision: 3, unit: "ms", order: 2 },
          driverVersion: { label: "Driver", readOnly: true, order: 3 },
          internalGuid: { hidden: true },
        },
        { id: "device-inspector", readOnly: true },
      );
    });
  },
);
```

In TypeScript, `col.inspect` accepts `{ readOnly: true }` to emit a non-editable summary panel. Even when omitted, `col.inspect` does not attach `onChange` callbacks or return `InputHandle` references for a button capture list, so use `col.field(...)` whenever an editable TypeScript control needs to update application state.

## Commands, replies, and `ThingWire`

### Stateless `ProviderSurface` and dispatch guards

`ProviderSurface` holds the built `SurfaceDocument` and its command map as an immutable runtime object, separate from your application state. Construct a surface once at startup and pass your store into the dispatch method on each incoming command:

- **C# (`ProviderSurface<TContext>`):** `surface.HandleInvocation(store, invocation)`
- **Rust (`ProviderSurface<Ctx>`):** `surface.handle_invocation(&mut store, &invocation)`
- **TypeScript (`ProviderSurface<TContext>`):** `await surface.handleInvocation(invocation, store)`

Before your handler runs, `ProviderSurface` validates every incoming `CommandInvocation`:

1. `surface_key` matches the surface's canonical `thing:surface:<providerId>.<label>` key.
2. `surface_version` matches the built document's `version` (rejecting stale screens after a layout update).
3. `command` matches a declared command on the surface (and answers Core's internal draft-update notification for passive inputs automatically).
4. `items` length matches the `Repeat` nesting depth where that control or button was attached.
5. Captured inputs unpack into the exact static types expected by your `InputHandle<T>` arguments (returning `Denied` or `Failed` if malformed).

### `Reply` helpers

Handlers return a typed reply that lowers into `CommandResult` with `seq = 1` (or an explicit `seq` in C# and TypeScript):

| Outcome | C# (`Reply`) | Rust (`Reply`) | TypeScript (`Reply`) |
| --- | --- | --- | --- |
| Complete | `Reply.Complete(sourceVersion, clearDrafts)` | `Reply::ok()` / `Reply::completed(ver)` (`.keep_drafts()`) | `Reply.ok({ sourceVersion, clearDrafts })` |
| Deny | `Reply.Deny(reason, target: handle)` | `Reply::deny(reason)` / `Reply::deny_node(handle, reason)` | `Reply.deny(reason, handle)` |
| Fail | `Reply.Fail(reason)` | `Reply::fail(reason)` | `Reply.fail(reason)` |
| Pending | `Reply.Pending(message)` | `Reply::pending(message)` | `Reply.pending(message)` |
| Open surface | `Reply.OpenSurface("thing:surface:...")` | `Reply::open_surface("thing:surface:...")` | `Reply.openSurface("thing:surface:...")` |
| Open external URL | `Reply.OpenExternal("https://...", resumeCmd)` | `Reply::open_external("https://...", &resume_cmd)` | `Reply.openExternal("https://...", resumeCmd)` |

Passing `sourceVersion` (or calling `Reply::completed(ver)` in Rust) attaches an optional provider state revision stamp to `CommandResult` so hosts and logs can tell which store revision produced the reply; plain `Reply.Complete()`, `Reply::ok()`, and `Reply.ok()` omit it.

To return `OpenExternal`, declare a resume command handle first and pass it into the reply (`OpenExternal` requires an absolute `http://` or `https://` URL free of whitespace or control characters, and `OpenSurface` requires a `"thing:surface:..."` key):

```csharp
// C# (ProviderSurface<AudioStore>)
var authSurface = ProviderSurface<AudioStore>.Define("game.audio", "auth", 1, "Account", ui =>
{
    var finishLogin = ui.Command("resume", (store, _) =>
    {
        store.Version++;
        return Reply.Complete(sourceVersion: store.Version);
    });
    ui.Button("Sign In", (_, _) => Reply.OpenExternal("https://example.com/auth", finishLogin));
});
```

Rust uses `let finish_login = ui.command("resume", |store| ...);` with `Reply::open_external("https://example.com/auth", &finish_login)`. TypeScript uses `const finishLogin = ui.command("resume", (store, scope) => ...)` (or `(_, scope) => ...` on `defineStateless`) with `Reply.openExternal("https://example.com/auth", finishLogin)`.

Handlers registered on `ProviderSurface` emit one `seq = 1` result per invocation. When a Rust provider needs to return a non-terminal `Pending` reply at `seq = 1` followed asynchronously by a terminal result at `seq = 2`, decode the incoming invocation bytes manually with `wire::decode_invocation(&incoming_bytes)?` to obtain `inv: CommandInvocation`, then encode `wire::encode_result(&CommandResult::pending(&inv, Seq::FIRST, "Working..."))?` followed later by `wire::encode_result(&CommandResult::completed(&inv, Seq::FIRST.next(), None, true, None))?`.

### Provider lifecycle and `ThingWire`

`ThingWire` (C# / TypeScript) and `thing_contract::wire` (Rust) wrap CultCache schema registration and depth-checked MessagePack encoding across the full provider lifecycle:

1. **On startup:** Publish `(surfaceKey, surfaceBytes)` and your initial state `(stateKey, stateBytes)` using the same record key declared on your state handle. Also send your state type's schema name and `schemaMembers` catalog rows to the host so `thing-state` can map positional MessagePack array slots back to member names when resolving `Bind` paths.
2. **On each incoming command:** Pass incoming `CommandInvocation` wire bytes to `HandleInvocationWire` (C#), `handle_invocation_wire` (Rust), or `await handleInvocationWire` (TypeScript), then send the resulting `(resultKey, resultBytes)` back to the host.
3. **After every state mutation:** Re-encode and send the updated state bytes (`wire.EncodeState` in C#, `wire::encode_state` in Rust, or `ThingWire.encodeState` in TypeScript) alongside `(resultKey, resultBytes)`. Mutating your in-memory struct or object does not re-encode or push wire records automatically: if a handler returns `Reply.Complete` (`clearDrafts` defaults to `true`) while the host still holds old state bytes, Core clears the user's draft and the screen snaps back to the stale values.

```csharp
// C#
var wire = ThingWire.ForTypes(typeof(AudioMixerState));
var surface = MixerSurface.Build();
var store = new AudioStore();

// 1. On startup: send surface, initial state ("main"), and schema members to the host
var (surfaceKey, surfaceBytes) = surface.EncodeSurface();
var (stateKey, stateBytes) = wire.EncodeState("main", store.Mixer);
var stateSchema = ThingWire.StateSchemaOf<AudioMixerState>();
var stateMembers = wire.SchemaMembers<AudioMixerState>();

// 2. On each incoming CommandInvocation: dispatch and reply
var (resultKey, resultBytes) = surface.HandleInvocationWire(store, incomingInvocationBytes);

// 3. After a handler mutates store.Mixer: re-encode and send updated state bytes
(stateKey, stateBytes) = wire.EncodeState("main", store.Mixer);
```

```rust
// Rust
use cultcache_rs::DatabaseEntry;
use thing_contract::wire;

let surface = build_mixer_surface()?;
let mut store = AudioStore::default();

// 1. On startup: send surface, initial state ("main"), and schema members to the host
let (surface_key, surface_bytes) = surface.encode_surface()?;
let (state_key, state_bytes) = wire::encode_state("main", &store.mixer)?;
let state_schema = AudioMixerState::SCHEMA_NAME;
let state_members = wire::schema_members::<AudioMixerState>();

// 2. On each incoming CommandInvocation: dispatch and reply
let (result_key, result_bytes) =
    surface.handle_invocation_wire(&mut store, &incoming_invocation_bytes)?;

// 3. After a handler mutates store.mixer: re-encode and send updated state bytes
let (state_key, state_bytes) = wire::encode_state("main", &store.mixer)?;
```

```ts
// TypeScript
import { ThingWire } from "@gamecult/thing-contract/authoring";

const surface = buildMixerSurface();
const store: AudioStore = {
  version: 1,
  mixer: {
    profileName: "Default",
    masterVolume: 0.8,
    muted: false,
    maxVoices: 64,
    outputMode: "stereo",
    buses: [
      { id: "music", label: "Music", gain: 0.85 },
      { id: "sfx", label: "Effects", gain: 1.0 },
    ],
  },
};

// 1. On startup: send surface, initial state ("main"), and schema metadata to the host
const encodedSurface = surface.encodeSurface();
let encodedState = ThingWire.encodeState(mixerDesc, "main", store.mixer);
// encodedState carries { key, schema, bytes, members }

// 2. On each incoming CommandInvocation: await handleInvocationWire(bytes, store)
const reply = await surface.handleInvocationWire(incomingInvocationBytes, store);
// Send reply.key ("thing:result:<invocationId>.1") and reply.bytes to the host.

// 3. After a handler mutates store.mixer: re-encode and send updated state bytes
encodedState = ThingWire.encodeState(mixerDesc, "main", store.mixer);
```

**TypeScript argument order and async return:** C# (`HandleInvocationWire(store, bytes)`) and Rust (`handle_invocation_wire(&mut store, &bytes)`) pass the store first and return synchronously, while TypeScript reverses the argument order (`await surface.handleInvocationWire(incomingInvocationBytes, store)`) and returns a `Promise`.

## Practical gotchas and current limits

- **Format numbers and booleans before placing them in text:** Thing never converts integers, floats, or booleans into strings automatically. Passing an unformatted numeric or boolean binding to a text node fails at compile time in all three languages:

  | Runtime | Number | Duration | Timestamp |
  | --- | --- | --- | --- |
  | C# | `.Format(...)` | `.FormatDuration()` | `.FormatTimestamp()` |
  | Rust | `.format(NumberFormat::...)` | `.duration()` | `.timestamp()` |
  | TypeScript | `.format({ ... })` | `.formatDuration()` | `.formatTimestamp()` |

- **Float precision defaults to 2 fixed decimals:** Thing formats bound integers with `0` decimal places by default and floats (`f32`/`f64`, `float`/`double`, `number`) with `2`. Because a numeric `TextInput` seeds its editable draft from that formatted string, an unedited float such as `0.1234` submits as `0.12` unless you pass explicit precision (`.precision(4)` or `#[thing(precision = 4)]` in Rust, `{ precision: 4 }` in TypeScript). In C#, `Field` fixes numeric `TextInput` precision at `0` for integers and `2` for floats; to seed higher precision on a numeric `TextInput`, pass `s.Bind(...).Format(precision: 4)` as the initial `UiText` to `col.TextInput(..., out var handle, inputKind: new InputKindNumber())` (which yields `InputHandle<string>`) or bind a ranged slider `Field`.
- **C# `decimal` serializes as text:** `MessagePack-CSharp` writes `System.Decimal` as a wire string. In C#, `decimal` properties bind to text readouts and text-backed numeric inputs even when `[CultInspectorRange]` is present, and reject `Slider` or `NumberFormat`.
- **C# collection element identity (`ImmutableArray<T>` vs `List<T>`):** `GameCult.Caching` accepts `ImmutableArray<T>` properties on `[CultDocument]` records with no extra attributes. If you expose `List<T>` on a state record, annotate a string key property on `T` with `[CultElementId(nameof(T.Id))]` or `CultDocumentRegistry` throws at startup.
- **Read-only inspect renders a placeholder for booleans:** Thing's text formatters cover numbers, durations, timestamps, and affixes, with no boolean formatter yet. Editable boolean fields render as `Toggle` controls, while read-only boolean fields in auto-inspectors emit a literal placeholder (`"[bool]"` in Rust and TypeScript, `"<Label>: [read-only bool]"` in C#) so Thing Core avoids `BindTypeMismatch`.
- **Built-in style tokens:** Thing's default theme provides four `TextToken` values (`Title` (`"title"`), `Body` (`"body"`), `Text` (`"thing.text"`), and `Placeholder` (`"thing.text.placeholder"`)) and 15 `ColorToken` values (`Surface`, `ControlFill`, `Error`, `Focus`, and 11 more UI tokens). Stick to `TextToken` and `ColorToken` unless your host registers custom theme token names.
- **When to bump `version`:** Core ignores a republished `SurfaceDocument` whose `version` is less than or equal to the version already loaded (`Code::StaleVersionIgnored`). Increment `version` when nodes, bindings, or declared commands change; push live value updates through state records (`wire.EncodeState` in C#, `wire::encode_state` in Rust, `ThingWire.encodeState` in TypeScript).

## Under the hood: raw wire DTOs

If you are building bindings for another language, writing custom codegen, or assembling `CompositionDocument` and `AssetCatalog` payloads directly, the underlying contract definitions live in:

- Rust: [`crates/thing-contract/src/`](../../crates/thing-contract/src/) (`SurfaceDocument`, `CompositionDocument`, `CommandInvocation`, `CommandResult`, `AssetCatalog`)
- C#: [`packages/GameCult.Thing.Contract/`](../../packages/GameCult.Thing.Contract/)
- TypeScript: [`packages/thing-contract/src/`](../../packages/thing-contract/src/)
- Cross-runtime parity stores: [`tests/thing-contract-parity/`](../../tests/thing-contract-parity/)

All five wire records enforce fixed formats and bounds:

- **Record key prefixes:** `thing:surface:<providerId>.<label>`, `thing:composition:<publisher>.<name>.v<version>`, `thing:invocation:<invocationId>`, `thing:result:<invocationId>.<seq>`, and `thing:asset_catalog:<providerId>.<catalogId>`.
- **Domain bounds:** non-dotted `Segment` names, `Version >= 0`, `Count >= 0`, `Seq >= 1`, and a 256-container MessagePack nesting limit checked by CultCache on decode and encode.
- **Diagnostics and troubleshooting:** See [Glossary and Gotchas](04-glossary-and-gotchas.md) for wire rules and runtime diagnostic codes (`BindTypeMismatch`, `BindMemberMissing`, `Code::StaleVersionIgnored`).
