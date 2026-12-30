//! One hero, one enemy (or one enemy several times), and the pointer verbs.

use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::actor::REVIVED;
use crate::content::{Bonus, Refire, Trick};
use crate::heap::{Addr, Slot};
use crate::leak::{self, LeakOp, Outcome};
use crate::world::{GameEvent, Intent, Kind, Mode, World, slot_name};

pub const MAX_CYCLES: u8 = 6;
const PEEK_COST: u8 = 1;
const PIN_COST: u8 = 2;
/// What the Borrow Checker borrows and the Collector sweeps.
const LOOSE: [Slot; 4] = [Slot::Atk, Slot::Def, Slot::Wit, Slot::Luck];
const WINDUP_ROUNDS: u32 = 2;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fight {
    /// More than one only for the Undertaker, whose copies all share a single HP cell.
    pub foes: Vec<Addr>,
    pub round: u32,
    pub cycles: u8,
    pub peeked: bool,
    defending: bool,
    /// The hero's pointer that the Borrow Checker holds, and the slot it asked for next.
    pub loan: Option<(Slot, Addr)>,
    pub notice: Option<Slot>,
}

struct Blow {
    from: Addr,
    to: Addr,
    guarded: bool,
    bonus: i16,
    times: i16,
    slot: Slot,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    Won,
    Lost,
    Both,
    Fled,
}

impl Fight {
    /// Whose turn it is among the copies.
    pub fn acting(&self) -> Addr {
        self.foes[self.round as usize % self.foes.len()]
    }
}

impl World {
    pub fn swap_cost(&self) -> u8 {
        let off: u8 = self.bonuses().map(|b| if let Bonus::SwapDiscount(n) = b { n } else { 0 }).sum();
        3u8.saturating_sub(off).max(1)
    }

    pub(crate) fn begin_fight(&mut self, foe: Addr) {
        let extra: u8 = self.bonuses().map(|b| if let Bonus::StartCycles(n) = b { n } else { 0 }).sum();
        let name = self.def(foe).map_or(String::new(), |d| d.name.clone());
        self.say(format!("{name} would like a word."));
        let cycles = (3 + extra).min(MAX_CYCLES);
        let mut f = Fight {
            foes: vec![foe],
            round: 1,
            cycles,
            peeked: false,
            defending: false,
            loan: None,
            notice: None,
        };
        self.ask_for_a_loan(&mut f);
        self.mode = Mode::Combat(f);
    }

    /// Why this action cannot be taken, checked before anything is spent.
    fn objection(&self, f: &Fight, intent: Intent) -> Option<String> {
        let heap = &self.estate.heap;
        let pinned = |a, s| heap.is_pinned(a, s).unwrap_or(true);
        let short =
            |cost: u8| (f.cycles < cost).then(|| format!("That costs {cost} Cycles. You have {}.", f.cycles));
        match intent {
            Intent::Attack | Intent::Defend | Intent::UseItem(_) => None,
            Intent::Flee => {
                let boss = self.def(f.foes[0]).is_some_and(|d| d.boss);
                boss.then(|| "You cannot flee. There is a process to follow.".into())
            }
            Intent::Peek if f.peeked => Some("You have already read them.".into()),
            Intent::Peek => short(PEEK_COST),
            Intent::Pin(s) | Intent::Swap(s) if f.loan.is_some_and(|(out, _)| out == s) => {
                Some(format!("Your {} is out on loan until the end of this round.", slot_name(s)))
            }
            Intent::Pin(s) if pinned(self.hero, s) => {
                Some(format!("Your {} is already pinned.", slot_name(s)))
            }
            Intent::Pin(_) => short(PIN_COST),
            Intent::Swap(Slot::Hp) => Some("HP is never for sale.".into()),
            Intent::Swap(s) if pinned(self.hero, s) || pinned(f.acting(), s) => {
                Some(format!("{} is pinned. Nobody moves it.", slot_name(s)))
            }
            Intent::Swap(_) => short(self.swap_cost()),
            _ => Some("Not now. You are being attacked.".into()),
        }
    }

