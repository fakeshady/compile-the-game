//! Turns `App` into pixels. Reads the world, never changes it.

use std::collections::BTreeMap;

use ce_core::combat::Fight;
use ce_core::content::{ItemDef, MAP_H, MAP_W, Thing};
use ce_core::heap::{Addr, BLOCKS, FLAGS, ROM_BASE, Slot};
use ce_core::leak::Pos;
use ce_core::quest::Status;
use ce_core::world::{Ending, Kind, MAX_HEIRS, Mode, slot_name};

use crate::app::{App, Click, Key, PACE, Screen, VERBS, Verb};
use crate::canvas::{Canvas, H, Light, W, lit, mix, shade};
use crate::sprites::Sheet;

const TILE: i32 = 16;
/// The map view. The right-hand panel and the log fill the rest.
const VIEW_W: i32 = 440;
const VIEW_H: i32 = 240;
const COLS: usize = 78;
/// Its shelves are headstones.
const CEMETERY: usize = 3;

const INK: u32 = 0x120e18;
const FACE: u32 = 0x241c2e;
const EDGE: u32 = 0x7a5c6a;
const PLAIN: u32 = 0xe2dccd;
const DIM: u32 = 0x8f889c;
const WARN: u32 = 0xfad160;
const BAD: u32 = 0xee6a5c;
const LEAK: u32 = 0xee74b4;

pub struct View {
    pub canvas: Canvas,
    sheet: Sheet,
    zone: usize,
    /// Smoothed positions in tiles, so sprites glide instead of jumping.
    seen: BTreeMap<Addr, (f32, f32)>,
    hero: (f32, f32),
    camera: f32,
    /// What the mouse would hit, as of the last `draw`: x, y, width, height. Later ones win.
    hot: Vec<((i32, i32, i32, i32), Click)>,
    map_open: bool,
}

/// A stable number per position, so textures stay put.
fn noise(x: i32, y: i32) -> u32 {
    let n = (x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263)) as u32;
    (n ^ (n >> 13)).wrapping_mul(1_274_126_177) >> 16
}

fn grain(x: i32, y: i32, amount: f32) -> f32 {
    1.0 + ((noise(x, y) % 100) as f32 / 100.0 - 0.5) * amount
}

struct Mood {
    floor: u32,
    wall: u32,
    ambient: Light,
    lamp: Light,
}

fn mood(zone: usize) -> Mood {
    match zone {
        // Oak, candle wax, old carpet.
        0 => Mood {
            floor: 0x94603e,
            wall: 0xa8685a,
            ambient: Light(0.40, 0.36, 0.52),
            lamp: Light(1.0, 0.66, 0.32),
        },
        // Cobbles at dusk.
        1 => Mood {
            floor: 0x748094,
            wall: 0x9c8078,
            ambient: Light(0.44, 0.48, 0.70),
            lamp: Light(1.0, 0.74, 0.40),
        },
        // Wet grass and hedges.
        3 => Mood {
            floor: 0x5c8850,
            wall: 0x4a7040,
            ambient: Light(0.42, 0.46, 0.66),
            lamp: Light(0.85, 0.80, 0.52),
        },
        // A green screen that nobody dares turn off.
        4 => Mood {
            floor: 0x5c6c64,
            wall: 0x587068,
            ambient: Light(0.24, 0.40, 0.30),
            lamp: Light(0.38, 1.05, 0.46),
        },
        // Nothing, well lit.
        5 => Mood {
            floor: 0x3c3854,
            wall: 0x54507a,
            ambient: Light(0.46, 0.42, 0.62),
            lamp: Light(0.80, 0.60, 1.05),
        },
        // Mortuary tile.
        _ => Mood {
            floor: 0x74a09a,
            wall: 0x5e8a8c,
            ambient: Light(0.32, 0.42, 0.50),
            lamp: Light(0.50, 1.0, 0.78),
        },
    }
}

fn floor_texel(zone: usize, base: u32, x: i32, y: i32) -> u32 {
    match zone {
        0 => {
            let plank = y.div_euclid(8);
            let along = (x + plank * 37).rem_euclid(48);
            let seam = y.rem_euclid(8) == 7 || along == 0;
            let tone = grain(plank * 7 + (x + plank * 37).div_euclid(48), 3, 0.28) * grain(x / 5, y, 0.12);
            shade(base, if seam { 0.52 } else { tone })
        }
        1 => {
            let row = y.div_euclid(8);
            let shifted = x + (row & 1) * 5;
            let (cx, cy) = (shifted.rem_euclid(10), y.rem_euclid(8));
            let corner = (cx <= 1 || cx == 9) && (cy <= 1 || cy == 7);
            if cx == 0 || cy == 0 || corner {
                shade(base, 0.48)
            } else {
                let top = if cy == 1 { 1.15 } else { 1.0 };
                shade(base, top * grain(shifted.div_euclid(10), row, 0.34))
            }
        }
        3 => {
            let blade = noise(x, y.div_euclid(3)) % 11 == 0;
            let patch = grain(x.div_euclid(9), y.div_euclid(7), 0.16) * grain(x, y, 0.10);
            shade(base, if blade { 1.3 } else { patch })
        }
        4 => {
            // Raised floor: big panels, a vent here and there.
            let (px, py) = (x.rem_euclid(24), y.rem_euclid(24));
            let vent = noise(x.div_euclid(24), y.div_euclid(24)) % 5 == 0;
            let slot = vent && (5..19).contains(&px) && (5..19).contains(&py) && py % 3 == 0;
            let edge = px == 0 || py == 0;
            shade(
                base,
                if slot {
                    0.3
                } else if edge {
                    0.55
                } else {
                    grain(x / 2, y, 0.08)
                },
            )
        }
        5 => {
            // Bare ground, with the odd bit that never got written.
            let bit = noise(x.div_euclid(3), y.div_euclid(3)) % 97 == 0;
            let line = x.rem_euclid(32) == 0 || y.rem_euclid(32) == 0;
            shade(
                base,
                if bit {
                    2.0
                } else if line {
                    1.35
                } else {
                    grain(x / 3, y / 3, 0.08)
                },
            )
        }
        _ => {
            let (tx, ty) = (x.div_euclid(16), y.div_euclid(16));
            if x.rem_euclid(16) == 0 || y.rem_euclid(16) == 0 {
                shade(base, 0.55)
            } else {
                let check = if (tx + ty) & 1 == 0 { 0.98 } else { 0.76 };
                shade(base, check * grain(tx, ty, 0.12) * grain(x / 2, y / 2, 0.06))
            }
        }
    }
}

fn wall_texel(zone: usize, base: u32, x: i32, y: i32) -> u32 {
    match zone {
        // Hedge.
        3 => {
            let leaf = noise(x.div_euclid(2), y.div_euclid(2)) % 7;
            shade(base, if leaf == 0 { 1.45 } else { grain(x.div_euclid(3), y.div_euclid(3), 0.7) })
        }
        _ => brick_texel(base, x, y),
    }
}

