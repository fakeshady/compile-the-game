//! Plays whole games, so that balance is measured and not guessed.

use std::collections::BTreeMap;
use std::sync::Arc;

use rand::{RngExt, SeedableRng};
use rand_pcg::Pcg32;

use crate::combat::Fight;
use crate::content::{Content, ItemDef, Thing, Trick};
use crate::heap::{Addr, Slot};
use crate::leak::Pos;
use crate::world::{Dir, Entity, Intent, Kind, MenuKind, Mode, World};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bot {
    /// Goose, ring, biscuits, water. Swaps only to disarm something absurd, like the Linker.
    Careful,
    /// Takes every relic, and any better ATK it meets.
    Greedy,
    /// Presses anything. It is only here to find crashes.
    Random,
}

#[derive(Clone, Debug, Default)]
pub struct Run {
    pub finished: bool,
    /// Neither finished nor out of heirs: a bug in the game or in the bot.
    pub stuck: Option<String>,
    pub heirs: u8,
    /// Who killed each heir, and in which zone.
    pub deaths: Vec<String>,
    /// Rounds each fight took, by enemy id.
    pub fights: Vec<(usize, u32)>,
}

const PATIENCE: u32 = 20_000;
const LARDER: usize = 4;

pub fn play(content: Arc<Content>, bot: Bot, seed: u64) -> Run {
    let mut w = World::new(content, seed);
    let mut run = Run::default();
    let mut rng = Pcg32::seed_from_u64(seed ^ 0xB07);
    let mut last_foe = None;
    // Whoever is being chased, so that the bot does not keep changing its mind.
    let mut quarry = None;
    let mut trail = Vec::new();
    for _ in 0..PATIENCE {
        let was_fighting = matches!(w.mode, Mode::Combat(_));
        if let Mode::Combat(f) = &w.mode {
            last_foe = w.entity(f.foes[0]).map(|e| (e.def, f.round));
        }
        let heir_alive = !matches!(&w.mode, Mode::Menu(m) if m.kind == MenuKind::Probate);
        let intent = match (bot, w.mode.clone()) {
            (_, Mode::Escheat | Mode::Ended(..)) => break,
            (_, Mode::Menu(m)) if matches!(m.kind, MenuKind::Ending(_)) => {
                run.finished = true;
                break;
            }
            (Bot::Random, _) => mash(&mut rng),
            (_, Mode::Combat(f)) => w.tactics(bot, &f),
            (_, Mode::Menu(m)) => w.decide(&m.kind),
            (_, Mode::Explore) => match w.next_move(bot, &mut quarry) {
                // Two people being polite in a doorway can go on for ever. Do something else.
                Some(_) if dithering(&trail) => {
                    Intent::Move([Dir::Up, Dir::Down, Dir::Left, Dir::Right][rng.random_range(0..4)])
                }
                Some(intent) => intent,
                None => {
                    run.stuck = Some(format!("zone {} at {:?}, facts {:?}", w.zone, w.pos, w.facts));
                    break;
                }
            },
        };
        trail.push((w.pos, intent, w.share_of_hp()));
        w.step(intent);
        if was_fighting && !matches!(w.mode, Mode::Combat(_)) {
            run.fights.extend(last_foe);
        }
        let died = matches!(&w.mode, Mode::Menu(m) if m.kind == MenuKind::Probate) && heir_alive;
        if died || w.mode == Mode::Escheat {
            let foe = last_foe.filter(|_| was_fighting);
            let killer = foe.map_or("a shared HP cell", |(n, _)| &w.content.actors[n].name);
            run.deaths.push(format!("{killer}, {}", w.content.zones[w.zone].name));
        }
    }
    run.heirs = w.heir;
    if !run.finished && run.stuck.is_none() && w.mode != Mode::Escheat && bot != Bot::Random {
        run.stuck = Some(format!(
            "going round in circles in zone {}: {:?}",
            w.zone,
            &trail[trail.len().saturating_sub(6)..]
        ));
    }
    run
}