    pub(crate) fn fight_step(&mut self, mut f: Fight, intent: Intent) {
        if let Some(why) = self.objection(&f, intent) {
            self.refuse(why);
            self.mode = Mode::Combat(f);
            return;
        }
        if intent == Intent::Peek {
            f.cycles -= PEEK_COST;
            f.peeked = true;
            self.say("You read them like a register.");
            self.mode = Mode::Combat(f);
            return;
        }
        let foe = f.acting();
        // Eating can fail, so it happens before the round is committed.
        if let Intent::UseItem(n) = intent
            && !self.eat(n, Some(foe))
        {
            self.mode = Mode::Combat(f);
            return;
        }
        f.defending = intent == Intent::Defend;
        let wit = |w: &Self, a| w.estate.effective(a, Slot::Wit);
        let hero_first = wit(self, self.hero) >= wit(self, foe);
        let mut end = None;
        for hero_turn in [hero_first, !hero_first] {
            if end.is_none() {
                end = if hero_turn { self.hero_turn(&mut f, foe, intent) } else { self.foe_turn(&mut f) };
            }
        }
        match end {
            None => {
                self.collect_the_loan(&mut f);
                f.round += 1;
                f.cycles = (f.cycles + 1).min(MAX_CYCLES);
                self.recurse(&mut f);
                if self.trick(foe) == Trick::Collect && f.round.is_multiple_of(3) {
                    self.alert("It is marking. Next: any stat of yours that nobody else keeps alive.");
                }
                self.mode = Mode::Combat(f);
            }
            Some(end) => {
                self.return_the_loan(&mut f);
                self.finish(&f, end);
            }
        }
    }

    fn hero_turn(&mut self, f: &mut Fight, foe: Addr, intent: Intent) -> Option<End> {
        match intent {
            Intent::Attack => {
                let guarded = self.foe_defends(f);
                let (damage, crit) = self.hit(Blow {
                    from: self.hero,
                    to: foe,
                    guarded,
                    bonus: self.atk_bonus(),
                    times: 1,
                    slot: Slot::Hp,
                });
                let how = if crit { "You find an unhandled case" } else { "You attack" };
                self.say(format!("{how}. {damage} damage."));
                let end = self.settle(f);
                if crit && end.is_none() {
                    self.trigger(|r| r == Refire::OnCrit, Some(foe));
                }
                return end;
            }
            Intent::Defend => self.say("You brace, legally and otherwise."),
            Intent::Pin(slot) => {
                f.cycles -= PIN_COST;
                let _ = self.estate.heap.set_pin(self.hero, slot, true);
                self.alert(format!("Your {} is pinned until this is over.", slot_name(slot)));
            }
            Intent::Swap(slot) => {
                f.cycles -= self.swap_cost();
                let read = |w: &Self| w.estate.effective(w.hero, slot);
                let before = read(self);
                if self.estate.heap.swap_ptr(self.hero, foe, slot).is_ok() {
                    let after = read(self);
                    self.out.push(GameEvent::Leaked(Some(slot), None));
                    self.alert(format!("SWAP: you trade {} pointers. {before} -> {after}", slot_name(slot)));
                }
            }
            Intent::Flee => {
                let roll = self.combat_rng.random_range(1..=20);
                let (mine, theirs) =
                    (self.estate.effective(self.hero, Slot::Wit), self.estate.effective(foe, Slot::Wit));
                if mine + roll >= theirs + 10 {
                    return Some(End::Fled);
                }
                self.say("You attempt to leave. A form is required.");
            }
            _ => {}
        }
        None
    }