fn brick_texel(base: u32, x: i32, y: i32) -> u32 {
    let row = y.div_euclid(5);
    let shifted = x + (row & 1) * 5;
    if y.rem_euclid(5) == 4 || shifted.rem_euclid(10) == 9 {
        shade(base, 0.45)
    } else {
        let top = if y.rem_euclid(5) == 0 { 1.18 } else { 1.0 };
        shade(base, top * grain(shifted.div_euclid(10), row, 0.30))
    }
}

impl View {
    pub fn new(app: &App) -> anyhow::Result<Self> {
        let mut view = Self {
            canvas: Canvas::new(),
            sheet: Sheet::load()?,
            zone: usize::MAX,
            seen: BTreeMap::new(),
            hero: (0.0, 0.0),
            camera: 0.0,
            hot: Vec::new(),
            map_open: false,
        };
        view.tick(app);
        Ok(view)
    }

    /// One animation frame of gliding.
    pub fn tick(&mut self, app: &App) {
        let w = &app.world;
        let jump = self.zone != w.zone;
        self.zone = w.zone;
        let glide = |from: (f32, f32), to: (i16, i16)| {
            let to = (f32::from(to.0), f32::from(to.1));
            let (dx, dy) = (to.0 - from.0, to.1 - from.1);
            if jump || dx.abs() + dy.abs() > 3.0 {
                return to;
            }
            // A constant speed that finishes one tile exactly as the next step begins.
            let part = |d: f32| d.clamp(-1.0 / PACE as f32, 1.0 / PACE as f32) * d.abs().max(1.0);
            (from.0 + part(dx), from.1 + part(dy))
        };
        self.hero = glide(self.hero, w.pos);
        let here = w.entities.iter().filter(|e| e.zone == w.zone);
        self.seen = here
            .map(|e| {
                let start = (f32::from(e.pos.0), f32::from(e.pos.1));
                (e.addr, glide(self.seen.get(&e.addr).copied().unwrap_or(start), e.pos))
            })
            .collect();
        let want = (self.hero.0 * TILE as f32 + 8.0 - VIEW_W as f32 / 2.0)
            .clamp(0.0, (MAP_W as i32 * TILE - VIEW_W) as f32);
        self.camera = if jump { want } else { self.camera + (want - self.camera) * 0.25 };
    }

    /// What is under this pixel.
    pub fn at(&self, (px, py): (i32, i32)) -> Option<Click> {
        let inside = |&&((x, y, w, h), _): &&((i32, i32, i32, i32), Click)| {
            (x..x + w).contains(&px) && (y..y + h).contains(&py)
        };
        if let Some(&(_, what)) = self.hot.iter().rev().find(inside) {
            return Some(what);
        }
        let on_map = self.map_open && (0..VIEW_W).contains(&px) && (0..VIEW_H).contains(&py);
        let cam = self.camera.round() as i32;
        on_map.then_some(Click::Tile((((px + cam) / TILE) as i16, (py / TILE) as i16)))
    }

    /// A column of choices, each a line that can be clicked.
    fn list(&mut self, app: &App, x: i32, y: i32, width: i32, step: i32) {
        for (n, line) in app.choices().iter().enumerate() {
            let top = y + n as i32 * step;
            let lit = app.focus == Some(n);
            if lit {
                self.canvas.fill(x - 5, top - 3, width, step - 1, 0x6a4a78);
            }
            self.canvas.label(x, top, &format!("{}  {line}", n + 1), if lit { WARN } else { PLAIN });
            self.hot.push(((x - 5, top - 3, width, step), Click::Pick(n)));
        }
    }

    pub fn draw(&mut self, app: &App) {
        self.hot.clear();
        self.map_open = matches!(app.screen, Screen::Play) && app.world.mode == Mode::Explore;
        self.canvas.fill(0, 0, W, H, INK);
        match app.screen {
            Screen::Title => return self.title(app),
            Screen::Help => return self.help(),
            Screen::Quests => return self.quests(app),
            Screen::Memory { cursor } => return self.memory(app, cursor),
            _ => {}
        }
        if let Mode::Ended(ending, lines) = &app.world.mode {
            return self.epilogue(app, *ending, lines);
        }
        if let Mode::Combat(fight) = &app.world.mode {
            self.combat(app, fight);
            self.combat_panel(app, fight);
        } else {
            self.map(app);
            self.hero_panel(app);
        }
        self.log(app);
        self.popups(app);
    }

    // --- the map -----------------------------------------------------------

    fn sees(app: &App, from: (i32, i32), to: (i32, i32)) -> bool {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let steps = dx.abs().max(dy.abs());
        let w = &app.world;
        (1..steps).all(|i| {
            let along = |a: i32, d: i32| a + (d as f32 * i as f32 / steps as f32).round() as i32;
            w.content.terrain(w.zone, (along(from.0, dx) as i16, along(from.1, dy) as i16)) != '#'
        })
    }

    /// Light per tile: ambient, the hero's candle, and the lamps.
    fn lights(app: &App, m: &Mood) -> Vec<Light> {
        let w = &app.world;
        let t = app.frame as f32;
        let candle = 1.0 + 0.05 * (t * 0.31).sin() + 0.04 * (t * 0.73).sin();
        let mut sources =
            vec![((i32::from(w.pos.0), i32::from(w.pos.1)), 7.5, Light(1.0, 0.86, 0.62), candle)];
        for (n, &(x, y)) in w.content.zones[w.zone].lights.iter().enumerate() {
            let sway = 1.0 + 0.08 * (t * 0.23 + n as f32 * 1.9).sin();
            sources.push(((x.into(), y.into()), 6.5, m.lamp, 1.1 * sway));
        }
        let mut out = vec![m.ambient; MAP_W * MAP_H];
        for y in 0..MAP_H as i32 {
            for x in 0..MAP_W as i32 {
                for &(from, reach, color, power) in &sources {
                    let near = 1.0 - ((x - from.0) as f32).hypot((y - from.1) as f32) / reach;
                    if near > 0.0 && Self::sees(app, from, (x, y)) {
                        let cell = &mut out[y as usize * MAP_W + x as usize];
                        *cell = cell.plus(color, near * power);
                    }
                }
            }
        }
        out
    }

