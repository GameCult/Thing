//! The one interest ledger: core holds a state interest once however many readers ask for it. A
//! reader (the Resolver or the Binder) holds and releases through the ledger, never through the
//! port, so one `SubscriptionId` per interest is shared by count and an interest nothing reads
//! is unsubscribed.

use std::collections::{HashMap, HashSet};

use super::{Interest, StatePort, SubscriptionId};

#[derive(Debug, Default)]
pub struct Ledger {
    held: HashMap<Interest, (SubscriptionId, usize)>,
}

impl Ledger {
    pub fn new() -> Self {
        Self::default()
    }

    /// One more reader of `interest`; the port is asked only for the first.
    pub fn hold(&mut self, port: &mut dyn StatePort, interest: &Interest) -> SubscriptionId {
        let (id, count) = self.held.entry(interest.clone()).or_insert_with(|| (port.subscribe(interest.clone()), 0));
        *count += 1;
        *id
    }

    /// One reader fewer; the port is told when the last goes. Releasing what is not held does nothing.
    pub fn release(&mut self, port: &mut dyn StatePort, interest: &Interest) {
        let Some((id, count)) = self.held.get_mut(interest) else { return };
        *count -= 1;
        if *count == 0 {
            let id = *id;
            self.held.remove(interest);
            port.unsubscribe(id);
        }
    }

    /// Move one reader from the interests it held to the ones it holds now: hold only the added,
    /// release only the removed, touch nothing else.
    pub fn diff(&mut self, port: &mut dyn StatePort, old: &HashSet<Interest>, new: &HashSet<Interest>) {
        for added in new.difference(old) {
            self.hold(port, added);
        }
        for removed in old.difference(new) {
            self.release(port, removed);
        }
    }

    /// How many readers hold `interest`.
    pub fn readers(&self, interest: &Interest) -> usize {
        self.held.get(interest).map_or(0, |(_, count)| *count)
    }
}