    fn foe_turn(&mut self, f: &mut Fight) -> Option<End> {
        let foe = f.acting();
        let content = self.content.clone();
        let def = &content.actors[self.entity(foe)?.def];
        let (name, trick) = (&def.name, self.trick(foe));
        let (mut blows, mut times, mut slot) = (1, 1, Slot::Hp);
        match trick {
            _ if self.foe_defends(f) => {
                self.say(format!("{name} folds its arms. DEF doubled this round."));
                return None;
            }
            Trick::Race => match self.combat_rng.random_range(0..3) {
                0 => {
                    self.say(format!("{name} arrives before itself, and has to wait."));
                    return None;
                }
                n => blows = n,
            },
            Trick::Warn if !f.round.is_multiple_of(4) => {
                self.say(format!("{name}: this is warning {} of 3. It is very polite.", f.round % 4));
                return None;
            }
            Trick::Warn => times = 3,
            Trick::HitsMaxHp => slot = Slot::MaxHp,
            Trick::Windup if f.round <= WINDUP_ROUNDS => {
                self.say(format!("{name} is resolving symbols. {} of {WINDUP_ROUNDS}.", f.round));
                return None;
            }
            Trick::Collect if f.round.is_multiple_of(3) => {
                self.sweep(foe);
                return None;
            }
            Trick::DriftLuck if f.round == 1 => {
                self.enemy_leak(name, LeakOp::Drift(Slot::Luck), "addressed to the cell next door");
                return None;
            }
            Trick::NullAtHalf if self.at_half(foe) => {
                let flags = self.estate.heap.flags(foe).unwrap_or(0);
                let _ = self.estate.heap.set_flags(foe, flags | REVIVED);
                let slot = LOOSE[self.combat_rng.random_range(0..LOOSE.len())];
                self.enemy_leak(name, LeakOp::Null(slot), "terminated");
                return None;
            }
            _ => {}
        }
        for _ in 0..blows {
            let (bonus, guarded) = (self.foe_bonus(f), f.defending);
            let blow = Blow { from: foe, to: self.hero, guarded, bonus, times, slot };
            let (damage, crit) = self.hit(blow);
            let attack = def.enemy.as_ref().map_or("looks at you.", |e| &e.attack);
            let crit = if crit { "Critical! " } else { "" };
            let what = if slot == Slot::MaxHp { "MAXHP " } else { "" };
            self.say(format!("{name} {attack} {crit}{damage} {what}damage."));
            let end = self.settle(f);
            if end.is_some() {
                return end;
            }
        }
        None
    }

    fn at_half(&self, foe: Addr) -> bool {
        let e = &self.estate;
        let spent = e.heap.flags(foe).unwrap_or(0) & REVIVED != 0;
        !spent && e.effective(foe, Slot::Hp) * 2 <= e.effective(foe, Slot::MaxHp)
    }

    /// An enemy doing to the hero what relics usually do.
    fn enemy_leak(&mut self, name: &str, op: LeakOp, how: &str) {
        let (LeakOp::Drift(slot) | LeakOp::Null(slot)) = op else { return };
        let stat = slot_name(slot);
        match leak::apply(&mut self.estate, op, self.hero, None, &mut self.rng) {
            Ok(Outcome::Leaked(_)) => {
                self.out.push(GameEvent::Leaked(Some(slot), None));
                self.alert(format!("{name}: your {stat} pointer has been {how}."));
            }
            _ => self.say(format!("{name} tugs at your {stat}. It holds.")),
        }
    }

    /// Damage goes through the defender's pointer, so everyone sharing that cell feels it.
    fn hit(&mut self, b: Blow) -> (i16, bool) {
        let e = &self.estate;
        let atk = e.effective(b.from, Slot::Atk) + b.bonus;
        let def = e.effective(b.to, Slot::Def) * if b.guarded { 2 } else { 1 };
        let luck = e.effective(b.from, Slot::Luck).min(50);
        let before = e.effective(b.to, b.slot);
        let mut damage = (atk + self.combat_rng.random_range(1..=6) - def).max(1) * b.times;
        let crit = self.combat_rng.random_range(0..100) < luck && self.trick(b.to) != Trick::CritProof;
        if crit {
            damage *= 2;
        }
        let hero = b.to == self.hero;
        if hero && self.bonuses().any(|b| b == Bonus::HalveDamage) {
            damage = (damage + 1) / 2;
        }
        let mut left = before.saturating_sub(damage);
        if b.slot == Slot::MaxHp {
            // Never fatal by itself, but HP has to fit in what remains.
            left = left.max(10.min(before));
            let hp = self.estate.effective(b.to, Slot::Hp).min(left);
            let _ = self.estate.heap.set_stat(b.to, Slot::Hp, hp);
        }
        let _ = self.estate.heap.set_stat(b.to, b.slot, left);
        self.out.push(GameEvent::Hit { hero, damage });
        (damage, crit)
    }

    /// Extra damage from the enemy's trick: Stack Frames grow, the Borrow Checker resents leaks.
    fn foe_bonus(&self, f: &Fight) -> i16 {
        match self.trick(f.acting()) {
            Trick::Escalate => f.round as i16 - 1,
            Trick::Borrow => {
                let leaks = self.estate.leak_count(self.hero) - u8::from(f.loan.is_some());
                3 * i16::from(leaks)
            }
            _ => 0,
        }
    }

    // --- the Borrow Checker ------------------------------------------------

