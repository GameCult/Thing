//! Id sources for tests: a script of the UUIDs a fixture holds, and a counter.

use thing_core::port::IdSource;

/// Gives the UUIDs it was built with, in order, as the 16 bytes they spell. A fixture id is
/// already v4, so core's version and variant bits leave it as it was. Panics when exhausted.
#[derive(Debug)]
pub struct ScriptedIds {
    left: std::vec::IntoIter<[u8; 16]>,
}

impl ScriptedIds {
    pub fn new<S: AsRef<str>>(uuids: impl IntoIterator<Item = S>) -> Self {
        let decoded: Vec<[u8; 16]> = uuids
            .into_iter()
            .map(|uuid| {
                let digits: Vec<u8> = uuid.as_ref().bytes().filter(|byte| *byte != b'-').collect();
                assert_eq!(digits.len(), 32, "{} is not a UUID", uuid.as_ref());
                let mut bytes = [0u8; 16];
                for (byte, pair) in bytes.iter_mut().zip(digits.chunks(2)) {
                    *byte = u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).expect("hex digits");
                }
                bytes
            })
            .collect();
        Self { left: decoded.into_iter() }
    }

    /// How many ids have not been drawn.
    pub fn remaining(&self) -> usize {
        self.left.len()
    }
}

impl IdSource for ScriptedIds {
    fn fill(&mut self, bytes: &mut [u8; 16]) {
        *bytes = self.left.next().expect("ScriptedIds ran out of ids");
    }
}

/// Counts: the first id spells 1, the next 2.
#[derive(Debug, Default)]
pub struct SeqIds {
    next: u128,
}

impl SeqIds {
    pub fn new() -> Self {
        Self::default()
    }
}

impl IdSource for SeqIds {
    fn fill(&mut self, bytes: &mut [u8; 16]) {
        self.next += 1;
        *bytes = self.next.to_be_bytes();
    }
}
