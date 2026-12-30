//! Spawning, dying and staying around afterwards.

use serde::{Deserialize, Serialize};

use crate::alloc::Alloc;
use crate::heap::{ACTORS, Addr, BAG_SLOTS, BLOCKS, CANARY, CANARY_OFFSET, Fault, GOLD_OFFSET, Heap, Slot};

pub const ZOMBIE: u16 = 1 << 6;
pub const DEAD: u16 = 1 << 7;
pub const BOSS: u16 = 1 << 8;
/// Has already used its one free resurrection.
pub const REVIVED: u16 = 1 << 9;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stats {
    pub hp: i16,
    pub atk: i16,
    pub def: i16,
    pub wit: i16,
    pub luck: i16,
    pub gold: i16,
}

/// The heap plus the bookkeeping that keeps it honest.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Estate {
    pub heap: Heap,
    alloc: Alloc,
}

/// The cell in actor `n`'s own block that `slot` was born pointing at.
fn home(index: u16, slot: Slot) -> Addr {
    Addr(BLOCKS.addr(index).0 + 2 * slot as u16)
}

pub fn index_of(actor: Addr) -> u16 {
    (actor.0 - ACTORS.base) / ACTORS.stride
}

impl Estate {
    pub fn with_will(will: &str) -> Self {
        Self { heap: Heap::with_rom(will), alloc: Alloc::default() }
    }

    /// `None` when the estate is full. Overwrites whatever the last tenant left behind.
    pub fn spawn(&mut self, archetype: u16, stats: Stats, flags: u16) -> Option<Addr> {
        let needed: Vec<u16> = self.living().filter_map(|a| self.hp_block(a)).collect();
        let index = self.alloc.take(|n| needed.contains(&n))?;
        let actor = ACTORS.addr(index);
        let write = |heap: &mut Heap| -> Result<(), Fault> {
            heap.write(actor, archetype)?;
            heap.set_flags(actor, flags)?;
            let values = [stats.hp, stats.hp, stats.atk, stats.def, stats.wit, stats.luck];
            for (slot, value) in Slot::ALL.into_iter().zip(values) {
                heap.set_ptr(actor, slot, home(index, slot))?;
                heap.set_stat(actor, slot, value)?;
            }
            for n in 0..BAG_SLOTS {
                heap.set_bag(actor, n, Addr::NULL)?;
            }
            let block = BLOCKS.addr(index).0;
            heap.write(Addr(block + GOLD_OFFSET), stats.gold as u16)?;
            heap.write(Addr(block + CANARY_OFFSET), CANARY)
        };
        write(&mut self.heap).expect("actor regions are always mapped and writable");
        Some(actor)
    }

    /// Frees the index. The bytes stay exactly as they were.
    pub fn bury(&mut self, actor: Addr) -> Result<(), Fault> {
        if self.alloc.give_back(index_of(actor)) {
            let flags = self.heap.flags(actor)?;
            self.heap.set_flags(actor, flags | DEAD)?;
        }
        Ok(())
    }

    /// Dead, but still holding a record and a stat block. For former heirs.
    pub fn zombify(&mut self, actor: Addr) -> Result<(), Fault> {
        let flags = self.heap.flags(actor)?;
        self.heap.set_flags(actor, flags | ZOMBIE)
    }

    pub fn is_living(&self, actor: Addr) -> bool {
        self.alloc.is_live(index_of(actor)) && self.heap.flags(actor).is_ok_and(|f| f & (ZOMBIE | DEAD) == 0)
    }

