//! The invocation lifecycle: `Issued -> Pending* -> Completed | Denied | Failed`, with the core-only
//! terminal states `Malformed` and `TimedOut`. Terminal is final: a later result is a diagnostic,
//! never a state change. Core decides every transition; a provider only offers results.

use thing_contract::{CommandResult, DatabaseEntry, Outcome};

use super::{Commands, HostEffect, Lane, Live, Mark, State, capture, fault, validate};
use crate::bind::BoundTree;
use crate::diagnostic::{Code, Diagnostic};
use crate::input::Drafts;
use crate::port::{Change, Ledger, Record, StatePort};
use crate::time::Timestamp;

/// What one drained change did: the effects for the host to run, and what core says about it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answered {
    pub effects: Vec<HostEffect>,
    pub diagnostics: Vec<Diagnostic>,
}

impl Commands {
    /// One drained change. Only a command result is this module's; any other address is not and
    /// answers empty. A result under no held invocation is `UnknownInvocation`, logged only.
    /// `trees` finds a surface's bound tree by record key.
    pub fn apply<'t>(
        &mut self,
        change: &Change,
        now: Timestamp,
        trees: &dyn Fn(&str) -> Option<&'t BoundTree>,
        drafts: &mut Drafts,
        port: &mut dyn StatePort,
        ledger: &mut Ledger,
    ) -> Answered {
        let mut answered = Answered::default();
        let address = match change {
            Change::Upsert(entry) => &entry.address,
            Change::Delete(address) => address,
            Change::Refused(refusal) => &refusal.address,
        };
        if address.schema.as_str() != CommandResult::SCHEMA_NAME {
            return answered;
        }
        self.expire(now);
        let Some(at) = self.live.iter().position(|live| live.interest.matches(address)) else {
            if !matches!(change, Change::Delete(_)) {
                answered.diagnostics.push(fault(
                    address.key.as_str(),
                    None,
                    Code::UnknownInvocation,
                    "no invocation of this id is held",
                ));
            }
            return answered;
        };
        if matches!(change, Change::Delete(_)) {
            return answered;
        }
        let surface = self.live[at].surface.clone();
        let lane = self.live[at].lane;
        let issuing = self.live[at].issuing.clone();
        let diag_node = self.live[at].diag_node.clone();
        if self.live[at].state.is_terminal() {
            answered.diagnostics.push(fault(&surface, diag_node.as_deref(), Code::ResultAfterTerminal, "the invocation is already terminal"));
            return answered;
        }
        let result = match change {
            Change::Upsert(entry) => match &entry.record {
                // One equality catches a body naming another invocation, and a seq that is not the key's.
                Record::Result(result) if result.record_key() == address.key.as_str() => result,
                Record::Result(_) => {
                    self.malformed(at, "the result is not the one its key names", now, &mut answered, port, ledger);
                    return answered;
                }
                _ => {
                    self.malformed(at, "the record at a result address is not a result", now, &mut answered, port, ledger);
                    return answered;
                }
            },
            _ => {
                self.malformed(at, "the result was refused at decode", now, &mut answered, port, ledger);
                return answered;
            }
        };
        let seq = result.seq().get();
        if seq <= self.live[at].highest {
            return answered;
        }
        self.live[at].highest = seq;
        match result.outcome() {
            Outcome::Pending(pending) => {
                self.live[at].state = State::Pending(pending.message.clone());
                self.live[at].deadline = now.plus_ms(self.timeout_for(lane));
            }
            Outcome::Completed(completed) => {
                if !matches!(lane, Lane::LiveValue) {
                    let effect = match &completed.effect {
                        None => None,
                        Some(effect) => match validate::effect(effect, trees(&surface), &self.live[at]) {
                            Ok(effect) => Some(effect),
                            Err(detail) => {
                                self.malformed(at, &detail, now, &mut answered, port, ledger);
                                return answered;
                            }
                        },
                    };
                    if completed.clear_drafts {
                        drafts.clear_held(&surface, &self.live[at].held);
                    }
                    answered.effects.extend(effect);
                }
                self.settle(at, State::Completed, None, now, port, ledger);
            }
            Outcome::Denied(denied) => {
                if matches!(lane, Lane::Control) {
                    let mut target = issuing.clone();
                    if let Some(declared) = &denied.node {
                        let found = trees(&surface).and_then(|tree| capture::laid_id(&tree.index(), &self.live[at].scope, declared));
                        match found {
                            Some(laid) => target = Some(laid),
                            None => answered.diagnostics.push(fault(
                                &surface,
                                diag_node.as_deref(),
                                Code::MalformedResult,
                                "denied node not in the surface",
                            )),
                        }
                    }
                    self.settle(at, State::Denied, None, now, port, ledger);
                    if let Some(node) = target {
                        self.marks.insert((surface, node), Mark::Denied { reason: denied.reason.clone() });
                    }
                } else {
                    answered.diagnostics.push(fault(
                        &surface,
                        diag_node.as_deref(),
                        Code::ActivationRefused,
                        denied.reason.clone(),
                    ));
                    self.settle(at, State::Denied, None, now, port, ledger);
                }
            }
            Outcome::Failed(failed) => {
                if matches!(lane, Lane::Control) {
                    self.settle(at, State::Failed, Some(Mark::Failed { reason: failed.reason.clone() }), now, port, ledger);
                } else {
                    answered.diagnostics.push(fault(
                        &surface,
                        diag_node.as_deref(),
                        Code::ActivationRefused,
                        failed.reason.clone(),
                    ));
                    self.settle(at, State::Failed, None, now, port, ledger);
                }
            }
        }
        answered
    }

    /// Within a frame results apply before `tick` (`Core::frame` drains and applies, then ticks), so a
    /// result queued for the frame its deadline passes wins over the timeout.
    /// Move every non-terminal invocation whose deadline has come to `TimedOut`, and promote any elapsed
    /// debounced `PendingStream::LiveValue` entries into `ready_streams`. A deadline is compared with
    /// the time given: a wall clock that went backward delays a timeout, never fires one early.
    pub fn tick(&mut self, now: Timestamp, port: &mut dyn StatePort, ledger: &mut Ledger) -> Vec<Diagnostic> {
        self.expire(now);
        let mut diagnostics = Vec::new();
        for at in 0..self.live.len() {
            let live = &self.live[at];
            if !live.state.is_terminal() && live.deadline <= now {
                diagnostics.push(fault(&live.surface, live.diag_node.as_deref(), Code::InvocationTimedOut, "no result by the deadline"));
                self.settle(at, State::TimedOut, Some(Mark::TimedOut), now, port, ledger);
            }
        }
        let mut due = Vec::new();
        for (key, pending) in &self.pending_streams {
            if let super::PendingStream::LiveValue { flush_at: Some(t), .. } = pending
                && *t <= now
                && !self.has_in_flight(key)
            {
                due.push(key.clone());
            }
        }
        for key in due {
            if !self.ready_streams.contains(&key) {
                self.ready_streams.push(key);
            }
        }
        diagnostics
    }

    /// The earliest deadline of an invocation still waiting or debounced live-value stream; the frame's `next_wake`.
    pub fn next_deadline(&self) -> Option<Timestamp> {
        let live_min = self.live.iter().filter(|live| !live.state.is_terminal()).map(|live: &Live| live.deadline).min();
        let debounce_min = self
            .pending_streams
            .iter()
            .filter_map(|(key, pending)| match pending {
                super::PendingStream::LiveValue { flush_at: Some(t), .. } if !self.has_in_flight(key) => Some(*t),
                _ => None,
            })
            .min();
        match (live_min, debounce_min) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// A result core will not take: the invocation is `Malformed`, and nothing it carried runs.
    fn malformed(&mut self, at: usize, detail: &str, now: Timestamp, answered: &mut Answered, port: &mut dyn StatePort, ledger: &mut Ledger) {
        let live = &self.live[at];
        answered.diagnostics.push(fault(&live.surface, live.diag_node.as_deref(), Code::MalformedResult, detail));
        self.settle(at, State::Malformed, Some(Mark::Malformed), now, port, ledger);
    }

    /// Forget the invocations that went terminal a whole timeout ago: a result after that is for an
    /// invocation core no longer holds, so the table stays bounded by the work of one timeout. A
    /// result inside the window is still judged against the invocation (`ResultAfterTerminal`).
    fn expire(&mut self, now: Timestamp) {
        let timeout = self.timeout_ms;
        self.live.retain(|live| live.done.is_none_or(|done| now < done.plus_ms(timeout)));
    }

    /// Enter a terminal state: the interest in results is released in the same call, and the
    /// issuing control node (if any) shows the mark. Stream invocations enqueue their stream key
    /// for post-draw flush (never minting inside `apply` or `tick`).
    fn settle(&mut self, at: usize, state: State, mark: Option<Mark>, now: Timestamp, port: &mut dyn StatePort, ledger: &mut Ledger) {
        let (stream_key, control_mark) = {
            let live = &mut self.live[at];
            live.state = state;
            live.done = Some(now);
            ledger.release(port, &live.interest);
            let control_mark = if matches!(live.lane, Lane::Control)
                && let (Some(mark), Some(node)) = (mark, &live.issuing)
            {
                Some((live.surface.clone(), node.clone(), mark))
            } else {
                None
            };
            (live.stream_key.clone(), control_mark)
        };
        if let Some((surface, node, mark)) = control_mark {
            self.marks.insert((surface, node), mark);
        }
        if let Some(key) = stream_key
            && !self.ready_streams.contains(&key)
        {
            self.ready_streams.push(key);
        }
    }
}
