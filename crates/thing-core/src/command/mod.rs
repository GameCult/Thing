//! Commands: the one owner of invocation minting, the invocation lifecycle and result validation.
//! It follows the Resolver and Binder: it is handed what the frame drained and never drains, reads
//! no clock (time is a parameter) and awaits nothing. Core writes no record but an invocation, and
//! that leaves through `take_outbound`, never through a port.
//!
//! Every way of minting (a press, a key, a confirmed dialog, a resume after an external step)
//! ends in `mint`. A user action mints one id; nothing re-mints.

mod capture;
mod lifecycle;
#[cfg(test)]
mod tests;
mod validate;

use std::collections::HashMap;

use thing_contract::{
    CapturedInput, CommandDecl, CommandInvocation, CommandRef, CommandResult, DatabaseEntry,
    DragEventPayload, DragPhase, FiniteF64, InputValue, KeyModifiers, Node, PointerButton,
    PointerEventPayload, PointerHitTarget, PointerPhase, RecordPayload, Seq, Version,
    WheelEventPayload, WheelUnit, wire,
};

use crate::bind::{Bound, BoundTree, Field, Located};
use crate::diagnostic::{Code, Diagnostic};
use crate::input::Drafts;
use crate::layout::Rect;
use crate::port::{IdSource, Interest, Ledger, Prefix, StatePort};
use crate::render::Rendered;
use crate::time::Timestamp;

pub use lifecycle::Answered;

/// The empty MessagePack array: a payload record with no slots. Non-interactive commands carry this.
const EMPTY_PAYLOAD: [u8; 1] = [0x90];

/// Execution lane for a live invocation. Only `Lane::Control` drives node busyness and sticky marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Lane {
    Control,
    PointerDiscrete,
    PointerMove,
    Wheel,
    LiveValue,
}

/// Coalesced continuous stream kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum StreamKind {
    Move,
    Wheel,
    TextChange,
    SliderScrub,
}

/// One in-flight / pending stream slot per `(surface_key, laid_node_id, stream_kind)` so `Repeat`
/// instances never collide.
pub(crate) type StreamKey = (String, String, StreamKind);

/// Latest pending raw sample waiting for its in-flight stream invocation to settle before post-draw flush.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PendingStream {
    Move {
        laid_node: String,
        command_id: String,
        at: (f32, f32),
        button: PointerButton,
        modifiers: KeyModifiers,
    },
    Wheel {
        laid_node: String,
        command_id: String,
        at: (f32, f32),
        delta_x: f64,
        delta_y: f64,
        unit: WheelUnit,
        modifiers: KeyModifiers,
    },
    LiveValue {
        laid_node: String,
        command_id: String,
        flush_at: Option<Timestamp>,
    },
}

/// A deferred pointer-cancel invocation queued during reconcile/modal-trap and drained on post-draw flush.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct QueuedCancel {
    pub surface_key: String,
    pub surface_version: Version,
    pub laid_node: String,
    pub declared_source: String,
    pub items: Vec<String>,
    pub command_id: String,
    pub payload: PointerEventPayload,
}

/// A deferred drag-cancel invocation queued during reconcile/modal-trap/vanish and drained on post-draw flush.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct QueuedDragCancel {
    pub surface_key: String,
    pub surface_version: Version,
    pub laid_node: String,
    pub declared_source: String,
    pub items: Vec<String>,
    pub command_id: String,
    pub payload: DragEventPayload,
}

pub(crate) fn fin(v: f64) -> FiniteF64 {
    FiniteF64::try_new(v).expect("expected finite f64")
}

/// Sanitize raw logical surface coordinates `at` into finite `f64` values, falling back to `0.0`
/// for non-finite components so direct Rust inputs can never panic `PointerEventPayload::new`.
pub(crate) fn sanitize_surface_coords(at: (f32, f32)) -> (f64, f64) {
    let sx = if at.0.is_finite() { f64::from(at.0) } else { 0.0 };
    let sy = if at.1.is_finite() { f64::from(at.1) } else { 0.0 };
    (sx, sy)
}

/// Compute `(x, y, local_x, local_y, width, height)` for a logical pointer position `at` against a
/// node's scrolled logical `Placed::rect`. `local_x`/`local_y` are node-relative logical px;
/// `x`/`y` are normalized by `width`/`height` (unclamped during drag, `0.0` when `w <= 0`/`h <= 0`
/// or non-finite). Every returned component is guaranteed finite.
pub(crate) fn compute_local_coords(at: (f32, f32), rect: Rect) -> (f64, f64, f64, f64, f64, f64) {
    let width = if rect.w.is_finite() && rect.w > 0.0 { f64::from(rect.w) } else { 0.0 };
    let height = if rect.h.is_finite() && rect.h > 0.0 { f64::from(rect.h) } else { 0.0 };
    let local_x = if at.0.is_finite() && rect.x.is_finite() {
        let v = f64::from(at.0) - f64::from(rect.x);
        if v.is_finite() { v } else { 0.0 }
    } else {
        0.0
    };
    let local_y = if at.1.is_finite() && rect.y.is_finite() {
        let v = f64::from(at.1) - f64::from(rect.y);
        if v.is_finite() { v } else { 0.0 }
    } else {
        0.0
    };
    let x = if width > 0.0 && local_x.is_finite() {
        let v = local_x / width;
        if v.is_finite() { v } else { 0.0 }
    } else {
        0.0
    };
    let y = if height > 0.0 && local_y.is_finite() {
        let v = local_y / height;
        if v.is_finite() { v } else { 0.0 }
    } else {
        0.0
    };
    (x, y, local_x, local_y, width, height)
}

/// What the user did to one node.
#[derive(Clone, Debug, PartialEq)]
pub struct Activation {
    /// The laid id, instance ids included.
    pub node: String,
    pub kind: ActivationKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ActivationKind {
    /// A Button or an Overlay's dismissal.
    Press,
    /// A Toggle, a Slider or a Select took a value; it is written to Drafts first, then the command fires.
    Change(InputValue),
    /// A TextInput's submit.
    Submit,
}

/// What the host runs for a provider's result. Closed.
#[derive(Clone, Debug, PartialEq)]
pub enum HostEffect {
    OpenSurface { key: String },
    OpenExternal { url: String, resume: Resume },
}

/// The command to run when an external step returns. The host holds it across a navigation (the
/// session dies on `location.assign`) and hands it to `Core::resume`. `source` and `items` are the
/// invocation's, so a resumed command names the same row.
#[derive(Clone, Debug, PartialEq)]
pub struct Resume {
    pub surface_key: String,
    pub command: String,
    pub source: String,
    pub items: Vec<String>,
}

/// Why a node shows a fault: the last terminal answer of an invocation issued from it, until it mints again.
#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Denied { reason: String },
    Failed { reason: String },
    Malformed,
    TimedOut,
}

/// What render and accessibility read of one node. Derived from the live invocations; nothing is
/// stored on a node.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NodeState {
    /// A non-terminal invocation was issued from this node.
    pub busy: bool,
    pub mark: Option<Mark>,
    /// The message of the latest Pending result of a busy node's invocation.
    pub pending: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NodeStates {
    nodes: HashMap<String, NodeState>,
}

