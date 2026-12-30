//! One hero, one enemy (or one enemy several times), and the pointer verbs.

use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::actor::REVIVED;
use crate::content::{Bonus, Refire, Trick};
use crate::heap::{Addr, Slot};
use crate::world::{Intent, Kind, Mode, World, slot_name};

pub const MAX_CYCLES: u8 = 6;
const PEEK_COST: u8 = 1;
const PIN_COST: u8 = 2;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fight {
    /// More than one only for the Undertaker, whose copies all share a single HP cell.
    pub foes: Vec<Addr>,
    pub round: u32,
    pub cycles: u8,
    pub peeked: bool,
    defending: bool,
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
        self.mode =
            Mode::Combat(Fight { foes: vec![foe], round: 1, cycles, peeked: false, defending: false });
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
        self.fight_round = f.round;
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
                f.round += 1;
                f.cycles = (f.cycles + 1).min(MAX_CYCLES);
                self.recurse(&mut f);
                self.mode = Mode::Combat(f);
            }
            Some(end) => self.finish(&f, end),
        }
    }

    fn hero_turn(&mut self, f: &mut Fight, foe: Addr, intent: Intent) -> Option<End> {
        match intent {
            Intent::Attack => {
                let guarded = self.foe_defends(f);
                let (damage, crit) = self.hit(self.hero, foe, guarded);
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
                    self.out.push(crate::world::GameEvent::Leaked(Some(slot), None));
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
        let index = self.entity(foe).map(|e| e.def)?;
        if self.foe_defends(f) {
            self.say(format!("{} folds its arms. DEF doubled this round.", content.actors[index].name));
            return None;
        }
        let (damage, crit) = self.hit(foe, self.hero, f.defending);
        let def = &content.actors[index];
        let attack = def.enemy.as_ref().map_or("looks at you.", |e| &e.attack);
        let crit = if crit { "Critical! " } else { "" };
        self.say(format!("{} {attack} {crit}{damage} damage.", def.name));
        self.settle(f)
    }

    /// Damage goes through the defender's pointer, so everyone sharing that cell feels it.
    fn hit(&mut self, attacker: Addr, defender: Addr, defending: bool) -> (i16, bool) {
        let bonus = if attacker == self.hero { self.atk_bonus() } else { 0 };
        let e = &self.estate;
        let atk = e.effective(attacker, Slot::Atk) + bonus + self.escalation(attacker);
        let def = e.effective(defender, Slot::Def) * if defending { 2 } else { 1 };
        let luck = e.effective(attacker, Slot::Luck).min(50);
        let hp = e.effective(defender, Slot::Hp);
        let mut damage = (atk + self.combat_rng.random_range(1..=6) - def).max(1);
        let crit = self.combat_rng.random_range(0..100) < luck;
        if crit {
            damage *= 2;
        }
        if defender == self.hero && self.bonuses().any(|b| b == Bonus::HalveDamage) {
            damage = (damage + 1) / 2;
        }
        let _ = self.estate.heap.set_stat(defender, Slot::Hp, hp.saturating_sub(damage));
        self.out.push(crate::world::GameEvent::Hit { hero: defender == self.hero, damage });
        (damage, crit)
    }

    fn foe_defends(&self, f: &Fight) -> bool {
        self.trick(f.acting()) == Trick::DefendAlternate && f.round.is_multiple_of(2)
    }

    /// Stack Frames hit harder the longer they are left open.
    fn escalation(&self, attacker: Addr) -> i16 {
        if self.trick(attacker) == Trick::Escalate { self.fight_round as i16 - 1 } else { 0 }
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
        if def.boss {
            self.open_level_up();
        }
    }

    /// For the intent line on the combat screen: visible once peeked, or with the Locket.
    pub fn foe_intent(&self, f: &Fight) -> Option<String> {
        if !f.peeked && !self.bonuses().any(|b| b == Bonus::SeeIntents) {
            return None;
        }
        let foe = f.acting();
        if self.foe_defends(f) {
            return Some("BRACE (DEF x2)".into());
        }
        let grown = if self.trick(foe) == Trick::Escalate { f.round as i16 - 1 } else { 0 };
        let atk = self.estate.effective(foe, Slot::Atk) + grown;
        self.def(foe)?.enemy.as_ref().map(|e| format!("{} (atk {atk})", e.move_name))
    }

    pub fn is_enemy(&self, addr: Addr) -> bool {
        self.entity(addr).is_some_and(|e| e.kind == Kind::Enemy)
    }
}
