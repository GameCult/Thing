# 2. Build a Provider

A Thing **Provider** defines state types, lays out UI surfaces against those state records, and handles typed user commands. You can write providers in C# (`GameCult.Thing.Contract.Authoring`), Rust (`thing-contract` and `thing-contract-derive`), or TypeScript (`@gamecult/thing-contract/authoring`), sharing the same binary MessagePack wire format across all three runtimes.

## Quick start: a working panel in 20 lines

You define a plain state class or struct once, bind fields directly with compiler checking, and attach handlers to controls. `ProviderSurface` builds the retained tree, allocates deterministic node IDs, declares commands, and wires MessagePack serialization.

Here is a complete C# provider surface with a bound heading, a text input, and a button that captures the edited text:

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

`state.Bind(s => s.Preset)` checks the member name against the `CultDocument` schema, `col.Field(...)` creates a labeled row with a `TextInput` and returns an `InputHandle<string>`, and `col.Button(...)` receives `nextPreset` already unpacked as a `string`.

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

### C# (`GameCult.Thing.Contract.Authoring`)

In C#, annotate your state class with `[CultDocument]` and `[MessagePackObject]`, and annotate any nested list item classes with `[MessagePackObject]` and integer `[Key(n)]` slots. Member selectors (`s => s.MasterVolume`, `b => b.Gain`) inspect the expression tree and reject unkeyed or `[IgnoreMember]` fields.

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
                    store.Version++;
                    return Reply.Complete(sourceVersion: store.Version);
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
                            store.Version++;
                            return Reply.Complete(sourceVersion: store.Version);
                        });
                    });
                });
            }, new LayoutStyle { Padding = Pad.All(12), Gap = 8 });
        });
}
```

### Rust (`thing_contract::authoring` and `thing-contract-derive`)

Add `thing-contract`, `cultcache-rs`, and `serde = "1"` to `[dependencies]` in `Cargo.toml` (`#[derive(DatabaseEntry)]` and `#[derive(CultSlots)]` emit `serde::` trait implementations).

In Rust, `#[derive(ThingFields)]` generates compile-time `FieldRef` constants (`AudioMixerState::PROFILE_NAME`, `AudioBus::GAIN`) matching the `PascalCase` names exported by `#[derive(DatabaseEntry)]` and the slot indexes on `#[derive(CultSlots)]` nested structs. `#[derive(ThingChoice)]` turns a unit enum into a closed wire-string choice type that serializes as `"System.String"` and renders as a `Select` dropdown.

`InputHandle<T>` implements `Copy`, so you can pass handles into `button_with` and reuse them inside a `move` callback for `Reply::deny_node`.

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
    #[thing(no_inspect)]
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
                    ui.field_on_change(mixer.field(AudioMixerState::MUTED), |store, muted| {
                        store.mixer.muted = muted;
                        store.version += 1;
                        let Ok(ver) = Version::new(store.version) else {
                            return Reply::fail("Invalid state version");
                        };
                        Reply::completed(ver)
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
                            store.version += 1;
                            let Ok(ver) = Version::new(store.version) else {
                                return Reply::fail("Invalid state version");
                            };
                            Reply::completed(ver)
                        });
                    });
                });
            });
        },
    ))
}
```

### TypeScript (`@gamecult/thing-contract/authoring`)

In TypeScript, define positional slots with `codecs.slots` from `@gamecult/cultcache-ts` and pass the descriptor to `defineDocumentType`. `ui.state(...)` checks field paths with `FieldPath<T>` and infers capture types in button handlers (`[name, volume, voices, mode]`) and `scope.itemKey` inside `ui.repeat(...)`.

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
            store.version += 1;
            return Reply.ok({ sourceVersion: store.version });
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
              store.version += 1;
              return Reply.ok({ sourceVersion: store.version });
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
        insp.Members["Name"].WithId("device-name");
        col.Button("Refresh", (_, _) => Reply.Complete());
    });
});
```

