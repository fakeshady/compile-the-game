use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const HEAP_SIZE: usize = 0x1000;
pub const ACTORS: Region = Region {
    base: 0x0100,
    stride: 0x20,
    count: 48,
};
pub const BLOCKS: Region = Region {
    base: 0x0700,
    stride: 0x10,
    count: 48,
};
pub const ITEMS: Region = Region {
    base: 0x0A00,
    stride: 0x10,
    count: 64,
};
pub const ROM_BASE: u16 = 0x0F00;

pub const CANARY: u16 = 0xBEEF;
pub const GOLD_OFFSET: u16 = 0x0C;
pub const CANARY_OFFSET: u16 = 0x0E;
pub const BAG_SLOTS: u16 = 8;

const BAG: u16 = 0x10;
const PTR_TABLE: u16 = 0x04; // offset of the six stat pointers in an actor record
const PINS: u16 = 0x02; // offset of the flags word; bits 0..=5 are pins

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub base: u16,
    pub stride: u16,
    pub count: u16,
}

impl Region {
    pub fn addr(self, index: u16) -> Addr {
        assert!(index < self.count, "region index out of range");
        Addr(self.base + index * self.stride)
    }
}

/// A simulated address. It is only ever an index into `Heap::bytes`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Addr(pub u16);

impl Addr {
    pub const NULL: Addr = Addr(0);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u16)]
pub enum Slot {
    Hp = 0,
    MaxHp = 1,
    Atk = 2,
    Def = 3,
    Wit = 4,
    Luck = 5,
}