impl NodeStates {
    /// The state of a laid node; a node nothing happened to is the default.
    pub fn get(&self, node: &str) -> NodeState {
        self.nodes.get(node).cloned().unwrap_or_default()
    }
}

/// A command waiting for the user's yes. Its captures are the values at the user's action.
#[derive(Clone, Debug, PartialEq)]
pub struct Confirming {
    pub surface: String,
    pub node: String,
    pub command: String,
    pub text: String,
    prepared: Prepared,
}

impl Confirming {
    pub fn captured(&self) -> &[CapturedInput] {
        &self.prepared.captured
    }
}

/// Everything an invocation is except its id and its time: what a confirm holds until the user answers.
#[derive(Clone, Debug, PartialEq)]
struct Prepared {
    surface: String,
    provider: String,
    version: Version,
    command: String,
    payload: RecordPayload,
    captured: Vec<CapturedInput>,
    held: Vec<(String, InputValue)>,
    source: String,
    items: Vec<String>,
    lane: Lane,
    stream_key: Option<StreamKey>,
    diag_node: Option<String>,
    /// The laid node the user acted on; `Some` only for `Lane::Control` node activations.
    issuing: Option<String>,
    /// The instance prefixes around the issuing node, innermost first.
    scope: Vec<String>,
    arg: Option<String>,
}

/// An invocation core issued. Terminal ones stay so a late result is judged, not lost.
#[derive(Clone, Debug)]
struct Live {
    surface: String,
    lane: Lane,
    stream_key: Option<StreamKey>,
    diag_node: Option<String>,
    issuing: Option<String>,
    state: State,
    /// The highest result `seq` taken.
    highest: i32,
    deadline: Timestamp,
    /// When it went terminal; `None` while it waits.
    done: Option<Timestamp>,
    held: Vec<(String, InputValue)>,
    scope: Vec<String>,
    interest: Interest,
    source: String,
    items: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
enum State {
    Issued,
    Pending(String),
    Completed,
    Denied,
    Failed,
    Malformed,
    TimedOut,
}

impl State {
    fn is_terminal(&self) -> bool {
        !matches!(self, State::Issued | State::Pending(_))
    }
}

pub struct Commands {
    client: String,
    timeout_ms: u32,
    stream_timeout_ms: u32,
    text_change_debounce_ms: u32,
    live: Vec<Live>,
    marks: HashMap<(String, String), Mark>,
    confirming: Option<Confirming>,
    outbound: Vec<CommandInvocation>,
    pending_streams: HashMap<StreamKey, PendingStream>,
    ready_streams: Vec<StreamKey>,
    queued_cancels: Vec<QueuedCancel>,
    queued_drag_cancels: Vec<QueuedDragCancel>,
}

fn fault(surface: &str, node: Option<&str>, code: Code, detail: impl Into<String>) -> Diagnostic {
    Diagnostic { code, surface: surface.to_string(), node: node.map(str::to_string), detail: detail.into() }
}

/// An activation core did not act on because the caller asked for something invalid; nothing was
/// minted and no draft was written. A host treats it as a bug in itself.
fn refused(surface: &str, node: &str, detail: &str) -> Diagnostic {
    fault(surface, Some(node), Code::ActivationRefused, detail)
}

/// An otherwise valid activation a user state stopped (a command waits for confirmation, or the control
/// is disabled or waits for its result); nothing was minted and no draft was written. A host may show
/// or drop it and never treats it as a bug.
fn blocked(surface: &str, node: &str, detail: &str) -> Diagnostic {
    fault(surface, Some(node), Code::ActivationBlocked, detail)
}

/// A v4 UUID from 16 bytes: the version and variant bits are core's, so a minted id is always
/// UUID-shaped and dot-free (a result key splits at its last dot).
fn uuid(ids: &mut dyn IdSource) -> String {
    let mut bytes = [0u8; 16];
    ids.fill(&mut bytes);
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

/// The key prefix every result of `invocation` shares, derived from the contract's one key
/// scheme: a result's key is this followed by its `seq`.
fn result_prefix(invocation: &CommandInvocation) -> String {
    let key = CommandResult::pending(invocation, Seq::first(), "").record_key();
    key[..key.rfind('.').map_or(key.len(), |dot| dot + 1)].to_string()
}

/// The command a node fires for an activation, when the node takes that kind of activation.
fn command_of<'a>(node: &'a Node, kind: &ActivationKind) -> Option<&'a CommandRef> {
    match (node, kind) {
        (Node::Button(n), ActivationKind::Press) => Some(&n.on_activate),
        (Node::Overlay(n), ActivationKind::Press) => Some(&n.dismiss),
        (Node::TextInput(n), ActivationKind::Submit) => Some(&n.submit),
        (Node::Toggle(n), ActivationKind::Change(InputValue::Bool(_))) => Some(&n.on_change),
        (Node::Slider(n), ActivationKind::Change(InputValue::Number(_))) => Some(&n.commit),
        (Node::Select(n), ActivationKind::Change(InputValue::Choice(_))) => Some(&n.on_change),
        _ => None,
    }
}

pub(crate) fn node_on_pointer(node: &Node) -> Option<&CommandRef> {
    match node {
        Node::Box(n) => n.on_pointer.as_ref(),
        Node::Path(n) => n.on_pointer.as_ref(),
        Node::Plot(n) => n.on_pointer.as_ref(),
        _ => None,
    }
}

pub(crate) fn node_on_wheel(node: &Node) -> Option<&CommandRef> {
    match node {
        Node::Box(n) => n.on_wheel.as_ref(),
        Node::Path(n) => n.on_wheel.as_ref(),
        Node::Plot(n) => n.on_wheel.as_ref(),
        _ => None,
    }
}

fn root_node_id(node: &Node) -> String {
    match node {
        Node::Box(n) => n.common.id.clone(),
        Node::Text(n) => n.common.id.clone(),
        Node::Image(n) => n.common.id.clone(),
        Node::Button(n) => n.common.id.clone(),
        Node::Toggle(n) => n.common.id.clone(),
        Node::Slider(n) => n.common.id.clone(),
        Node::TextInput(n) => n.common.id.clone(),
        Node::Select(n) => n.common.id.clone(),
        Node::Repeat(n) => n.common.id.clone(),
        Node::Overlay(n) => n.common.id.clone(),
        Node::Plot(n) => n.common.id.clone(),
        Node::Embed(n) => n.common.id.clone(),
        Node::Use(n) => n.common.id.clone(),
        Node::Path(n) => n.common.id.clone(),
        Node::Slot(_) => String::new(),
    }
}

fn is_interaction_schema(schema: &str) -> bool {
    schema == PointerEventPayload::SCHEMA_NAME
        || schema == WheelEventPayload::SCHEMA_NAME
        || schema == DragEventPayload::SCHEMA_NAME
}

/// Where a command is fired from: the declared id of its source, and the instances around it.
struct Origin {
    issuing: Option<String>,
    source: String,
    scope: Vec<String>,
    items: Vec<String>,
    arg: Option<String>,
}