Omit the `onChange` callback (`col.Inspect(device)`) to generate passive draft-backed inputs for writable properties while keeping `[CultInspectorReadOnly]` and get-only properties non-editable. Pass `includeGetOnlyEditable: true` if an immutable constructor-initialized class should still emit editable controls. Nested `[MessagePackObject]` properties expand recursively with `MemberIndex` bindings, and collection, union, `[Flags]`, or cyclic members render safe literal placeholders.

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
        { id: "device-inspector" },
      );
      col.button("Refresh", () => Reply.ok());
    });
  },
);
```

In TypeScript, `ui.inspect` produces passive draft-backed inputs by default, or a read-only panel when you pass `{ readOnly: true }`. Use `col.field(...)` when you want live `onChange` callbacks or `InputHandle` references for a button capture list.

## Commands, replies, and `ThingWire`

### Stateless `ProviderSurface` and dispatch guards

`ProviderSurface<TContext>` / `ProviderSurface<Ctx>` holds the built `SurfaceDocument` and its handler map without owning your application state. You can construct a surface once at startup and pass `&mut store` / `store` into `handle_invocation` / `HandleInvocation` / `handleInvocation` on each incoming command.

Before your handler runs, `ProviderSurface` validates every incoming `CommandInvocation`:

1. `surface_key` matches the surface's canonical `thing:surface:<providerId>.<label>` key.
2. `surface_version` matches the built document's `version` (rejecting stale screens after a layout update).
3. `command` matches a declared command on the surface (and answers internal passive-field draft acknowledgements automatically).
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

`OpenExternal` requires an absolute `http://` or `https://` URL without whitespace or control characters, and its `resume` command must be a `CommandHandle` declared on the same surface (`ui.command(...)` / `ui.Command(...)`). `OpenSurface` requires a `"thing:surface:..."` key.

When a Rust handler needs to send a non-terminal `Pending` reply at `seq = 1` followed asynchronously by a terminal result at `seq = 2`, build `CommandResult::pending(&inv, Seq::FIRST, ...)` and `CommandResult::completed(&inv, Seq::FIRST.next(), ...)` and encode with `wire::encode_result`.

### Encoding and decoding with `ThingWire`

