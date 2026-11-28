//! The frame entry: one `Core::frame` call per frame the host makes drains the port, resolves,
//! binds, lays out and renders. Core owns the pipeline order and is the only caller of
//! `StatePort::drain`; it reads no clock, sleeps nowhere and never awaits. Later cuts extend
//! `frame` in place with their own step; there is no second entry.

use thing_contract::{DatabaseEntry, ProviderId, RecordKey, SchemaId, SurfaceDocument};

use crate::bind::Binder;
use crate::diagnostic::Diagnostic;
use crate::input::InputEvent;
use crate::layout::{LaidTree, LayoutError, LayoutFrame, Measure, Metrics, layout};
use crate::port::{Address, Change, Interest, Ledger, Lookup, StatePort};
use crate::render::{RenderCommand, RenderInput, Rendered, ScrollOffsets, render};
use crate::resolve::{Limits, Resolver};
use crate::theme::Theme;
use crate::time::Timestamp;

/// What a core is built with. `metrics` is the mode of the one `Measure` core owns.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub limits: Limits,
    pub metrics: Metrics,
}

impl Config {
    pub fn new(metrics: Metrics) -> Self {
        Self { limits: Limits::default(), metrics }
    }
}

/// The ports lent to one frame. The host owns its state port and changes it between frames;
/// it lends the same port every frame, because core's `Ledger` counts the subscriptions it made
/// on that port.
pub struct Ports<'a> {
    pub state: &'a mut dyn StatePort,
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
}

pub struct Core {
    metrics: Metrics,
    measure: Box<dyn Measure>,
    resolver: Resolver,
    binder: Binder,
    ledger: Ledger,
    scroll: ScrollOffsets,
    theme: Theme,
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
        // Input routes only to owners that exist; none does yet, so events change nothing.
        let FrameInput { now: _, viewport, scale, events: _ } = input;
        let port = ports.state;
        let mut changes = Vec::new();
        if self.wanted != self.shown {
            self.switch(port, &mut changes);
        }
        changes.extend(port.drain());

        let mut diagnostics = Vec::new();
        for change in &changes {
            let intake = self.resolver.apply(change, port, &mut self.ledger);
            diagnostics.extend(intake.diagnostics);
            for (key, replaced) in intake.changed {
                if replaced {
                    if let Some(tree) = self.resolver.tree(&key).cloned() {
                        diagnostics.extend(self.binder.bind(tree, port, &mut self.ledger).diagnostics);
                    }
                } else {
                    self.binder.forget(&key, port, &mut self.ledger);
                }
            }
            diagnostics.extend(self.binder.apply(change, port, &mut self.ledger).diagnostics);
        }

        let commands = self.draw(viewport, scale, &mut diagnostics);
        FrameOutput { commands, diagnostics, next_wake: None }
    }

    /// Leave the surface shown and take the one wanted: the interest is held before the one read,
    /// and what the read finds enters as a change like any republish.
    fn switch(&mut self, port: &mut dyn StatePort, changes: &mut Vec<Change>) {
        if let Some(old) = self.shown.take() {
            self.resolver.forget(old.key.as_str(), port, &mut self.ledger);
            self.binder.forget(old.key.as_str(), port, &mut self.ledger);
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
        let tree = self.shown.as_ref().and_then(|address| self.binder.tree(address.key.as_str()));
        let Some(tree) = tree else {
            self.last = None;
            return Vec::new();
        };
        let frame = LayoutFrame { viewport, scale, metrics: self.metrics };
        match layout(tree, &frame, self.measure.as_mut()) {
            Ok(laid) => {
                let input = RenderInput { scale, metrics: self.metrics, viewport, scroll: &self.scroll, theme: &self.theme };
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
