//! Plays the first two zones with the real content.

use std::sync::Arc;

use ce_core::content::{Content, ItemDef};
use ce_core::heap::{Addr, Slot};
use ce_core::world::{Dir, GameEvent, Intent, MenuKind, Mode, World};

fn content() -> Arc<Content> {
    let maps = [
        ("reading_room", include_str!("../../ce-game/assets/maps/reading_room.map")),
        ("the_stack", include_str!("../../ce-game/assets/maps/the_stack.map")),
        ("heapsborough", include_str!("../../ce-game/assets/maps/heapsborough.map")),
    ];
    let loaded = Content::load(
        include_str!("../../ce-game/assets/content/actors.ron"),
        include_str!("../../ce-game/assets/content/items.ron"),
        include_str!("../../ce-game/assets/content/zones.ron"),
        &maps,
    );
    Arc::new(loaded.unwrap_or_else(|bad| panic!("content problems:\n{}", bad.join("\n"))))
}

fn world(seed: u64) -> World {
    World::new(content(), seed)
}

fn addr(w: &World, id: &str) -> Addr {
    let def = w.content.actor(id).unwrap();
    w.entities.iter().find(|e| e.def == def).unwrap_or_else(|| panic!("no {id}")).addr
}

fn stat(w: &World, a: Addr, s: Slot) -> i16 {
    w.estate.heap.stat(a, s).unwrap()
}

/// Walks until adjacent to, then onto, the target. Stops if the mode changes.
fn walk_to(w: &mut World, to: (i16, i16)) {
    for _ in 0..200 {
        if w.pos == to || w.mode != Mode::Explore {
            return;
        }
        // Fight whoever is adjacent; failing that head for the target, or for whoever blocks the way.
        let foes: Vec<_> =
            w.entities.iter().filter(|e| e.zone == w.zone && w.is_enemy(e.addr)).map(|e| e.pos).collect();
        let near = |p: &(i16, i16)| p.0.abs_diff(w.pos.0) + p.1.abs_diff(w.pos.1) == 1;
        let goals = foes.iter().copied().filter(near).chain([to]).chain(foes.iter().copied());
        let next = goals.into_iter().find_map(|at| w.path_step(w.pos, at, usize::MAX));
        let next = next.expect("a way forward");
        let dir = match (next.0 - w.pos.0, next.1 - w.pos.1) {
            (0, -1) => Dir::Up,
            (0, 1) => Dir::Down,
            (-1, 0) => Dir::Left,
            _ => Dir::Right,
        };
        let zone = w.zone;
        w.step(Intent::Move(dir));
        if w.zone != zone {
            return;
        }
    }
    panic!("never arrived at {to:?} from {:?} in zone {}", w.pos, w.zone);
}

fn meet(w: &mut World, id: &str) {
    let a = addr(w, id);
    for _ in 0..200 {
        let (x, y) = w.entity(a).unwrap().pos;
        if w.pos.0.abs_diff(x) + w.pos.1.abs_diff(y) == 1 {
            w.step(Intent::Interact);
            return;
        }
        let next = w.path_step(w.pos, (x, y), usize::MAX).expect("reachable");
        walk_to(w, next);
    }
    panic!("never met {id}");
}

/// Puts the hero next to an enemy with nothing else going on.
fn duel(w: &mut World, id: &str) -> Addr {
    let foe = addr(w, id);
    w.entities.retain(|e| e.addr == foe);
    w.entities[0].zone = w.zone;
    w.entities[0].pos = (w.pos.0 + 1, w.pos.1);
    w.step(Intent::Move(Dir::Right));
    assert!(matches!(w.mode, Mode::Combat(_)), "no fight: {:?}", w.mode);
    foe
}

fn cycles(w: &World) -> u8 {
    let Mode::Combat(f) = &w.mode else { panic!("not fighting: {:?}", w.mode) };
    f.cycles
}

const RING: (i16, i16) = (41, 2);

#[test]
fn the_default_route_leaks_onto_the_mourner() {
    let mut w = world(1);
    walk_to(&mut w, RING);
    assert_eq!(stat(&w, w.hero, Slot::Atk), 3);
    assert_eq!(stat(&w, addr(&w, "mourner"), Slot::Atk), 6);
    assert!(w.entities.iter().any(|e| w.is_enemy(e.addr) && e.zone == 0), "the server arrives");
}