`ThingWire` (C# / TypeScript) and `thing_contract::wire` (Rust) handle CultCache registration and depth-checked MessagePack serialization so you do not have to configure `MessagePackSerializer`, `CultCache`, or `CultDocumentRegistry` manually:

```csharp
// C#
var wire = ThingWire.ForTypes(typeof(AudioMixerState));
var surface = MixerSurface.Build();
var store = new AudioStore();

var (surfaceKey, surfaceBytes) = surface.EncodeSurface();
var (stateKey, stateBytes) = wire.EncodeState("main", store.Mixer);
var stateMembers = wire.SchemaMembers<AudioMixerState>();

var (resultKey, resultBytes) = surface.HandleInvocationWire(store, incomingInvocationBytes);
```

```rust
// Rust
use thing_contract::wire;

let surface = build_mixer_surface()?;
let mut store = AudioStore::default();

let (surface_key, surface_bytes) = surface.encode_surface()?;
let (state_key, state_bytes) = wire::encode_state("main", &store.mixer)?;
let state_members = wire::schema_members::<AudioMixerState>();

let (result_key, result_bytes) =
    surface.handle_invocation_wire(&mut store, &incoming_invocation_bytes)?;
```

```ts
// TypeScript
import { ThingWire } from "@gamecult/thing-contract/authoring";

const surface = buildMixerSurface();
const encodedSurface = surface.encodeSurface();
const encodedState = ThingWire.encodeState(mixerDesc, "main", store.mixer);
// encodedState carries { key, schema, bytes, members }

const reply = await surface.handleInvocationWire(incomingInvocationBytes, store);
// Send reply.key ("thing:result:<invocationId>.1") and reply.bytes to the host.
```

## Practical gotchas and current limits

- **Format numbers and booleans before placing them in text:** Thing never coerces integers, floats, or booleans into strings. Passing an unformatted numeric or boolean binding to a text node fails at compile time in Rust, C#, and TypeScript. Call `.format(...)` / `.Format(...)`, `.duration()` / `.formatDuration()` / `.FormatDuration()`, or `.timestamp()` / `.formatTimestamp()` / `.FormatTimestamp()` first.
- **Float precision defaults to 2 fixed decimals:** `thing-core` renders `Format::Number` as fixed-point text. Integers default to `0` decimal places, and floats (`f32`/`f64`, `float`/`double`, `number`) default to `2`. Because a numeric `TextInput` seeds its initial editable text from that formatted string, an unedited float such as `0.1234` submits as `0.12` unless you pass explicit precision (`.precision(4)` or `#[thing(precision = 4)]` in Rust, `{ precision: 4 }` in TypeScript, or `.Format(precision: 4)` / `TextInput` with `NumberFormat` in C#).
- **C# `decimal` serializes as text:** `MessagePack-CSharp` writes `System.Decimal` as a string on the wire (`StateValue::Text`). In C#, `decimal` properties bind directly as `UiText` and render as text-backed `TextInput` (`InputKindNumber` with `Format = null`) or readouts, even if `[CultInspectorRange]` is present, and reject `Slider` or `NumberFormat`.
- **C# collection element identity (`ImmutableArray<T>` vs `List<T>`):** `GameCult.Caching` allows `ImmutableArray<T>` properties on `[CultDocument]` records without extra attributes. If you use `List<T>` (or mutable collection properties that `CultDocumentRegistry` classifies by element identity), annotate a string key property on `T` with `[CultElementId(nameof(T.Id))]` or `CultDocumentRegistry` throws at startup.
- **Read-only inspect renders a literal placeholder for booleans:** Thing's `Format` union currently supports `Number`, `Duration`, `Timestamp`, and `Affix`, with no `Format::Bool` arm yet. Editable boolean fields render as `Toggle` controls, while read-only boolean fields in `Inspect` / `inspect_readonly` emit a literal placeholder (`"[bool]"` in Rust and TypeScript, `"<Label>: [read-only bool]"` in C#) so `thing-core` never hits `BindTypeMismatch`.
- **Built-in text style tokens:** `Theme::std()` ships four text tokens: `Title` (`"title"`), `Body` (`"body"`), `Text` (`"thing.text"`), and `Placeholder` (`"thing.text.placeholder"`). Use `TextToken` (`ColorToken` for the 15 standard theme colors) unless your host registers custom token names on its `Theme`.
- **When to bump `version`:** `Core` ignores a republished `SurfaceDocument` whose `version` is less than or equal to the version already loaded (`Code::StaleVersionIgnored`). Increment `version` when nodes, bindings, or declared commands change; push live value updates through state records (`wire.EncodeState` / `wire::encode_state` / `ThingWire.encodeState`).

## Under the hood: raw wire DTOs

If you are building bindings for another language, writing custom codegen, or assembling `CompositionDocument` and `AssetCatalog` payloads directly, the underlying contract definitions live in:

- Rust: [`crates/thing-contract/src/`](../../crates/thing-contract/src/) (`SurfaceDocument`, `CompositionDocument`, `CommandInvocation`, `CommandResult`, `AssetCatalog`)
- C#: [`packages/GameCult.Thing.Contract/`](../../packages/GameCult.Thing.Contract/)
- TypeScript: [`packages/thing-contract/src/`](../../packages/thing-contract/src/)
- Cross-runtime parity stores: [`tests/thing-contract-parity/`](../../tests/thing-contract-parity/)

All five wire records enforce fixed key prefixes (`thing:surface:<providerId>.<label>`, `thing:composition:<publisher>.<name>.v<version>`, `thing:invocation:<invocationId>`, `thing:result:<invocationId>.<seq>`, `thing:asset_catalog:<providerId>.<catalogId>`), non-dotted `Segment` names, `Version >= 0`, `Count >= 0`, `Seq >= 1`, and a 256-container MessagePack nesting limit checked by CultCache on decode and encode.