    fn ask_for_a_loan(&mut self, f: &mut Fight) {
        if self.trick(f.foes[0]) == Trick::Borrow {
            let slot = LOOSE[self.combat_rng.random_range(0..LOOSE.len())];
            f.notice = Some(slot);
            self.alert(format!(
                "It will borrow your {} after this round. A PIN would stop it.",
                slot_name(slot)
            ));
        }
    }

    fn return_the_loan(&mut self, f: &mut Fight) {
        let Some((slot, cell)) = f.loan.take() else { return };
        // A relic may have traded the empty pointer away meanwhile. It follows the emptiness.
        for who in [self.hero, f.foes[0]] {
            if self.estate.heap.ptr(who, slot) == Ok(Addr::NULL) {
                let _ = self.estate.heap.set_ptr(who, slot, cell);
                return;
            }
        }
    }

    fn collect_the_loan(&mut self, f: &mut Fight) {
        self.return_the_loan(f);
        let Some(slot) = f.notice.take() else { return };
        let (hero, stat) = (self.hero, slot_name(slot));
        let cell = self.estate.heap.ptr(hero, slot).unwrap_or(Addr::NULL);
        if self.estate.heap.is_pinned(hero, slot).unwrap_or(true) {
            self.say(format!("It reaches for your {stat}. It is pinned. It makes a note."));
        } else if cell != Addr::NULL {
            let _ = self.estate.heap.set_ptr(hero, slot, Addr::NULL);
            f.loan = Some((slot, cell));
            self.out.push(GameEvent::Leaked(Some(slot), None));
            self.alert(format!("Your {stat} has been borrowed, mutably. Back in one round."));
        }
        self.ask_for_a_loan(f);
    }

    // --- the Garbage Collector ---------------------------------------------

    /// Is anyone but the hero keeping this cell alive?
    fn is_kept_alive(&self, cell: Addr, collector: Addr) -> bool {
        let e = &self.estate;
        let read = |a: Addr| Slot::ALL.iter().any(|&s| e.heap.ptr(a, s) == Ok(cell));
        let resident = |a: Addr| self.entity(a).is_some_and(|x| x.kind == Kind::Resident) && e.is_living(a);
        e.living().any(|a| a != self.hero && a != collector && read(a))
            || e.owner_of(cell).is_some_and(resident)
    }

    fn sweep(&mut self, collector: Addr) {
        let heap = &self.estate.heap;
        let mut cells: Vec<(Addr, Slot)> =
            LOOSE.iter().filter_map(|&s| Some((heap.ptr(self.hero, s).ok()?, s))).collect();
        cells.sort_by_key(|c| c.0);
        let doomed = cells.into_iter().find(|&(cell, _)| {
            cell != Addr::NULL
                && heap.read(cell).is_ok_and(|v| v != 0)
                && !self.is_kept_alive(cell, collector)
        });
        let Some((cell, slot)) = doomed else {
            return self.say("MARK AND SWEEP. Everything you are is in use by somebody. It sweeps air.");
        };
        let _ = self.estate.heap.write(cell, 0);
        self.out.push(GameEvent::Leaked(Some(slot), None));
        self.alert(format!("MARK AND SWEEP. Nobody else needed your {}. It is 0 now.", slot_name(slot)));
    }

    fn foe_defends(&self, f: &Fight) -> bool {
        self.trick(f.acting()) == Trick::DefendAlternate && f.round.is_multiple_of(2)
    }

    fn trick(&self, foe: Addr) -> Trick {
        self.def(foe).and_then(|d| d.enemy.as_ref()).map_or(Trick::None, |e| e.trick)
    }

    /// Who is still standing. Resurrection comes first, because the cell may be shared.
    fn settle(&mut self, f: &mut Fight) -> Option<End> {
        let foe = f.foes[0];
        let down = |w: &Self, a| w.estate.effective(a, Slot::Hp) < 1;
        let flags = self.estate.heap.flags(foe).unwrap_or(0);
        if down(self, foe) && self.trick(foe) == Trick::ReviveOnce && flags & REVIVED == 0 {
            let half = (self.estate.effective(foe, Slot::MaxHp) / 2).max(1);
            let _ = self.estate.heap.set_stat(foe, Slot::Hp, half);
            let _ = self.estate.heap.set_flags(foe, flags | REVIVED);
            self.say("It dies, but nobody has collected its exit status. It gets up.");
        }
        let mallory = self.facts.contains("mallory") && self.trick(foe) == Trick::Collect;
        if mallory && down(self, self.hero) && self.facts.insert("mallory_helped".into()) {
            let half = (self.estate.effective(self.hero, Slot::MaxHp) / 2).max(1);
            let _ = self.estate.heap.set_stat(self.hero, Slot::Hp, half);
            self.alert("Mallory takes hold of your HP pointer. \"Not this one. This one is mine.\"");
        }
        match (down(self, self.hero), down(self, foe)) {
            (true, true) => Some(End::Both),
            (true, false) => Some(End::Lost),
            (false, true) => Some(End::Won),
            (false, false) => None,
        }
    }

