//! Colour and light. Every glyph stays plain ASCII; all the mood is in the RGB.

use ce_core::content::{MAP_H, MAP_W, Thing};
use ce_core::world::Kind;
use ratatui::style::{Color, Modifier, Style};

use crate::app::App;
use crate::ui::Canvas;

#[derive(Clone, Copy)]
pub struct Rgb(pub f32, pub f32, pub f32);

impl Rgb {
    pub fn lit(self, by: Rgb) -> Color {
        let f = |c: f32, l: f32| (c * l).clamp(0.0, 255.0) as u8;
        Color::Rgb(f(self.0, by.0), f(self.1, by.1), f(self.2, by.2))
    }

    pub fn times(self, k: f32) -> Rgb {
        Rgb(self.0 * k, self.1 * k, self.2 * k)
    }

    fn plus(self, o: Rgb) -> Rgb {
        Rgb(self.0 + o.0, self.1 + o.1, self.2 + o.2)
    }

    pub fn mix(self, o: Rgb, t: f32) -> Rgb {
        self.times(1.0 - t).plus(o.times(t))
    }

    pub fn color(self) -> Color {
        self.lit(Rgb(1.0, 1.0, 1.0))
    }
}

struct Palette {
    floor: Rgb,
    wall: Rgb,
    ambient: Rgb,
    lamp: Rgb,
}

fn palette(zone: usize) -> Palette {
    match zone {
        // Oak, candle wax, old carpet.
        0 => Palette {
            floor: Rgb(86.0, 58.0, 48.0),
            wall: Rgb(176.0, 128.0, 96.0),
            ambient: Rgb(0.74, 0.70, 0.86),
            lamp: Rgb(1.0, 0.72, 0.38),
        },
        // Cobbles at dusk.
        1 => Palette {
            floor: Rgb(62.0, 74.0, 82.0),
            wall: Rgb(150.0, 140.0, 150.0),
            ambient: Rgb(0.80, 0.84, 1.0),
            lamp: Rgb(1.0, 0.80, 0.45),
        },
        // Mortuary tile.
        _ => Palette {
            floor: Rgb(48.0, 74.0, 74.0),
            wall: Rgb(112.0, 156.0, 150.0),
            ambient: Rgb(0.66, 0.78, 0.82),
            lamp: Rgb(0.55, 0.95, 0.80),
        },
    }
}

/// A stable per-tile number, so textures do not crawl.
fn noise(x: i32, y: i32) -> u32 {
    let n = (x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263)) as u32;
    (n ^ (n >> 13)).wrapping_mul(1_274_126_177) >> 16
}

/// Everyone has their own colour, so a face is recognisable across the room.
pub fn actor_color(id: &str) -> Rgb {
    match id {
        "executor" => Rgb(170.0, 180.0, 235.0),
        "mourner" => Rgb(190.0, 140.0, 225.0),
        "goose" => Rgb(250.0, 250.0, 240.0),
        "baker" => Rgb(250.0, 190.0, 110.0),
        "notary" => Rgb(120.0, 210.0, 170.0),
        "orphan" => Rgb(140.0, 215.0, 250.0),
        "postmistress" => Rgb(110.0, 160.0, 250.0),
        "cousin" => Rgb(210.0, 210.0, 120.0),
        "reverend" => Rgb(245.0, 235.0, 160.0),
        "zombie_process" => Rgb(140.0, 215.0, 100.0),
        "pallbearer" => Rgb(200.0, 150.0, 150.0),
        "stack_frame" => Rgb(240.0, 140.0, 70.0),
        "undertaker" => Rgb(225.0, 90.0, 190.0),
        _ => Rgb(240.0, 95.0, 80.0),
    }
}

/// Zone colour for the combat backdrop.
pub fn backdrop(zone: usize) -> Rgb {
    palette(zone).floor
}

fn sees(app: &App, from: (i32, i32), to: (i32, i32)) -> bool {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let steps = dx.abs().max(dy.abs());
    let w = &app.world;
    (1..steps).all(|i| {
        let along = |a: i32, d: i32| a + (d as f32 * i as f32 / steps as f32).round() as i32;
        w.content.terrain(w.zone, (along(from.0, dx) as i16, along(from.1, dy) as i16)) != '#'
    })
}