impl Slot {
    pub const ALL: [Slot; 6] = [
        Slot::Hp,
        Slot::MaxHp,
        Slot::Atk,
        Slot::Def,
        Slot::Wit,
        Slot::Luck,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum Fault {
    #[error("SIGSEGV: address {0:#06x} is not mapped")]
    Unmapped(u16),
    #[error("SIGBUS: address {0:#06x} is misaligned")]
    Misaligned(u16),
    #[error("SIGSEGV: address {0:#06x} is read-only")]
    ReadOnly(u16),
    #[error("EPERM: that pointer is pinned")]
    Pinned,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Heap {
    bytes: Vec<u8>,
}

impl Default for Heap {
    fn default() -> Self {
        Self {
            bytes: vec![0; HEAP_SIZE],
        }
    }
}

impl Heap {
    /// An empty estate with `text` burned into the read-only page.
    pub fn with_rom(text: &str) -> Self {
        let mut heap = Self::default();
        let base = ROM_BASE as usize;
        let len = text.len().min(HEAP_SIZE - base);
        heap.bytes[base..base + len].copy_from_slice(&text.as_bytes()[..len]);
        heap
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    fn check(at: Addr) -> Result<usize, Fault> {
        match at.0 {
            a if a < ACTORS.base || a as usize + 1 >= HEAP_SIZE => Err(Fault::Unmapped(a)),
            a if a % 2 != 0 => Err(Fault::Misaligned(a)),
            a => Ok(a as usize),
        }
    }

    pub fn read(&self, at: Addr) -> Result<u16, Fault> {
        let i = Self::check(at)?;
        Ok(u16::from_le_bytes([self.bytes[i], self.bytes[i + 1]]))
    }

    pub fn write(&mut self, at: Addr, value: u16) -> Result<(), Fault> {
        let i = Self::check(at)?;
        if at.0 >= ROM_BASE {
            return Err(Fault::ReadOnly(at.0));
        }
        self.bytes[i..i + 2].copy_from_slice(&value.to_le_bytes());
        Ok(())
    }

    /// Where an actor's stat pointer lives (not what it points at).
    fn slot_addr(actor: Addr, slot: Slot) -> Addr {
        Addr(actor.0 + PTR_TABLE + 2 * slot as u16)
    }

    pub fn ptr(&self, actor: Addr, slot: Slot) -> Result<Addr, Fault> {
        self.read(Self::slot_addr(actor, slot)).map(Addr)
    }

    pub fn set_ptr(&mut self, actor: Addr, slot: Slot, to: Addr) -> Result<(), Fault> {
        self.write(Self::slot_addr(actor, slot), to.0)
    }

    /// The only legal way to read a stat: follow the pointer.
    pub fn stat(&self, actor: Addr, slot: Slot) -> Result<i16, Fault> {
        Ok(self.read(self.ptr(actor, slot)?)? as i16)
    }

    /// The only legal way to change a stat. Everyone aliasing the cell sees it.
    pub fn set_stat(&mut self, actor: Addr, slot: Slot, value: i16) -> Result<(), Fault> {
        let cell = self.ptr(actor, slot)?;
        self.write(cell, value as u16)
    }

    pub fn flags(&self, actor: Addr) -> Result<u16, Fault> {
        self.read(Addr(actor.0 + PINS))
    }

    pub fn set_flags(&mut self, actor: Addr, flags: u16) -> Result<(), Fault> {
        self.write(Addr(actor.0 + PINS), flags)
    }

    pub fn set_pin(&mut self, actor: Addr, slot: Slot, on: bool) -> Result<(), Fault> {
        let bit = 1 << slot as u16;
        let flags = self.flags(actor)?;
        self.set_flags(actor, if on { flags | bit } else { flags & !bit })
    }

    /// Bag pointer `n` (0..BAG_SLOTS). `Addr::NULL` means the pocket is empty.
    pub fn bag(&self, actor: Addr, n: u16) -> Result<Addr, Fault> {
        assert!(n < BAG_SLOTS, "bag slot out of range");
        self.read(Addr(actor.0 + BAG + 2 * n)).map(Addr)
    }

    pub fn set_bag(&mut self, actor: Addr, n: u16, item: Addr) -> Result<(), Fault> {
        assert!(n < BAG_SLOTS, "bag slot out of range");
        self.write(Addr(actor.0 + BAG + 2 * n), item.0)
    }

    pub fn is_pinned(&self, actor: Addr, slot: Slot) -> Result<bool, Fault> {
        Ok(self.read(Addr(actor.0 + PINS))? & (1 << slot as u16) != 0)
    }

    /// The signature mechanic. Values never move; ownership does.
    pub fn swap_ptr(&mut self, a: Addr, b: Addr, slot: Slot) -> Result<(), Fault> {
        if self.is_pinned(a, slot)? || self.is_pinned(b, slot)? {
            return Err(Fault::Pinned);
        }
        let (pa, pb) = (self.ptr(a, slot)?, self.ptr(b, slot)?);
        self.set_ptr(a, slot, pb)?;
        self.set_ptr(b, slot, pa)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two actors whose pointers start out aimed at their own stat blocks.
    fn pair() -> (Heap, Addr, Addr) {
        let mut h = Heap::default();
        let (hero, baker) = (ACTORS.addr(0), ACTORS.addr(1));
        for (n, actor) in [hero, baker].into_iter().enumerate() {
            for slot in Slot::ALL {
                let cell = Addr(BLOCKS.addr(n as u16).0 + 2 * slot as u16);
                h.set_ptr(actor, slot, cell).unwrap();
                h.set_stat(actor, slot, 10 * (n as i16 + 1)).unwrap();
            }
        }
        (h, hero, baker)
    }

    #[test]
    fn swapping_trades_stats_without_moving_values() {
        let (mut h, hero, baker) = pair();
        h.swap_ptr(hero, baker, Slot::Atk).unwrap();
        assert_eq!(h.stat(hero, Slot::Atk), Ok(20));
        assert_eq!(h.stat(baker, Slot::Atk), Ok(10));
        assert_eq!(h.read(Addr(0x0704)), Ok(10)); // the hero's old cell is untouched
    }

    #[test]
    fn aliased_hp_hurts_both_owners() {
        let (mut h, hero, baker) = pair();
        let cell = h.ptr(baker, Slot::Hp).unwrap();
        h.set_ptr(hero, Slot::Hp, cell).unwrap();
        h.set_stat(baker, Slot::Hp, 3).unwrap();
        assert_eq!(h.stat(hero, Slot::Hp), Ok(3));
    }

    #[test]
    fn faults_are_values_not_panics() {
        let (mut h, hero, baker) = pair();
        h.set_ptr(hero, Slot::Luck, Addr::NULL).unwrap();
        assert_eq!(h.stat(hero, Slot::Luck), Err(Fault::Unmapped(0)));
        assert_eq!(h.write(Addr(ROM_BASE), 1), Err(Fault::ReadOnly(ROM_BASE)));
        h.write(Addr(baker.0 + PINS), 1 << Slot::Atk as u16)
            .unwrap();
        assert_eq!(h.swap_ptr(hero, baker, Slot::Atk), Err(Fault::Pinned));
    }

    #[test]
    fn every_address_is_safe() {
        let mut h = Heap::default();
        for a in 0..=u16::MAX {
            if h.write(Addr(a), 0xBEEF).is_ok() {
                assert_eq!(h.read(Addr(a)), Ok(0xBEEF));
            }
        }
    }

    #[test]
    fn swapping_twice_changes_nothing() {
        for slot in Slot::ALL {
            let (mut h, hero, baker) = pair();
            let before = h.bytes.clone();
            h.swap_ptr(hero, baker, slot).unwrap();
            assert_ne!(h.bytes, before);
            h.swap_ptr(hero, baker, slot).unwrap();
            assert_eq!(h.bytes, before);
        }
    }
}