    fn map(&mut self, app: &App) {
        let w = &app.world;
        let m = mood(w.zone);
        let lights = Self::lights(app, &m);
        let cam = self.camera.round() as i32;
        self.canvas.clip(0, 0, VIEW_W, VIEW_H);
        for ty in 0..MAP_H as i32 {
            for tx in cam / TILE..=(cam + VIEW_W) / TILE {
                self.tile(app, &m, tx, ty, cam);
            }
        }
        self.apply_light(&lights, cam);

        let at = |x: f32, y: f32| ((x * TILE as f32).round() as i32 - cam, (y * TILE as f32).round() as i32);
        let glow = |x: f32, y: f32| {
            let l = lights[(y.round() as usize).min(MAP_H - 1) * MAP_W + (x.round() as usize).min(MAP_W - 1)];
            // Nobody fades out entirely: the player needs to know who is nearest.
            Light(l.0.clamp(0.72, 1.25), l.1.clamp(0.72, 1.25), l.2.clamp(0.72, 1.25))
        };
        let c = &mut self.canvas;
        let mut stand = |name: &str, (x, y): (f32, f32), lift: i32, shadow: bool| {
            let (px, py) = at(x, y);
            if shadow {
                c.shadow(px + 8, py + 14, 6, 2);
            }
            c.sprite(px, py - 2 - lift, self.sheet.get(name), 1, glow(x, y), false);
        };
        let zone = &w.content.zones[w.zone];
        let float = |p: (i16, i16)| (f32::from(p.0), f32::from(p.1));
        for &p in &zone.lights {
            stand("lamp", float(p), 0, true);
        }
        if w.zone == CEMETERY {
            for y in 0..MAP_H as i16 {
                for x in (cam / TILE) as i16..=((cam + VIEW_W) / TILE) as i16 {
                    if w.content.terrain(w.zone, (x, y)) == '=' {
                        stand("tomb", float((x, y)), 0, true);
                    }
                }
            }
        }
        for (&glyph, thing) in &zone.things {
            let Some(p) = w.content.find(w.zone, glyph) else { continue };
            match thing {
                Thing::Sign(_) => stand("sign", float(p), 0, true),
                Thing::Exit(..) | Thing::Gate(..) => stand("exit", float(p), 0, false),
                _ => {}
            }
        }
        for &(_, p, def) in w.floor.iter().filter(|f| f.0 == w.zone) {
            let bob = ((app.frame as f32 * 0.12).sin() * 1.6 + 1.6) as i32;
            let food = matches!(w.content.items[def], ItemDef::Food { .. });
            stand(if food { "biscuit" } else { "relic" }, float(p), if food { 0 } else { bob }, true);
        }
        // Lower on the map means nearer the viewer, so draw it later.
        let mut cast: Vec<(f32, &str, (f32, f32), bool)> = vec![(self.hero.1, "hero", self.hero, true)];
        for e in w.entities.iter().filter(|e| e.zone == w.zone) {
            let p = self.seen.get(&e.addr).copied().unwrap_or(float(e.pos));
            let name = if e.kind == Kind::Corpse { "corpse" } else { w.content.actors[e.def].id.as_str() };
            cast.push((p.1, name, p, e.kind != Kind::Corpse));
        }
        cast.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (n, (_, name, p, alive)) in cast.into_iter().enumerate() {
            let breathing = alive && (app.frame as usize / 16 + n * 3) % 4 == 0;
            let moving = (p.0 - p.0.round()).abs() + (p.1 - p.1.round()).abs() > 0.08;
            stand(name, p, if moving { 2 } else { i32::from(breathing) }, true);
        }

        // Who would be hit by a leak right now.
        if let Some(e) = w.nearest_target().and_then(|a| w.entity(a)) {
            let (px, py) = at(f32::from(e.pos.0), f32::from(e.pos.1));
            let y = py - 9 - i32::from(app.frame % 40 < 20);
            let x = px.clamp(4, VIEW_W - 20);
            for i in 0..4 {
                self.canvas.fill(x + 4 + i, y + i, 8 - 2 * i, 1, LEAK);
            }
        }
        for e in w.entities.iter().filter(|e| e.zone == w.zone && e.kind == Kind::Resident) {
            if let Some(mark) = w.quest_mark(e.def) {
                let p = self.seen.get(&e.addr).copied().unwrap_or(float(e.pos));
                let (px, py) = at(p.0, p.1);
                let bob = i32::from(app.frame % 40 < 20);
                big_label(&mut self.canvas, px + 10, py - 11 - bob, &mark.to_string(), WARN);
            }
        }
        self.beam(app, cam);
        self.canvas.label(6, 6, &zone.name, PLAIN);
        if let Some(Click::Tile(p)) = app.hover.filter(|_| self.map_open) {
            self.pointer(app, p, cam);
        }
        self.canvas.unclip();
        self.canvas.fill(0, VIEW_H - 1, VIEW_W, 1, INK);
    }

    /// Outlines the tile under the mouse and says what a click would do.
    fn pointer(&mut self, app: &App, p: Pos, cam: i32) {
        let w = &app.world;
        let thing = (w.content.zones[w.zone].things.iter())
            .find(|(g, _)| w.content.find(w.zone, **g) == Some(p))
            .map(|(_, t)| t);
        let item = w.floor.iter().find(|f| f.0 == w.zone && f.1 == p).map(|f| &w.content.items[f.2]);
        let what = if let Some(e) = w.entities.iter().find(|e| e.zone == w.zone && e.pos == p) {
            let name = &w.content.actors[e.def].name;
            match e.kind {
                Kind::Resident => format!("Talk to {name}"),
                Kind::Enemy => format!("Fight {name}"),
                Kind::Corpse => "A late relative".into(),
            }
        } else if p == w.pos {
            "Wait a turn".into()
        } else if let Some(Thing::Exit(zone, _) | Thing::Gate(zone, ..)) = thing {
            format!("To {}", w.content.zones[*zone].name)
        } else if let Some(Thing::Sign(_)) = thing {
            "Read".into()
        } else if let Some(item) = item {
            (if matches!(item, ItemDef::Food { .. }) { "Take the biscuit" } else { "Take the relic" }).into()
        } else if w.content.terrain(w.zone, p) == '~' {
            "Drink".into()
        } else if w.content.walkable(w.zone, p) {
            String::new()
        } else {
            return;
        };
        let (x, y) = (i32::from(p.0) * TILE - cam, i32::from(p.1) * TILE);
        for (dx, dy, dw, dh) in [(0, 0, 16, 1), (0, 15, 16, 1), (0, 0, 1, 16), (15, 0, 1, 16)] {
            self.canvas.fill(x + dx, y + dy, dw, dh, WARN);
        }
        let width = what.len() as i32 * 8;
        let left = (x + 8 - width / 2).clamp(4, VIEW_W - width - 4);
        self.canvas.label(left, if y < 200 { y + 20 } else { y - 12 }, &what, WARN);
    }

