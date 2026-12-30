//! Pointer leaks. Every curse in the game goes through `apply`, which owns the safety rules.

use rand::{Rng, RngExt};
use serde::{Deserialize, Serialize};

use crate::actor::Estate;
use crate::heap::{Addr, BAG_SLOTS, BLOCKS, Fault, GOLD_OFFSET, Slot};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LeakOp {
    Swap(Slot),
    Alias(Slot),
    Dangle(Slot),
    Drift(Slot),
    Null(Slot),
    BagSwap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// `Some(slot)` for a stat, `None` when it was a bag pointer.
    Leaked(Option<Slot>),
    /// A pin on either side stopped it.
    Blocked,
    /// Nobody to leak at, or nothing to leak.
    Fizzled,
}

impl LeakOp {
    /// Content must reject these: HP may be shared or traded, but never left pointing nowhere.
    pub fn is_allowed(self) -> bool {
        use LeakOp::{Dangle, Drift, Null};
        !matches!(self, Dangle(Slot::Hp) | Drift(Slot::Hp) | Null(Slot::Hp))
    }
}

pub type Pos = (i16, i16);

/// Nearest by Manhattan distance, ties to the lowest address. Never random: players aim this.
pub fn nearest(from: Pos, candidates: impl IntoIterator<Item = (Addr, Pos)>) -> Option<Addr> {
    let distance = |p: Pos| from.0.abs_diff(p.0) + from.1.abs_diff(p.1);
    let key = |&(addr, pos): &(Addr, Pos)| (distance(pos), addr);
    candidates.into_iter().min_by_key(key).map(|(addr, _)| addr)
}

pub fn apply(
    estate: &mut Estate,
    op: LeakOp,
    hero: Addr,
    target: Option<Addr>,
    rng: &mut impl Rng,
) -> Result<Outcome, Fault> {
    if !op.is_allowed() {
        return Ok(Outcome::Fizzled);
    }
    let healthy = |&t: &Addr| {
        t != hero && estate.is_living(t) && estate.heap.stat(t, Slot::Hp).is_ok_and(|hp| hp >= 1)
    };
    let target = target.filter(healthy);
    let outcome = match op {
        LeakOp::Swap(slot) => with_target(estate, slot, hero, target, trade)?,
        LeakOp::Alias(slot) => with_target(estate, slot, hero, target, share)?,
        LeakOp::Dangle(slot) => match estate.last_grave() {
            Some(grave) => {
                let cell = Addr(BLOCKS.addr(grave).0 + 2 * slot as u16);
                repoint(estate, slot, hero, cell)?
            }
            None => with_target(estate, slot, hero, target, trade)?,
        },
        LeakOp::Drift(slot) => {
            let at = estate.heap.ptr(hero, slot)?;
            // Stop at GOLD: one more step would let stat writes trample the canary.
            if at == Addr::NULL || at.0 % BLOCKS.stride >= GOLD_OFFSET {
                Outcome::Fizzled
            } else {
                repoint(estate, slot, hero, Addr(at.0 + 2))?
            }
        }
        LeakOp::Null(slot) => repoint(estate, slot, hero, Addr::NULL)?,
        LeakOp::BagSwap => swap_bags(estate, hero, target, rng)?,
    };
    // A leak may leave you in a terrible state, but it never kills on the spot.
    if estate.heap.stat(hero, Slot::Hp)? < 1 {
        estate.heap.set_stat(hero, Slot::Hp, 1)?;
    }
    Ok(outcome)
}

type Exchange = fn(&mut Estate, Addr, Addr, Slot) -> Result<(), Fault>;

fn trade(e: &mut Estate, hero: Addr, target: Addr, slot: Slot) -> Result<(), Fault> {
    e.heap.swap_ptr(hero, target, slot)
}

fn share(e: &mut Estate, hero: Addr, target: Addr, slot: Slot) -> Result<(), Fault> {
    let cell = e.heap.ptr(target, slot)?;
    e.heap.set_ptr(hero, slot, cell)
}