#[test]
fn the_goose_route_leaves_with_eighteen_attack() {
    let mut w = world(1);
    meet(&mut w, "goose");
    walk_to(&mut w, RING);
    assert_eq!(stat(&w, w.hero, Slot::Atk), 18);
    assert_eq!(stat(&w, addr(&w, "goose"), Slot::Atk), 6);
}

#[test]
fn replays_are_identical_and_survive_a_save() {
    let play = |save_at: Option<usize>| {
        let mut w = world(7);
        let keys = [Dir::Down, Dir::Down, Dir::Right, Dir::Right, Dir::Down, Dir::Left];
        for n in 0..300 {
            if save_at == Some(n) {
                let text = ron::to_string(&w).unwrap();
                let mut back: World = ron::from_str(&text).unwrap();
                back.content = w.content.clone();
                w = back;
            }
            w.step(if n % 50 == 49 { Intent::Attack } else { Intent::Move(keys[(n * 7 + n / 9) % 6]) });
        }
        w.state_hash()
    };
    assert_eq!(play(None), play(None));
    assert_eq!(play(None), play(Some(150)));
}

#[test]
fn refused_actions_cost_nothing() {
    let mut w = world(1);
    let before = w.state_hash();
    assert!(matches!(w.step(Intent::Attack)[..], [GameEvent::Refused(_)]));
    assert_eq!(w.state_hash(), before);
}

#[test]
fn verbs_cost_cycles_and_swaps_outlive_the_enemy() {
    let mut w = world(3);
    walk_to(&mut w, RING);
    w.floor.clear();
    let foe = duel(&mut w, "process_server");
    assert_eq!(cycles(&w), 4, "3, plus 1 from the ring");
    w.step(Intent::Peek);
    assert_eq!(cycles(&w), 3);
    assert!(matches!(w.step(Intent::Swap(Slot::Hp))[..], [GameEvent::Refused(_)]));
    w.estate.heap.set_pin(foe, Slot::Def, true).unwrap();
    assert!(matches!(w.step(Intent::Swap(Slot::Def))[..], [GameEvent::Refused(_)]));
    assert_eq!(cycles(&w), 3, "refusals are free");
    w.estate.heap.set_stat(foe, Slot::Atk, 40).unwrap();
    w.step(Intent::Swap(Slot::Atk));
    assert_eq!(cycles(&w), 1, "3 spent, 1 earned");
    assert_eq!(stat(&w, w.hero, Slot::Atk), 40);
    w.step(Intent::Attack);
    assert!(!w.estate.is_living(foe));
    assert_eq!(stat(&w, w.hero, Slot::Atk), 40, "dangling, but the bytes linger");
    assert_eq!(w.owner_name(w.estate.heap.ptr(w.hero, Slot::Atk).unwrap()), "(vacant)");
}

#[test]
fn sharing_an_hp_cell_kills_both() {
    let mut w = world(1);
    let foe = {
        walk_to(&mut w, RING);
        duel(&mut w, "process_server")
    };
    let cell = w.estate.heap.ptr(foe, Slot::Hp).unwrap();
    w.estate.heap.set_ptr(w.hero, Slot::Hp, cell).unwrap();
    w.estate.heap.set_stat(foe, Slot::Hp, 1).unwrap();
    w.step(Intent::Attack);
    assert!(!w.estate.is_living(foe) && !w.estate.is_living(w.hero));
    assert!(matches!(&w.mode, Mode::Menu(m) if m.kind == MenuKind::Probate));
}

#[test]
fn one_hit_hurts_every_undertaker() {
    let mut w = world(5);
    w.estate.heap.set_stat(w.hero, Slot::Hp, 500).unwrap();
    let foe = duel(&mut w, "undertaker");
    for _ in 0..5 {
        w.step(Intent::Defend);
    }
    let Mode::Combat(f) = &w.mode else { panic!() };
    let copies = f.foes.clone();
    assert_eq!(copies.len(), 4);
    w.step(Intent::Attack);
    let left = stat(&w, foe, Slot::Hp);
    assert!(left < 48);
    assert!(copies.iter().all(|&c| stat(&w, c, Slot::Hp) == left));
    w.estate.heap.set_stat(foe, Slot::Hp, 1).unwrap();
    w.step(Intent::Attack);
    assert!(copies.iter().all(|&c| !w.estate.is_living(c)), "the stack unwinds");
}

