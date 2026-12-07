//! Commands: the one owner of invocation minting, the invocation lifecycle and result validation.
//! It follows the Resolver and Binder: it is handed what the frame drained and never drains, reads
//! no clock (time is a parameter) and awaits nothing. Core writes no record but an invocation, and
//! that leaves through `take_outbound`, never through a port.
//!
//! Every way of minting (a press, a key, a confirmed dialog, a resume after an external step)
//! ends in `mint`. A user action mints one id; nothing re-mints.

mod capture;
mod lifecycle;
mod validate;

use std::collections::HashMap;

use thing_contract::{
    CapturedInput, CommandDecl, CommandId, CommandInvocation, CommandRef, CommandResult, DatabaseEntry, InputValue, Node, NodeId,
    ProviderId, RecordPayload, SchemaId, Seq, Version,
};

use crate::bind::{Bound, BoundTree, Field};
use crate::diagnostic::{Code, Diagnostic};
use crate::input::Drafts;
use crate::port::{IdSource, Interest, Ledger, Prefix, StatePort};
use crate::time::Timestamp;

pub use lifecycle::Answered;

/// The empty MessagePack array: a payload record with no slots. Thing Script has no payload source yet.
const EMPTY_PAYLOAD: [u8; 1] = [0x90];

/// What the user did to one node.
#[derive(Clone, Debug, PartialEq)]
pub struct Activation {
    /// The laid id, instance ids included.
    pub node: NodeId,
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
    pub command: CommandId,
    pub source: NodeId,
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
    nodes: HashMap<NodeId, NodeState>,
}

impl NodeStates {
    /// The state of a laid node; a node nothing happened to is the default.
    pub fn get(&self, node: &NodeId) -> NodeState {
        self.nodes.get(node).cloned().unwrap_or_default()
    }
}

/// A command waiting for the user's yes. Its captures are the values at the user's action.
#[derive(Clone, Debug, PartialEq)]
pub struct Confirming {
    pub surface: String,
    pub node: NodeId,
    pub command: CommandId,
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
    provider: ProviderId,
    version: Version,
    command: CommandId,
    payload_schema: SchemaId,
    captured: Vec<CapturedInput>,
    held: Vec<(NodeId, InputValue)>,
    source: NodeId,
    items: Vec<String>,
    /// The laid node the user acted on; a resume has none.
    issuing: Option<NodeId>,
    /// The instance prefixes around the issuing node, innermost first.
    scope: Vec<String>,
}

/// An invocation core issued. Terminal ones stay so a late result is judged, not lost.
#[derive(Clone, Debug)]
struct Live {
    surface: String,
    issuing: Option<NodeId>,
    state: State,
    /// The highest result `seq` taken.
    highest: i32,
    deadline: Timestamp,
    /// When it went terminal; `None` while it waits.
    done: Option<Timestamp>,
    held: Vec<(NodeId, InputValue)>,
    scope: Vec<String>,
    interest: Interest,
    source: NodeId,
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
    live: Vec<Live>,
    marks: HashMap<(String, NodeId), Mark>,
    confirming: Option<Confirming>,
    outbound: Vec<CommandInvocation>,
}

fn fault(surface: &str, node: Option<&NodeId>, code: Code, detail: impl Into<String>) -> Diagnostic {
    Diagnostic { code, surface: surface.to_string(), node: node.cloned(), detail: detail.into() }
}

/// An activation core did not act on because the caller asked for something invalid; nothing was
/// minted and no draft was written. A host treats it as a bug in itself.
fn refused(surface: &str, node: &NodeId, detail: &str) -> Diagnostic {
    fault(surface, Some(node), Code::ActivationRefused, detail)
}