    /// The Undertaker calls itself. Each copy is a new actor pointing at the first one's HP.
    fn recurse(&mut self, f: &mut Fight) {
        if self.trick(f.foes[0]) != Trick::Recurse || !matches!(f.round, 2 | 4 | 6) {
            return;
        }
        let Some((def, zone, pos)) = self.entity(f.foes[0]).map(|e| (e.def, e.zone, e.pos)) else { return };
        let Ok(cell) = self.estate.heap.ptr(f.foes[0], Slot::Hp) else { return };
        if let Some(copy) = self.add_actor(def, zone, pos) {
            let _ = self.estate.heap.set_ptr(copy, Slot::Hp, cell);
            f.foes.push(copy);
            self.alert(format!("It calls itself. There are now {} of it, one HP cell deep.", f.foes.len()));
        }
    }

    fn finish(&mut self, f: &Fight, end: End) {
        self.mode = Mode::Explore;
        for slot in Slot::ALL {
            let _ = self.estate.heap.set_pin(self.hero, slot, false);
        }
        if end == End::Fled {
            self.say("You leave without signing anything.");
            for e in self.entities.iter_mut().filter(|e| f.foes.contains(&e.addr)) {
                e.stunned = 4;
            }
            return;
        }
        if end == End::Lost {
            // Copies are temporary; the original stays where it was.
            for &copy in &f.foes[1..] {
                self.remove(copy);
            }
            return self.hero_dies();
        }
        let first = f.foes[0];
        let Some(def) = self.def(first).cloned() else { return };
        let loot = self.estate.gold(first).unwrap_or(0).max(0);
        for &foe in f.foes.iter().rev() {
            self.remove(foe);
        }
        if def.boss {
            self.facts.insert(def.id.clone());
        }
        let last = def.enemy.as_ref().is_some_and(|e| e.trick == Trick::Collect);
        let death = def.enemy.map_or(String::new(), |e| e.death);
        self.say(format!("{} {death}", def.name));
        if end == End::Both {
            self.alert("You shared one HP cell. Mutually assured deallocation.");
            return self.hero_dies();
        }
        let gold = self.estate.gold(self.hero).unwrap_or(0).saturating_add(loot);
        let _ = self.estate.set_gold(self.hero, gold);
        self.say(format!("You find {loot} gold and no closure."));
        self.trigger(|r| r == Refire::OnKill, None);
        if last {
            self.open_endings();
        } else if def.boss {
            self.open_level_up();
        }
    }

    /// For the intent line on the combat screen: visible once peeked, or with the Locket.
    pub fn foe_intent(&self, f: &Fight) -> Option<String> {
        if !f.peeked && !self.bonuses().any(|b| b == Bonus::SeeIntents) {
            return None;
        }
        let foe = f.acting();
        let atk = self.estate.effective(foe, Slot::Atk) + self.foe_bonus(f);
        let enemy = self.def(foe)?.enemy.as_ref()?;
        let usual = format!("{} (atk {atk})", enemy.move_name);
        Some(match enemy.trick {
            _ if self.foe_defends(f) => "BRACE (DEF x2)".into(),
            Trick::Race => format!("{} x0, x1 or x2", enemy.move_name),
            Trick::Warn if f.round.is_multiple_of(4) => "REMOVAL (x3)".into(),
            Trick::Warn => format!("WARNING {} of 3", f.round % 4),
            Trick::Windup if f.round <= WINDUP_ROUNDS => format!("LOADING (atk {atk})"),
            Trick::HitsMaxHp => format!("{usual} on MAXHP"),
            Trick::Collect if f.round.is_multiple_of(3) => "MARK AND SWEEP".into(),
            _ => usual,
        })
    }

    pub fn is_enemy(&self, addr: Addr) -> bool {
        self.entity(addr).is_some_and(|e| e.kind == Kind::Enemy)
    }
}