impl Commands {
    pub fn new(client: impl Into<String>, timeout_ms: u32, stream_timeout_ms: u32) -> Self {
        Self {
            client: client.into(),
            timeout_ms,
            stream_timeout_ms,
            text_change_debounce_ms: 0,
            live: Vec::new(),
            marks: HashMap::new(),
            confirming: None,
            outbound: Vec::new(),
            pending_streams: HashMap::new(),
            ready_streams: Vec::new(),
            queued_cancels: Vec::new(),
            queued_drag_cancels: Vec::new(),
        }
    }

    pub fn set_text_change_debounce_ms(&mut self, ms: u32) {
        self.text_change_debounce_ms = ms;
    }

    pub fn set_stream_timeout_ms(&mut self, ms: u32) {
        self.stream_timeout_ms = ms;
    }

    pub(crate) fn clear(&mut self) {
        self.live.clear();
        self.marks.clear();
        self.confirming = None;
        self.outbound.clear();
        self.pending_streams.clear();
        self.ready_streams.clear();
        self.queued_cancels.clear();
        self.queued_drag_cancels.clear();
    }

    pub(super) fn timeout_for(&self, lane: Lane) -> u32 {
        match lane {
            Lane::PointerMove | Lane::Wheel | Lane::LiveValue => self.stream_timeout_ms,
            Lane::Control | Lane::PointerDiscrete => self.timeout_ms,
        }
    }

    /// The one commit primitive: the user acted on `act.node` of `tree`. Every path calls it. It
    /// mints one invocation, or nothing. A refusal (a node that is not a command source for this kind, a
    /// node nobody laid, a change the input does not take) answers with a `Code::ActivationRefused`
    /// diagnostic, whatever the user is doing; a well-formed activation a user state stops (a command
    /// waiting on confirmation, a change to a busy control) answers with `Code::ActivationBlocked`. A press
    /// on a disabled or busy button is neither: the user sees it, so it stays silent.
    #[allow(clippy::too_many_arguments)]
    pub fn activate(
        &mut self,
        act: Activation,
        tree: &BoundTree,
        drafts: &mut Drafts,
        now: Timestamp,
        ids: &mut dyn IdSource,
        port: &mut dyn StatePort,
        ledger: &mut Ledger,
    ) -> Vec<Diagnostic> {
        let surface = tree.resolved().document().record_key();
        let Some(located) = tree.locate(&act.node) else {
            return vec![refused(&surface, &act.node, "the node is not in the surface")];
        };
        // A Param command is the same refusal: resolve leaves none in a tree, so none reaches here.
        let Some(CommandRef::Id(command)) = command_of(located.node, &act.kind) else {
            return vec![refused(&surface, &act.node, "the node fires no command for this activation")];
        };
        // Caller bugs are told before user states: a malformed activation is a bug whatever the user is doing.
        let taken = match &act.kind {
            ActivationKind::Change(value) => match capture::change(tree, &act.node, located.node, value) {
                Ok(taken) => Some(taken),
                Err(detail) => return vec![refused(&surface, &act.node, detail)],
            },
            _ => None,
        };
        // A control that takes no change holds no value the user did not send: the gate is before the draft.
        let stopped = if taken.is_some() { self.refuses_change(tree, &act.node) } else { self.confirming_refusal(&surface, &act.node) };
        if let Some(stopped) = stopped {
            return vec![stopped];
        }
        if let Some(taken) = taken {
            drafts.set(&surface, &act.node, taken);
        }
        if self.holds(tree, &act.node) {
            return Vec::new();
        }
        if matches!(act.kind, ActivationKind::Submit) {
            self.drop_pending_live(&surface, &act.node, StreamKind::TextChange);
        } else if matches!(located.node, Node::Slider(_))
            && matches!(act.kind, ActivationKind::Change(InputValue::Number(_)))
        {
            self.drop_pending_live(&surface, &act.node, StreamKind::SliderScrub);
        }
        let Some(decl) = tree.resolved().document().commands.iter().find(|decl| decl.id == command.id) else {
            return vec![fault(&surface, Some(&act.node), Code::UndeclaredCommand, "the command is not declared")];
        };
        let arg = if let Node::Button(button) = located.node
            && matches!(act.kind, ActivationKind::Press)
            && button.arg.is_some()
        {
            match tree.value(&act.node, Field::ButtonArg) {
                Some(Bound::Text(s)) => Some(s.clone()),
                _ => None,
            }
        } else {
            None
        };
        let origin = Origin {
            issuing: Some(act.node.clone()),
            source: located.declared,
            scope: located.prefixes,
            items: located.items,
            arg,
        };
        let prepared = match self.prepare(tree, drafts, decl, origin) {
            Ok(prepared) => prepared,
            Err(diagnostic) => return vec![diagnostic],
        };
        self.begin(prepared, act.node, decl.confirm.as_ref(), now, ids, port, ledger)
    }

    /// Why `node` takes no change now, said as `Code::ActivationBlocked`: a command waits for confirmation,
    /// or its own invocation waits for a result. A change that is blocked writes no draft, so a busy
    /// control never holds a value that was not sent. A press on a disabled or busy button stays silent
    /// (`activate`); a change is an edit the user made and is told.
    pub(crate) fn refuses_change(&self, tree: &BoundTree, node: &str) -> Option<Diagnostic> {
        let surface = tree.resolved().document().record_key();
        if let Some(waiting) = self.confirming_refusal(&surface, node) {
            return Some(waiting);
        }
        self.holds(tree, node).then(|| blocked(&surface, node, "the control is waiting for a result"))
    }

    fn confirming_refusal(&self, surface: &str, node: &str) -> Option<Diagnostic> {
        self.confirming.is_some().then(|| blocked(surface, node, "a command is waiting for confirmation"))
    }

    /// Whether `node` is a disabled Button or has an invocation waiting for its result.
    fn holds(&self, tree: &BoundTree, node: &str) -> bool {
        let disabled = tree.value(node, Field::Enabled) == Some(&Bound::Bool(false));
        disabled || self.busy(&tree.resolved().document().record_key(), node)
    }

    /// Answer the command waiting on confirmation. Accepting mints with the captures taken at the
    /// user's action; rejecting drops it and draws no id.
    pub fn confirm(&mut self, accept: bool, now: Timestamp, ids: &mut dyn IdSource, port: &mut dyn StatePort, ledger: &mut Ledger) {
        if let Some(confirming) = self.confirming.take()
            && accept
        {
            self.mint(confirming.prepared, now, ids, port, ledger);
        }
    }

    pub fn confirming(&self) -> Option<&Confirming> {
        self.confirming.as_ref()
    }

    /// Run the command an external step named, as the invocation that asked for it: its declared
    /// captures, its source and items, no issuing node (nothing is marked busy).
    #[allow(clippy::too_many_arguments)]
    pub fn resume(
        &mut self,
        resume: &Resume,
        tree: &BoundTree,
        drafts: &Drafts,
        now: Timestamp,
        ids: &mut dyn IdSource,
        port: &mut dyn StatePort,
        ledger: &mut Ledger,
    ) -> Vec<Diagnostic> {
        let surface = tree.resolved().document().record_key();
        let decl = tree.resolved().document().commands.iter().find(|decl| decl.id == resume.command);
        let (Some(decl), true) = (decl, surface == resume.surface_key) else {
            return vec![fault(&surface, None, Code::UndeclaredCommand, "the command to resume is not declared at the held version")];
        };
        if is_interaction_schema(decl.payload_schema.as_str()) {
            return vec![fault(
                &surface,
                None,
                Code::ActivationRefused,
                "cannot resume a pointer or wheel interaction command",
            )];
        }
        let scope = tree.locate_source(&resume.source, &resume.items).map(|located| located.prefixes).unwrap_or_default();
        let origin = Origin { issuing: None, source: resume.source.clone(), scope, items: resume.items.clone(), arg: None };
        match self.prepare(tree, drafts, decl, origin) {
            Ok(prepared) => self.begin(prepared, resume.source.clone(), decl.confirm.as_ref(), now, ids, port, ledger),
            Err(diagnostic) => vec![diagnostic],
        }
    }