fn with_target(
    e: &mut Estate,
    slot: Slot,
    hero: Addr,
    target: Option<Addr>,
    exchange: Exchange,
) -> Result<Outcome, Fault> {
    let Some(target) = target else {
        return Ok(Outcome::Fizzled);
    };
    if e.heap.is_pinned(hero, slot)? || e.heap.is_pinned(target, slot)? {
        return Ok(Outcome::Blocked);
    }
    exchange(e, hero, target, slot)?;
    Ok(Outcome::Leaked(Some(slot)))
}

fn repoint(e: &mut Estate, slot: Slot, hero: Addr, to: Addr) -> Result<Outcome, Fault> {
    if e.heap.is_pinned(hero, slot)? {
        return Ok(Outcome::Blocked);
    }
    e.heap.set_ptr(hero, slot, to)?;
    Ok(Outcome::Leaked(Some(slot)))
}

fn swap_bags(
    e: &mut Estate,
    hero: Addr,
    target: Option<Addr>,
    rng: &mut impl Rng,
) -> Result<Outcome, Fault> {
    let mut full = Vec::new();
    for n in 0..BAG_SLOTS {
        if e.heap.bag(hero, n)? != Addr::NULL {
            full.push(n);
        }
    }
    let Some(target) = target.filter(|_| !full.is_empty()) else {
        return Ok(Outcome::Fizzled);
    };
    let mine = full[rng.random_range(0..full.len())];
    let theirs = rng.random_range(0..BAG_SLOTS);
    let (a, b) = (e.heap.bag(hero, mine)?, e.heap.bag(target, theirs)?);
    e.heap.set_bag(hero, mine, b)?;
    e.heap.set_bag(target, theirs, a)?;
    Ok(Outcome::Leaked(None))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor::Stats;
    use crate::heap::{CANARY, CANARY_OFFSET, ITEMS};
    use rand::SeedableRng;
    use rand_pcg::Pcg32;

    const HERO: Stats = Stats {
        hp: 30,
        atk: 6,
        def: 2,
        wit: 5,
        luck: 5,
        gold: 12,
    };
    const GOOSE: Stats = Stats {
        hp: 9,
        atk: 18,
        def: 0,
        wit: 1,
        luck: 3,
        gold: 0,
    };

    fn scene() -> (Estate, Addr, Addr, Pcg32) {
        let mut e = Estate::default();
        let hero = e.spawn(0, HERO, 0).unwrap();
        let goose = e.spawn(1, GOOSE, 0).unwrap();
        (e, hero, goose, Pcg32::seed_from_u64(1))
    }

    #[test]
    fn swap_gives_you_the_strength_of_a_goose() {
        let (mut e, hero, goose, mut rng) = scene();
        let out = apply(&mut e, LeakOp::Swap(Slot::Atk), hero, Some(goose), &mut rng);
        assert_eq!(out, Ok(Outcome::Leaked(Some(Slot::Atk))));
        assert_eq!(e.heap.stat(hero, Slot::Atk), Ok(18));
        assert_eq!(e.heap.stat(goose, Slot::Atk), Ok(6));
        assert_eq!((e.leak_count(hero), e.leak_count(goose)), (1, 1));
    }

    #[test]
    fn alias_shares_one_cell() {
        let (mut e, hero, goose, mut rng) = scene();
        apply(&mut e, LeakOp::Alias(Slot::Hp), hero, Some(goose), &mut rng).unwrap();
        e.heap.set_stat(hero, Slot::Hp, 4).unwrap();
        assert_eq!(e.heap.stat(goose, Slot::Hp), Ok(4));
        assert_eq!(e.leak_count(goose), 0);
    }

    #[test]
    fn dangle_wants_a_grave_and_settles_for_a_swap() {
        let (mut e, hero, goose, mut rng) = scene();
        let op = LeakOp::Dangle(Slot::Wit);
        apply(&mut e, op, hero, Some(goose), &mut rng).unwrap();
        assert_eq!(e.heap.stat(goose, Slot::Wit), Ok(5), "no grave: swapped");
        let foe = e.spawn(2, Stats { wit: 44, ..GOOSE }, 0).unwrap();
        e.bury(foe).unwrap();
        apply(&mut e, op, hero, None, &mut rng).unwrap();
        assert_eq!(e.heap.stat(hero, Slot::Wit), Ok(44));
    }

    #[test]
    fn drift_reads_gold_then_stops_before_the_canary() {
        let (mut e, hero, _, mut rng) = scene();
        let op = LeakOp::Drift(Slot::Luck);
        apply(&mut e, op, hero, None, &mut rng).unwrap();
        assert_eq!(e.heap.stat(hero, Slot::Luck), Ok(12));
        assert_eq!(
            apply(&mut e, op, hero, None, &mut rng),
            Ok(Outcome::Fizzled)
        );
    }

    #[test]
    fn null_reads_as_zero() {
        let (mut e, hero, _, mut rng) = scene();
        apply(&mut e, LeakOp::Null(Slot::Def), hero, None, &mut rng).unwrap();
        assert!(e.heap.stat(hero, Slot::Def).is_err());
        assert_eq!(e.effective(hero, Slot::Def), 0);
    }

    #[test]
    fn bag_swap_moves_the_item() {
        let (mut e, hero, goose, mut rng) = scene();
        let item = ITEMS.addr(3);
        e.heap.set_bag(hero, 0, item).unwrap();
        apply(&mut e, LeakOp::BagSwap, hero, Some(goose), &mut rng).unwrap();
        assert_eq!(e.heap.bag(hero, 0), Ok(Addr::NULL));
        assert!((0..BAG_SLOTS).any(|n| e.heap.bag(goose, n) == Ok(item)));
    }

    #[test]
    fn hp_can_never_be_left_pointing_nowhere() {
        let (mut e, hero, goose, mut rng) = scene();
        for op in [
            LeakOp::Dangle(Slot::Hp),
            LeakOp::Drift(Slot::Hp),
            LeakOp::Null(Slot::Hp),
        ] {
            assert!(!op.is_allowed());
            assert_eq!(
                apply(&mut e, op, hero, Some(goose), &mut rng),
                Ok(Outcome::Fizzled)
            );
        }
        assert_eq!(e.leak_count(hero), 0);
    }

    #[test]
    fn pins_block_from_either_side() {
        for pin_hero in [true, false] {
            let (mut e, hero, goose, mut rng) = scene();
            e.heap
                .set_pin(if pin_hero { hero } else { goose }, Slot::Atk, true)
                .unwrap();
            for op in [LeakOp::Swap(Slot::Atk), LeakOp::Alias(Slot::Atk)] {
                assert_eq!(
                    apply(&mut e, op, hero, Some(goose), &mut rng),
                    Ok(Outcome::Blocked)
                );
            }
            assert_eq!(e.leak_count(hero), 0);
        }
    }

    #[test]
    fn invalid_targets_fizzle() {
        let (mut e, hero, goose, mut rng) = scene();
        let op = LeakOp::Swap(Slot::Atk);
        assert_eq!(
            apply(&mut e, op, hero, None, &mut rng),
            Ok(Outcome::Fizzled)
        );
        assert_eq!(
            apply(&mut e, op, hero, Some(hero), &mut rng),
            Ok(Outcome::Fizzled)
        );
        e.heap.set_stat(goose, Slot::Hp, 0).unwrap();
        assert_eq!(
            apply(&mut e, op, hero, Some(goose), &mut rng),
            Ok(Outcome::Fizzled)
        );
    }

    #[test]
    fn a_leak_never_kills_on_the_spot() {
        let (mut e, hero, _, mut rng) = scene();
        e.heap.set_stat(hero, Slot::Hp, -3).unwrap();
        apply(&mut e, LeakOp::Null(Slot::Def), hero, None, &mut rng).unwrap();
        assert_eq!(e.heap.stat(hero, Slot::Hp), Ok(1));
    }

    #[test]
    fn targeting_is_nearest_then_lowest_address() {
        let (a, b, c) = (Addr(0x120), Addr(0x140), Addr(0x160));
        assert_eq!(
            nearest((0, 0), [(c, (1, 1)), (b, (2, 0)), (a, (5, 0))]),
            Some(b)
        );
        assert_eq!(nearest((0, 0), []), None);
    }

    /// Everything at once, on a crowded estate, 10,000 times per seed.
    #[test]
    fn fuzz_the_estate() {
        for seed in 0..20 {
            fuzz(seed);
        }
    }

    fn fuzz(seed: u64) {
        let mut rng = Pcg32::seed_from_u64(seed);
        let mut e = Estate::with_will("I AM NOT DEAD");
        let mut hero = e.spawn(0, HERO, 0).unwrap();
        let mut heirs = 1;
        while e.spawn(1, GOOSE, 0).is_some() {}
        for step in 0..10_000 {
            let residents: Vec<Addr> = e.living().filter(|&a| a != hero).collect();
            let someone =
                (!residents.is_empty()).then(|| residents[rng.random_range(0..residents.len())]);
            let slot = Slot::ALL[rng.random_range(0..6)];
            match rng.random_range(0..10) {
                0 | 1 => {
                    e.spawn(
                        2,
                        Stats {
                            hp: rng.random_range(1..60),
                            ..GOOSE
                        },
                        0,
                    );
                }
                2 | 3 => {
                    let victim = someone.unwrap_or(hero);
                    let hp = e.heap.stat(victim, Slot::Hp).unwrap();
                    let hurt = hp.saturating_sub(rng.random_range(0..25));
                    e.heap.set_stat(victim, Slot::Hp, hurt).unwrap();
                }
                4 => {
                    let _ = e.heap.set_stat(hero, slot, rng.random_range(1..99));
                }
                5 => {
                    let item = ITEMS.addr(rng.random_range(0..ITEMS.count));
                    e.heap
                        .set_bag(hero, rng.random_range(0..BAG_SLOTS), item)
                        .unwrap();
                }
                _ => {
                    let op = match rng.random_range(0..6) {
                        0 => LeakOp::Swap(slot),
                        1 => LeakOp::Alias(slot),
                        2 => LeakOp::Dangle(slot),
                        3 => LeakOp::Drift(slot),
                        4 => LeakOp::Null(slot),
                        _ => LeakOp::BagSwap,
                    };
                    apply(&mut e, op, hero, someone, &mut rng).unwrap();
                }
            }
            let fallen: Vec<Addr> = e
                .living()
                .filter(|&a| e.heap.stat(a, Slot::Hp).unwrap() < 1)
                .collect();
            for actor in fallen {
                if actor != hero {
                    e.bury(actor).unwrap();
                } else if heirs < 7 {
                    e.zombify(hero).unwrap();
                    // Evict until one fits: a block holding someone's HP stays reserved.
                    hero = loop {
                        if let Some(heir) = e.spawn(0, HERO, 0) {
                            break heir;
                        }
                        let evicted = e.living().last().expect("a full estate has residents");
                        e.bury(evicted).unwrap();
                    };
                    heirs += 1;
                } else {
                    e.heap.set_stat(hero, Slot::Hp, 30).unwrap();
                }
            }
            check(&e, hero, seed, step);
        }
    }

    fn check(e: &Estate, hero: Addr, seed: u64, step: u32) {
        assert!(e.is_living(hero), "seed {seed} step {step}: hero lost");
        for actor in e.living() {
            assert!(
                e.heap.stat(actor, Slot::Hp).is_ok(),
                "seed {seed} step {step}: HP faulted"
            );
        }
        for n in 0..BLOCKS.count {
            let canary = e.heap.read(Addr(BLOCKS.addr(n).0 + CANARY_OFFSET));
            assert_eq!(canary, Ok(CANARY), "seed {seed} step {step}: canary {n}");
        }
        let rom = String::from_utf8_lossy(&e.heap.bytes()[0x0F00..0x0F0D]).into_owned();
        assert_eq!(rom, "I AM NOT DEAD", "seed {seed} step {step}: ROM changed");
    }
}