    fn tile(&mut self, app: &App, m: &Mood, tx: i32, ty: i32, cam: i32) {
        let w = &app.world;
        let kind = |dx: i32, dy: i32| w.content.terrain(w.zone, ((tx + dx) as i16, (ty + dy) as i16));
        let here = kind(0, 0);
        let face = here == '#' && kind(0, 1) != '#';
        let edge = here == '#' && (-1..=1).any(|dy| (-1..=1).any(|dx| kind(dx, dy) != '#'));
        let under_wall = here != '#' && kind(0, -1) == '#';
        for py in 0..TILE {
            for px in 0..TILE {
                let (x, y) = (tx * TILE + px, ty * TILE + py);
                let mut c = match here {
                    '#' if face && py < 4 => shade(m.wall, if py == 3 { 0.4 } else { 1.05 }),
                    '#' if face => wall_texel(w.zone, m.wall, x, y + 1),
                    '#' if edge => shade(m.wall, 0.50 * grain(x / 2, y / 2, 0.12)),
                    '#' => INK,
                    '~' => {
                        let t = app.frame as f32 * 0.09;
                        let wave = (x as f32 * 0.35 + (y as f32 * 0.8 + t).sin() * 2.0 + t).sin();
                        let rim = (kind(-1, 0) != '~' && px < 2) || (kind(1, 0) != '~' && px > 13);
                        match (rim || !(2..=13).contains(&py), wave > 0.86) {
                            (true, _) => shade(0x9a96a8, grain(x / 3, y / 3, 0.3)),
                            (_, true) => 0xb8ecff,
                            _ => mix(0x2458a8, 0x3c84d0, wave * 0.5 + 0.5),
                        }
                    }
                    // A doorway: frame at the sides, mat in the middle.
                    '+' if !(2..=13).contains(&px) => 0x6a3e28,
                    '+' => shade(0xb87840, if py % 5 == 4 { 0.6 } else { grain(x / 4, y / 5, 0.15) }),
                    '=' if w.zone != CEMETERY && (3..12).contains(&py) => {
                        shade(0x9a5a38, [1.25, 1.0, 1.0, 0.6, 0.95, 0.9, 0.55, 0.5, 0.45][(py - 3) as usize])
                    }
                    _ => floor_texel(w.zone, m.floor, x, y),
                };
                if under_wall && py < 5 {
                    c = shade(c, 0.55 + 0.09 * py as f32);
                }
                self.canvas.set(x - cam, y, c);
            }
        }
    }

    /// Smooth light, dithered into bands so that it still looks like pixel art.
    fn apply_light(&mut self, lights: &[Light], cam: i32) {
        const BAYER: [[f32; 4]; 4] =
            [[0.0, 8.0, 2.0, 10.0], [12.0, 4.0, 14.0, 6.0], [3.0, 11.0, 1.0, 9.0], [15.0, 7.0, 13.0, 5.0]];
        const BANDS: f32 = 9.0;
        let get = |x: i32, y: i32| {
            lights[y.clamp(0, MAP_H as i32 - 1) as usize * MAP_W + x.clamp(0, MAP_W as i32 - 1) as usize]
        };
        for y in 0..VIEW_H {
            let fy = (y as f32 - 7.5) / TILE as f32;
            let (y0, ky) = (fy.floor() as i32, fy - fy.floor());
            for x in 0..VIEW_W {
                let fx = ((x + cam) as f32 - 7.5) / TILE as f32;
                let (x0, kx) = (fx.floor() as i32, fx - fx.floor());
                let top = get(x0, y0).mix(get(x0 + 1, y0), kx);
                let low = get(x0, y0 + 1).mix(get(x0 + 1, y0 + 1), kx);
                let l = top.mix(low, ky);
                let nudge = BAYER[(y & 3) as usize][((x + cam) & 3) as usize] / 16.0;
                let band = |v: f32| ((v.min(1.5) * BANDS + nudge).floor() / BANDS).max(0.1);
                let i = (y * W + x) as usize;
                self.canvas.px[i] = lit(self.canvas.px[i], Light(band(l.0), band(l.1), band(l.2)));
            }
        }
    }

    /// The leak itself: loose bytes streaming between you and whoever has your stat now.
    fn beam(&mut self, app: &App, cam: i32) {
        let Some(to) = app.beam.filter(|_| app.flash > 0) else { return };
        let centre = |p: (i16, i16)| (f32::from(p.0) * 16.0 + 8.0 - cam as f32, f32::from(p.1) * 16.0 + 6.0);
        let (a, b) = (centre(app.world.pos), centre(to));
        let length = (b.0 - a.0).hypot(b.1 - a.1).max(1.0);
        for i in 0..length as i32 {
            let k = i as f32 / length;
            let wave = (k * 14.0 - app.frame as f32 * 0.5).sin() * 5.0 * (k * std::f32::consts::PI).sin();
            let (nx, ny) = (-(b.1 - a.1) / length, (b.0 - a.0) / length);
            for (side, color) in [(1.0, LEAK), (-1.0, 0x7ee0ec)] {
                let x = (a.0 + (b.0 - a.0) * k + nx * wave * side) as i32;
                let y = (a.1 + (b.1 - a.1) * k + ny * wave * side) as i32;
                self.canvas.blend(x, y - 1, color, 0.4);
                self.canvas.blend(x, y + 1, color, 0.4);
                self.canvas.set(x, y, color);
                if i % 14 == (app.frame as i32) % 14 {
                    let digit = b"0123456789ABCDEF"[(noise(i, app.frame as i32 / 3) % 16) as usize] as char;
                    self.canvas.label(x - 4, y - 4, &digit.to_string(), color);
                }
            }
        }
    }

    // --- the right-hand panel ----------------------------------------------

    fn hero_panel(&mut self, app: &App) {
        let w = &app.world;
        let c = &mut self.canvas;
        c.panel(VIEW_W, 0, W - VIEW_W, VIEW_H, FACE, EDGE);
        let x = VIEW_W + 8;
        c.sprite(x, 8, self.sheet.get("hero"), 2, Light::FULL, false);
        c.text(x + 40, 10, &format!("HEIR {} OF {MAX_HEIRS}", w.heir), PLAIN);
        let gold = w.estate.gold(w.hero).unwrap_or(0);
        c.text(x + 40, 20, &format!("v0.{}  {gold} gold", w.version), WARN);
        let (hp, max) = health(app, w.hero);
        c.bar(x + 40, 30, 144, (hp, max), &format!("{hp}/{max}"), hp_color(hp, max));

        c.text(x, 50, "STAT  AT    VAL OWNER", DIM);
        for (y, slot) in (62..).step_by(13).zip(Slot::ALL) {
            let cell = w.estate.heap.ptr(w.hero, slot).unwrap_or(Addr::NULL);
            let value = w.estate.heap.stat(w.hero, slot).map_or("SEGV".into(), |v| v.to_string());
            let owner = w.owner_name(cell);
            let changed = app.changed == Some(slot);
            if changed && app.flash > 0 && (app.calm || app.flash % 8 < 5) {
                c.fill(x - 3, y - 2, 190, 12, 0x6a2c5a);
            }
            let color = if owner == "you" { PLAIN } else { LEAK };
            c.text(x, y, &format!("{:<5} {:04X} {value:>4} {owner:.8}", slot_name(slot), cell.0), color);
        }
        if w.atk_bonus() != 0 {
            c.text(x, 140, &format!("Relics add +{} ATK", w.atk_bonus()), WARN);
        }
        if self.map_open {
            self.hot.push(((VIEW_W, 48, W - VIEW_W, 96), Click::Key(Key::Tab)));
            self.hot.push(((VIEW_W, 168, W - VIEW_W, 40), Click::Key(Key::Char('i'))));
        }
        let leaks = i32::from(app.leaks());
        c.text(x, 154, "LEAKS", if leaks > 0 { LEAK } else { DIM });
        c.bar(x + 48, 152, 136, (leaks, 6), &format!("{leaks}/6"), 0xb04890);

        let bag = w.bag();
        c.text(x, 172, &format!("BAG {}/8", bag.len()), DIM);
        c.text(x + 112, 172, "i: open", DIM);
        for n in 0..8 {
            let (bx, by) = (x + (n % 8) * 23, 184);
            c.fill(bx, by, 21, 21, INK);
            c.fill(bx + 1, by + 1, 19, 19, 0x382c44);
            if let Some((_, _, def)) = bag.get(n as usize) {
                let food = matches!(w.content.items[*def], ItemDef::Food { .. });
                let icon = self.sheet.get(if food { "biscuit" } else { "relic" });
                c.sprite(bx + 2, by + 2, icon, 1, relic_tint(*def), false);
            }
        }
        if let Some((_, _, def)) = bag.last() {
            c.text(x, 212, w.content.items[*def].name(), DIM);
        }
        if let Some(name) = w.nearest_target().and_then(|a| w.def(a)).map(|d| &d.name) {
            c.text(x, 225, &format!("Nearest: {name:.14}"), LEAK);
        }
    }

