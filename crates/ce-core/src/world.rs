//! The whole game state and the one function that changes it: `World::step`.

use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;

use rand::{RngExt, SeedableRng};
use rand_pcg::Pcg32;
use serde::{Deserialize, Serialize};

use crate::actor::{Estate, Stats};
use crate::combat::Fight;
use crate::content::{ActorDef, Bonus, Content, ItemDef, MAP_H, MAP_W, Refire, Thing};
use crate::heap::{Addr, BAG_SLOTS, ITEMS, Slot};
use crate::leak::{self, LeakOp, Outcome, Pos};

pub const MAX_HEIRS: u8 = 7;
const SIGHT: usize = 10;
/// Without this the Matryoshka could be opened over and over for free food.
const BAG_COOLDOWN: u32 = 30;

const WILL: &str = "LAST WILL OF MALLORY HEAP. I LEAVE EVERYTHING TO WHOEVER STILL POINTS AT ME. I AM NOT DEAD. I AM MERELY UNREACHABLE. DO NOT LET THE COLLECTOR COUNT ME. P.S. THE GOOSE IS LOAD-BEARING. -- M.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intent {
    Move(Dir),
    Interact,
    /// Interact with one particular neighbouring tile.
    InteractAt(Pos),
    Wait,
    Attack,
    Defend,
    Flee,
    Peek,
    Pin(Slot),
    Swap(Slot),
    OpenBag,
    UseItem(u16),
    DropItem(u16),
    Choose(usize),
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GameEvent {
    Say(String),
    /// Something happened to memory. Shown with a `!`.
    Alert(String),
    Refused(String),
    /// Who is talking (index into `content.actors`) and what they say.
    Speak(usize, String),
    /// Which stat moved, and where the other end of the pointer is standing.
    Leaked(Option<Slot>, Option<Pos>),
    /// Damage dealt, for the screen to make a fuss about.
    Hit {
        hero: bool,
        damage: i16,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Resident,
    Enemy,
    Corpse,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entity {
    pub addr: Addr,
    pub def: usize,
    pub zone: usize,
    pub pos: Pos,
    pub kind: Kind,
    /// Residents follow the hero; enemies hunt from any distance.
    pub tracking: bool,
    talks: usize,
    stories: usize,
    pub stunned: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MenuKind {
    Notary(Vec<Slot>),
    Shop,
    LevelUp,
    Probate,
    /// The stat already chosen, how many items may pass on, and the pockets chosen so far.
    Keepsake(Slot, usize, Vec<u16>),
    Ending(Vec<Ending>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ending {
    Free,
    Leak,
    Inherit,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Menu {
    pub kind: MenuKind,
    pub title: String,
    pub options: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    Explore,
    Combat(Fight),
    Menu(Menu),
    /// The seventh heir is dead and the estate has passed to the state.
    Escheat,
    /// The Collector is dead and the player has chosen. The lines are the epilogue.
    Ended(Ending, Vec<String>),
}

impl Mode {
    pub fn is_over(&self) -> bool {
        matches!(self, Self::Escheat | Self::Ended(..))
    }
}

/// Slots offered at probate and on level up. HP is never on the list.
pub const HEIRLOOMS: [Slot; 5] = [Slot::MaxHp, Slot::Atk, Slot::Def, Slot::Wit, Slot::Luck];
const TRAINABLE: [Slot; 4] = [Slot::Atk, Slot::Def, Slot::Wit, Slot::Luck];

#[derive(Clone, Serialize, Deserialize)]
pub struct World {
    #[serde(skip)]
    pub content: Arc<Content>,
    #[serde(skip)]
    pub(crate) out: Vec<GameEvent>,
    pub estate: Estate,
    pub(crate) rng: Pcg32,
    pub(crate) combat_rng: Pcg32,
    pub hero: Addr,
    pub heir: u8,
    pub version: u8,
    pub zone: usize,
    pub pos: Pos,
    pub entities: Vec<Entity>,
    /// Items on the ground: zone, position, index into `content.items`.
    pub floor: Vec<(usize, Pos, usize)>,
    pub mode: Mode,
    pub steps: u32,
    talks: u32,
    notary_visits: i16,
    pro_bono_used: bool,
    leaked_in: Vec<bool>,
    visited: Vec<bool>,
    /// Ids of dead bosses, and `mallory` / `mallory_helped`.
    pub facts: BTreeSet<String>,
}

pub fn slot_name(slot: Slot) -> &'static str {
    match slot {
        Slot::Hp => "HP",
        Slot::MaxHp => "MAXHP",
        Slot::Atk => "ATK",
        Slot::Def => "DEF",
        Slot::Wit => "WIT",
        Slot::Luck => "LUCK",
    }
}

fn stats_of(def: &ActorDef) -> Stats {
    let (hp, atk, def_, wit, luck) = def.stats;
    Stats { hp, atk, def: def_, wit, luck, gold: def.gold }
}

impl World {
    pub fn new(content: Arc<Content>, seed: u64) -> Self {
        let heir_def = content.actor("heir").expect("validated content has an heir");
        let mut estate = Estate::with_will(WILL);
        let hero =
            estate.spawn(heir_def as u16, stats_of(&content.actors[heir_def]), 0).expect("empty estate");
        let zones = content.zones.len();
        let mut world = Self {
            out: Vec::new(),
            estate,
            rng: Pcg32::seed_from_u64(seed),
            combat_rng: Pcg32::seed_from_u64(seed ^ 0x5EED_C0DE),
            hero,
            heir: 1,
            version: 1,
            zone: 0,
            pos: content.find(0, '@').expect("zone 0 has a start"),
            entities: Vec::new(),
            floor: Vec::new(),
            mode: Mode::Explore,
            steps: 0,
            talks: 0,
            notary_visits: 0,
            pro_bono_used: false,
            leaked_in: vec![false; zones],
            visited: vec![false; zones],
            facts: BTreeSet::new(),
            content,
        };
        world.visited[0] = true;
        let content = world.content.clone();
        for (zone, def) in content.zones.iter().enumerate() {
            for (&glyph, thing) in &def.things {
                let pos = content.find(zone, glyph).expect("validated");
                match thing {
                    Thing::Actor(id) => {
                        world.add_actor(content.actor(id).expect("validated"), zone, pos);
                    }
                    Thing::Item(id) => world.floor.push((zone, pos, content.item(id).expect("validated"))),
                    Thing::Sign(_) | Thing::Exit(..) | Thing::Gate(..) => {}
                }
            }
        }
        world
    }

    pub fn step(&mut self, intent: Intent) -> Vec<GameEvent> {
        match std::mem::replace(&mut self.mode, Mode::Explore) {
            Mode::Explore => self.explore(intent),
            Mode::Combat(fight) => self.fight_step(fight, intent),
            Mode::Menu(menu) => self.choose(menu, intent),
            Mode::Escheat => {
                self.mode = Mode::Escheat;
                self.refuse("The estate is closed.");
            }
            Mode::Ended(ending, lines) => {
                self.mode = Mode::Ended(ending, lines);
                self.refuse("The estate is closed. Kindly, this time.");
            }
        }
        self.reap();
        std::mem::take(&mut self.out)
    }

    /// FNV-1a over the serialised state, so replays can be compared across runs and machines.
    pub fn state_hash(&self) -> u64 {
        let text = ron::to_string(self).expect("the world always serialises");
        text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
    }

    // --- lookups -----------------------------------------------------------

    pub fn entity(&self, addr: Addr) -> Option<&Entity> {
        self.entities.iter().find(|e| e.addr == addr)
    }

    pub fn def(&self, addr: Addr) -> Option<&ActorDef> {
        self.entity(addr).map(|e| &self.content.actors[e.def])
    }

    /// Who a cell belongs to, as the player should read it.
    pub fn owner_name(&self, cell: Addr) -> String {
        if cell == Addr::NULL {
            return "SEGV".into();
        }
        match self.estate.owner_of(cell) {
            Some(a) if a == self.hero => "you".into(),
            Some(a) => match self.entity(a) {
                Some(e) if e.kind == Kind::Corpse => "LATE HEIR".into(),
                Some(e) => self.content.actors[e.def].name.clone(),
                None => "(vacant)".into(),
            },
            None => "???".into(),
        }
    }

    fn name(&self, addr: Addr) -> String {
        self.def(addr).map_or("nobody".into(), |d| d.name.clone())
    }

    pub(crate) fn entity_at(&self, zone: usize, pos: Pos) -> Option<usize> {
        self.entities.iter().position(|e| e.zone == zone && e.pos == pos)
    }

    /// Who a leak would hit right now, outside combat.
    pub fn nearest_target(&self) -> Option<Addr> {
        let here = self.entities.iter().filter(|e| e.zone == self.zone && e.kind != Kind::Corpse);
        leak::nearest(self.pos, here.map(|e| (e.addr, e.pos)))
    }

    /// Bag contents: pocket number, item address, index into `content.items`.
    pub fn bag(&self) -> Vec<(u16, Addr, usize)> {
        let heap = &self.estate.heap;
        (0..BAG_SLOTS)
            .filter_map(|n| {
                let item = heap.bag(self.hero, n).ok().filter(|a| *a != Addr::NULL)?;
                let def = heap.read(item).ok()?.checked_sub(1)? as usize;
                (def < self.content.items.len()).then_some((n, item, def))
            })
            .collect()
    }

    pub fn charges(&self, item: Addr) -> u16 {
        self.estate.heap.read(Addr(item.0 + 2)).unwrap_or(0)
    }

    pub fn bonuses(&self) -> impl Iterator<Item = Bonus> {
        self.bag().into_iter().filter_map(|(_, _, def)| match self.content.items[def] {
            ItemDef::Relic { bonus, .. } => Some(bonus),
            ItemDef::Food { .. } => None,
        })
    }

    /// Relic bonuses are the only stat changes that never touch the heap.
    pub fn atk_bonus(&self) -> i16 {
        let faults = self.estate.heap.stat(self.hero, Slot::Def).is_err();
        self.bonuses()
            .map(|b| match b {
                Bonus::AtkWhileDefFaults(n) if faults => n,
                _ => 0,
            })
            .sum()
    }

    // --- small helpers -----------------------------------------------------

    pub(crate) fn say(&mut self, text: impl Into<String>) {
        self.out.push(GameEvent::Say(text.into()));
    }

    pub(crate) fn alert(&mut self, text: impl Into<String>) {
        self.out.push(GameEvent::Alert(text.into()));
    }

    pub(crate) fn refuse(&mut self, text: impl Into<String>) {
        self.out.push(GameEvent::Refused(text.into()));
    }

    pub(crate) fn add_actor(&mut self, def: usize, zone: usize, pos: Pos) -> Option<Addr> {
        let content = self.content.clone();
        let d = &content.actors[def];
        let pins = d.pins.iter().fold(0, |bits, s| bits | 1 << *s as u16);
        let boss = if d.boss { crate::actor::BOSS } else { 0 };
        let addr = self.estate.spawn(def as u16, stats_of(d), pins | boss)?;
        let kind = if d.enemy.is_some() { Kind::Enemy } else { Kind::Resident };
        self.entities.push(Entity {
            addr,
            def,
            zone,
            pos,
            kind,
            tracking: false,
            talks: 0,
            stories: 0,
            stunned: 0,
        });
        Some(addr)
    }

    /// The nearest walkable, unoccupied tile, starting with `pos` itself.
    pub(crate) fn free_near(&self, zone: usize, pos: Pos) -> Pos {
        let mut queue = VecDeque::from([pos]);
        let mut seen = std::collections::BTreeSet::from([pos]);
        while let Some(at) = queue.pop_front() {
            let hero_here = zone == self.zone && at == self.pos;
            if !hero_here && self.entity_at(zone, at).is_none() {
                return at;
            }
            for next in neighbours(at) {
                if self.content.walkable(zone, next) && seen.insert(next) {
                    queue.push_back(next);
                }
            }
        }
        pos
    }

    /// First step of a shortest path around walls and people, or `None` if out of range.
    pub fn path_step(&self, from: Pos, to: Pos, limit: usize) -> Option<Pos> {
        self.search(from, to, limit, &self.tiles(|t| matches!(t, Thing::Sign(_))))
    }

    /// The hero's next step towards `to`, never treading on a relic or an exit along the way.
    pub fn route(&self, to: Pos) -> Option<Pos> {
        let mut avoid = self.tiles(|t| matches!(t, Thing::Sign(_) | Thing::Exit(..) | Thing::Gate(..)));
        avoid.extend(self.floor.iter().filter(|f| f.0 == self.zone).map(|f| f.1));
        self.search(self.pos, to, usize::MAX, &avoid)
    }

    fn tiles(&self, which: impl Fn(&Thing) -> bool) -> Vec<Pos> {
        let things = self.content.zones[self.zone].things.iter();
        things.filter(|(_, t)| which(t)).filter_map(|(&g, _)| self.content.find(self.zone, g)).collect()
    }

    fn search(&self, from: Pos, to: Pos, limit: usize, avoid: &[Pos]) -> Option<Pos> {
        let index = |(x, y): Pos| {
            let (x, y) = (usize::try_from(x).ok()?, usize::try_from(y).ok()?);
            (x < MAP_W && y < MAP_H).then_some(y * MAP_W + x)
        };
        // Everything not to be stepped on, including where the search has already been.
        let mut shut = [false; MAP_W * MAP_H];
        for e in self.entities.iter().filter(|e| e.zone == self.zone) {
            // The hero can trade places with followers and the dead. Nobody else can.
            let steps_aside = e.kind == Kind::Corpse || (e.kind == Kind::Resident && e.tracking);
            if from != self.pos || !steps_aside {
                index(e.pos).into_iter().for_each(|i| shut[i] = true);
            }
        }
        avoid.iter().chain([&to]).filter_map(|&at| index(at)).for_each(|i| shut[i] = true);
        let mut queue = VecDeque::from([(to, 0usize)]);
        while let Some((at, d)) = queue.pop_front() {
            if d >= limit {
                return None;
            }
            for next in neighbours(at) {
                if next == from {
                    return Some(at);
                }
                let Some(i) = index(next) else { continue };
                if !shut[i] && self.content.walkable(self.zone, next) {
                    shut[i] = true;
                    queue.push_back((next, d + 1));
                }
            }
        }
        None
    }

    // --- exploring ---------------------------------------------------------

    fn explore(&mut self, intent: Intent) {
        match intent {
            Intent::Move(dir) => {
                let (x, y) = self.pos;
                let to = match dir {
                    Dir::Up => (x, y - 1),
                    Dir::Down => (x, y + 1),
                    Dir::Left => (x - 1, y),
                    Dir::Right => (x + 1, y),
                };
                self.walk(to);
            }
            Intent::Wait => self.end_turn(),
            Intent::Interact => self.interact(&neighbours(self.pos)),
            Intent::InteractAt(at) if neighbours(self.pos).contains(&at) => self.interact(&[at]),
            Intent::OpenBag => {
                let now = self.steps;
                for (_, item, def) in self.bag() {
                    let ItemDef::Relic { refire: Refire::OnOpenBag, .. } = self.content.items[def] else {
                        continue;
                    };
                    let last = Addr(item.0 + 4);
                    let since = now.wrapping_sub(u32::from(self.estate.heap.read(last).unwrap_or(0)));
                    if since >= BAG_COOLDOWN {
                        let _ = self.estate.heap.write(last, now as u16);
                        self.fire(def, None);
                    }
                }
            }
            Intent::UseItem(n) => {
                if self.eat(n, None) {
                    self.end_turn();
                }
            }
            Intent::DropItem(n) => self.drop_item(n),
            _ => self.refuse("There is nobody here to do that to."),
        }
    }

    fn walk(&mut self, to: Pos) {
        if let Some(i) = self.entity_at(self.zone, to) {
            let e = &self.entities[i];
            match e.kind {
                Kind::Enemy => return self.begin_fight(self.entities[i].addr),
                Kind::Resident if !e.tracking => {
                    self.talk(i);
                    return self.end_turn();
                }
                // Followers and the dead step aside, so neither can wall you in.
                Kind::Resident => self.entities[i].pos = self.pos,
                Kind::Corpse => {
                    self.talk_to_corpse();
                    self.entities[i].pos = self.pos;
                }
            }
        } else if self.content.terrain(self.zone, to) == '~' {
            return self.drink();
        } else if !self.content.walkable(self.zone, to) {
            return self.refuse("That is a wall. It is load-bearing. So few of us are.");
        }
        let content = self.content.clone();
        for (&glyph, thing) in &content.zones[self.zone].things {
            if content.find(self.zone, glyph) != Some(to) {
                continue;
            }
            match thing {
                Thing::Sign(text) => {
                    self.say(text.clone());
                    return;
                }
                Thing::Exit(zone, arrive) => return self.travel(*zone, *arrive),
                Thing::Gate(zone, arrive, bosses, locked) => {
                    if bosses.iter().all(|b| self.facts.contains(b)) {
                        return self.travel(*zone, *arrive);
                    }
                    return self.say(locked.clone());
                }
                _ => {}
            }
        }
        self.pos = to;
        self.steps += 1;
        if let Some(i) = self.floor.iter().position(|&(z, p, _)| z == self.zone && p == to) {
            self.pick_up(i);
        }
        let steps = self.steps;
        self.trigger(|r| matches!(r, Refire::EverySteps(n) if steps.is_multiple_of(n)), None);
        self.end_turn();
    }

    /// Water is free healing, so a bad fight costs time and not the whole run.
    fn drink(&mut self) {
        let hp = self.estate.effective(self.hero, Slot::Hp);
        let max = self.estate.effective(self.hero, Slot::MaxHp);
        if hp >= max {
            return self.refuse("You are not thirsty. The water looks relieved.");
        }
        let _ = self.estate.heap.set_stat(self.hero, Slot::Hp, max);
        self.say(format!("You drink. It tastes of pennies and other people's wishes. +{} HP.", max - hp));
        self.trigger(|r| r == Refire::OnHeal, None);
        self.end_turn();
    }

    fn interact(&mut self, tiles: &[Pos]) {
        for &at in tiles {
            if let Some(i) = self.entity_at(self.zone, at) {
                match self.entities[i].kind {
                    Kind::Resident => self.talk(i),
                    Kind::Corpse => self.talk_to_corpse(),
                    Kind::Enemy => return self.begin_fight(self.entities[i].addr),
                }
                return self.end_turn();
            }
            let content = self.content.clone();
            for (&glyph, thing) in &content.zones[self.zone].things {
                if let Thing::Sign(text) = thing
                    && content.find(self.zone, glyph) == Some(at)
                {
                    return self.say(text.clone());
                }
            }
        }
        self.refuse("You address the empty air. It has retained counsel.");
    }

    fn travel(&mut self, zone: usize, arrive: char) {
        let here = self.pos;
        let came_from = self.zone;
        let goose_comes = self.bonuses().any(|b| b == Bonus::GooseFollows);
        self.zone = zone;
        self.pos = (-1, -1);
        self.pos = self.free_near(zone, self.content.find(zone, arrive).expect("validated"));
        for i in 0..self.entities.len() {
            let e = &self.entities[i];
            let near = e.pos.0.abs_diff(here.0) + e.pos.1.abs_diff(here.1) <= 4;
            if goose_comes && e.kind == Kind::Resident && e.tracking && e.zone == came_from && near {
                self.entities[i].pos = self.free_near(zone, self.pos);
                self.entities[i].zone = zone;
            }
        }
        let def = self.content.zones[zone].clone();
        if !std::mem::replace(&mut self.visited[zone], true) {
            self.alert(def.title);
            self.say(def.arrival);
        } else {
            self.say(format!("{}, again.", def.name));
        }
        self.trigger(|r| r == Refire::OnZoneChange, None);
    }

    /// Everyone else moves.
    fn end_turn(&mut self) {
        if self.mode != Mode::Explore {
            return;
        }
        for i in 0..self.entities.len() {
            let e = &mut self.entities[i];
            if e.zone != self.zone || e.kind == Kind::Corpse {
                continue;
            }
            if e.stunned > 0 {
                e.stunned -= 1;
                continue;
            }
            // Bosses wait. It is their building.
            let hunting = e.kind == Kind::Enemy && !self.content.actors[e.def].boss;
            if !hunting && !e.tracking {
                continue;
            }
            let (from, addr) = (e.pos, e.addr);
            let limit = if e.tracking { usize::MAX } else { SIGHT };
            match self.path_step(from, self.pos, limit) {
                Some(next) if next == self.pos => {
                    if hunting {
                        return self.begin_fight(addr);
                    }
                }
                Some(next) => self.entities[i].pos = next,
                None => {}
            }
        }
    }

    /// Anyone whose HP cell ran out while nobody was looking.
    fn reap(&mut self) {
        if self.mode.is_over() || matches!(self.mode, Mode::Combat(_)) {
            return;
        }
        let empty = |w: &Self, a: Addr| w.estate.heap.stat(a, Slot::Hp).is_ok_and(|hp| hp < 1);
        for addr in
            self.entities.iter().filter(|e| e.kind != Kind::Corpse).map(|e| e.addr).collect::<Vec<_>>()
        {
            if empty(self, addr) {
                let name = self.name(addr);
                self.alert(format!("{name} has been deallocated. You shared an HP cell."));
                self.remove(addr);
            }
        }
        if self.estate.is_living(self.hero) && empty(self, self.hero) {
            self.hero_dies();
        }
    }

    pub(crate) fn remove(&mut self, addr: Addr) {
        let _ = self.estate.bury(addr);
        self.entities.retain(|e| e.addr != addr);
    }

    // --- talking -----------------------------------------------------------

    /// What a resident says about their own condition, if there is anything to say.
    fn reaction(&self, who: Addr) -> Option<String> {
        let talk = self.def(who)?.talk.as_ref()?;
        let (e, heap) = (&self.estate, &self.estate.heap);
        let foreign = |s| heap.ptr(who, s).is_ok_and(|c| e.owner_of(c) != Some(who));
        let stat = |s| e.effective(who, s);
        let line = if heap.ptr(who, Slot::Hp) == heap.ptr(self.hero, Slot::Hp) {
            &talk.shares_hp
        } else if stat(Slot::Hp) * 4 < stat(Slot::MaxHp) {
            &talk.hp_low
        } else if foreign(Slot::Atk) && stat(Slot::Atk) >= 14 {
            &talk.atk_high
        } else if foreign(Slot::Luck) && stat(Slot::Luck) <= 5 {
            &talk.luck_low
        } else if foreign(Slot::Wit) && stat(Slot::Wit) >= 14 {
            &talk.wit_high
        } else if foreign(Slot::Wit) && stat(Slot::Wit) <= 2 {
            &talk.wit_low
        } else if e.leak_count(self.hero) >= 4 {
            &talk.hero_leaky
        } else {
            return None;
        };
        Some(line.clone())
    }

    fn talk(&mut self, i: usize) {
        let content = self.content.clone();
        let addr = self.entities[i].addr;
        let def = &content.actors[self.entities[i].def];
        let Some(talk) = &def.talk else { return };
        self.talks += 1;
        self.entities[i].talks += 1;
        // Alternate, so a permanent condition cannot hide someone's story.
        // The first meeting is always their own words. After that, business comes first.
        let business = if self.entities[i].talks > 1 { self.quest_talk(i) } else { None };
        match business.or_else(|| self.reaction(addr).filter(|_| self.entities[i].talks % 2 == 1)) {
            Some(line) => self.out.push(GameEvent::Speak(self.entities[i].def, line)),
            None => self.next_story(i, &talk.lines),
        }
        if self.bonuses().any(|b| b == Bonus::ExtraLine) {
            self.next_story(i, &talk.lines);
        }
        if def.follows {
            self.entities[i].tracking = true;
        }
        if def.id == "mallory" && self.facts.insert("mallory".into()) {
            self.alert("MALLORY HEAP is not dead. Nobody was pointing at her. You are, now.");
        }
        if def.id == "goose" {
            self.trigger(|r| r == Refire::OnHonk, None);
        }
        let talks = self.talks;
        self.trigger(|r| matches!(r, Refire::EveryTalks(n) if talks.is_multiple_of(n)), None);
        if def.shop {
            self.open_shop();
        } else if def.notary {
            self.open_notary();
        }
    }

    fn next_story(&mut self, i: usize, lines: &[String]) {
        let n = self.entities[i].stories;
        self.entities[i].stories += 1;
        self.out.push(GameEvent::Speak(self.entities[i].def, lines[n % lines.len()].clone()));
    }

    fn talk_to_corpse(&mut self) {
        self.say("Your late relative says nothing. They are waiting on a parent process.");
        self.trigger(|r| r == Refire::OnCorpseTalk, None);
    }

    // --- items and relics --------------------------------------------------

    fn pick_up(&mut self, floor_index: usize) {
        let def = self.floor[floor_index].2;
        if !self.give(def) {
            return self.say("Your bag is full. The dead can afford to wait.");
        }
        self.floor.remove(floor_index);
        match self.content.clone().items[def] {
            ItemDef::Relic { ref pickup, .. } => {
                self.say(pickup.clone());
                self.fire(def, None);
            }
            ItemDef::Food { ref name, .. } => {
                self.say(format!("You find a {name}. Nobody admits to dropping it."))
            }
        }
    }

    /// Creates an item in the heap and points a free pocket at it.
    fn give(&mut self, def: usize) -> bool {
        let heap = &mut self.estate.heap;
        let pocket = (0..BAG_SLOTS).find(|&n| heap.bag(self.hero, n) == Ok(Addr::NULL));
        let record = (0..ITEMS.count).map(|n| ITEMS.addr(n)).find(|&a| heap.read(a) == Ok(0));
        let (Some(pocket), Some(record)) = (pocket, record) else { return false };
        let ok = heap.write(record, def as u16 + 1).is_ok()
            && heap.write(Addr(record.0 + 2), 1).is_ok()
            && heap.write(Addr(record.0 + 4), 0).is_ok();
        ok && heap.set_bag(self.hero, pocket, record).is_ok()
    }

    fn destroy(&mut self, pocket: u16, item: Addr) {
        let heap = &mut self.estate.heap;
        let _ = heap.write(item, 0);
        let _ = heap.set_bag(self.hero, pocket, Addr::NULL);
    }

    /// One helping gone.
    pub(crate) fn use_up(&mut self, pocket: u16, item: Addr) {
        let left = self.charges(item).saturating_sub(1);
        let _ = self.estate.heap.write(Addr(item.0 + 2), left);
        if left == 0 {
            self.destroy(pocket, item);
        }
    }

    fn drop_item(&mut self, pocket: u16) {
        let Some((n, item, def)) = self.bag().into_iter().find(|b| b.0 == pocket) else {
            return self.refuse("That pocket points at nothing.");
        };
        self.destroy(n, item);
        let content = self.content.clone();
        match &content.items[def] {
            ItemDef::Relic { name, .. } => {
                self.say(format!("You drop the {name}. Its destructor runs."));
                self.fire(def, None);
            }
            ItemDef::Food { name, .. } => self.say(format!("You drop the {name}. It bounces.")),
        }
        self.end_turn();
    }

    /// Returns false, having explained why, if that pocket is not lunch.
    pub(crate) fn eat(&mut self, pocket: u16, foe: Option<Addr>) -> bool {
        let content = self.content.clone();
        let found = self.bag().into_iter().find(|b| b.0 == pocket);
        let Some((n, item, def)) = found else {
            self.refuse("That pocket points at nothing.");
            return false;
        };
        let ItemDef::Food { heal, text, .. } = &content.items[def] else {
            self.refuse("It does nothing when used. It is busy doing things to you.");
            return false;
        };
        let percent: i16 = self.bonuses().map(|b| if let Bonus::HealPercent(p) = b { p } else { 0 }).sum();
        let hp = self.estate.effective(self.hero, Slot::Hp);
        let max = self.estate.effective(self.hero, Slot::MaxHp);
        // Leaks can leave HP above MAXHP. Lunch should not take it away.
        let healed = hp.saturating_add(heal + heal * percent / 100).min(max).max(hp);
        let _ = self.estate.heap.set_stat(self.hero, Slot::Hp, healed);
        self.say(text.clone());
        self.say(format!("You recover {} HP.", healed - hp));
        self.use_up(n, item);
        self.trigger(|r| r == Refire::OnHeal, foe);
        true
    }

    /// Fires every carried relic whose trigger matches.
    pub(crate) fn trigger(&mut self, when: impl Fn(Refire) -> bool, foe: Option<Addr>) {
        for (_, _, def) in self.bag() {
            if let ItemDef::Relic { refire, .. } = self.content.items[def]
                && when(refire)
            {
                self.fire(def, foe);
            }
        }
    }

    fn fire(&mut self, def: usize, foe: Option<Addr>) {
        let content = self.content.clone();
        let ItemDef::Relic { name, leak, bonus, .. } = &content.items[def] else { return };
        let any_slot = Slot::ALL[self.rng.random_range(0..Slot::ALL.len())];
        let op = match leak.unwrap_or(LeakOp::Swap(any_slot)) {
            LeakOp::Dangle(s) if self.estate.last_grave().is_none() => LeakOp::Swap(s),
            op => op,
        };
        // Alone in the bag, the doll would only give itself away.
        if op == LeakOp::BagSwap && self.bag().len() < 2 {
            return self.say(format!("The {name} looks for something of yours to lose. Not yet."));
        }
        let zone = self.zone;
        let target = foe.or_else(|| self.nearest_target());
        let slot = match op {
            LeakOp::Swap(s) | LeakOp::Alias(s) | LeakOp::Dangle(s) | LeakOp::Drift(s) | LeakOp::Null(s) => {
                Some(s)
            }
            LeakOp::BagSwap => None,
        };
        let read = |w: &Self| slot.and_then(|s| w.estate.heap.stat(w.hero, s).ok());
        let before = read(self);
        let whereabouts = target.and_then(|t| self.entity(t)).map(|e| e.pos);
        let outcome = leak::apply(&mut self.estate, op, self.hero, target, &mut self.rng)
            .expect("hero and target records are mapped");
        let after = read(self);
        let whom = target.map_or("nobody".into(), |t| self.name(t));
        match outcome {
            Outcome::Fizzled => {
                return self.say(format!("The {name} twitches. Nothing leaks. It seems embarrassed."));
            }
            Outcome::Blocked => {
                let stat = slot.map_or("bag", slot_name);
                return self.alert(format!("The {name} pulls at your {stat}. A pin holds it."));
            }
            Outcome::Leaked(s) => self.out.push(GameEvent::Leaked(s, whereabouts)),
        }
        let stat = slot.map_or("bag", slot_name);
        let show = |v: Option<i16>| v.map_or("SEGV".into(), |v| v.to_string());
        let change = format!("{} -> {}", show(before), show(after));
        self.alert(match op {
            LeakOp::Swap(_) => format!("LEAK: your {stat} was exchanged with {whom}'s. {change}"),
            LeakOp::Alias(_) => format!("LEAK: you and {whom} now share one {stat} cell. {change}"),
            LeakOp::Dangle(_) => format!("LEAK: your {stat} points into an empty grave. {change}"),
            LeakOp::Drift(_) => format!("LEAK: your {stat} slipped one cell along. {change}"),
            LeakOp::Null(_) => format!("LEAK: your {stat} points at nothing at all. {change}"),
            LeakOp::BagSwap => format!("LEAK: something of yours is now in {whom}'s pocket."),
        });
        if foe.is_none()
            && matches!(op, LeakOp::Swap(_) | LeakOp::Alias(_))
            && let Some(line) = target.and_then(|t| self.reaction(t))
        {
            self.say(format!("{whom}: {line}"));
        }
        match *bonus {
            Bonus::GoldOnFire(n) => {
                let gold = self.estate.gold(self.hero).unwrap_or(0).saturating_add(n);
                let _ = self.estate.set_gold(self.hero, gold);
                self.say(format!("You have won {n} gold and somebody's {stat}."));
            }
            Bonus::ChargeOnFire => {
                for (_, item, d) in self.bag() {
                    if matches!(content.items[d], ItemDef::Food { .. }) {
                        let more = self.charges(item).saturating_add(1);
                        let _ = self.estate.heap.write(Addr(item.0 + 2), more);
                    }
                }
            }
            _ => {}
        }
        if !std::mem::replace(&mut self.leaked_in[zone], true)
            && let Some((id, glyph, message)) = &content.zones[zone].after_leak
        {
            let at = self.free_near(zone, content.find(zone, *glyph).expect("validated"));
            if let Some(addr) = self.add_actor(content.actor(id).expect("validated"), zone, at) {
                self.entities.iter_mut().filter(|e| e.addr == addr).for_each(|e| e.tracking = true);
                self.say(message.clone());
            }
        }
    }

    // --- menus -------------------------------------------------------------

    fn open_shop(&mut self) {
        let mut options = Vec::new();
        for item in &self.content.items {
            if let ItemDef::Food { name, price, heal, .. } = item {
                options.push(format!("{name} (+{heal} HP) - {price} gold"));
            }
        }
        self.mode = Mode::Menu(Menu { kind: MenuKind::Shop, title: "BESS'S BAKERY".into(), options });
    }

    pub fn notary_price(&self) -> i16 {
        15 + 10 * self.notary_visits
    }

    fn open_notary(&mut self) {
        let leaked: Vec<Slot> =
            Slot::ALL.into_iter().filter(|&s| self.estate.is_foreign(self.hero, s)).collect();
        if leaked.is_empty() {
            return self.say("NOTARY: \"You are entirely yourself. My condolences.\"");
        }
        let options = leaked
            .iter()
            .map(|&s| {
                let cell = self.estate.heap.ptr(self.hero, s).unwrap_or(Addr::NULL);
                format!("Restore {:<5} (now {:04X}, {})", slot_name(s), cell.0, self.owner_name(cell))
            })
            .collect();
        let broke = self.estate.gold(self.hero).unwrap_or(0) < self.notary_price();
        let title = if broke && !self.pro_bono_used {
            "NOTARY - one free, pro bono".to_owned()
        } else {
            format!("NOTARY - {} gold each", self.notary_price())
        };
        self.mode = Mode::Menu(Menu { kind: MenuKind::Notary(leaked), title, options });
    }

    pub(crate) fn open_level_up(&mut self) {
        self.version += 1;
        let max = self.estate.effective(self.hero, Slot::MaxHp).saturating_add(6);
        let _ = self.estate.heap.set_stat(self.hero, Slot::MaxHp, max);
        let _ = self.estate.heap.set_stat(self.hero, Slot::Hp, max);
        let options = self.describe(&TRAINABLE, self.hero);
        let title = format!("RELEASED v0.{} - train which stat? (+3)", self.version);
        self.mode = Mode::Menu(Menu { kind: MenuKind::LevelUp, title, options });
        self.trigger(|r| r == Refire::OnLevelUp, None);
    }

    fn describe(&self, slots: &[Slot], of: Addr) -> Vec<String> {
        let row = |&s: &Slot| {
            let cell = self.estate.heap.ptr(of, s).unwrap_or(Addr::NULL);
            let value = self.estate.effective(of, s);
            format!("{:<5} {:04X} -> {value:>4}  {}", slot_name(s), cell.0, self.owner_name(cell))
        };
        slots.iter().map(row).collect()
    }

    fn choose(&mut self, menu: Menu, intent: Intent) {
        let optional = matches!(menu.kind, MenuKind::Notary(_) | MenuKind::Shop);
        let n = match intent {
            Intent::Choose(n) if n < menu.options.len() => n,
            Intent::Cancel if optional => return,
            _ => {
                self.mode = Mode::Menu(menu);
                return self.refuse("Please choose from the options provided.");
            }
        };
        match menu.kind {
            MenuKind::Shop => self.buy(n),
            MenuKind::Notary(slots) => self.notarise(slots[n]),
            MenuKind::LevelUp => {
                let slot = TRAINABLE[n];
                let cell = self.estate.heap.ptr(self.hero, slot).unwrap_or(Addr::NULL);
                let raised = self.estate.effective(self.hero, slot) + 3;
                if self.estate.heap.set_stat(self.hero, slot, raised).is_err() {
                    return self.say("You train very hard at address zero. Nothing is stored there.");
                }
                match self.owner_name(cell) {
                    own if own == "you" => self.say(format!("Your {} is now {raised}.", slot_name(slot))),
                    owner => self.say(format!(
                        "You have trained the {} of {owner}. It is now {raised}.",
                        slot_name(slot)
                    )),
                }
            }
            MenuKind::Probate => self.open_keepsake(HEIRLOOMS[n], self.keepsakes(), Vec::new()),
            MenuKind::Keepsake(slot, keep, mut chosen) => {
                let pick = self.bag().into_iter().map(|b| b.0).filter(|p| !chosen.contains(p)).nth(n);
                chosen.extend(pick);
                self.open_keepsake(slot, keep, chosen);
            }
            MenuKind::Ending(endings) => self.end(endings[n]),
        }
    }

    fn buy(&mut self, n: usize) {
        let content = self.content.clone();
        let foods = content.items.iter().enumerate().filter(|(_, i)| matches!(i, ItemDef::Food { .. }));
        let Some((def, ItemDef::Food { name, price, .. })) = foods.into_iter().nth(n) else { return };
        let gold = self.estate.gold(self.hero).unwrap_or(0);
        if gold < *price {
            return self.say("BESS: \"I'd do it on credit, love, but look what happened to your aunt.\"");
        }
        if !self.give(def) {
            return self.say("Your bag is full.");
        }
        let _ = self.estate.set_gold(self.hero, gold - price);
        self.say(format!("You buy a {name}. Bess throws in a look of concern."));
    }

    fn notarise(&mut self, slot: Slot) {
        let (gold, price) = (self.estate.gold(self.hero).unwrap_or(0), self.notary_price());
        if gold >= price {
            let _ = self.estate.set_gold(self.hero, gold - price);
            self.notary_visits += 1;
        } else if self.pro_bono_used {
            return self.say("NOTARY: \"I have already done my good deed for your generation.\"");
        } else {
            self.pro_bono_used = true;
            self.say("NOTARY: \"Pro bono. It is Latin for reluctantly.\"");
        }
        let others = self.estate.restore(self.hero, slot).expect("the hero's record is mapped");
        self.alert(format!("Your {} points at you again.", slot_name(slot)));
        for other in others {
            let name = self.name(other);
            self.say(format!("{name} gets theirs back, and looks briefly surprised."));
        }
    }

    // --- endings -----------------------------------------------------------

    pub(crate) fn open_endings(&mut self) {
        let leaks = self.estate.leak_count(self.hero);
        let mut choices = vec![(Ending::Free, "Free the estate. Everyone, properly.")];
        if leaks >= 3 {
            choices.push((Ending::Leak, "mem::forget. Nobody is ever collected."));
        }
        if leaks == 0 {
            choices.push((Ending::Inherit, "Sign the will. It becomes yours."));
        }
        let (endings, options) = choices.into_iter().map(|(e, text)| (e, text.to_owned())).unzip();
        let title = "THE COLLECTOR IS GONE. WHAT NOW?".into();
        self.mode = Mode::Menu(Menu { kind: MenuKind::Ending(endings), title, options });
    }

    fn end(&mut self, ending: Ending) {
        let content = self.content.clone();
        let lines = match ending {
            Ending::Free => {
                let mut lines = Vec::new();
                for e in self.entities.iter().filter(|e| e.kind == Kind::Resident) {
                    let def = &content.actors[e.def];
                    if let Some(talk) = &def.talk {
                        lines.push(format!("{}: {}", def.name, talk.goodbye));
                    }
                }
                self.entities.clear();
                // Everything between the null page and the will.
                for at in (0x0100..crate::heap::ROM_BASE).step_by(2) {
                    let _ = self.estate.heap.write(Addr(at), 0);
                }
                lines.push("0 bytes in use.".into());
                lines
            }
            Ending::Leak => [
                "You forget to free anything. It is the kindest thing you have ever done.",
                "The town cannot be collected. Everyone in it points at someone.",
                "Bess opens at nine. Bess will always open at nine.",
                "The Orphan is forty-seven for ever, and has stopped minding.",
                "Once a century somebody asks how much memory is left. Nobody looks.",
                "The goose outlives the sun. It seems disappointed.",
            ]
            .map(String::from)
            .to_vec(),
            Ending::Inherit => vec![
                "You sign. The ink was already dry, and it was already your name.".into(),
                "Mr. Thread shakes your hand and bills you for it.".into(),
                "You are the base class now. Others will be derived from you.".into(),
                "They will have your eyes, your debts and your default arguments.".into(),
                "Mallory shows you where the good biscuits are, and then she rests.".into(),
                format!("Version 0.{} is final. Somewhere, a great-niece opens a letter.", self.version),
            ],
        };
        self.mode = Mode::Ended(ending, lines);
    }

    // --- dying -------------------------------------------------------------

    pub(crate) fn hero_dies(&mut self) {
        let _ = self.estate.zombify(self.hero);
        let def = self.content.actor("heir").expect("validated");
        let (addr, zone, pos) = (self.hero, self.zone, self.pos);
        self.entities.push(Entity {
            addr,
            def,
            zone,
            pos,
            kind: Kind::Corpse,
            tracking: false,
            talks: 0,
            stories: 0,
            stunned: 0,
        });
        self.alert(format!("Heir {} of {MAX_HEIRS} has exited with a non-zero status.", self.heir));
        if self.heir >= MAX_HEIRS {
            self.say("There is no further next of kin. The estate passes to the state.");
            self.mode = Mode::Escheat;
            return;
        }
        let options = self.describe(&HEIRLOOMS, self.hero);
        let title = format!("PROBATE - what does heir {} inherit?", self.heir + 1);
        self.mode = Mode::Menu(Menu { kind: MenuKind::Probate, title, options });
    }

    /// How many items an heir may leave to the next.
    fn keepsakes(&self) -> usize {
        let extra = |b| if let Bonus::ExtraInheritance(n) = b { usize::from(n) } else { 0 };
        1 + self.bonuses().map(extra).sum::<usize>()
    }

    /// Asks which item passes on, unless there is nothing left to decide.
    fn open_keepsake(&mut self, slot: Slot, keep: usize, chosen: Vec<u16>) {
        let bag = self.bag();
        if bag.len() <= keep {
            return self.succeed(slot, bag.iter().map(|b| b.0).collect());
        }
        if chosen.len() >= keep {
            return self.succeed(slot, chosen);
        }
        let options = (bag.iter().filter(|b| !chosen.contains(&b.0)))
            .map(|b| self.content.items[b.2].name().to_owned())
            .collect();
        let title = match keep - chosen.len() {
            1 => "PROBATE - which item passes on?".to_owned(),
            n => format!("PROBATE - which {n} items pass on?"),
        };
        self.mode = Mode::Menu(Menu { kind: MenuKind::Keepsake(slot, keep, chosen), title, options });
    }

    fn succeed(&mut self, slot: Slot, pockets: Vec<u16>) {
        let late = self.hero;
        let def = self.content.actor("heir").expect("validated");
        let mut stats = stats_of(&self.content.actors[def]);
        stats.hp += 4 * i16::from(self.heir);
        let gold = self.estate.gold(late).unwrap_or(0).max(0);
        let tax = (i32::from(gold) * 40 / 100) as i16;
        stats.gold = gold - tax;
        let heirlooms: Vec<_> = self.bag().into_iter().filter(|b| pockets.contains(&b.0)).collect();
        let Some(hero) = self.estate.spawn(def as u16, stats, 0) else {
            self.say("There is no room in the estate for another heir.");
            self.mode = Mode::Escheat;
            return;
        };
        self.hero = hero;
        self.heir += 1;
        self.pro_bono_used = false;
        let heap = &mut self.estate.heap;
        let cell = heap.ptr(late, slot).expect("mapped");
        heap.set_ptr(hero, slot, cell).expect("mapped");
        for (n, (pocket, item, _)) in heirlooms.iter().enumerate() {
            heap.set_bag(late, *pocket, Addr::NULL).expect("mapped");
            heap.set_bag(hero, n as u16, *item).expect("mapped");
        }
        let start = self.content.find(self.zone, '@').or_else(|| self.content.find(self.zone, '<'));
        self.pos = (-1, -1);
        self.pos = self.free_near(self.zone, start.expect("validated"));
        self.say(format!("Heir {} arrives in borrowed shoes. Estate tax: {tax} gold.", self.heir));
        self.alert(format!("You inherit {}, still warm. +4 MAXHP of generational trauma.", slot_name(slot)));
    }
}

fn neighbours((x, y): Pos) -> [Pos; 4] {
    [(x, y - 1), (x, y + 1), (x - 1, y), (x + 1, y)]
}