#[test]
fn zombies_get_up_exactly_once() {
    let mut w = world(2);
    let foe = duel(&mut w, "zombie_process");
    w.estate.heap.set_stat(w.hero, Slot::Atk, 90).unwrap();
    w.step(Intent::Attack);
    assert!(w.estate.is_living(foe));
    w.step(Intent::Attack);
    assert!(!w.estate.is_living(foe));
}

#[test]
fn every_relic_can_be_worn_and_dropped() {
    let c = content();
    for (def, item) in c.items.iter().enumerate() {
        let ItemDef::Relic { id, .. } = item else { continue };
        let mut w = World::new(c.clone(), 9);
        w.floor = vec![(0, (9, 4), def)];
        w.step(Intent::Move(Dir::Right));
        assert_eq!(w.bag().len(), 1, "{id} was not picked up");
        let pocket = w.bag()[0].0;
        let events = w.step(Intent::DropItem(pocket));
        assert!(w.bag().is_empty(), "{id} was not dropped");
        let loud = |e: &GameEvent| !matches!(e, GameEvent::Refused(_));
        assert!(events.iter().filter(|e| loud(e)).count() >= 2, "{id}: destructor was silent");
        assert!(stat(&w, w.hero, Slot::Hp) >= 1);
    }
}

fn wear(w: &mut World, id: &str) -> Vec<GameEvent> {
    let def = w.content.item(id).unwrap();
    let at = (w.pos.0 + 1, w.pos.1);
    w.floor.push((w.zone, at, def));
    w.step(Intent::Move(Dir::Right))
}

#[test]
fn upsides_work() {
    let mut w = world(1);
    wear(&mut w, "null_urn");
    assert!(w.estate.heap.stat(w.hero, Slot::Def).is_err());
    assert_eq!(w.atk_bonus(), 8);

    let mut w = world(1);
    wear(&mut w, "off_by_one");
    assert_eq!(stat(&w, w.hero, Slot::Luck), 12);
    w.estate.set_gold(w.hero, 50).unwrap();
    assert_eq!(stat(&w, w.hero, Slot::Luck), 50, "as lucky as you are rich");

    let mut w = world(1);
    wear(&mut w, "power_of_attorney");
    assert_eq!(w.swap_cost(), 2);

    let mut w = world(1);
    wear(&mut w, "biscuit");
    w.estate.heap.set_stat(w.hero, Slot::Hp, 5).unwrap();
    wear(&mut w, "spoon");
    let food = w.bag().iter().find(|b| w.content.items[b.2].id() == "biscuit").unwrap().0;
    w.step(Intent::UseItem(food));
    assert_eq!(stat(&w, w.hero, Slot::Hp), 20, "10, plus half again");
}

#[test]
fn the_notary_undoes_a_leak_even_for_the_broke() {
    let mut w = world(1);
    walk_to(&mut w, RING);
    let mourner = addr(&w, "mourner");
    w.estate.set_gold(w.hero, 0).unwrap();
    let keep = [w.hero, mourner, addr(&w, "notary")];
    w.entities.retain(|e| keep.contains(&e.addr));
    walk_to(&mut w, (40, 12));
    assert_eq!(w.zone, 1);
    meet(&mut w, "notary");
    assert!(matches!(&w.mode, Mode::Menu(m) if m.kind == MenuKind::Notary(vec![Slot::Atk])));
    w.step(Intent::Choose(0));
    assert_eq!((stat(&w, w.hero, Slot::Atk), stat(&w, mourner, Slot::Atk)), (6, 3));
    assert_eq!(w.estate.leak_count(w.hero) + w.estate.leak_count(mourner), 0);
}

#[test]
fn seven_heirs_and_then_the_state() {
    let mut w = world(1);
    for heir in 1..=7 {
        assert_eq!(w.heir, heir);
        let late = w.hero;
        w.estate.set_gold(late, 100).unwrap();
        w.estate.heap.set_stat(late, Slot::Hp, 0).unwrap();
        w.step(Intent::Wait);
        if heir == 7 {
            break;
        }
        w.step(Intent::Choose(1));
        assert_ne!(w.hero, late);
        assert_eq!(w.estate.gold(w.hero), Ok(60));
        assert_eq!(stat(&w, w.hero, Slot::MaxHp), 30 + 4 * i16::from(heir));
        assert_eq!(w.estate.heap.ptr(w.hero, Slot::Atk), w.estate.heap.ptr(late, Slot::Atk));
        assert_eq!(w.estate.leak_count(w.hero), 1);
    }
    assert_eq!(w.mode, Mode::Escheat);
}

