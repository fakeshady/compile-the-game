//! Which actor/stat-block indices are in use. Lives outside the simulated heap on purpose:
//! in-game corruption must never be able to break the allocator.

use serde::{Deserialize, Serialize};

use crate::heap::ACTORS;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Alloc {
    /// Used as a stack: the most recently freed index is last.
    free: Vec<u16>,
    ever_used: Vec<bool>,
}

impl Default for Alloc {
    fn default() -> Self {
        Self {
            free: (0..ACTORS.count).rev().collect(),
            ever_used: vec![false; ACTORS.count as usize],
        }
    }
}

impl Alloc {
    /// Last in, first out, skipping any index the caller says is still needed.
    pub fn take(&mut self, is_blocked: impl Fn(u16) -> bool) -> Option<u16> {
        let at = self.free.iter().rposition(|&n| !is_blocked(n))?;
        let index = self.free.remove(at);
        self.ever_used[index as usize] = true;
        Some(index)
    }

    /// Returns false, and changes nothing, on a double free.
    pub fn give_back(&mut self, index: u16) -> bool {
        let ok = index < ACTORS.count && !self.free.contains(&index);
        if ok {
            self.free.push(index);
        }
        ok
    }

    pub fn is_live(&self, index: u16) -> bool {
        index < ACTORS.count && !self.free.contains(&index)
    }

    /// The freshest grave: the last freed index that has not been reused.
    pub fn last_freed(&self) -> Option<u16> {
        let used = |n: &&u16| self.ever_used[**n as usize];
        self.free.iter().rev().find(used).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reuse_is_last_in_first_out() {
        let mut a = Alloc::default();
        let got: Vec<_> = (0..3).map(|_| a.take(|_| false).unwrap()).collect();
        assert_eq!(got, [0, 1, 2]);
        assert_eq!(a.last_freed(), None);
        assert!(a.give_back(0) && a.give_back(1));
        assert!(!a.give_back(1), "double free must be refused");
        assert_eq!(a.last_freed(), Some(1));
        assert_eq!(a.take(|n| n == 1), Some(0));
        assert_eq!(a.take(|_| false), Some(1));
    }

    #[test]
    fn a_full_estate_says_no() {
        let mut a = Alloc::default();
        for _ in 0..ACTORS.count {
            assert!(a.take(|_| false).is_some());
        }
        assert_eq!(a.take(|_| false), None);
    }
}