/// An otherwise valid activation a user state stopped (a command waits for confirmation, or the control
/// is disabled or waits for its result); nothing was minted and no draft was written. A host may show
/// or drop it and never treats it as a bug.
fn blocked(surface: &str, node: &NodeId, detail: &str) -> Diagnostic {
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
    let key = CommandResult::pending(invocation, Seq::FIRST, "").record_key();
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

/// Where a command is fired from: the declared id of its source, and the instances around it.
struct Origin {
    issuing: Option<NodeId>,
    source: NodeId,
    scope: Vec<String>,
    items: Vec<String>,
}

impl Commands {
    pub fn new(client: impl Into<String>, timeout_ms: u32) -> Self {
        Self {
            client: client.into(),
            timeout_ms,
            live: Vec::new(),
            marks: HashMap::new(),
            confirming: None,
            outbound: Vec::new(),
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
        let Some(decl) = tree.resolved().document().commands.iter().find(|decl| decl.id == command.id) else {
            return vec![fault(&surface, Some(&act.node), Code::UndeclaredCommand, "the command is not declared")];
        };
        let origin = Origin {
            issuing: Some(act.node.clone()),
            source: located.declared,
            scope: located.prefixes,
            items: located.items,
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
    pub(crate) fn refuses_change(&self, tree: &BoundTree, node: &NodeId) -> Option<Diagnostic> {
        let surface = tree.resolved().document().record_key();
        if let Some(waiting) = self.confirming_refusal(&surface, node) {
            return Some(waiting);
        }
        self.holds(tree, node).then(|| blocked(&surface, node, "the control is waiting for a result"))
    }

    fn confirming_refusal(&self, surface: &str, node: &NodeId) -> Option<Diagnostic> {
        self.confirming.is_some().then(|| blocked(surface, node, "a command is waiting for confirmation"))
    }

    /// Whether `node` is a disabled Button or has an invocation waiting for its result.
    fn holds(&self, tree: &BoundTree, node: &NodeId) -> bool {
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
        let scope = tree.locate_source(&resume.source, &resume.items).map(|located| located.prefixes).unwrap_or_default();
        let origin = Origin { issuing: None, source: resume.source.clone(), scope, items: resume.items.clone() };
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
        let mut nodes: HashMap<NodeId, NodeState> = HashMap::new();
        for ((held, node), mark) in &self.marks {
            if held == surface {
                nodes.entry(node.clone()).or_default().mark = Some(mark.clone());
            }
        }
        for live in self.live.iter().filter(|live| live.surface == surface && !live.state.is_terminal()) {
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
    /// marks go and a confirmation waiting on it is dropped.
    pub fn forget(&mut self, surface: &str, port: &mut dyn StatePort, ledger: &mut Ledger) {
        for live in self.live.iter().filter(|live| live.surface == surface && !live.state.is_terminal()) {
            ledger.release(port, &live.interest);
        }
        self.live.retain(|live| live.surface != surface);
        self.marks.retain(|(held, _), _| held != surface);
        if self.confirming.as_ref().is_some_and(|confirming| confirming.surface == surface) {
            self.confirming = None;
        }
    }

    pub(crate) fn busy(&self, surface: &str, node: &NodeId) -> bool {
        self.live.iter().any(|live| !live.state.is_terminal() && live.surface == surface && live.issuing.as_ref() == Some(node))
    }

    fn prepare(&self, tree: &BoundTree, drafts: &Drafts, decl: &CommandDecl, origin: Origin) -> Result<Prepared, Diagnostic> {
        let document = tree.resolved().document();
        let surface = document.record_key();
        let captured = capture::capture(tree, drafts, &surface, &origin.scope, decl).map_err(|node| {
            fault(&surface, Some(&node), Code::CaptureUnavailable, "the captured input has no value to send")
        })?;
        Ok(Prepared {
            surface,
            provider: document.provider_id.clone(),
            version: document.version,
            command: decl.id.clone(),
            payload_schema: decl.payload_schema.clone(),
            captured: captured.inputs,
            held: captured.held,
            source: origin.source,
            items: origin.items,
            issuing: origin.issuing,
            scope: origin.scope,
        })
    }

    /// Where every way of acting on a command meets its confirmation: a command that asks waits for the
    /// user's yes, holding the captures it was prepared with; any other mints. One command waits at a time.
    #[allow(clippy::too_many_arguments)]
    fn begin(
        &mut self,
        prepared: Prepared,
        node: NodeId,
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
            payload: RecordPayload { schema: prepared.payload_schema, bytes: EMPTY_PAYLOAD.to_vec() },
            captured: prepared.captured,
            client: self.client.clone(),
            issued_at: now.rfc3339(),
            delegation: None,
            source: prepared.source.clone(),
            items: prepared.items.clone(),
        };
        let interest = Interest::Prefix(Prefix {
            provider: prepared.provider,
            schema: SchemaId::new(CommandResult::SCHEMA_NAME),
            key_prefix: result_prefix(&invocation),
        });
        ledger.hold(port, &interest);
        if let Some(node) = &prepared.issuing {
            self.marks.remove(&(prepared.surface.clone(), node.clone()));
        }
        self.live.push(Live {
            surface: prepared.surface,
            issuing: prepared.issuing,
            state: State::Issued,
            highest: 0,
            deadline: now.plus_ms(self.timeout_ms),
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
