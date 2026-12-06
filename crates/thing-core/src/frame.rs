//! The frame entry: one `Core::frame` call per frame the host makes drains the port, resolves,
//! binds, lays out and renders. Core owns the pipeline order and is the only caller of
//! `StatePort::drain`; it reads no clock, sleeps nowhere and never awaits. Later cuts extend
//! `frame` in place with their own step; there is no second entry.

use thing_contract::{CommandInvocation, DatabaseEntry, ProviderId, RecordKey, SchemaId, SurfaceDocument};

use std::collections::HashSet;

use crate::bind::Binder;
use crate::command::{Activation, Commands, Confirming, HostEffect, Resume};
use crate::diagnostic::{Code, Diagnostic};
use crate::input::{Drafts, Input, InputEvent, Owners, Seen};
use crate::layout::{LaidTree, LayoutError, LayoutFrame, Measure, Metrics, layout};
use crate::port::{Address, Change, IdSource, Interest, Ledger, Lookup, StatePort};
use crate::render::{RenderCommand, RenderInput, Rendered, ScrollOffsets, Session, render};
use crate::resolve::{Limits, Resolver};
use crate::theme::Theme;
use crate::time::Timestamp;

/// What a core is built with. `metrics` is the mode of the one `Measure` core owns.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub limits: Limits,
    pub metrics: Metrics,
    /// How long an invocation waits for a result, and for the next one after a Pending (a heartbeat).
    /// A guess, to be measured (build-spec O5).
    pub invocation_timeout_ms: u32,
    /// The kind of host core runs in (`renderer.web`, `renderer.tui`), written to every invocation. It
    /// is never a caller identity: core has no identity to write, the transport sets it.
    pub client: String,
}

impl Config {
    pub fn new(metrics: Metrics, client: impl Into<String>) -> Self {
        Self { limits: Limits::default(), metrics, invocation_timeout_ms: 15_000, client: client.into() }
    }
}

/// The ports lent to one frame. The host owns its state port and changes it between frames;
/// it lends the same port every frame, because core's `Ledger` counts the subscriptions it made
/// on that port.
pub struct Ports<'a> {
    pub state: &'a mut dyn StatePort,
    pub ids: &'a mut dyn IdSource,
}

/// What the host tells core each frame. `viewport` is the one writer of size: logical px
/// (`Metrics::Pixels`) or cells (`Metrics::Cells`), the space `LayoutFrame` takes; a resize is
/// the next frame's viewport.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameInput {
    pub now: Timestamp,
    pub viewport: (f32, f32),
    pub scale: f32,
    pub events: Vec<InputEvent>,
}

/// What a frame hands back. Later cuts add fields; hosts keep compiling.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct FrameOutput {
    pub commands: Vec<RenderCommand>,
    pub diagnostics: Vec<Diagnostic>,
    /// When the host should call `frame` again with nothing else to say; `None` while nothing in
    /// core depends on time.
    pub next_wake: Option<Timestamp>,
    /// The invocations minted since the last frame, in order: core's only outbound write.
    pub outbound: Vec<CommandInvocation>,
    /// What the host runs for the results taken this frame.
    pub effects: Vec<HostEffect>,
}

pub struct Core {
    metrics: Metrics,
    measure: Box<dyn Measure>,
    resolver: Resolver,
    binder: Binder,
    ledger: Ledger,
    scroll: ScrollOffsets,
    theme: Theme,
    commands: Commands,
    drafts: Drafts,
    /// The pointer's press in progress.
    input: Input,
    /// What activations said since the last frame; the frame's diagnostics carry it out.
    notes: Vec<Diagnostic>,
    /// Resumes whose surface had not bound when the host handed them over; each runs at that surface's
    /// first bind, or is dropped when the surface is left first.
    held: Vec<Resume>,
    /// The surface `show` named, and the one whose interest and trees are held.
    wanted: Option<Address>,
    shown: Option<Address>,
    /// The last good frame: what the user saw, which hit-test reads.
    last: Option<(LaidTree, Rendered)>,
}

impl Core {
    pub fn new(config: Config, measure: Box<dyn Measure>) -> Self {
        Self {
            metrics: config.metrics,
            measure,
            resolver: Resolver::new(config.limits.clone()),
            binder: Binder::new(config.limits),
            ledger: Ledger::new(),
            scroll: ScrollOffsets::default(),
            theme: Theme::std(),
            commands: Commands::new(config.client, config.invocation_timeout_ms),
            drafts: Drafts::new(),
            input: Input::new(),
            notes: Vec::new(),
            held: Vec::new(),
            wanted: None,
            shown: None,
            last: None,
        }
    }

    /// Name the one surface displayed. It takes effect at the next frame.
    pub fn show(&mut self, provider: ProviderId, key: RecordKey) {
        self.wanted = Some(Address { provider, schema: SchemaId::new(SurfaceDocument::SCHEMA_NAME), key });
    }