    // --- combat --------------------------------------------------------------

    fn combat(&mut self, app: &App, f: &Fight) {
        let w = &app.world;
        let m = mood(w.zone);
        let struck = app.foe_hurt.is_some() && app.impact > 8;
        let hurt = app.hero_hurt.is_some() && app.impact > 0 && app.impact <= 8;
        let quake = if hurt && !app.calm { (app.impact as i32 % 3 - 1) * 3 } else { 0 };
        const HORIZON: i32 = 122;
        self.canvas.clip(0, 0, VIEW_W, VIEW_H);
        for y in 0..VIEW_H {
            for x in 0..VIEW_W {
                let c = if y < HORIZON {
                    wall_texel(w.zone, m.wall, (x + quake) / 3, y / 3)
                } else {
                    // Fake perspective: the floor spreads out as it comes nearer.
                    let depth = 34.0 / (y - HORIZON + 14) as f32;
                    let fx = ((x + quake - VIEW_W / 2) as f32 * depth * 0.8) as i32 + 400;
                    floor_texel(w.zone, m.floor, fx, (depth * 60.0) as i32)
                };
                let d = ((x - 300) as f32 / 230.0).hypot((y - 120) as f32 / 130.0);
                let l = m.ambient.mix(m.lamp, 0.35).plus(m.lamp, (0.95 - d).max(0.0));
                self.canvas.set(x, y, lit(c, l));
            }
        }
        self.canvas.tint(0, HORIZON, VIEW_W, 3, 0, 0.45);

        let foe = f.acting();
        let def = w.def(foe);
        let id = def.map_or("", |d| d.id.as_str());
        let bob = i32::from(app.frame % 50 < 25) * 2;
        let whiten = struck && !app.calm && app.impact % 4 < 2;
        // The other copies wait behind.
        for n in 1..f.foes.len() as i32 {
            let back = Light(0.5, 0.42, 0.6);
            self.canvas.sprite(236 + n * 44, 40 + bob, self.sheet.get(id), 4, back, whiten);
        }
        self.canvas.shadow(298, 160, 46, 8);
        let shove = if struck { (app.impact as i32 % 4 - 1) * 4 } else { 0 };
        self.canvas.sprite(250 + shove, 62 + bob, self.sheet.get(id), 6, Light::FULL, whiten);
        self.canvas.shadow(92, 196, 34, 7);
        let lean = if struck { 14 } else { 0 };
        self.canvas.sprite(
            52 + lean + quake,
            116 - bob / 2,
            self.sheet.get("hero"),
            5,
            Light(0.95, 0.9, 0.95),
            hurt && !app.calm,
        );

        let c = &mut self.canvas;
        let (hp, max) = health(app, foe);
        let numbers = if f.peeked { format!("{hp}/{max}") } else { "??".into() };
        c.label(226, 10, def.map_or("", |d| &d.name), PLAIN);
        c.bar(226, 21, 200, (hp, max), &numbers, hp_color(hp, max));
        if let Some(slot) = f.notice.filter(|_| f.loan.is_none() || app.frame % 120 < 80) {
            c.label(226, 49, &format!("Borrows next: {}", slot_name(slot)), LEAK);
        } else if let Some((slot, _)) = f.loan {
            c.label(226, 49, &format!("Holding your {}", slot_name(slot)), LEAK);
        }
        if let Some(intent) = w.foe_intent(f) {
            c.label(226, 37, &format!("Next: {intent}"), WARN);
        }
        let (hp, max) = health(app, w.hero);
        c.label(12, 10, &format!("YOU, HEIR {}", w.heir), PLAIN);
        c.bar(12, 21, 160, (hp, max), &format!("{hp}/{max}"), hp_color(hp, max));
        c.label(12, 38, "CYCLES", 0x9cc4ff);
        for n in 0..6 {
            c.fill(66 + n * 14, 37, 12, 10, INK);
            c.fill(67 + n * 14, 38, 10, 8, if n < i32::from(f.cycles) { 0x5290e8 } else { 0x26304c });
        }
        if app.impact > 0 {
            let rise = i32::from(crate::app::IMPACT_FRAMES - app.impact);
            if let Some(n) = app.foe_hurt {
                big_label(c, 214, 86 - rise, &format!("-{n}"), WARN);
            }
            if let Some(n) = app.hero_hurt {
                big_label(c, 134, 128 - rise, &format!("-{n}"), BAD);
            }
        }
        let swap = w.swap_cost().to_string();
        let ready = matches!(app.screen, Screen::Play) && app.choosing.is_none();
        let mut x = 2;
        for (n, name) in VERBS.into_iter().enumerate() {
            let cost = ["", "", "", "", "1", "2", &swap][n];
            let word = name.len() as i32 * 8;
            let width = word + if cost.is_empty() { 20 } else { 30 };
            let lit = ready && app.focus == Some(n);
            let face = match (lit, cost.is_empty()) {
                (true, _) => 0x9a5a48,
                (_, true) => 0x4a3a58,
                _ => 0x2c4a90,
            };
            c.panel(x, 218, width, 18, face, if lit { WARN } else { EDGE });
            c.text(x + 5, 223, &(n + 1).to_string(), WARN);
            c.text(x + 15, 223, name, PLAIN);
            c.text(x + 17 + word, 223, cost, 0x9cc4ff);
            if ready {
                self.hot.push(((x, 214, width + 2, 26), Click::Pick(n)));
            }
            x += width + 2;
        }
        c.unclip();
    }