/// Light arriving at a tile: ambient, the hero's candle, and any lamps.
fn light(app: &App, p: &Palette, at: (i32, i32)) -> Rgb {
    let w = &app.world;
    let mut total = p.ambient;
    let mut add = |from: (i32, i32), reach: f32, color: Rgb, power: f32| {
        // Terminal cells are twice as tall as wide.
        let (dx, dy) = ((at.0 - from.0) as f32 * 0.5, (at.1 - from.1) as f32);
        let near = 1.0 - dx.hypot(dy) / reach;
        if near > 0.0 && sees(app, from, at) {
            total = total.plus(color.times(near * near * power));
        }
    };
    let t = app.frame as f32;
    let flicker = 1.0 + 0.05 * (t * 0.31).sin() + 0.04 * (t * 0.73).sin();
    add((w.pos.0.into(), w.pos.1.into()), 8.5, Rgb(1.0, 0.86, 0.66), 1.25 * flicker);
    for (n, &(x, y)) in w.content.zones[w.zone].lights.iter().enumerate() {
        let sway = 1.0 + 0.09 * (t * 0.23 + n as f32 * 1.9).sin();
        add((x.into(), y.into()), 6.0, p.lamp, 1.1 * sway);
    }
    total
}

pub fn map(c: &mut Canvas, app: &App) {
    let w = &app.world;
    let p = palette(w.zone);
    let zone = &w.content.zones[w.zone];
    let glow = |at: (i16, i16)| light(app, &p, (at.0.into(), at.1.into()));
    for y in 0..MAP_H as i16 {
        for x in 0..MAP_W as i16 {
            tile(c, app, &p, x, y, glow((x, y)));
        }
    }
    let mut plot = |(x, y): (i16, i16), glyph: char, color: Rgb, floor: Rgb| {
        let by = glow((x, y));
        // People never fade out entirely; the player needs to know who is nearest.
        let seen = Rgb(by.0.max(0.8), by.1.max(0.8), by.2.max(0.8));
        let style =
            Style::new().fg(color.lit(seen)).bg(floor.times(0.62).lit(by)).add_modifier(Modifier::BOLD);
        c.cell(1 + x as u16, 2 + y as u16, glyph, style);
    };
    let gold = Rgb(255.0, 205.0, 80.0);
    for &at in &zone.lights {
        plot(at, 'i', p.lamp.times(255.0), p.floor);
    }
    for (&glyph, thing) in &zone.things {
        let Some(at) = w.content.find(w.zone, glyph) else { continue };
        match thing {
            Thing::Sign(_) => plot(at, '?', Rgb(230.0, 220.0, 190.0), p.floor),
            Thing::Exit(..) => {
                let arrow = if glyph == '<' { '<' } else { '>' };
                plot(at, arrow, Rgb(150.0, 255.0, 170.0), Rgb(40.0, 120.0, 70.0));
            }
            _ => {}
        }
    }
    for &(_, at, _) in w.floor.iter().filter(|f| f.0 == w.zone) {
        // Cursed things shimmer.
        let t = ((app.frame as f32 * 0.12).sin() + 1.0) / 2.0;
        plot(at, '*', gold.mix(Rgb(230.0, 90.0, 230.0), t), Rgb(120.0, 60.0, 120.0));
    }
    for e in w.entities.iter().filter(|e| e.zone == w.zone) {
        let def = &w.content.actors[e.def];
        match e.kind {
            Kind::Corpse => plot(e.pos, '%', Rgb(150.0, 140.0, 140.0), Rgb(110.0, 30.0, 30.0)),
            Kind::Enemy => plot(e.pos, def.glyph, actor_color(&def.id), Rgb(170.0, 30.0, 30.0)),
            Kind::Resident => plot(e.pos, def.glyph, actor_color(&def.id), p.floor.times(1.3)),
        }
    }
    plot(w.pos, '@', Rgb(255.0, 255.0, 255.0), Rgb(190.0, 150.0, 70.0));
    beam(c, app);
}