    /// The invocations minted since the last call, in order.
    pub fn take_outbound(&mut self) -> Vec<CommandInvocation> {
        std::mem::take(&mut self.outbound)
    }

    /// What render and accessibility read for `surface`.
    pub fn view(&self, surface: &str) -> NodeStates {
        let mut nodes: HashMap<String, NodeState> = HashMap::new();
        for ((held, node), mark) in &self.marks {
            if held == surface {
                nodes.entry(node.clone()).or_default().mark = Some(mark.clone());
            }
        }
        for live in self.live.iter().filter(|live| {
            matches!(live.lane, Lane::Control) && live.surface == surface && !live.state.is_terminal()
        }) {
            if let Some(node) = &live.issuing {
                let state = nodes.entry(node.clone()).or_default();
                state.busy = true;
                if let State::Pending(message) = &live.state {
                    state.pending = Some(message.clone());
                }
            }
        }
        NodeStates { nodes }
    }

    /// The surface is no longer shown: its invocations leave the table with their interests, its
    /// marks go, pending/ready streams and queued cancels for it are cleared, and a confirmation
    /// waiting on it is dropped.
    pub fn forget(&mut self, surface: &str, port: &mut dyn StatePort, ledger: &mut Ledger) {
        for live in self.live.iter().filter(|live| live.surface == surface && !live.state.is_terminal()) {
            ledger.release(port, &live.interest);
        }
        self.live.retain(|live| live.surface != surface);
        self.marks.retain(|(held, _), _| held != surface);
        self.pending_streams.retain(|(held, _, _), _| held != surface);
        self.ready_streams.retain(|(held, _, _)| held != surface);
        self.queued_cancels.retain(|cancel| cancel.surface_key != surface);
        self.queued_drag_cancels.retain(|cancel| cancel.surface_key != surface);
        if self.confirming.as_ref().is_some_and(|confirming| confirming.surface == surface) {
            self.confirming = None;
        }
    }

    pub(crate) fn busy(&self, surface: &str, node: &str) -> bool {
        self.live.iter().any(|live| {
            matches!(live.lane, Lane::Control)
                && !live.state.is_terminal()
                && live.surface == surface
                && live.issuing.as_deref() == Some(node)
        })
    }

    fn has_in_flight(&self, key: &StreamKey) -> bool {
        self.live.iter().any(|live| !live.state.is_terminal() && live.stream_key.as_ref() == Some(key))
    }

    /// Drop any queued `PointerMove` sample for `(surface, laid_node)` from both `pending_streams`
    /// and `ready_streams` so a stale move can never flush after `Up` or `Cancel`.
    pub(crate) fn drop_pending_move(&mut self, surface: &str, laid_node: &str) {
        let key = (surface.to_string(), laid_node.to_string(), StreamKind::Move);
        self.pending_streams.remove(&key);
        self.ready_streams.retain(|k| k != &key);
    }

    /// Drop any queued `LiveValue` sample (`TextChange` or `SliderScrub`) for `(surface, laid_node)`
    /// from both `pending_streams` and `ready_streams` so a stale live callback never races `submit`/`commit`/`cancel`.
    pub(crate) fn drop_pending_live(&mut self, surface: &str, laid_node: &str, kind: StreamKind) {
        let key = (surface.to_string(), laid_node.to_string(), kind);
        self.pending_streams.remove(&key);
        self.ready_streams.retain(|k| k != &key);
    }

    /// Drop all queued `LiveValue` entries of `kind` for `surface` (or across all surfaces when
    /// `None`) from both `pending_streams` and `ready_streams`.
    pub(crate) fn drop_live_kind(&mut self, surface: Option<&str>, kind: StreamKind) {
        self.pending_streams.retain(|(s, _, k), _| *k != kind || surface.is_some_and(|target| s != target));
        self.ready_streams.retain(|(s, _, k)| *k != kind || surface.is_some_and(|target| s != target));
    }