    fn combat_panel(&mut self, app: &App, f: &Fight) {
        let w = &app.world;
        let heap = &w.estate.heap;
        let c = &mut self.canvas;
        c.panel(VIEW_W, 0, W - VIEW_W, VIEW_H, FACE, EDGE);
        let x = VIEW_W + 8;
        c.text(x, 9, &format!("ROUND {}", f.round), PLAIN);
        c.text(x + 48, 24, "THEIRS", BAD);
        c.text(x + 120, 24, "YOURS", PLAIN);
        let choosing = app.choosing.is_some() && matches!(app.screen, Screen::Play);
        for (n, slot) in Slot::ALL.into_iter().enumerate() {
            let y = 38 + n as i32 * 25;
            let lit = choosing && app.focus == Some(n);
            let face = match (lit, app.changed == Some(slot)) {
                (true, _) => 0x9a5a48,
                (_, true) => 0x6a2c5a,
                _ => 0x2e2438,
            };
            c.fill(x - 3, y - 3, 190, 23, face);
            c.text(x, y, slot_name(slot), WARN);
            if choosing {
                c.text(x, y + 9, &(n + 1).to_string(), PLAIN);
                self.hot.push(((x - 3, y - 3, 190, 25), Click::Pick(n)));
            }
            for (who, dx) in [(f.acting(), 48), (w.hero, 120)] {
                if who != w.hero && !f.peeked {
                    c.text(x + dx, y, "????", DIM);
                    continue;
                }
                let cell = heap.ptr(who, slot).unwrap_or(Addr::NULL);
                let value = heap.stat(who, slot).map_or("SEGV".into(), |v| v.to_string());
                c.text(x + dx, y, &value, PLAIN);
                c.text(x + dx, y + 9, &format!("@{:04X}", cell.0), DIM);
                if heap.is_pinned(who, slot).unwrap_or(false) {
                    c.text(x + dx + 40, y, "PIN", 0x7ee0ec);
                }
            }
        }
        if w.atk_bonus() != 0 {
            c.text(x, 190, &format!("Relics add +{} ATK", w.atk_bonus()), WARN);
        }
        let advice = match app.choosing {
            Some(Verb::Pin) => ["Hold which of yours?", "Pick a row above.", "Esc to think again."],
            Some(Verb::Swap) => ["Trade which stat?", "Pick a row above.", "Esc to think again."],
            None => ["SWAP trades a row, for", "good. PIN stops that.", "HP is never for sale."],
        };
        for (y, line) in [202, 212, 224].into_iter().zip(advice) {
            c.text(x, y, line, DIM);
        }
    }

    // --- log, speech and boxes -----------------------------------------------

    fn log(&mut self, app: &App) {
        let c = &mut self.canvas;
        c.panel(0, VIEW_H, W, H - VIEW_H, FACE, EDGE);
        let (reminder, buttons) = app.buttons();
        c.text(8, H - 13, reminder, DIM);
        let mut x = 20 + reminder.len() as i32 * 8;
        for (name, key) in buttons {
            let (width, lit) = (name.len() as i32 * 8 + 6, app.hover == Some(Click::Key(key)));
            c.fill(x, H - 17, width, 14, if lit { 0x9a5a48 } else { 0x4a3a58 });
            c.text(x + 3, H - 13, name, PLAIN);
            self.hot.push(((x, H - 19, width, 19), Click::Key(key)));
            x += width + 3;
        }
        let speaking = matches!(app.world.mode, Mode::Explore | Mode::Menu(_));
        if let Some((who, words)) = app.speech.as_ref().filter(|_| speaking) {
            let def = &app.world.content.actors[*who];
            c.panel(8, VIEW_H + 8, 84, 84, 0x4a3a58, WARN);
            let talk = i32::from(app.frame % 12 < 6 && app.frame.wrapping_sub(app.spoke_at) < 40);
            c.sprite(18, VIEW_H + 18 - talk, self.sheet.get(&def.id), 4, Light::FULL, false);
            c.text(104, VIEW_H + 12, &def.name, WARN);
            for (y, line) in (VIEW_H + 28..).step_by(13).zip(wrap(words, 64)) {
                c.text(104, y, &line, PLAIN);
            }
            // Anything else that just happened still gets said.
            let rest = app.log.iter().skip(app.fresh).filter(|l| !l.contains(words.as_str()));
            for (y, line) in (VIEW_H + 68..).step_by(12).zip(rest.take(2)) {
                let color = if line.starts_with(" !") { LEAK } else { DIM };
                c.text(104, y, line.get(..66.min(line.len())).unwrap_or(line).trim(), color);
            }
            return;
        }
        let mut rows = Vec::new();
        for (n, entry) in app.log.iter().enumerate().skip(app.log.len().saturating_sub(12)) {
            let color = match (n >= app.fresh, entry.as_bytes().get(1)) {
                (false, _) => 0x6e677c,
                (_, Some(b'!')) => LEAK,
                (_, Some(b'-')) => DIM,
                _ => PLAIN,
            };
            rows.extend(wrap(entry.get(3..).unwrap_or(entry), COLS - 2).into_iter().map(|l| (l, color)));
        }
        let skip = rows.len().saturating_sub(7);
        for (y, (line, color)) in (VIEW_H + 8..).step_by(13).zip(&rows[skip..]) {
            c.text(8, y, line, *color);
        }
    }

    fn popups(&mut self, app: &App) {
        let letter = [
            "Dear Mx. Haep,",
            "",
            "Having run out of you, the estate of",
            "Mallory Heap passes to the state.",
            "",
            "We are sorry for your loss, which is total.",
            "",
        ];
        let (title, above): (&str, &[&str]) = match (&app.screen, &app.world.mode) {
            (Screen::Pause, _) => ("PAUSED. THE DEAD ARE PATIENT.", &[]),
            (Screen::Bag { dropping: true }, _) => ("BAG - DROP WHICH?", &[]),
            (Screen::Bag { .. }, _) => ("BAG - USE WHICH?", &[]),
            (_, Mode::Menu(menu)) => (&menu.title, &[]),
            (_, Mode::Escheat) => ("NOTICE OF ESCHEAT", &letter),
            _ => return,
        };
        let rows = (above.len() + app.choices().len()) as i32;
        let height = 38 + rows * 15;
        let (x, y) = (32, (VIEW_H - height) / 2);
        self.hot.clear();
        let c = &mut self.canvas;
        c.tint(0, 0, VIEW_W, VIEW_H, INK, 0.45);
        c.panel(x, y, 376, height, 0x2e2438, WARN);
        c.text(x + 12, y + 10, title, WARN);
        for (row, line) in (y + 30..).step_by(15).zip(above) {
            c.text(x + 12, row, line, PLAIN);
        }
        self.list(app, x + 12, y + 30 + above.len() as i32 * 15, 362, 15);
    }