    pub fn frame(&mut self, input: FrameInput, ports: Ports<'_>) -> FrameOutput {
        let FrameInput { now, viewport, scale, events } = input;
        let port = ports.state;
        // Input is judged entirely against the frame the user saw: its geometry and the values bound
        // into it. Nothing of this frame (the surface it switches to, the provider updates it drains,
        // the tree it binds) is in place yet, so no event reads a world the user did not look at.
        let routed = self.route(&events, scale, now, ports.ids, port);
        let mut changes = Vec::new();
        if self.wanted != self.shown {
            self.switch(port, &mut changes);
        }
        changes.extend(port.drain());

        let mut diagnostics = std::mem::take(&mut self.notes);
        diagnostics.extend(routed);
        let mut effects = Vec::new();
        let mut rebound = false;
        for change in &changes {
            let intake = self.resolver.apply(change, port, &mut self.ledger);
            diagnostics.extend(intake.diagnostics);
            for (key, replaced) in intake.changed {
                if replaced {
                    if let Some(tree) = self.resolver.tree(&key).cloned() {
                        let bound = self.binder.bind(tree, port, &mut self.ledger);
                        rebound |= !bound.dirty.is_empty();
                        diagnostics.extend(bound.diagnostics);
                    }
                } else {
                    self.binder.forget(&key, port, &mut self.ledger);
                    self.input.cancel(&key, &mut self.drafts);
                    self.input.clear_focus(&key, &mut self.drafts);
                    self.scroll = ScrollOffsets::default();
                    self.drafts.retain(&key, &HashSet::new());
                }
            }
            let applied = self.binder.apply(change, port, &mut self.ledger);
            rebound |= !applied.dirty.is_empty();
            diagnostics.extend(applied.diagnostics);
            let binder = &self.binder;
            let answered = self.commands.apply(change, now, &|key| binder.tree(key), &mut self.drafts, port, &mut self.ledger);
            diagnostics.extend(answered.diagnostics);
            effects.extend(answered.effects);
        }
        if rebound {
            self.retain_drafts();
        }
        for resume in std::mem::take(&mut self.held) {
            match self.binder.tree(&resume.surface_key) {
                Some(tree) => {
                    let said = self.commands.resume(&resume, tree, &self.drafts, now, ports.ids, port, &mut self.ledger);
                    diagnostics.extend(said);
                }
                None => self.held.push(resume),
            }
        }
        // Results of this frame are applied above, before the deadline is judged: a late result that was
        // already queued wins over the timeout.
        diagnostics.extend(self.commands.tick(now, port, &mut self.ledger));

        let commands = self.draw(viewport, scale, &mut diagnostics);
        FrameOutput {
            commands,
            diagnostics,
            next_wake: self.commands.next_deadline(),
            outbound: self.commands.take_outbound(),
            effects,
        }
    }

    /// The host's semantic activation: the user, or an accessibility action or an automation acting for
    /// them, activated a node of the shown surface. It is the one primitive every input path ends in (pointer and
    /// keyboard routes arrive here too). The invocation it mints is in the next
    /// frame's `outbound`; a refusal (see `Commands::activate`) is said in that frame's `diagnostics`.
    pub fn activate(&mut self, act: Activation, now: Timestamp, ports: Ports<'_>) {
        let Some(tree) = self.shown.as_ref().and_then(|shown| self.binder.tree(shown.key.as_str())) else {
            let node = Some(act.node);
            self.notes.push(Diagnostic { code: Code::ActivationRefused, surface: String::new(), node, detail: "no surface is shown".into() });
            return;
        };
        let said = self.commands.activate(act, tree, &mut self.drafts, now, ports.ids, ports.state, &mut self.ledger);
        self.notes.extend(said);
    }

    /// Answer the command waiting on confirmation (`confirming`). The host shows the question and calls
    /// this with the user's answer; accepting mints with the captures taken at the activation.
    pub fn confirm(&mut self, accept: bool, now: Timestamp, ports: Ports<'_>) {
        self.commands.confirm(accept, now, ports.ids, ports.state, &mut self.ledger);
    }

    /// The command waiting for the user's yes or no, for the host to ask.
    pub fn confirming(&self) -> Option<&Confirming> {
        self.commands.confirming()
    }

    /// Run the command an `OpenExternal` effect named, once the external step has returned. The host
    /// holds the `Resume` across the navigation and hands it back here; the command is minted, or asks
    /// for confirmation, like an activation. A resume handed over before its surface has bound is held and
    /// runs at the first bind; one whose surface is left first is dropped and said. Any other refusal is
    /// said in the next frame's `diagnostics`.
    pub fn resume(&mut self, resume: &Resume, now: Timestamp, ports: Ports<'_>) {
        let Some(tree) = self.binder.tree(&resume.surface_key) else {
            self.held.push(resume.clone());
            return;
        };
        let said = self.commands.resume(resume, tree, &self.drafts, now, ports.ids, ports.state, &mut self.ledger);
        self.notes.extend(said);
    }

