//! Everything that is data: people, relics, zones. Parsed from text the caller supplies.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::Deserialize;

use crate::heap::Slot;
use crate::leak::LeakOp;
use crate::quest::{self, QuestDef};

pub const MAP_W: usize = 46;
pub const MAP_H: usize = 15;
pub const MAX_LINE: usize = 76;

#[derive(Clone, Debug, Deserialize)]
pub struct ActorDef {
    pub id: String,
    pub name: String,
    pub glyph: char,
    /// HP, ATK, DEF, WIT, LUCK
    pub stats: (i16, i16, i16, i16, i16),
    pub gold: i16,
    #[serde(default)]
    pub boss: bool,
    #[serde(default)]
    pub pins: Vec<Slot>,
    #[serde(default)]
    pub talk: Option<Talk>,
    #[serde(default)]
    pub enemy: Option<EnemyDef>,
    /// Trails after the hero once spoken to.
    #[serde(default)]
    pub follows: bool,
    #[serde(default)]
    pub shop: bool,
    #[serde(default)]
    pub notary: bool,
}

/// Every resident must react to every condition, so these are fields and not a map.
#[derive(Clone, Debug, Deserialize)]
pub struct Talk {
    pub lines: Vec<String>,
    pub atk_high: String,
    pub luck_low: String,
    pub wit_high: String,
    pub wit_low: String,
    pub shares_hp: String,
    pub hp_low: String,
    pub hero_leaky: String,
    /// For the Free ending. Played straight.
    pub goodbye: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct EnemyDef {
    pub trick: Trick,
    pub move_name: String,
    pub attack: String,
    pub death: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum Trick {
    None,
    /// Gets up once, at half health.
    ReviveOnce,
    /// Adds a copy sharing the same HP cell at rounds 2, 4 and 6.
    Recurse,
    /// Braces instead of attacking on even rounds.
    DefendAlternate,
    /// +1 damage for every round the fight has lasted.
    Escalate,
    /// Opens by drifting the hero's LUCK.
    DriftLuck,
    /// Acts zero, one or two times a round.
    Race,
    /// Warns three times, then hits for triple.
    Warn,
    CritProof,
    /// Off by one: damages the cell after HP, which is MAXHP.
    HitsMaxHp,
    /// Nulls one unpinned slot, once, at half health.
    NullAtHalf,
    /// Takes one of the hero's pointers for a round at a time.
    Borrow,
    /// Spends two rounds resolving symbols, then hits very hard.
    Windup,
    /// Every third round, zeroes a cell that nobody else keeps alive.
    Collect,
}

#[derive(Clone, Debug, Deserialize)]
pub enum ItemDef {
    Food {
        id: String,
        name: String,
        heal: i16,
        price: i16,
        text: String,
    },
    /// `leak: None` means a swap of a random slot.
    Relic {
        id: String,
        name: String,
        leak: Option<LeakOp>,
        refire: Refire,
        bonus: Bonus,
        pickup: String,
    },
}

impl ItemDef {
    pub fn id(&self) -> &str {
        match self {
            Self::Food { id, .. } | Self::Relic { id, .. } => id,
        }
    }
    pub fn name(&self) -> &str {
        match self {
            Self::Food { name, .. } | Self::Relic { name, .. } => name,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum Refire {
    Never,
    OnCrit,
    OnHeal,
    OnKill,
    OnZoneChange,
    OnLevelUp,
    OnOpenBag,
    OnHonk,
    OnCorpseTalk,
    EveryTalks(u32),
    EverySteps(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum Bonus {
    Nothing,
    StartCycles(u8),
    HealPercent(i16),
    SeeIntents,
    HalveDamage,
    AtkWhileDefFaults(i16),
    ExtraLine,
    SwapDiscount(u8),
    GoldOnFire(i16),
    ChargeOnFire,
    GooseFollows,
    ExtraInheritance(u8),
}

#[derive(Clone, Debug, Deserialize)]
pub enum Thing {
    Actor(String),
    Item(String),
    Sign(String),
    /// Destination zone, and the glyph to arrive on.
    Exit(usize, char),
    /// An exit that opens once these bosses are dead, and what it says until then.
    Gate(usize, char, Vec<String>, String),
}

#[derive(Clone, Debug, Deserialize)]
pub struct ZoneDef {
    pub name: String,
    pub title: String,
    pub map: String,
    pub things: BTreeMap<char, Thing>,
    pub arrival: String,
    /// Lamps. Purely decorative.
    #[serde(default)]
    pub lights: Vec<(i16, i16)>,
    /// Enemy id, glyph to enter by, message. Fires after the first leak in this zone.
    #[serde(default)]
    pub after_leak: Option<(String, char, String)>,
}

#[derive(Clone, Debug, Default)]
pub struct Content {
    pub actors: Vec<ActorDef>,
    pub items: Vec<ItemDef>,
    pub zones: Vec<ZoneDef>,
    pub quests: Vec<QuestDef>,
    /// One per zone, in the same order.
    pub maps: Vec<Vec<Vec<char>>>,
}

fn is_terrain(c: char) -> bool {
    "#.+~=@".contains(c)
}

impl Content {
    /// `maps` pairs each map name with its text. Every problem is reported, not just the first.
    pub fn load(
        actors: &str,
        items: &str,
        zones: &str,
        quests: &str,
        maps: &[(&str, &str)],
    ) -> Result<Self, Vec<String>> {
        let options = ron::Options::default();
        let mut errors = Vec::new();
        let mut content = Self {
            actors: options
                .from_str(actors)
                .map_err(|e| errors.push(format!("actors.ron: {e}")))
                .unwrap_or_default(),
            items: options
                .from_str(items)
                .map_err(|e| errors.push(format!("items.ron: {e}")))
                .unwrap_or_default(),
            quests: options
                .from_str(quests)
                .map_err(|e| errors.push(format!("quests.ron: {e}")))
                .unwrap_or_default(),
            zones: Vec::new(),
            maps: Vec::new(),
        };
        match options.from_str::<Vec<ZoneDef>>(zones) {
            Ok(z) => content.zones = z,
            Err(e) => errors.push(format!("zones.ron: {e}")),
        }
        for zone in &content.zones {
            let text = maps.iter().find(|(name, _)| *name == zone.map).map(|(_, t)| *t);
            if text.is_none() {
                errors.push(format!("{}: no map called {}", zone.name, zone.map));
            }
            content.maps.push(text.unwrap_or("").lines().map(|l| l.chars().collect()).collect());
        }
        if errors.is_empty() {
            errors = content.validate();
        }
        if errors.is_empty() { Ok(content) } else { Err(errors) }
    }

    pub fn actor(&self, id: &str) -> Option<usize> {
        self.actors.iter().position(|a| a.id == id)
    }

    pub fn item(&self, id: &str) -> Option<usize> {
        self.items.iter().position(|i| i.id() == id)
    }

    pub fn find(&self, zone: usize, glyph: char) -> Option<(i16, i16)> {
        let rows = self.maps.get(zone)?.iter().enumerate();
        rows.flat_map(|(y, row)| row.iter().enumerate().map(move |(x, c)| (x, y, *c)))
            .find(|&(_, _, c)| c == glyph)
            .map(|(x, y, _)| (x as i16, y as i16))
    }

    /// What is underfoot, with anything that is not terrain treated as floor.
    pub fn terrain(&self, zone: usize, (x, y): (i16, i16)) -> char {
        let cell = usize::try_from(y).ok().and_then(|y| self.maps.get(zone)?.get(y));
        let c = cell.and_then(|row| row.get(usize::try_from(x).ok()?)).copied().unwrap_or('#');
        if is_terrain(c) && c != '@' { c } else { '.' }
    }

    pub fn walkable(&self, zone: usize, at: (i16, i16)) -> bool {
        matches!(self.terrain(zone, at), '.' | '+')
    }

    fn validate(&self) -> Vec<String> {
        let mut bad = Vec::new();
        let mut ids = BTreeSet::new();
        for id in self.actors.iter().map(|a| a.id.as_str()).chain(self.items.iter().map(ItemDef::id)) {
            if !ids.insert(id) {
                bad.push(format!("duplicate id {id}"));
            }
        }
        let text = |bad: &mut Vec<String>, place: &str, s: &str, prefix: usize| {
            if s.len() + prefix > MAX_LINE {
                bad.push(format!("{place}: {} characters, limit {MAX_LINE}: {s}", s.len() + prefix));
            }
            if !s.bytes().all(|b| (0x20..0x7f).contains(&b)) {
                bad.push(format!("{place}: not printable ASCII: {s}"));
            }
        };
        for a in &self.actors {
            text(&mut bad, &a.id, &a.name, 0);
            if let Some(t) = &a.talk {
                let reactions = [
                    &t.atk_high,
                    &t.luck_low,
                    &t.wit_high,
                    &t.wit_low,
                    &t.shares_hp,
                    &t.hp_low,
                    &t.hero_leaky,
                    &t.goodbye,
                ];
                if t.lines.len() < 3 {
                    bad.push(format!("{}: needs a default line and two story lines", a.id));
                }
                for line in t.lines.iter().chain(reactions) {
                    text(&mut bad, &a.id, line, 0);
                }
            }
            if let Some(e) = &a.enemy {
                text(&mut bad, &a.id, &e.death, a.name.len() + 1);
                text(&mut bad, &a.id, &e.attack, 4);
            }
            if a.stats.0 < 1 {
                bad.push(format!("{}: born dead", a.id));
            }
        }
        for item in &self.items {
            // Names have to fit the 31-column panel after an address.
            if item.name().len() > 22 {
                bad.push(format!("{}: name longer than 22", item.id()));
            }
            match item {
                ItemDef::Food { text: t, .. } => text(&mut bad, item.id(), t, 0),
                ItemDef::Relic { pickup, leak, .. } => {
                    text(&mut bad, item.id(), pickup, 0);
                    if leak.is_some_and(|op| !op.is_allowed()) {
                        bad.push(format!("{}: that leak may not touch HP", item.id()));
                    }
                }
            }
        }
        for (n, zone) in self.zones.iter().enumerate() {
            self.validate_zone(n, zone, &mut bad);
            text(&mut bad, &zone.name, &zone.arrival, 0);
            text(&mut bad, &zone.name, &zone.title, 0);
        }
        if self.actor("heir").is_none() {
            bad.push("no actor called heir".into());
        }
        quest::validate(self, &mut bad);
        bad
    }

    fn validate_zone(&self, n: usize, zone: &ZoneDef, bad: &mut Vec<String>) {
        let map = &self.maps[n];
        if map.len() != MAP_H || map.iter().any(|r| r.len() != MAP_W) {
            bad.push(format!("{}: map must be {MAP_W}x{MAP_H}", zone.map));
            return;
        }
        let mut seen = BTreeMap::new();
        for c in map.iter().flatten().filter(|c| !is_terrain(**c)) {
            *seen.entry(*c).or_insert(0) += 1;
            if !zone.things.contains_key(c) {
                bad.push(format!("{}: glyph '{c}' means nothing", zone.map));
            }
        }
        for (glyph, thing) in &zone.things {
            if seen.get(glyph) != Some(&1) {
                bad.push(format!("{}: '{glyph}' must appear exactly once", zone.map));
            }
            let known = match thing {
                Thing::Actor(id) => self.actor(id).is_some(),
                Thing::Item(id) => self.item(id).is_some(),
                Thing::Sign(s) => s.len() <= MAX_LINE && s.is_ascii(),
                Thing::Exit(to, at) => self.find(*to, *at).is_some(),
                Thing::Gate(to, at, bosses, s) => {
                    let real = |id: &String| self.actor(id).is_some_and(|n| self.actors[n].boss);
                    self.find(*to, *at).is_some()
                        && bosses.iter().all(real)
                        && s.len() <= MAX_LINE
                        && s.is_ascii()
                }
            };
            if !known {
                bad.push(format!("{}: '{glyph}' is broken: {thing:?}", zone.map));
            }
        }
        if let Some((id, at, _)) = &zone.after_leak
            && (self.actor(id).is_none() || self.find(n, *at).is_none())
        {
            bad.push(format!("{}: after_leak is broken", zone.map));
        }
        let Some(start) = self.find(n, '@').or_else(|| self.find(n, '<')) else {
            bad.push(format!("{}: no way in", zone.map));
            return;
        };
        let (mut reached, mut queue) = (BTreeSet::from([start]), VecDeque::from([start]));
        while let Some((x, y)) = queue.pop_front() {
            for next in [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)] {
                if self.walkable(n, next) && reached.insert(next) {
                    queue.push_back(next);
                }
            }
        }
        for glyph in zone.things.keys() {
            if self.find(n, *glyph).is_some_and(|at| !reached.contains(&at)) {
                bad.push(format!("{}: '{glyph}' cannot be reached", zone.map));
            }
        }
    }
}