/// Back and forth between two tiles, three times over.
fn dithering(trail: &[(Pos, Intent, i32)]) -> bool {
    let last: Vec<Pos> = trail.iter().rev().take(6).map(|t| t.0).collect();
    last.len() == 6 && last[0] != last[1] && (2..6).all(|n| last[n] == last[n - 2])
}

fn mash(rng: &mut Pcg32) -> Intent {
    let slot = Slot::ALL[rng.random_range(0..6)];
    match rng.random_range(0..24) {
        0 => Intent::Interact,
        1 => Intent::OpenBag,
        2 => Intent::UseItem(rng.random_range(0..8)),
        3 => Intent::DropItem(rng.random_range(0..8)),
        4 | 5 => Intent::Choose(rng.random_range(0..6)),
        6..=8 => Intent::Attack,
        9 => Intent::Swap(slot),
        10 => Intent::Pin(slot),
        11 => Intent::Peek,
        12 => Intent::Flee,
        13 => Intent::Cancel,
        _ => Intent::Move([Dir::Up, Dir::Down, Dir::Left, Dir::Right][rng.random_range(0..4)]),
    }
}

impl World {
    fn share_of_hp(&self) -> i32 {
        let read = |s| i32::from(self.estate.effective(self.hero, s));
        read(Slot::Hp) * 100 / read(Slot::MaxHp).max(1)
    }

    fn lunch(&self) -> Option<Intent> {
        let mut bag = self.bag().into_iter();
        bag.find(|b| matches!(self.content.items[b.2], ItemDef::Food { .. })).map(|b| Intent::UseItem(b.0))
    }

    fn tactics(&self, bot: Bot, f: &Fight) -> Intent {
        let foe = f.acting();
        let trick = self.def(foe).and_then(|d| d.enemy.as_ref()).map_or(Trick::None, |e| e.trick);
        let read = |a: Addr, s| self.estate.effective(a, s);
        let pinned = |a: Addr, s| self.estate.heap.is_pinned(a, s).unwrap_or(true);
        let (mine, theirs) = (read(self.hero, Slot::Atk), read(foe, Slot::Atk));
        let can_steal = f.cycles >= self.swap_cost()
            && f.loan.is_none_or(|l| l.0 != Slot::Atk)
            && !pinned(foe, Slot::Atk)
            && !pinned(self.hero, Slot::Atk);
        let worth_it = if bot == Bot::Greedy { theirs > mine + 2 } else { theirs > 25 && theirs > mine };
        if can_steal && worth_it {
            return Intent::Swap(Slot::Atk);
        }
        if self.share_of_hp() < 40
            && let Some(eat) = self.lunch()
        {
            return eat;
        }
        match trick {
            Trick::Warn if f.round.is_multiple_of(4) => Intent::Defend,
            Trick::Borrow
                if f.loan.is_none_or(|l| l.0 != Slot::Atk)
                    && f.notice == Some(Slot::Atk)
                    && f.cycles >= 2
                    && !pinned(self.hero, Slot::Atk) =>
            {
                Intent::Pin(Slot::Atk)
            }
            _ => Intent::Attack,
        }
    }

    fn decide(&self, menu: &MenuKind) -> Intent {
        let read = |s| self.estate.effective(self.hero, s);
        match menu {
            MenuKind::Shop if self.can_shop() => Intent::Choose(0),
            MenuKind::Shop | MenuKind::Notary(_) => Intent::Cancel,
            // ATK, then DEF, then ATK again.
            MenuKind::LevelUp => Intent::Choose(usize::from(self.version % 2 == 1)),
            MenuKind::Probate => Intent::Choose(usize::from(read(Slot::Atk) > 6)),
            MenuKind::Keepsake(..) | MenuKind::Ending(_) => Intent::Choose(0),
        }
    }