fn tile(c: &mut Canvas, app: &App, p: &Palette, x: i16, y: i16, by: Rgb) {
    let w = &app.world;
    let at = |dx: i16, dy: i16| w.content.terrain(w.zone, (x + dx, y + dy));
    let grain = noise(x.into(), y.into());
    let vary = 0.88 + (grain % 100) as f32 * 0.0024;
    let (glyph, fg, bg) = match at(0, 0) {
        '#' => {
            let open = |dx, dy| at(dx, dy) != '#';
            if open(0, 1) {
                // A wall face: bricks, offset on alternate columns.
                let brick = if (x + y) % 4 == 0 { '|' } else { '_' };
                (brick, p.wall.times(0.85 * vary), p.wall.times(0.50 * vary))
            } else if (-1..=1).any(|dy| (-1..=1).any(|dx| open(dx, dy))) {
                ('#', p.wall.times(0.50), p.wall.times(0.28 * vary))
            } else {
                (' ', Rgb(0.0, 0.0, 0.0), Rgb(14.0, 13.0, 20.0))
            }
        }
        '~' => {
            let wave =
                ((app.frame as f32 * 0.10 + f32::from(x) * 0.9 + f32::from(y) * 1.7).sin() + 1.0) / 2.0;
            let glyph = if wave > 0.62 {
                '~'
            } else if wave > 0.25 {
                '-'
            } else {
                ' '
            };
            (glyph, Rgb(150.0, 215.0, 255.0), Rgb(28.0, 78.0, 140.0).mix(Rgb(50.0, 120.0, 185.0), wave))
        }
        '+' => ('+', Rgb(235.0, 180.0, 110.0), Rgb(112.0, 70.0, 38.0)),
        '=' => ('=', Rgb(190.0, 130.0, 80.0), Rgb(82.0, 50.0, 34.0)),
        _ => {
            let glyph = match grain % 23 {
                0 => ',',
                1 => '`',
                2..=8 => '.',
                _ => ' ',
            };
            (glyph, p.floor.times(1.5), p.floor.times(0.62 * vary))
        }
    };
    c.cell(1 + x as u16, 2 + y as u16, glyph, Style::new().fg(fg.lit(by)).bg(bg.lit(by)));
}

/// The leak itself: a line of loose bytes running between you and whoever got your stat.
fn beam(c: &mut Canvas, app: &App) {
    let Some(to) = app.beam.filter(|_| app.flash > 0) else { return };
    let from = app.world.pos;
    let (dx, dy) = (f32::from(to.0 - from.0), f32::from(to.1 - from.1));
    let steps = dx.abs().max(dy.abs()) as i32;
    for i in 1..steps {
        let k = i as f32 / steps as f32;
        let (x, y) = (from.0 + (dx * k).round() as i16, from.1 + (dy * k).round() as i16);
        let digit = b"0123456789ABCDEF"[(noise(i, app.frame as i32 / 2) % 16) as usize] as char;
        let color = Rgb(255.0, 90.0, 220.0).mix(Rgb(90.0, 240.0, 255.0), k);
        let style = Style::new().fg(color.color()).bg(color.times(0.22).color()).add_modifier(Modifier::BOLD);
        c.cell(1 + x as u16, 2 + y as u16, digit, style);
    }
}

/// Falling hex for the title screen.
pub fn hex_rain(c: &mut Canvas, frame: u32) {
    for x in 0..80i32 {
        let speed = 0.10 + (noise(x, 1) % 100) as f32 * 0.0022;
        let head = (frame as f32 * speed + (noise(x, 2) % 40) as f32) % 40.0;
        for y in 0..24i32 {
            let behind = head - y as f32;
            if !(0.0..12.0).contains(&behind) || noise(x, 3) % 3 == 0 {
                continue;
            }
            let digit = b"0123456789ABCDEF"[(noise(x * 31 + y, frame as i32 / 9) % 16) as usize] as char;
            let color = Rgb(70.0, 125.0, 110.0).times((1.0 - behind / 12.0) * 0.8);
            c.cell(x as u16, y as u16, digit, Style::new().fg(color.color()));
        }
    }
}