/// Random button mashing must never panic, whatever state it gets into.
#[test]
fn mashing_buttons_is_safe() {
    use rand::{RngExt, SeedableRng};
    for seed in 0..40 {
        let mut rng = rand_pcg::Pcg32::seed_from_u64(seed);
        let mut w = world(seed);
        for _ in 0..3000 {
            let slot = Slot::ALL[rng.random_range(0..6)];
            let dirs = [Dir::Up, Dir::Down, Dir::Left, Dir::Right];
            let intent = match rng.random_range(0..24) {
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
                _ => Intent::Move(dirs[rng.random_range(0..4)]),
            };
            w.step(intent);
            assert!(w.mode == Mode::Escheat || w.estate.heap.stat(w.hero, Slot::Hp).is_ok());
        }
    }
}

#[test]
fn water_heals_and_is_not_wasted() {
    let mut w = world(1);
    w.pos = (10, 10);
    assert!(matches!(w.step(Intent::Move(Dir::Down))[..], [GameEvent::Refused(_)]));
    w.estate.heap.set_stat(w.hero, Slot::Hp, 4).unwrap();
    w.step(Intent::Move(Dir::Down));
    assert_eq!((stat(&w, w.hero, Slot::Hp), w.pos), (30, (10, 10)));
}

/// Prints how each fight goes for a hero who only attacks. A tuning aid, with loose limits.
#[test]
fn fights_are_neither_free_nor_hopeless() {
    let win_rate = |foe: &str, atk: i16| {
        let wins = (0..200)
            .filter(|&seed| {
                let mut w = world(seed);
                w.estate.heap.set_stat(w.hero, Slot::Atk, atk).unwrap();
                let a = duel(&mut w, foe);
                while matches!(w.mode, Mode::Combat(_)) {
                    w.step(Intent::Attack);
                }
                w.estate.is_living(w.hero) && !w.estate.is_living(a)
            })
            .count();
        println!("{foe:<16} ATK {atk:>2}: {}%", wins / 2);
        wins / 2
    };
    for foe in ["process_server", "zombie_process", "stack_frame", "pallbearer"] {
        assert!(win_rate(foe, 6) >= 50, "{foe} is too hard");
    }
    assert!(win_rate("undertaker", 6) <= 40, "the boss should need more than attacking");
    assert!(win_rate("undertaker", 18) >= 60, "the goose should be worth it");
}

/// Walks somewhere, fighting whatever objects and drinking when hurt.
fn journey(w: &mut World, to: (i16, i16), fountain: Option<(i16, i16)>) {
    let zone = w.zone;
    for _ in 0..400 {
        match &w.mode {
            Mode::Combat(_) => {
                w.step(Intent::Attack);
            }
            Mode::Menu(_) => {
                w.step(Intent::Choose(1)); // ATK, at probate
            }
            Mode::Explore if w.pos == to || w.zone != zone => return,
            Mode::Explore => {
                let thirsty = w.estate.effective(w.hero, Slot::Hp) < 20;
                match fountain.filter(|_| thirsty) {
                    Some((x, y)) if w.pos == (x, y) => {
                        w.step(Intent::Move(Dir::Down));
                    }
                    Some(f) => walk_to(w, f),
                    None => walk_to(w, to),
                }
            }
            Mode::Escheat => panic!("the bot ran out of heirs"),
        }
    }
    panic!("never reached {to:?} in zone {zone}");
}

#[test]
fn a_bot_can_get_from_the_title_to_a_dead_undertaker() {
    for seed in 0..10 {
        let mut w = world(seed);
        meet(&mut w, "goose");
        journey(&mut w, RING, None);
        journey(&mut w, (40, 12), None);
        assert_eq!(w.zone, 1);
        journey(&mut w, (43, 7), Some((21, 5)));
        assert_eq!(w.zone, 2);
        let boss = addr(&w, "undertaker");
        for _ in 0..7 {
            if !w.estate.is_living(boss) {
                break;
            }
            journey(&mut w, (22, 4), Some((22, 9)));
            w.step(Intent::Move(Dir::Up));
            w.step(Intent::Move(Dir::Up));
            while matches!(w.mode, Mode::Combat(_)) {
                w.step(Intent::Attack);
            }
        }
        assert!(!w.estate.is_living(boss), "seed {seed}: the Undertaker won");
        assert!(matches!(&w.mode, Mode::Menu(m) if m.kind == MenuKind::LevelUp));
        println!("seed {seed}: boss beaten by heir {}", w.heir);
    }
}