    fn can_shop(&self) -> bool {
        let bag = self.bag();
        let food = bag.iter().filter(|b| matches!(self.content.items[b.2], ItemDef::Food { .. })).count();
        food < LARDER && bag.len() < 8 && self.estate.gold(self.hero).unwrap_or(0) >= 6
    }

    fn whereabouts(&self, id: &str) -> Option<(usize, Pos)> {
        let def = self.content.actor(id);
        self.entities.iter().find(|e| Some(e.def) == def && e.kind != Kind::Corpse).map(|e| (e.zone, e.pos))
    }

    /// What a sensible person does next. `None` means there is nothing they can do.
    fn next_move(&self, bot: Bot, quarry: &mut Option<Addr>) -> Option<Intent> {
        let here = |spot: Option<(usize, Pos)>| spot.filter(|s| s.0 == self.zone).map(|s| s.1);
        if self.share_of_hp() < 65 {
            let water = (0..15).flat_map(|y| (0..46).map(move |x| (x, y)));
            let nearest = water
                .filter(|&at| self.content.terrain(self.zone, at) == '~')
                .min_by_key(|at| at.0.abs_diff(self.pos.0) + at.1.abs_diff(self.pos.1));
            if let Some(step) = nearest.and_then(|at| self.towards(at)) {
                return Some(step);
            }
            if self.share_of_hp() < 50
                && let Some(eat) = self.lunch()
            {
                return Some(eat);
            }
        }
        // Deal with whoever is coming, rather than dance around them.
        let far = |p: Pos| p.0.abs_diff(self.pos.0) + p.1.abs_diff(self.pos.1);
        let hunting = |e: &&Entity| {
            let boss = self.content.actors[e.def].boss;
            e.zone == self.zone
                && e.kind == Kind::Enemy
                && !boss
                && (far(e.pos) <= 10 || *quarry == Some(e.addr))
        };
        let mut foes: Vec<&Entity> = self.entities.iter().filter(hunting).collect();
        foes.sort_by_key(|e| (Some(e.addr) != *quarry, far(e.pos)));
        for foe in foes {
            if let Some(step) = self.towards(foe.pos) {
                *quarry = Some(foe.addr);
                return Some(step);
            }
        }
        *quarry = None;
        let ring = self.floor.iter().any(|f| f.0 == 0 && self.content.items[f.2].id() == "kin_ring");
        if self.zone == 0 && ring {
            let goose = self.content.actor("goose");
            let wild = self.entities.iter().find(|e| Some(e.def) == goose && e.zone == 0 && !e.tracking);
            let ring = self.floor.iter().find(|f| f.0 == 0).map(|f| f.1);
            return self.towards(wild.map(|e| e.pos).or(ring)?);
        }
        let wanted =
            |def: usize| bot == Bot::Greedy || matches!(self.content.items[def], ItemDef::Food { .. });
        if self.bag().len() < 8 {
            let mut loot: Vec<_> = self.floor.iter().filter(|f| f.0 == self.zone && wanted(f.2)).collect();
            loot.sort_by_key(|f| far(f.1));
            if let Some(step) = loot.into_iter().find_map(|f| self.towards(f.1)) {
                return Some(step);
            }
        }
        if self.zone == 1
            && self.can_shop()
            && let Some(step) = here(self.whereabouts("baker")).and_then(|at| self.towards(at))
        {
            return Some(step);
        }
        if self.zone == 4
            && !self.facts.contains("mallory")
            && let Some(step) = here(self.whereabouts("mallory")).and_then(|at| self.towards(at))
        {
            return Some(step);
        }
        let order = ["undertaker", "borrow_checker", "linker", "garbage_collector"];
        let (zone, pos) = order.into_iter().find_map(|id| self.whereabouts(id))?;
        let target = if zone == self.zone { pos } else { self.door_towards(zone)? };
        self.towards(target).or_else(|| {
            // Somebody is in the doorway.
            let foes = self.entities.iter().filter(|e| e.zone == self.zone && e.kind == Kind::Enemy);
            foes.map(|e| e.pos).find_map(|at| self.towards(at))
        })
    }