    // --- whole screens ---------------------------------------------------------

    fn title(&mut self, app: &App) {
        let c = &mut self.canvas;
        for y in 0..H {
            let sky = mix(0x141026, 0x4a2c58, y as f32 / 270.0);
            c.fill(0, y, W, 1, sky);
        }
        for n in 0..90 {
            let (x, y) = ((noise(n, 1) % 640) as i32, (noise(n, 2) % 200) as i32);
            if (app.frame / 10 + noise(n, 3)) % 23 != 0 {
                c.set(x, y, if n % 5 == 0 { 0xfff4d0 } else { 0x8a7cb0 });
            }
        }
        // The moon, slightly corrupted.
        for dy in -34..=34i32 {
            for dx in -34..=34i32 {
                if dx * dx + dy * dy <= 34 * 34 {
                    let slip = if noise(dy / 5, app.frame as i32 / 40) % 9 == 0 { 9 } else { 0 };
                    let crater = noise(dx.div_euclid(9), dy.div_euclid(8)) % 5 == 0;
                    c.set(540 + dx + slip, 66 + dy, if crater { 0xd8c8a8 } else { 0xf4e8c8 });
                }
            }
        }
        for x in 0..W {
            let hill = 262 - ((x as f32 * 0.012).sin() * 16.0 + (x as f32 * 0.031).sin() * 6.0) as i32;
            c.fill(x, hill, 1, H - hill, 0x231a34);
            c.fill(x, 304, 1, H - 304, shade(0x3d5a4a, grain(x / 3, 1, 0.3)));
        }
        for (n, x) in [40, 118, 196, 420, 500, 580].into_iter().enumerate() {
            let k = if n % 2 == 0 { 3 } else { 2 };
            c.sprite(x, 308 - 16 * k, self.sheet.get("corpse"), k, Light(0.62, 0.58, 0.8), false);
        }
        let bob = i32::from(app.frame % 50 < 25) * 2;
        c.shadow(292, 306, 26, 5);
        c.sprite(260, 244 + bob / 2, self.sheet.get("hero"), 4, Light(0.95, 0.9, 1.0), false);
        c.sprite(338, 260 - bob, self.sheet.get("goose"), 3, Light::FULL, false);

        for (text, x, y, scale) in [("COMPILE ERROR", 60, 42, 4), ("INHERITANCE", 62, 82, 3)] {
            c.text_scaled(x + scale, y + scale, text, 0x120e18, scale);
            c.text_scaled(x, y, text, if scale == 4 { 0xee6a5c } else { 0xfad160 }, scale);
        }
        c.label(62, 118, "error[E0106]: missing lifetime specifier", 0xf0a090);
        let dead = app.predecessor.as_deref().unwrap_or("Your great-aunt");
        c.label(62, 140, &format!("{dead} has died. You are next."), PLAIN);
        self.list(app, 62, 166, 300, 15);
        let c = &mut self.canvas;
        c.label(8, H - 14, "WASD or arrows + E, or the mouse    - + volume   M mute   R less flashing", DIM);
        if !app.notice.is_empty() {
            c.label(8, H - 30, &app.notice, WARN);
        }
    }

    fn epilogue(&mut self, app: &App, ending: Ending, lines: &[String]) {
        let c = &mut self.canvas;
        let (title, sky, ground, cast) = match ending {
            Ending::Free => ("FREE", (0x2a3a6c, 0xf0b080), 0x4c7850, "hero goose"),
            Ending::Leak => (
                "mem::forget",
                (0x1c1030, 0x8a3a78),
                0x4a3a58,
                "baker orphan hero goose mallory cousin notary",
            ),
            Ending::Inherit => ("INHERITED", (0x1c1828, 0x6a4a3a), 0x5a3a28, "executor hero mallory"),
        };
        for y in 0..H {
            c.fill(0, y, W, 1, mix(sky.0, sky.1, y as f32 / 320.0));
        }
        for x in 0..W {
            c.fill(x, 318, 1, H - 318, shade(ground, grain(x / 3, 1, 0.3)));
        }
        let cast: Vec<&str> = cast.split(' ').collect();
        let left = W - 24 - cast.len() as i32 * 38;
        for (n, name) in (0..).zip(&cast) {
            let bob = i32::from((app.frame as i32 / 16 + n) % 4 == 0);
            c.shadow(left + n * 38 + 16, 321, 12, 3);
            c.sprite(left + n * 38, 290 - bob, self.sheet.get(name), 2, Light::FULL, false);
        }
        c.text_scaled(26, 18, title, INK, 3);
        c.text_scaled(24, 16, title, WARN, 3);
        let mut y = 52;
        for line in lines {
            for part in wrap(line, 72) {
                c.label(24, y, &part, PLAIN);
                y += 11;
            }
            y += if lines.len() > 8 { 3 } else { 12 };
        }
        self.list(app, 24, H - 16, 180, 14);
    }

    fn help(&mut self) {
        let c = &mut self.canvas;
        c.panel(0, 0, W, H, FACE, EDGE);
        c.text_scaled(24, 18, "HOW TO INHERIT", WARN, 2);
        let lines = [
            "You do not HAVE stats. You have pointers to cells that hold them.",
            "The panel shows each pointer, what it reads, and whose cell it is.",
            "",
            "Relics are useful, and cursed. Picking one up leaks a pointer, usually",
            "to whoever is standing NEAREST. A pink arrow marks them. Aim it.",
            "Dropping a relic makes it leak one last time.",
            "",
            "COMBAT  damage = ATK + d6 - DEF. Higher WIT goes first.",
            "  PEEK  read the enemy's stats. Free action.",
            "  PIN   hold one of your pointers in place until the fight ends.",
            "  SWAP  trade a stat with the enemy. You keep it. For ever.",
            "",
            "Walk into people to talk, into water to heal, into trouble to fight.",
            "!  has a quest for you    ?  is waiting for you. Talk to them again.",
            "The Notary, in Heapsborough, can put a pointer back.",
            "",
            "WASD/arrows move   E talk   Space wait   I bag   J quests   Tab memory",
            "MOUSE  click to walk, talk, fight or pick. Right click goes back.",
            "- + volume    M mute    R less flashing    Esc menu (leaving saves)",
        ];
        for (y, line) in (46..).step_by(15).zip(lines) {
            c.text(24, y, line, PLAIN);
        }
        c.text(24, H - 20, "any key or click  back to the paperwork", DIM);
        self.hot.push(((0, 0, W, H), Click::Key(Key::Esc)));
    }

