# 1. Mental Model

This guide introduces every core concept in Thing and walks through a single example from a user's keypress to the updated screen.

## Three background concepts in plain words

Before looking at Thing's pieces, here are three foundational terms used throughout these guides:

- **Retained UI tree:** A persistent hierarchy of UI elements (boxes, labels, buttons, inputs) kept in memory by Core. In Thing, the tree structure lives in `SurfaceDocument` while changing values live in separate state records, so updating data refreshes the affected controls without rebuilding the whole tree.
- **MessagePack:** A compact binary serialization format similar in purpose to JSON. Thing packs struct fields into numbered array positions (for example, `["Aria", "scout", 5]` in slots `[0]`, `[1]`, `[2]` without repeating field keys like `"Name"` or `"Class"` on every record) to stay compact.
- **Logical pixels vs. device pixels:** Logical pixels measure UI size independent of monitor zoom, while device pixels are physical pixels on the display hardware. On a 200% DPI monitor (`scale = 2.0`), a box `100` logical pixels wide spans `200` physical device pixels.

## The eight pieces of Thing

Thing splits UI work into two sides—a **Provider** that knows about your application's data and actions, and a **Host** that owns the screen—connected by **Core** and a small set of typed records.

1. **Provider:** Any service, tool, or game backend that publishes screens and handles user actions. A provider decides what controls exist and what happens when a user activates them. It can run in the same process as the host or across a network.
2. **Surface (`SurfaceDocument`):** The retained UI tree published by a provider, paired with a list of commands the screen can trigger (`CommandDecl`). You only republish a `SurfaceDocument` (with a higher `version` number) when the layout structure or declared commands change. Providers normally build these surfaces through the typed `ProviderSurface` authoring APIs covered in [Build a Provider](02-build-a-provider.md).
3. **State record:** A separate typed data record published by a provider—for example, a character profile holding `Name = "Aria"` and `Class = "scout"`. UI nodes point at fields inside state records using `Bind` entries, so changing live values updates the screen without republishing the entire `SurfaceDocument`.
4. **Host:** The application that actually shows the screen to a human—such as `thing-tui` in a terminal, a desktop window, or a game engine. The host owns the OS event loop, reads the clock, feeds documents and state records into **`StatePort`** (Thing's read-only store interface implemented by `RecordStore`), forwards keyboard and mouse events into Core, delivers outbound commands to providers, and paints graphics on screen.
5. **Core (`thing-core`):** The library embedded inside the host. Core takes documents, state records, input events, viewport size, scale, and the current time, then computes layout, text wrapping, focus, text editing, and a flat list of drawing commands (`RenderCommand`). Core never opens files or network sockets.
6. **Draft (`Drafts`):** Uncommitted input edits stored inside Core while the user interacts with a form—such as characters typed into a `TextInput`, a value dragged on a `Slider`, a flipped `Toggle`, or a picked `Select` item. Drafts keep user edits visible on screen immediately even while the provider's state record still holds the previous accepted value.
7. **`CommandInvocation`:** A typed message created by Core when the user submits a form, clicks a button, toggles a switch, changes a dropdown, or releases a slider. It carries the command name, the activating node ID, and a snapshot of captured input values (`captured`).
8. **`CommandResult`:** The provider's typed answer to a specific `CommandInvocation`. Every answer has a sequence number (`seq` starting at `1`) and one of four outcomes: `Pending` (still working), `Completed` (succeeded, optionally telling Core to clear drafts or open another screen/URL), `Denied` (refused due to permissions or validation), or `Failed` (unexpected error). In the authoring APIs, handlers return `Reply` helpers that lower into `CommandResult`.

## Walkthrough: "Rename Character" form

To see how all eight pieces move together, imagine a small character-editor screen with three controls inside a vertical `Box`:

- A `TextInput` (`id: "name-input"`), whose `initial` value is bound to `Name` in state record `"hero-1"` (`"Aria"`).
- A `Select` dropdown (`id: "class-select"`), with options `"scout"` (`"Scout"`) and `"engineer"` (`"Engineer"`), whose `value` is bound to `Class` in `"hero-1"` (`"scout"`), and `on_change` set to `"pick_class"`.
- A `Button` (`id: "save-btn"`) labeled `"Save"`, whose `on_activate` triggers command `"save_profile"`. The surface's `CommandDecl` for `"save_profile"` declares `captures: ["name-input", "class-select"]`.

Here is what happens frame by frame as the user renames Aria to Lyra and changes her class to Engineer:

### Step 1: Initial load and first frame

The provider publishes two records:
- Its `SurfaceDocument` under key `thing:surface:game.chars.profile` (`version: 1`).
- Its state record under schema `game.chars.profile.v1`, key `hero-1`, containing `{ Name: "Aria", Class: "scout" }`.

The host feeds both records into `StatePort` (for example `RecordStore`), tells Core to display `thing:surface:game.chars.profile`, and calls `Core::frame`.

Inside that first frame, Core:
1. Reads the `SurfaceDocument` and checks that every command reference is declared and every node ID is unique.
2. Reads `"hero-1"` and binds `"Aria"` to `"name-input"` and `"scout"` to `"class-select"`.
3. Solves layout rectangles and measures text.
4. Returns `FrameOutput` containing `RenderCommand`s to draw the box, `"Aria"` inside the text box, `"Scout"` inside the dropdown, and the `"Save"` button.

### Step 2: Typing in `TextInput` (drafts stay local)

The user clicks `"name-input"`, presses `Backspace` four times, and types `"Lyra"`.

Each frame, the host pushes `InputEvent::PointerDown`, `PointerUp`, `Key`, and `Text` events into `Core::frame`. Core updates focus to `"name-input"`, moves the caret, records edit undo history, and stores `InputValue::Text("Lyra")` inside its internal `Drafts` table for node `"name-input"`.

Notice two things:
- No `CommandInvocation` is emitted while typing. (`TextInput` emits a command only when the user presses `Enter`—or `Ctrl+Enter` in multiline mode—or when another control captures it.)
- The provider's state record `"hero-1"` still says `Name = "Aria"`. When Core renders `"name-input"`, it checks `Drafts` first and draws `"Lyra"`.

### Step 3: Choosing in `Select` (draft plus immediate change command)

Next, the user clicks `"class-select"`. Core opens a temporary dropdown list overlay anchored to `"class-select"`, draws the options `"Scout"` and `"Engineer"`, and waits for the user to pick one.

The user clicks `"Engineer"`. Core closes the dropdown overlay, writes `InputValue::Choice("engineer")` into `Drafts` for `"class-select"`, and immediately emits a `CommandInvocation` for `"pick_class"` (the command named in `Select.on_change`) in `FrameOutput.outbound`.

*(Note: `Toggle`, `Slider`, and `Select` all write to `Drafts` and fire their `on_change` or `commit` command as soon as the user commits a new choice or finishes dragging. In this walkthrough, assume the provider acknowledged `"pick_class"` with `Completed` and `clear_drafts: false`, keeping `"engineer"` staged in `Drafts` until `"Save"` submits the form.)*

### Step 4: Clicking `"Save"` (capture and invocation)

Now the user clicks `"save-btn"`. On that frame, Core:
1. Looks up `CommandDecl` for `"save_profile"` and sees `captures: ["name-input", "class-select"]`.
2. Reads the current value of each captured node (preferring `Drafts`, falling back to bound state if the user never edited that field):
   - `"name-input"` -> `InputValue::Text("Lyra")`
   - `"class-select"` -> `InputValue::Choice("engineer")`
3. Generates a fresh UUID v4 `invocation_id` (for example `"8a3c...-..."`).
4. Starts watching `StatePort` internally for result records matching prefix `thing:result:8a3c...-....` (your host simply feeds incoming `CommandResult` records into `StatePort` as they arrive).
5. Marks `"save-btn"` as **busy** (`NodeState::busy = true`), which paints the button in its disabled fill color and prevents accidental double-clicks until an answer arrives or the timeout expires.
6. Places the `CommandInvocation` into `FrameOutput.outbound`.

### Step 5: Provider processes the command and replies

The host forwards the `CommandInvocation` bytes from `FrameOutput.outbound` to the provider.

Inside the provider's handler for `"save_profile"`:
1. It checks `invocation.captured` to extract `"Lyra"` and `"engineer"`.
2. Suppose `"Lyra"` passes validation. The provider updates its own database / store so record `"hero-1"` now holds `{ Name: "Lyra", Class: "engineer" }`.
3. It builds a `CommandResult` using the contract's `Completed` constructor with `seq = 1`, `source_version = 2`, `clear_drafts = true`, and no `effect`.

### Step 6: Host feeds the reply back into Core

The host delivers both the updated `"hero-1"` state record and the `CommandResult` (stored under key `thing:result:8a3c...-....1`) into `StatePort`.

On the next `Core::frame`:
1. Core drains `StatePort` changes.
2. It reads the `CommandResult`, sees `Completed` with `clear_drafts: true`, and removes the held drafts for `"name-input"` and `"class-select"`—provided the user did not keep typing into `"name-input"` while waiting for the server. (If the user already typed `"Lyra 2"` while waiting, Core keeps `"Lyra 2"` in `Drafts` so their newer keystrokes are never overwritten!)
3. Core clears the busy flag on `"save-btn"` and unsubscribes from that invocation's results.
4. Core re-binds `"name-input"` and `"class-select"` from the updated `"hero-1"` state record (`"Lyra"` and `"engineer"`).
5. Core lays out and emits `RenderCommand`s showing `"Lyra"`, `"Engineer"`, and an active `"Save"` button again.

What if the provider had rejected `"Lyra"` (for example, because the name was already taken) and returned a `Denied` result at `seq = 1` with reason `"Name already taken"` targeting node `"name-input"`? Then Core leaves `"Lyra"` in `Drafts` so the user does not lose what they typed, clears the busy state on `"save-btn"`, and marks `"name-input"` with an error outline (`Mark::Denied`) until the user edits or tries again.