    /// The exit from here that leads towards `zone`, by way of as few zones as possible.
    fn door_towards(&self, zone: usize) -> Option<Pos> {
        let doors = |from: usize| {
            self.content.zones[from].things.iter().filter_map(|(&g, t)| match t {
                Thing::Exit(to, _) | Thing::Gate(to, ..) => Some((*to, g)),
                _ => None,
            })
        };
        let mut known = BTreeMap::from([(zone, ())]);
        loop {
            if let Some((_, glyph)) = doors(self.zone).find(|d| known.contains_key(&d.0)) {
                return self.content.find(self.zone, glyph);
            }
            let next: Vec<usize> = (0..self.content.zones.len())
                .filter(|z| !known.contains_key(z) && doors(*z).any(|d| known.contains_key(&d.0)))
                .collect();
            if next.is_empty() {
                return None;
            }
            known.extend(next.into_iter().map(|z| (z, ())));
        }
    }

    fn towards(&self, to: Pos) -> Option<Intent> {
        let step = self.route(to).or_else(|| self.path_step(self.pos, to, usize::MAX))?;
        Some(Intent::Move(match (step.0 - self.pos.0, step.1 - self.pos.1) {
            (0, -1) => Dir::Up,
            (0, 1) => Dir::Down,
            (-1, 0) => Dir::Left,
            _ => Dir::Right,
        }))
    }
}

/// Many runs of one bot, boiled down.
pub struct Summary {
    pub runs: usize,
    pub finished: usize,
    pub stuck: Vec<String>,
    /// Median heirs used by the runs that finished.
    pub heirs: u8,
    /// Median rounds per enemy, bosses included: name, rounds, whether it is a boss.
    pub rounds: Vec<(String, u32, bool)>,
    pub deaths: Vec<(String, usize)>,
}

fn median<T: Ord + Copy + Default>(mut list: Vec<T>) -> T {
    list.sort_unstable();
    list.get(list.len() / 2).copied().unwrap_or_default()
}

/// Spread over a few threads. The result depends only on the seeds.
pub fn simulate(content: &Arc<Content>, bot: Bot, runs: u64) -> Summary {
    const THREADS: u64 = 4;
    let all: Vec<Run> = std::thread::scope(|s| {
        let play_some = |t| {
            move || {
                (0..runs)
                    .filter(|n| n % THREADS == t)
                    .map(|n| play(content.clone(), bot, n))
                    .collect::<Vec<_>>()
            }
        };
        let workers: Vec<_> = (0..THREADS).map(|t| s.spawn(play_some(t))).collect();
        workers.into_iter().flat_map(|w| w.join().expect("a bot crashed the game")).collect()
    });
    let mut rounds = BTreeMap::<usize, Vec<u32>>::new();
    let mut deaths = BTreeMap::<String, usize>::new();
    for run in &all {
        run.fights.iter().for_each(|&(foe, n)| rounds.entry(foe).or_default().push(n));
        run.deaths.iter().for_each(|d| *deaths.entry(d.clone()).or_default() += 1);
    }
    let mut deaths: Vec<_> = deaths.into_iter().collect();
    deaths.sort_by_key(|d| std::cmp::Reverse(d.1));
    let name = |n: usize| (content.actors[n].name.clone(), content.actors[n].boss);
    Summary {
        runs: all.len(),
        finished: all.iter().filter(|r| r.finished).count(),
        stuck: all.iter().filter_map(|r| r.stuck.clone()).collect(),
        heirs: median(all.iter().filter(|r| r.finished).map(|r| r.heirs).collect()),
        rounds: rounds.into_iter().map(|(n, list)| (name(n).0, median(list), name(n).1)).collect(),
        deaths,
    }
}