    /// Coalesced live-value callback (`TextInput.on_change` or `Slider.on_scrub`) on `Lane::LiveValue`.
    /// Never marks the control busy, ignores `clear_drafts`/`effect`, auto-attaches self capture, and
    /// respects `text_change_debounce_ms` for `StreamKind::TextChange`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn activate_live_value(
        &mut self,
        laid_node: &str,
        command_id: &str,
        kind: StreamKind,
        tree: &BoundTree,
        drafts: &Drafts,
        now: Timestamp,
        ids: &mut dyn IdSource,
        port: &mut dyn StatePort,
        ledger: &mut Ledger,
    ) -> Vec<Diagnostic> {
        let document = tree.resolved().document();
        let surface = document.record_key();
        let key: StreamKey = (surface, laid_node.to_string(), kind);
        let debounce_ms = if matches!(kind, StreamKind::TextChange) { self.text_change_debounce_ms } else { 0 };
        if debounce_ms > 0 {
            let flush_at = now.plus_ms(debounce_ms);
            self.ready_streams.retain(|k| k != &key);
            self.pending_streams.insert(
                key,
                PendingStream::LiveValue {
                    laid_node: laid_node.to_string(),
                    command_id: command_id.to_string(),
                    flush_at: Some(flush_at),
                },
            );
            return Vec::new();
        }
        if self.has_in_flight(&key) {
            self.pending_streams.insert(
                key,
                PendingStream::LiveValue {
                    laid_node: laid_node.to_string(),
                    command_id: command_id.to_string(),
                    flush_at: None,
                },
            );
            return Vec::new();
        }
        self.pending_streams.remove(&key);
        self.ready_streams.retain(|k| k != &key);
        match self.prepare_live_value(tree, drafts, laid_node, command_id, key) {
            Ok(prepared) => {
                self.mint(prepared, now, ids, port, ledger);
                Vec::new()
            }
            Err(diag) => vec![diag],
        }
    }

    fn prepare_live_value(
        &self,
        tree: &BoundTree,
        drafts: &Drafts,
        laid_node: &str,
        command_id: &str,
        key: StreamKey,
    ) -> Result<Prepared, Diagnostic> {
        let document = tree.resolved().document();
        let surface = document.record_key();
        let Some(located) = tree.locate(laid_node) else {
            return Err(refused(&surface, laid_node, "the node is not in the surface"));
        };
        let Some(decl) = document.commands.iter().find(|decl| decl.id == command_id) else {
            return Err(fault(&surface, Some(laid_node), Code::UndeclaredCommand, "the command is not declared"));
        };
        if decl.confirm.is_some() || is_interaction_schema(&decl.payload_schema) {
            return Err(refused(&surface, laid_node, "command is not a valid live value handler"));
        }
        let captured = capture::capture_live(
            tree,
            drafts,
            &surface,
            &located.prefixes,
            decl,
            laid_node,
            &located.declared,
            located.node,
        )
        .map_err(|node| fault(&surface, Some(&node), Code::CaptureUnavailable, "the captured input has no value to send"))?;
        Ok(Prepared {
            surface,
            provider: document.provider_id.clone(),
            version: document.version,
            command: decl.id.clone(),
            payload: RecordPayload { schema: decl.payload_schema.clone(), bytes: EMPTY_PAYLOAD.to_vec() },
            captured: captured.inputs,
            held: Vec::new(),
            source: located.declared,
            items: located.items,
            lane: Lane::LiveValue,
            stream_key: Some(key),
            diag_node: Some(laid_node.to_string()),
            issuing: None,
            scope: located.prefixes,
            arg: None,
        })
    }

    /// Queue a deferred `PointerPhase::Cancel` (e.g. when a modal traps an active interactive press)
    /// and drop any pending `Move` sample for that node.
    pub(crate) fn queue_cancel(&mut self, cancel: QueuedCancel) {
        self.drop_pending_move(&cancel.surface_key, &cancel.laid_node);
        self.queued_cancels.push(cancel);
    }

    /// Queue a deferred `DragPhase::Cancel` (e.g. when reconcile cancels an active `ItemDrag`).
    pub(crate) fn queue_drag_cancel(&mut self, cancel: QueuedDragCancel) {
        self.queued_drag_cancels.push(cancel);
    }

    /// Drop deferred modal-trap pointer cancels for `surface`, or across all surfaces when `None`
    /// (preserving any queued `DragPhase::Cancel` on `queued_drag_cancels`).
    pub(crate) fn drop_queued_pointer_cancels(&mut self, surface: Option<&str>) {
        match surface {
            Some(surface) => self.queued_cancels.retain(|cancel| cancel.surface_key != surface),
            None => self.queued_cancels.clear(),
        }
    }

    /// Drop deferred modal-trap pointer and drag cancels for `surface`, or across all surfaces when `None`.
    pub(crate) fn drop_queued_cancels(&mut self, surface: Option<&str>) {
        self.drop_queued_pointer_cancels(surface);
        match surface {
            Some(surface) => {
                self.queued_drag_cancels.retain(|cancel| cancel.surface_key != surface);
            }
            None => {
                self.queued_drag_cancels.clear();
            }
        }
    }

    /// Discrete drag lifecycle event (`Start`, `Drop`, `Cancel`). Never blocks on `busy`, and blocks
    /// on `confirming` only for `Start` (`Drop`/`Cancel` bypass `confirming` so drag cleanup never deadlocks).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn activate_drag_discrete(
        &mut self,
        laid_node: &str,
        command_id: &str,
        payload: DragEventPayload,
        tree: &BoundTree,
        drafts: &Drafts,
        now: Timestamp,
        ids: &mut dyn IdSource,
        port: &mut dyn StatePort,
        ledger: &mut Ledger,
    ) -> Vec<Diagnostic> {
        let document = tree.resolved().document();
        let surface = document.record_key();
        if matches!(payload.phase, DragPhase::Start)
            && let Some(waiting) = self.confirming_refusal(&surface, laid_node)
        {
            return vec![waiting];
        }
        let Some(located) = tree.locate(laid_node) else {
            return vec![refused(&surface, laid_node, "the node is not in the surface")];
        };
        let Some(decl) = document.commands.iter().find(|decl| decl.id == command_id) else {
            return vec![fault(&surface, Some(laid_node), Code::UndeclaredCommand, "the command is not declared")];
        };
        if decl.confirm.is_some() || decl.payload_schema != DragEventPayload::SCHEMA_NAME {
            return vec![refused(&surface, laid_node, "command is not a valid drag lifecycle handler")];
        }
        let encoded = match wire::encode_drag_event(&payload) {
            Ok(encoded) => encoded,
            Err(_) => return vec![refused(&surface, laid_node, "failed to encode drag event payload")],
        };
        let prepared = match Self::prepare_interaction(
            tree,
            drafts,
            laid_node,
            decl,
            located,
            encoded,
            Lane::PointerDiscrete,
            None,
        ) {
            Ok(prepared) => prepared,
            Err(diag) => return vec![diag],
        };
        self.mint(prepared, now, ids, port, ledger);
        Vec::new()
    }

    /// Discrete pointer lifecycle event (`Down`, `Up`, `Cancel`). Drops any pending `Move` for the
    /// node before minting, never blocks on `busy`, and blocks on `confirming` only for `Down`
    /// (`Up`/`Cancel` bypass `confirming` so pointer cleanup never deadlocks).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn activate_pointer_discrete(
        &mut self,
        laid_node: &str,
        command_id: &str,
        payload: PointerEventPayload,
        tree: &BoundTree,
        drafts: &Drafts,
        now: Timestamp,
        ids: &mut dyn IdSource,
        port: &mut dyn StatePort,
        ledger: &mut Ledger,
    ) -> Vec<Diagnostic> {
        let document = tree.resolved().document();
        let surface = document.record_key();
        if matches!(payload.phase, PointerPhase::Move) {
            return vec![refused(&surface, laid_node, "pointer move must use activate_pointer_move")];
        }
        if matches!(payload.phase, PointerPhase::Down)
            && let Some(waiting) = self.confirming_refusal(&surface, laid_node)
        {
            return vec![waiting];
        }
        self.drop_pending_move(&surface, laid_node);
        let Some(located) = tree.locate(laid_node) else {
            return vec![refused(&surface, laid_node, "the node is not in the surface")];
        };
        let Some(decl) = document.commands.iter().find(|decl| decl.id == command_id) else {
            return vec![fault(&surface, Some(laid_node), Code::UndeclaredCommand, "the command is not declared")];
        };
        if decl.confirm.is_some() || decl.payload_schema != PointerEventPayload::SCHEMA_NAME {
            return vec![refused(&surface, laid_node, "command is not a valid on_pointer handler")];
        }
        let encoded = match wire::encode_pointer_event(&payload) {
            Ok(encoded) => encoded,
            Err(_) => return vec![refused(&surface, laid_node, "failed to encode pointer event payload")],
        };
        let prepared = match Self::prepare_interaction(
            tree,
            drafts,
            laid_node,
            decl,
            located,
            encoded,
            Lane::PointerDiscrete,
            None,
        ) {
            Ok(prepared) => prepared,
            Err(diag) => return vec![diag],
        };
        self.mint(prepared, now, ids, port, ledger);
        Vec::new()
    }

    /// Continuous `PointerMove` event keyed by `(surface, laid_node, StreamKind::Move)`.
    /// Mints immediately when no invocation for that stream key is in-flight; otherwise overwrites
    /// the single pending slot with the latest raw sample.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn activate_pointer_move(
        &mut self,
        laid_node: &str,
        command_id: &str,
        at: (f32, f32),
        payload: PointerEventPayload,
        tree: &BoundTree,
        drafts: &Drafts,
        now: Timestamp,
        ids: &mut dyn IdSource,
        port: &mut dyn StatePort,
        ledger: &mut Ledger,
    ) -> Vec<Diagnostic> {
        let document = tree.resolved().document();
        let surface = document.record_key();
        if !matches!(payload.phase, PointerPhase::Move) {
            return vec![refused(&surface, laid_node, "pointer move requires PointerPhase::Move")];
        }
        let key: StreamKey = (surface.clone(), laid_node.to_string(), StreamKind::Move);
        if self.has_in_flight(&key) {
            self.pending_streams.insert(
                key,
                PendingStream::Move {
                    laid_node: laid_node.to_string(),
                    command_id: command_id.to_string(),
                    at,
                    button: payload.button,
                    modifiers: payload.modifiers,
                },
            );
            return Vec::new();
        }
        self.pending_streams.remove(&key);
        self.ready_streams.retain(|k| k != &key);
        let Some(located) = tree.locate(laid_node) else {
            return vec![refused(&surface, laid_node, "the node is not in the surface")];
        };
        let Some(decl) = document.commands.iter().find(|decl| decl.id == command_id) else {
            return vec![fault(&surface, Some(laid_node), Code::UndeclaredCommand, "the command is not declared")];
        };
        if decl.confirm.is_some() || decl.payload_schema != PointerEventPayload::SCHEMA_NAME {
            return vec![refused(&surface, laid_node, "command is not a valid on_pointer handler")];
        }
        let encoded = match wire::encode_pointer_event(&payload) {
            Ok(encoded) => encoded,
            Err(_) => return vec![refused(&surface, laid_node, "failed to encode pointer event payload")],
        };
        let prepared = match Self::prepare_interaction(
            tree,
            drafts,
            laid_node,
            decl,
            located,
            encoded,
            Lane::PointerMove,
            Some(key),
        ) {
            Ok(prepared) => prepared,
            Err(diag) => return vec![diag],
        };
        self.mint(prepared, now, ids, port, ledger);
        Vec::new()
    }

    /// Continuous `Wheel` event keyed by `(surface, laid_node, StreamKind::Wheel)`.
    /// Mints immediately when idle; when in-flight, accumulates finite deltas on matching
    /// `(unit, modifiers)` (updating `at` to latest) and overwrites on mismatch.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn activate_wheel(
        &mut self,
        laid_node: &str,
        command_id: &str,
        at: (f32, f32),
        rect: Rect,
        delta_x: f64,
        delta_y: f64,
        unit: WheelUnit,
        modifiers: KeyModifiers,
        tree: &BoundTree,
        drafts: &Drafts,
        now: Timestamp,
        ids: &mut dyn IdSource,
        port: &mut dyn StatePort,
        ledger: &mut Ledger,
    ) -> Vec<Diagnostic> {
        let document = tree.resolved().document();
        let surface = document.record_key();
        if let Some(waiting) = self.confirming_refusal(&surface, laid_node) {
            return vec![waiting];
        }
        if !delta_x.is_finite() || !delta_y.is_finite() {
            return Vec::new();
        }
        let key: StreamKey = (surface.clone(), laid_node.to_string(), StreamKind::Wheel);
        if self.has_in_flight(&key) {
            if delta_x == 0.0 && delta_y == 0.0 {
                return Vec::new();
            }
            match self.pending_streams.get_mut(&key) {
                Some(PendingStream::Wheel {
                    laid_node: cur_node,
                    command_id: cur_cmd,
                    at: cur_at,
                    delta_x: cur_dx,
                    delta_y: cur_dy,
                    unit: cur_unit,
                    modifiers: cur_mods,
                }) if *cur_unit == unit && *cur_mods == modifiers => {
                    let next_dx = *cur_dx + delta_x;
                    let next_dy = *cur_dy + delta_y;
                    *cur_node = laid_node.to_string();
                    *cur_cmd = command_id.to_string();
                    *cur_at = at;
                    if next_dx.is_finite() && next_dy.is_finite() {
                        *cur_dx = next_dx;
                        *cur_dy = next_dy;
                    } else {
                        *cur_dx = delta_x;
                        *cur_dy = delta_y;
                    }
                }
                _ => {
                    self.pending_streams.insert(
                        key,
                        PendingStream::Wheel {
                            laid_node: laid_node.to_string(),
                            command_id: command_id.to_string(),
                            at,
                            delta_x,
                            delta_y,
                            unit,
                            modifiers,
                        },
                    );
                }
            }
            return Vec::new();
        }
        if delta_x == 0.0 && delta_y == 0.0 {
            return Vec::new();
        }
        self.pending_streams.remove(&key);
        self.ready_streams.retain(|k| k != &key);
        let Some(located) = tree.locate(laid_node) else {
            return vec![refused(&surface, laid_node, "the node is not in the surface")];
        };
        let Some(decl) = document.commands.iter().find(|decl| decl.id == command_id) else {
            return vec![fault(&surface, Some(laid_node), Code::UndeclaredCommand, "the command is not declared")];
        };
        if decl.confirm.is_some() || decl.payload_schema != WheelEventPayload::SCHEMA_NAME {
            return vec![refused(&surface, laid_node, "command is not a valid on_wheel handler")];
        }
        let (x, y, local_x, local_y, width, height) = compute_local_coords(at, rect);
        let payload = WheelEventPayload {
            x: fin(x),
            y: fin(y),
            local_x: fin(local_x),
            local_y: fin(local_y),
            width: fin(width),
            height: fin(height),
            delta_x: fin(delta_x),
            delta_y: fin(delta_y),
            unit,
            modifiers,
        };
        let encoded = match wire::encode_wheel_event(&payload) {
            Ok(encoded) => encoded,
            Err(_) => return vec![refused(&surface, laid_node, "failed to encode wheel event payload")],
        };
        let prepared = match Self::prepare_interaction(
            tree,
            drafts,
            laid_node,
            decl,
            located,
            encoded,
            Lane::Wheel,
            Some(key),
        ) {
            Ok(prepared) => prepared,
            Err(diag) => return vec![diag],
        };
        self.mint(prepared, now, ids, port, ledger);
        Vec::new()
    }

    /// Surface-level keyboard shortcut invocation: `source = surface root declared NodeId`,
    /// `items = vec![]`, `issuing = None`, respecting `decl.confirm` and `confirming`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn activate_shortcut(
        &mut self,
        command_id: &str,
        tree: &BoundTree,
        drafts: &Drafts,
        now: Timestamp,
        ids: &mut dyn IdSource,
        port: &mut dyn StatePort,
        ledger: &mut Ledger,
    ) -> Vec<Diagnostic> {
        let document = tree.resolved().document();
        let surface = document.record_key();
        let root_id = root_node_id(&document.root);
        if let Some(waiting) = self.confirming_refusal(&surface, &root_id) {
            return vec![waiting];
        }
        let Some(decl) = document.commands.iter().find(|decl| decl.id == command_id) else {
            return vec![fault(&surface, None, Code::UndeclaredCommand, "the shortcut command is not declared")];
        };
        if is_interaction_schema(&decl.payload_schema) {
            return vec![refused(&surface, &root_id, "shortcut command cannot use an interaction payload schema")];
        }
        let origin = Origin { issuing: None, source: root_id.clone(), scope: Vec::new(), items: Vec::new(), arg: None };
        let prepared = match self.prepare(tree, drafts, decl, origin) {
            Ok(prepared) => prepared,
            Err(diagnostic) => return vec![diagnostic],
        };
        self.begin(prepared, root_id, decl.confirm.as_ref(), now, ids, port, ledger)
    }

    /// Post-draw flush: drains `queued_cancels` and `ready_streams` for the shown `BoundTree` +
    /// `Rendered`, re-verifying node presence, command binding, pointer hit-test, wheel hit-test,
    /// and recomputing coordinates against fresh `Placed::rect` with `shown_tree.resolved().document().version`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn flush_pending(
        &mut self,
        shown_tree: &BoundTree,
        rendered: &Rendered,
        drafts: &Drafts,
        now: Timestamp,
        ids: &mut dyn IdSource,
        port: &mut dyn StatePort,
        ledger: &mut Ledger,
        pointer_hit_at: impl Fn((f32, f32)) -> (bool, Option<PointerHitTarget>),
        wheel_still_hits: impl Fn((f32, f32), f64, f64, WheelUnit, &str) -> bool,
    ) -> Vec<Diagnostic> {
        let document = shown_tree.resolved().document();
        let surface = document.record_key();
        let mut diagnostics = Vec::new();

        let mut cancels = Vec::new();
        let mut other_cancels = Vec::new();
        for cancel in std::mem::take(&mut self.queued_cancels) {
            if cancel.surface_key == surface {
                cancels.push(cancel);
            } else {
                other_cancels.push(cancel);
            }
        }
        self.queued_cancels = other_cancels;

        for cancel in cancels {
            self.drop_pending_move(&cancel.surface_key, &cancel.laid_node);
            let Ok(encoded) = wire::encode_pointer_event(&cancel.payload) else {
                continue;
            };
            let (captured, held, scope) = match (
                shown_tree.locate(&cancel.laid_node),
                document.commands.iter().find(|d| d.id == cancel.command_id),
            ) {
                (Some(located), Some(decl)) => match capture::capture(shown_tree, drafts, &cancel.surface_key, &located.prefixes, decl) {
                    Ok(cap) => (cap.inputs, cap.held, located.prefixes),
                    Err(node) => {
                        diagnostics.push(fault(
                            &cancel.surface_key,
                            Some(&node),
                            Code::CaptureUnavailable,
                            "the captured input has no value to send",
                        ));
                        continue;
                    }
                },
                _ => (Vec::new(), Vec::new(), Vec::new()),
            };
            let prepared = Prepared {
                surface: cancel.surface_key,
                provider: document.provider_id.clone(),
                version: cancel.surface_version,
                command: cancel.command_id,
                payload: encoded,
                captured,
                held,
                source: cancel.declared_source,
                items: cancel.items,
                lane: Lane::PointerDiscrete,
                stream_key: None,
                diag_node: Some(cancel.laid_node),
                issuing: None,
                scope,
                arg: None,
            };
            self.mint(prepared, now, ids, port, ledger);
        }

        let mut drag_cancels = Vec::new();
        let mut other_drag_cancels = Vec::new();
        for cancel in std::mem::take(&mut self.queued_drag_cancels) {
            if cancel.surface_key == surface {
                drag_cancels.push(cancel);
            } else {
                other_drag_cancels.push(cancel);
            }
        }
        self.queued_drag_cancels = other_drag_cancels;

        for cancel in drag_cancels {
            let Ok(encoded) = wire::encode_drag_event(&cancel.payload) else {
                continue;
            };
            let (captured, held, scope) = match (
                shown_tree.locate(&cancel.laid_node),
                document.commands.iter().find(|d| d.id == cancel.command_id),
            ) {
                (Some(located), Some(decl)) => match capture::capture(shown_tree, drafts, &cancel.surface_key, &located.prefixes, decl) {
                    Ok(cap) => (cap.inputs, cap.held, located.prefixes),
                    Err(node) => {
                        diagnostics.push(fault(
                            &cancel.surface_key,
                            Some(&node),
                            Code::CaptureUnavailable,
                            "the captured input has no value to send",
                        ));
                        continue;
                    }
                },
                _ => (Vec::new(), Vec::new(), Vec::new()),
            };
            let prepared = Prepared {
                surface: cancel.surface_key,
                provider: document.provider_id.clone(),
                version: cancel.surface_version,
                command: cancel.command_id,
                payload: encoded,
                captured,
                held,
                source: cancel.declared_source,
                items: cancel.items,
                lane: Lane::PointerDiscrete,
                stream_key: None,
                diag_node: Some(cancel.laid_node),
                issuing: None,
                scope,
                arg: None,
            };
            self.mint(prepared, now, ids, port, ledger);
        }

        let mut ready = Vec::new();
        let mut other_ready = Vec::new();
        for key in std::mem::take(&mut self.ready_streams) {
            if key.0 == surface {
                ready.push(key);
            } else {
                other_ready.push(key);
            }
        }
        self.ready_streams = other_ready;

        for key in ready {
            if self.has_in_flight(&key) {
                continue;
            }
            let Some(pending) = self.pending_streams.remove(&key) else {
                continue;
            };
            if self.confirming.is_some() {
                continue;
            }
            match pending {
                PendingStream::Move { laid_node, command_id, at, button, modifiers } => {
                    let Some(located) = shown_tree.locate(&laid_node) else {
                        continue;
                    };
                    if !matches!(node_on_pointer(located.node), Some(CommandRef::Id(r)) if r.id == command_id) {
                        continue;
                    }
                    let Some(rect) = rendered.placed.iter().find(|p| p.id == laid_node).map(|p| p.rect) else {
                        continue;
                    };
                    let Some(decl) = document.commands.iter().find(|d| d.id == command_id) else {
                        continue;
                    };
                    if decl.confirm.is_some() || decl.payload_schema.as_str() != PointerEventPayload::SCHEMA_NAME {
                        continue;
                    }
                    let (x, y, local_x, local_y, width, height) = compute_local_coords(at, rect);
                    let (surface_x, surface_y) = sanitize_surface_coords(at);
                    let (over_surface, target) = pointer_hit_at(at);
                    let payload = PointerEventPayload {
                        phase: PointerPhase::Move,
                        button,
                        x: fin(x),
                        y: fin(y),
                        local_x: fin(local_x),
                        local_y: fin(local_y),
                        width: fin(width),
                        height: fin(height),
                        modifiers,
                        surface_x: fin(surface_x),
                        surface_y: fin(surface_y),
                        over_surface,
                        target,
                    };
                    let Ok(encoded) = wire::encode_pointer_event(&payload) else {
                        continue;
                    };
                    match Self::prepare_interaction(
                        shown_tree,
                        drafts,
                        &laid_node,
                        decl,
                        located,
                        encoded,
                        Lane::PointerMove,
                        Some(key),
                    ) {
                        Ok(prepared) => self.mint(prepared, now, ids, port, ledger),
                        Err(diag) => diagnostics.push(diag),
                    }
                }
                PendingStream::Wheel { laid_node, command_id, at, delta_x, delta_y, unit, modifiers } => {
                    if !delta_x.is_finite() || !delta_y.is_finite() || (delta_x == 0.0 && delta_y == 0.0) {
                        continue;
                    }
                    if !wheel_still_hits(at, delta_x, delta_y, unit, &laid_node) {
                        continue;
                    }
                    let Some(located) = shown_tree.locate(&laid_node) else {
                        continue;
                    };
                    if !matches!(node_on_wheel(located.node), Some(CommandRef::Id(r)) if r.id == command_id) {
                        continue;
                    }
                    let Some(rect) = rendered.placed.iter().find(|p| p.id == laid_node).map(|p| p.rect) else {
                        continue;
                    };
                    let Some(decl) = document.commands.iter().find(|d| d.id == command_id) else {
                        continue;
                    };
                    if decl.confirm.is_some() || decl.payload_schema != WheelEventPayload::SCHEMA_NAME {
                        continue;
                    }
                    let (x, y, local_x, local_y, width, height) = compute_local_coords(at, rect);
                    let payload = WheelEventPayload {
                        x: fin(x),
                        y: fin(y),
                        local_x: fin(local_x),
                        local_y: fin(local_y),
                        width: fin(width),
                        height: fin(height),
                        delta_x: fin(delta_x),
                        delta_y: fin(delta_y),
                        unit,
                        modifiers,
                    };
                    let Ok(encoded) = wire::encode_wheel_event(&payload) else {
                        continue;
                    };
                    match Self::prepare_interaction(
                        shown_tree,
                        drafts,
                        &laid_node,
                        decl,
                        located,
                        encoded,
                        Lane::Wheel,
                        Some(key),
                    ) {
                        Ok(prepared) => self.mint(prepared, now, ids, port, ledger),
                        Err(diag) => diagnostics.push(diag),
                    }
                }
                PendingStream::LiveValue { laid_node, command_id, flush_at } => {
                    if let Some(target_t) = flush_at
                        && target_t > now
                    {
                        self.pending_streams.insert(
                            key,
                            PendingStream::LiveValue { laid_node, command_id, flush_at: Some(target_t) },
                        );
                        continue;
                    }
                    let Some(located) = shown_tree.locate(&laid_node) else {
                        continue;
                    };
                    let matches_cmd = match (key.2, located.node) {
                        (StreamKind::TextChange, Node::TextInput(n)) => {
                            matches!(&n.on_change, Some(CommandRef::Id(r)) if r.id == command_id)
                        }
                        (StreamKind::SliderScrub, Node::Slider(n)) => {
                            matches!(&n.on_scrub, Some(CommandRef::Id(r)) if r.id == command_id)
                        }
                        _ => false,
                    };
                    if !matches_cmd {
                        continue;
                    }
                    match self.prepare_live_value(shown_tree, drafts, &laid_node, &command_id, key) {
                        Ok(prepared) => self.mint(prepared, now, ids, port, ledger),
                        Err(diag) => diagnostics.push(diag),
                    }
                }
            }
        }

        diagnostics
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare_interaction(
        tree: &BoundTree,
        drafts: &Drafts,
        laid_node: &str,
        decl: &CommandDecl,
        located: Located<'_>,
        payload: RecordPayload,
        lane: Lane,
        stream_key: Option<StreamKey>,
    ) -> Result<Prepared, Diagnostic> {
        let document = tree.resolved().document();
        let surface = document.record_key();
        let captured = capture::capture(tree, drafts, &surface, &located.prefixes, decl).map_err(|node| {
            fault(&surface, Some(&node), Code::CaptureUnavailable, "the captured input has no value to send")
        })?;
        Ok(Prepared {
            surface,
            provider: document.provider_id.clone(),
            version: document.version,
            command: decl.id.clone(),
            payload,
            captured: captured.inputs,
            held: captured.held,
            source: located.declared,
            items: located.items,
            lane,
            stream_key,
            diag_node: Some(laid_node.to_string()),
            issuing: None,
            scope: located.prefixes,
            arg: None,
        })
    }

    fn prepare(&self, tree: &BoundTree, drafts: &Drafts, decl: &CommandDecl, origin: Origin) -> Result<Prepared, Diagnostic> {
        let document = tree.resolved().document();
        let surface = document.record_key();
        let captured = capture::capture(tree, drafts, &surface, &origin.scope, decl).map_err(|node| {
            fault(&surface, Some(&node), Code::CaptureUnavailable, "the captured input has no value to send")
        })?;
        let diag_node = origin.issuing.clone();
        Ok(Prepared {
            surface,
            provider: document.provider_id.clone(),
            version: document.version,
            command: decl.id.clone(),
            payload: RecordPayload { schema: decl.payload_schema.clone(), bytes: EMPTY_PAYLOAD.to_vec() },
            captured: captured.inputs,
            held: captured.held,
            source: origin.source,
            items: origin.items,
            lane: Lane::Control,
            stream_key: None,
            diag_node,
            issuing: origin.issuing,
            scope: origin.scope,
            arg: origin.arg,
        })
    }

    /// Where every way of acting on a command meets its confirmation: a command that asks waits for the
    /// user's yes, holding the captures it was prepared with; any other mints. One command waits at a time.
    #[allow(clippy::too_many_arguments)]
    fn begin(
        &mut self,
        prepared: Prepared,
        node: String,
        confirm: Option<&String>,
        now: Timestamp,
        ids: &mut dyn IdSource,
        port: &mut dyn StatePort,
        ledger: &mut Ledger,
    ) -> Vec<Diagnostic> {
        let Some(text) = confirm else {
            self.mint(prepared, now, ids, port, ledger);
            return Vec::new();
        };
        if self.confirming.is_some() {
            return vec![blocked(&prepared.surface, &node, "another command is waiting for confirmation")];
        }
        self.confirming = Some(Confirming { surface: prepared.surface.clone(), node, command: prepared.command.clone(), text: text.clone(), prepared });
        Vec::new()
    }

    /// The one mint: draw one id, hold the interest in its results before the host can send, and
    /// queue the invocation.
    fn mint(&mut self, prepared: Prepared, now: Timestamp, ids: &mut dyn IdSource, port: &mut dyn StatePort, ledger: &mut Ledger) {
        let invocation = CommandInvocation {
            invocation_id: uuid(ids),
            surface_key: prepared.surface.clone(),
            surface_version: prepared.version,
            command: prepared.command,
            payload: prepared.payload,
            captured: prepared.captured,
            client: self.client.clone(),
            issued_at: now.rfc3339(),
            delegation: None,
            source: prepared.source.clone(),
            items: prepared.items.clone(),
            arg: prepared.arg,
        };
        let interest = Interest::Prefix(Prefix {
            provider: prepared.provider,
            schema: CommandResult::SCHEMA_NAME.into(),
            key_prefix: result_prefix(&invocation),
        });
        ledger.hold(port, &interest);
        if matches!(prepared.lane, Lane::Control)
            && let Some(node) = &prepared.issuing
        {
            self.marks.remove(&(prepared.surface.clone(), node.clone()));
        }
        let deadline = now.plus_ms(self.timeout_for(prepared.lane));
        self.live.push(Live {
            surface: prepared.surface,
            lane: prepared.lane,
            stream_key: prepared.stream_key,
            diag_node: prepared.diag_node,
            issuing: prepared.issuing,
            state: State::Issued,
            highest: 0,
            deadline,
            done: None,
            held: prepared.held,
            scope: prepared.scope,
            interest,
            source: prepared.source,
            items: prepared.items,
        });
        self.outbound.push(invocation);
    }
}