    pub fn living(&self) -> impl Iterator<Item = Addr> + '_ {
        (0..ACTORS.count).map(|n| ACTORS.addr(n)).filter(|&a| self.is_living(a))
    }

    pub fn last_grave(&self) -> Option<u16> {
        self.alloc.last_freed()
    }

    /// How many stat slots do not point at the actor's own matching cell (0..=6).
    pub fn leak_count(&self, actor: Addr) -> u8 {
        Slot::ALL.iter().filter(|&&s| self.is_foreign(actor, s)).count() as u8
    }

    pub fn is_foreign(&self, actor: Addr, slot: Slot) -> bool {
        self.heap.ptr(actor, slot) != Ok(home(index_of(actor), slot))
    }

    /// Whose stat block a cell lies in, whether or not they are still around.
    pub fn owner_of(&self, cell: Addr) -> Option<Addr> {
        let offset = cell.0.checked_sub(BLOCKS.base)?;
        let index = offset / BLOCKS.stride;
        (index < BLOCKS.count).then(|| ACTORS.addr(index))
    }

    /// Points a slot back at the actor's own block, along with anyone who was squatting there.
    /// Returns the squatters. Nobody is handed back an HP below 1.
    pub fn restore(&mut self, actor: Addr, slot: Slot) -> Result<Vec<Addr>, Fault> {
        let cell = home(index_of(actor), slot);
        let squatters: Vec<Addr> =
            self.living().filter(|&a| a != actor && self.heap.ptr(a, slot) == Ok(cell)).collect();
        for &a in squatters.iter().chain([&actor]) {
            self.heap.set_ptr(a, slot, home(index_of(a), slot))?;
            if slot == Slot::Hp && self.heap.stat(a, slot)? < 1 {
                self.heap.set_stat(a, slot, 1)?;
            }
        }
        Ok(squatters)
    }

    /// Gold is by value: read from the actor's own block, never through a pointer.
    pub fn gold(&self, actor: Addr) -> Result<i16, Fault> {
        let block = BLOCKS.addr(index_of(actor)).0;
        Ok(self.heap.read(Addr(block + GOLD_OFFSET))? as i16)
    }

    pub fn set_gold(&mut self, actor: Addr, gold: i16) -> Result<(), Fault> {
        let block = BLOCKS.addr(index_of(actor)).0;
        self.heap.write(Addr(block + GOLD_OFFSET), gold as u16)
    }

    /// A stat as the rules see it: clamped, and 0 if the pointer faults.
    pub fn effective(&self, actor: Addr, slot: Slot) -> i16 {
        let raw = self.heap.stat(actor, slot).unwrap_or(0);
        match slot {
            Slot::Hp => raw,
            Slot::MaxHp => raw.clamp(1, 999),
            _ => raw.clamp(0, 99),
        }
    }

    fn hp_block(&self, actor: Addr) -> Option<u16> {
        let cell = self.heap.ptr(actor, Slot::Hp).ok()?;
        self.owner_of(cell).map(index_of)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Stats = Stats { hp: 10, atk: 6, def: 2, wit: 5, luck: 5, gold: 12 };

    #[test]
    fn a_new_actor_owns_everything_it_reads() {
        let mut e = Estate::default();
        let a = e.spawn(7, S, BOSS).unwrap();
        assert_eq!(e.leak_count(a), 0);
        assert_eq!(e.heap.stat(a, Slot::MaxHp), Ok(10));
        assert_eq!(e.gold(a), Ok(12));
        assert_eq!(e.heap.flags(a), Ok(BOSS));
        assert_eq!(e.heap.read(Addr(0x070E)), Ok(CANARY));
    }

    #[test]
    fn freed_bytes_linger_until_the_next_tenant() {
        let mut e = Estate::default();
        let (hero, foe) = (e.spawn(0, S, 0).unwrap(), e.spawn(1, S, 0).unwrap());
        e.heap.set_stat(foe, Slot::Atk, 18).unwrap();
        e.heap.swap_ptr(hero, foe, Slot::Atk).unwrap();
        e.bury(foe).unwrap();
        assert_eq!(e.heap.stat(hero, Slot::Atk), Ok(18));
        let tenant = e.spawn(2, Stats { atk: 3, ..S }, 0).unwrap();
        assert_eq!(tenant, foe);
        assert_eq!(e.heap.stat(hero, Slot::Atk), Ok(3));
    }

    #[test]
    fn a_block_holding_a_living_hp_is_not_reused() {
        let mut e = Estate::default();
        let (hero, foe) = (e.spawn(0, S, 0).unwrap(), e.spawn(1, S, 0).unwrap());
        e.heap.swap_ptr(hero, foe, Slot::Hp).unwrap();
        e.bury(foe).unwrap();
        assert_ne!(e.spawn(2, S, 0), Some(foe));
    }

    #[test]
    fn zombies_keep_their_block_but_are_not_living() {
        let mut e = Estate::default();
        let a = e.spawn(0, S, 0).unwrap();
        e.zombify(a).unwrap();
        assert!(!e.is_living(a));
        assert_ne!(e.spawn(0, S, 0), Some(a));
    }

    #[test]
    fn faults_and_silly_values_are_clamped_on_use_only() {
        let mut e = Estate::default();
        let a = e.spawn(0, S, 0).unwrap();
        e.heap.set_stat(a, Slot::Atk, 500).unwrap();
        assert_eq!(e.effective(a, Slot::Atk), 99);
        assert_eq!(e.heap.stat(a, Slot::Atk), Ok(500));
        e.heap.set_ptr(a, Slot::Def, Addr::NULL).unwrap();
        assert_eq!(e.effective(a, Slot::Def), 0);
    }
}