    fn route(&mut self, events: &[InputEvent], scale: f32, now: Timestamp, ids: &mut dyn IdSource, port: &mut dyn StatePort) -> Vec<Diagnostic> {
        let mut said = Vec::new();
        let (Some(shown), Some((laid, rendered))) = (&self.shown, &self.last) else { return said };
        let Some(tree) = self.binder.tree(shown.key.as_str()) else { return said };
        let line = self.theme.text.get("body").or_else(|| self.theme.text.get("thing.text")).map_or(16.0, |style| style.size);
        let seen = Seen { rendered, laid, tree, metrics: self.metrics, scale, line };
        let mut owners = Owners { commands: &mut self.commands, drafts: &mut self.drafts, scroll: &mut self.scroll, ids, port, ledger: &mut self.ledger };
        for event in events {
            said.extend(self.input.event(event, &seen, &mut owners, now));
        }
        said
    }

    /// Drop the drafts of nodes the shown surface no longer has.
    fn retain_drafts(&mut self) {
        let Some(shown) = &self.shown else { return };
        let key = shown.key.as_str();
        let live: HashSet<_> = match self.binder.tree(key) {
            Some(tree) => tree.index().keys().map(|id| (*id).clone()).collect(),
            None => HashSet::new(),
        };
        self.drafts.retain(key, &live);
    }

    /// Leave the surface shown and take the one wanted: the interest is held before the one read,
    /// and what the read finds enters as a change like any republish.
    fn switch(&mut self, port: &mut dyn StatePort, changes: &mut Vec<Change>) {
        // A resume is for the surface it names: leaving for another one forgets it.
        let wanted = self.wanted.as_ref().map(|address| address.key.as_str().to_string());
        for resume in std::mem::take(&mut self.held) {
            if wanted.as_deref() == Some(resume.surface_key.as_str()) {
                self.held.push(resume);
            } else {
                let detail = "the surface was left before it bound; the resume is dropped";
                self.notes.push(Diagnostic { code: Code::ActivationRefused, surface: resume.surface_key, node: Some(resume.source), detail: detail.into() });
            }
        }
        if let Some(old) = self.shown.take() {
            self.input.cancel(old.key.as_str(), &mut self.drafts);
            self.input.clear_focus(old.key.as_str(), &mut self.drafts);
            self.resolver.forget(old.key.as_str(), port, &mut self.ledger);
            self.binder.forget(old.key.as_str(), port, &mut self.ledger);
            self.commands.forget(old.key.as_str(), port, &mut self.ledger);
            self.ledger.release(port, &Interest::Record(old));
            self.scroll = ScrollOffsets::default();
            self.last = None;
        }
        if let Some(new) = self.wanted.clone() {
            self.ledger.hold(port, &Interest::Record(new.clone()));
            match port.read(&new) {
                Lookup::Present(entry) => changes.push(Change::Upsert(entry)),
                Lookup::Refused(refusal) => changes.push(Change::Refused(refusal)),
                Lookup::Absent => {}
            }
        }
        self.shown = self.wanted.clone();
    }

    fn draw(&mut self, viewport: (f32, f32), scale: f32, diagnostics: &mut Vec<Diagnostic>) -> Vec<RenderCommand> {
        let Some(address) = &self.shown else {
            self.last = None;
            return Vec::new();
        };
        let Some(tree) = self.binder.tree(address.key.as_str()) else {
            self.last = None;
            return Vec::new();
        };
        let frame = LayoutFrame { viewport, scale, metrics: self.metrics };
        match layout(tree, &frame, self.measure.as_mut()) {
            Ok(laid) => {
                self.input.reconcile(tree, &laid, &mut self.scroll, &mut self.drafts);
                let states = self.commands.view(address.key.as_str());
                let session = Session::new(&self.drafts, &states).with_focus(self.input.focus_view());
                let input = RenderInput { scale, metrics: self.metrics, viewport, scroll: &self.scroll, theme: &self.theme, session };
                let rendered = render(tree, &laid, &input, self.measure.as_mut());
                diagnostics.extend(rendered.diagnostics.iter().cloned());
                let commands = rendered.commands.clone();
                self.last = Some((laid, rendered));
                commands
            }
            Err(LayoutError::OutOfRange(diagnostic)) => {
                diagnostics.push(diagnostic);
                self.last.as_ref().map(|(_, rendered)| rendered.commands.clone()).unwrap_or_default()
            }
            // The host's room, not a document fault: nothing is drawn and the last good frame stays.
            Err(LayoutError::Frame(_)) => Vec::new(),
        }
    }
}