    fn quests(&mut self, app: &App) {
        let w = &app.world;
        self.hot.push(((0, 0, W, H), Click::Key(Key::Esc)));
        let c = &mut self.canvas;
        c.panel(0, 0, W, H, FACE, EDGE);
        c.text_scaled(24, 14, "JOURNAL", WARN, 2);
        let mut known: Vec<_> = (w.content.quests.iter().enumerate())
            .map(|(n, q)| (w.quest_status(n), n, q))
            .filter(|k| k.0 != Status::Unknown)
            .collect();
        let total = w.content.quests.len();
        let done = known.iter().filter(|k| k.0 == Status::Done).count();
        c.text(400, 20, &format!("{done} of {total} settled"), DIM);
        // Whatever can be handed in comes first, and whatever is over comes last.
        known.sort_by_key(|k| match k.0 {
            Status::Ready => 0,
            Status::Active => 1,
            _ => 2,
        });
        if known.is_empty() {
            c.text(24, 50, "Nobody has asked you for anything yet.", PLAIN);
            c.text(24, 66, "Talk to people twice. A ! means they have something to ask.", DIM);
        }
        for (y, (status, n, quest)) in (44..).step_by(27).zip(known) {
            let color = match status {
                Status::Ready => WARN,
                Status::Active => PLAIN,
                _ => 0x6e677c,
            };
            let from = w.content.actor(&quest.giver).map_or("", |a| &w.content.actors[a].name);
            c.text(24, y, &format!("{}  ({from})", quest.title), color);
            let dim = if status == Status::Active || status == Status::Ready { DIM } else { 0x6e677c };
            c.text(24, y + 11, w.quest_hint(n), dim);
        }
        c.text(24, H - 14, "J, Esc or click  close", DIM);
    }

    fn memory(&mut self, app: &App, cursor: u16) {
        let w = &app.world;
        let heap = &w.estate.heap;
        let c = &mut self.canvas;
        let page = cursor & 0x0F00;
        c.panel(0, 0, W, H, 0x101c1c, 0x3d7a5a);
        const GREEN: u32 = 0x86cc9c;
        c.text(12, 10, &format!("MEMORY  page {:02X}  {}", page >> 8, region(page)), PLAIN);
        c.text(480, 10, "pink = yours", LEAK);
        if (0x0700..0x0A00).contains(&page) {
            c.text(68, 26, "HP    MAX   ATK   DEF   WIT   LUCK  GOLD  CANARY", DIM);
        }
        let yours: Vec<Addr> = Slot::ALL.iter().filter_map(|&s| heap.ptr(w.hero, s).ok()).collect();
        for row in 0..16u16 {
            let (base, y) = (page + row * 16, 40 + i32::from(row) * 15);
            c.text(12, y, &format!("{base:04X}"), DIM);
            for col in 0..8u16 {
                let at = Addr(base + col * 2);
                let word = heap.read(at).map_or("----".into(), |v| format!("{v:04X}"));
                let x = 68 + i32::from(col) * 48;
                self.hot.push(((x - 8, y - 4, 48, 15), Click::Cell(at.0)));
                let mine = yours.contains(&at);
                if mine {
                    c.fill(x - 4, y - 3, 40, 14, 0x6a2c5a);
                }
                if at.0 == cursor {
                    c.fill(x - 4, y - 3, 40, 14, WARN);
                }
                let color = match (at.0 == cursor, mine, word == "0000") {
                    (true, _, _) => INK,
                    (_, true, _) => 0xffffff,
                    (_, _, true) => 0x3a5a4c,
                    _ => GREEN,
                };
                c.text(x, y, &word, color);
            }
            let note = if page < 0x0100 {
                "unmapped".into()
            } else if page >= ROM_BASE {
                let bytes = &heap.bytes()[base as usize..base as usize + 16];
                bytes.iter().map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { '.' }).collect()
            } else if (BLOCKS.base..0x0A00).contains(&page) {
                w.owner_name(Addr(base))
            } else {
                String::new()
            };
            c.text(462, y, &note, DIM);
        }
        let value = match heap.read(Addr(cursor)) {
            Ok(v) => format!("{cursor:04X} = {v:04X}h = {}", v as i16),
            Err(fault) => fault.to_string(),
        };
        c.text(12, 292, &value, WARN);
        if let Some(quest) = cursor.checked_sub(FLAGS.base).and_then(|n| w.content.quests.get(n as usize / 2))
        {
            c.text(12, 308, &format!("Quest flag: {}", quest.title), PLAIN);
        }
        let mut readers = Vec::new();
        for actor in w.estate.living() {
            for slot in Slot::ALL {
                if heap.ptr(actor, slot) == Ok(Addr(cursor)) {
                    let name = w.def(actor).map_or("you", |d| &d.name);
                    readers.push(format!("{name} ({})", slot_name(slot)));
                }
            }
        }
        if !readers.is_empty() {
            c.text(12, 308, &format!("Read by: {}", readers.join(", ")), PLAIN);
        }
        c.text(12, H - 18, "WASD or click  move    E or click again  follow", DIM);
        for (x, name, key) in [
            (404, "PgUp", Key::PageUp),
            (446, "PgDn", Key::PageDown),
            (488, "E follow", Key::Enter),
            (562, "Tab close", Key::Tab),
        ] {
            let (width, lit) = (name.len() as i32 * 8 + 6, app.hover == Some(Click::Key(key)));
            c.fill(x - 3, H - 22, width, 14, if lit { 0x3d7a5a } else { 0x24443a });
            c.text(x, H - 18, name, PLAIN);
            self.hot.push(((x - 3, H - 24, width, 18), Click::Key(key)));
        }
    }
}

fn big_label(c: &mut Canvas, x: i32, y: i32, text: &str, color: u32) {
    for (dx, dy) in [(-2, 0), (2, 0), (0, -2), (0, 2), (2, 2)] {
        c.text_scaled(x + dx, y + dy, text, INK, 2);
    }
    c.text_scaled(x, y, text, color, 2);
}

fn health(app: &App, who: Addr) -> (i32, i32) {
    let e = &app.world.estate;
    (e.effective(who, Slot::Hp).into(), e.effective(who, Slot::MaxHp).into())
}

fn hp_color(value: i32, max: i32) -> u32 {
    mix(0xdc4a46, 0x5cb05c, value as f32 / max.max(1) as f32)
}

/// Each relic gets its own cast, so a full bag is not eight identical rings.
fn relic_tint(def: usize) -> Light {
    let hue = |n: u32| 0.65 + (noise(def as i32, n as i32) % 70) as f32 / 100.0;
    Light(hue(1), hue(2), hue(3))
}

fn region(at: u16) -> &'static str {
    match at {
        0x0000..0x0100 => "NULL PAGE",
        0x0100..0x0700 => "ACTOR RECORDS",
        0x0700..0x0A00 => "STAT BLOCKS",
        0x0A00..0x0E00 => "ITEMS",
        0x0E00..0x0F00 => "FLAGS",
        _ => "READ ONLY",
    }
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let last = lines.last_mut().expect("never empty");
        if last.is_empty() {
            last.push_str(word);
        } else if last.len() + 1 + word.len() <= width {
            last.push(' ');
            last.push_str(word);
        } else {
            lines.push(word.to_owned());
        }
    }
    lines
}
