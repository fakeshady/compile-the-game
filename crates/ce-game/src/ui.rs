//! Draws `App` into exactly 80x24 characters of printable ASCII.

use ce_core::combat::Fight;
use ce_core::content::{ItemDef, MAP_W};
use ce_core::heap::{Addr, BLOCKS, ROM_BASE, Slot};
use ce_core::world::{MAX_HEIRS, Menu, Mode, slot_name};
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use crate::app::{App, Screen};
use crate::assets;
use crate::gfx::{self, Rgb};

pub const W: u16 = 80;
pub const H: u16 = 24;
const PANEL_X: u16 = 48;
const LOG_ROWS: usize = 5;

const INK: Color = Color::Rgb(14, 13, 20);
const PLAIN: Style = Style::new().fg(Color::Rgb(214, 208, 196));
const DIM: Style = Style::new().fg(Color::Rgb(124, 120, 138));
const BRIGHT: Style = Style::new().fg(Color::Rgb(255, 250, 235)).add_modifier(Modifier::BOLD);
const WARN: Style = Style::new().fg(Color::Rgb(250, 195, 80));
const FOE: Style = Style::new().fg(Color::Rgb(240, 95, 80));
const RULE: Style = Style::new().fg(Color::Rgb(112, 92, 78));
const BOX: Style = Style::new().bg(Color::Rgb(34, 28, 40));

pub struct Canvas<'a> {
    buf: &'a mut Buffer,
    origin: (u16, u16),
}

impl Canvas<'_> {
    pub fn put(&mut self, x: u16, y: u16, text: &str, style: Style) {
        if x < W && y < H {
            let room = (W - x) as usize;
            self.buf.set_stringn(self.origin.0 + x, self.origin.1 + y, text, room, style);
        }
    }

    pub fn cell(&mut self, x: u16, y: u16, glyph: char, style: Style) {
        self.put(x, y, glyph.encode_utf8(&mut [0; 4]), style);
    }

    /// A coloured bar with its numbers written on top.
    fn bar(&mut self, (x, y, width): (u16, u16, u16), value: i32, max: i32, label: &str, color: Rgb) {
        let filled = (value.max(0) * i32::from(width) + max.max(1) - 1) / max.max(1);
        for i in 0..width {
            let written = label.as_bytes().get(i as usize).map(|b| *b as char);
            let on = i32::from(i) < filled;
            let (glyph, fg) = match written {
                Some(c) => (c, Rgb(255.0, 255.0, 255.0)),
                None => (if on { '=' } else { '-' }, color.times(if on { 1.0 } else { 0.35 })),
            };
            let bg = color.times(if on { 0.55 } else { 0.16 });
            self.cell(x + i, y, glyph, Style::new().fg(fg.color()).bg(bg.color()));
        }
    }
}

/// Green when healthy, red when not.
fn health(value: i32, max: i32) -> Rgb {
    let t = (value as f32 / max.max(1) as f32).clamp(0.0, 1.0);
    Rgb(225.0, 70.0, 60.0).mix(Rgb(90.0, 200.0, 110.0), t)
}

pub fn draw(frame: &mut Frame, app: &App) {
    let area = frame.area();
    if area.width < W || area.height < H {
        let text = "Terminal too small: need 80x24. The estate is one page; this is less.";
        frame.buffer_mut().set_stringn(area.x, area.y, text, area.width as usize, PLAIN);
        return;
    }
    let origin = (area.x + (area.width - W) / 2, area.y + (area.height - H) / 2);
    frame.buffer_mut().set_style(area, Style::new().bg(INK).fg(Color::Rgb(214, 208, 196)));
    let c = &mut Canvas { buf: frame.buffer_mut(), origin };
    match app.screen {
        Screen::Title => title(c, app),
        Screen::Help => help(c),
        Screen::Memory { cursor } => memory(c, app, cursor),
        _ => play(c, app),
    }
}

fn title(c: &mut Canvas, app: &App) {
    gfx::hex_rain(c, app.frame);
    for (row, line) in (4..).zip(assets::LOGO.lines()) {
        for (x, glyph) in (11u16..).zip(line.chars()) {
            // A slow sheen passes across the lettering.
            let phase = f32::from(x) * 0.09 + f32::from(row) * 0.3 - app.frame as f32 * 0.05;
            let color = Rgb(235.0, 110.0, 80.0).mix(Rgb(255.0, 225.0, 140.0), (phase.sin() + 1.0) / 2.0);
            c.cell(x, row, glyph, Style::new().fg(color.color()).bg(INK).add_modifier(Modifier::BOLD));
        }
    }
    let mut line = |x, y, text: &str, style: Style| c.put(x, y, &format!(" {text} "), style.bg(INK));
    line(19, 13, "error[E0106]: missing lifetime specifier", FOE);
    line(14, 15, "Your great-aunt has died. You are next in the list.", PLAIN);
    if app.can_continue {
        line(14, 18, "c  continue with the inheritance", BRIGHT);
        line(14, 19, "n  new game (replaces the saved one)", PLAIN);
        line(14, 20, "q  decline it", DIM);
    } else {
        line(14, 18, "any key  accept the inheritance", BRIGHT);
        line(14, 19, "q        decline it", DIM);
    }
    if !app.notice.is_empty() {
        line(2, 22, &app.notice, WARN);
    }
}

fn help(c: &mut Canvas) {
    let lines = [
        "HOW TO INHERIT",
        "",
        "You do not HAVE stats. You have pointers to cells that hold them.",
        "The panel shows each pointer, what it reads, and whose cell it is.",
        "",
        "Water (~) heals: walk into it. Leaving saves the game.",
        "",
        "Relics (*) are useful, and cursed. Picking one up leaks a pointer,",
        "usually to whoever is standing NEAREST. That part is up to you.",
        "Dropping a relic makes it leak one last time.",
        "",
        "COMBAT  damage = ATK + d6 - DEF. Higher WIT goes first.",
        "  PEEK  read the enemy's stats. Free action.",
        "  PIN   hold one of your pointers in place until the fight ends.",
        "  SWAP  trade a stat with the enemy. You keep it. For ever.",
        "",
        "Enemies stand on red. Walk into people to talk to them.",
        "The Notary, in Heapsborough, can put a pointer back.",
    ];
    for (n, line) in (3..).zip(lines) {
        c.put(6, n, line, if n == 3 { BRIGHT } else { PLAIN });
    }
    c.put(6, 21, "any key  back to the paperwork", DIM);
}

fn frame_panes(c: &mut Canvas, right: &str) {
    let rule = format!("+{}+", "-".repeat(MAP_W));
    c.put(0, 1, &format!("{rule}{:-<31}+", format!("-- {right} ")), RULE);
    c.put(0, 17, &format!("{rule}{}+", "-".repeat(31)), RULE);
    for y in 2..17 {
        for x in [0, 47, 79] {
            c.put(x, y, "|", RULE);
        }
    }
}

fn play(c: &mut Canvas, app: &App) {
    let w = &app.world;
    let zone = &w.content.zones[w.zone];
    if let Mode::Combat(fight) = &w.mode {
        c.put(0, 0, &format!(" COMBAT  round {}", fight.round), BRIGHT);
        c.put(58, 0, "Cycles", BRIGHT);
        let label = format!(" {}/6", fight.cycles);
        c.bar((65, 0, 12), fight.cycles.into(), 6, &label, Rgb(110.0, 170.0, 250.0));
        let name = w.def(fight.acting()).map_or("", |d| &d.name);
        let head = if fight.peeked { format!("PEEK: {name}") } else { name.to_owned() };
        frame_panes(c, &head);
        combat(c, app, fight);
    } else {
        c.put(1, 0, "COMPILE ERROR: INHERITANCE", BRIGHT);
        c.put(33, 0, &format!("Zone {}: {}", w.zone + 1, zone.name), PLAIN);
        c.put(66, 0, &format!("Heir {} of {MAX_HEIRS}", w.heir), PLAIN);
        frame_panes(c, &format!("THE HEIR @ {:04X}", w.hero.0));
        gfx::map(c, app);
        hero_panel(c, app);
        if matches!(w.mode, Mode::Explore) && matches!(app.screen, Screen::Play) {
            speech(c, app);
        }
    }
    match (&app.screen, &w.mode) {
        (Screen::Bag { dropping }, _) => bag(c, app, *dropping),
        (Screen::Quit, _) => {
            popup(c, "LEAVE THE ESTATE?", &["The game will be saved.", "", "y  leave", "other key  stay"])
        }
        (_, Mode::Menu(m)) => menu(c, m),
        (_, Mode::Escheat) => popup(
            c,
            "NOTICE OF ESCHEAT",
            &[
                "Dear Mx. Haep,",
                "",
                "Having run out of you, the estate of",
                "Mallory Heap passes to the state.",
                "",
                "We are sorry for your loss, which is total.",
            ],
        ),
        _ => {}
    }
    log(c, app);
    c.put(0, 23, &app.prompt(), DIM);
}

fn hero_panel(c: &mut Canvas, app: &App) {
    let (x, w) = (PANEL_X + 1, &app.world);
    c.put(x, 3, "slot   ptr      val  owner", DIM);
    for (row, slot) in (4..).zip(Slot::ALL) {
        let cell = w.estate.heap.ptr(w.hero, slot).unwrap_or(Addr::NULL);
        let value = w.estate.heap.stat(w.hero, slot).map_or("SEGV".into(), |v| v.to_string());
        let changed = app.changed == Some(slot);
        let mark = if changed { "!" } else { "" };
        let owner = w.owner_name(cell);
        let mut line = format!("{:<6} {:04X} -> {value:>4}  {owner:.8}", slot_name(slot), cell.0);
        if slot == Slot::Atk && w.atk_bonus() != 0 {
            line =
                format!("{:<6} {:04X} -> {value:>4}+{} {owner:.6}", slot_name(slot), cell.0, w.atk_bonus());
        }
        let style = match (changed && app.flash > 0, owner == "you") {
            (true, _) => WARN.add_modifier(Modifier::REVERSED),
            (_, true) => PLAIN,
            _ => WARN,
        };
        c.put(x, row, &line, style);
        c.put(PANEL_X + 30, row, mark, WARN);
    }
    let leaks = app.leaks();
    c.put(x, 11, "leaks", PLAIN);
    c.bar((x + 7, 11, 18), leaks.into(), 6, &format!(" {leaks}/6"), Rgb(230.0, 100.0, 210.0));
    let hp = i32::from(w.estate.effective(w.hero, Slot::Hp));
    let max = i32::from(w.estate.effective(w.hero, Slot::MaxHp));
    c.put(x, 2, "health", PLAIN);
    c.bar((x + 7, 2, 18), hp, max, &format!(" {hp}/{max}"), health(hp, max));
    let gold = w.estate.gold(w.hero).unwrap_or(0);
    c.put(x, 12, &format!("gold   {gold:<8} v0.{}", w.version), PLAIN);
    let bag = w.bag();
    c.put(x, 14, &format!("bag    {}/8   (i to open)", bag.len()), DIM);
    // Two rows are free; show the newest items.
    for (row, (_, item, def)) in (15..17).zip(bag.iter().rev()) {
        c.put(x, row, &format!("{:04X} {}", item.0, w.content.items[*def].name()), PLAIN);
    }
}

fn combat(c: &mut Canvas, app: &App, f: &Fight) {
    let w = &app.world;
    let heap = &w.estate.heap;
    let foe = f.acting();
    let id = w.def(foe).map_or("", |d| &d.id);
    // Backdrop: the room, darkening upwards, with a floor to stand on.
    let base = gfx::backdrop(w.zone);
    for y in 2..10u16 {
        let shade = if y == 9 { 0.75 } else { 0.14 + f32::from(y) * 0.035 };
        for x in 1..=MAP_W as u16 {
            let glyph = if y == 9 && (x * 7) % 5 == 0 { '_' } else { ' ' };
            c.cell(x, y, glyph, Style::new().fg(base.times(1.3).color()).bg(base.times(shade).color()));
        }
    }
    let struck = app.foe_hurt.is_some() && app.impact > 7;
    let shake = u16::from(struck && app.impact % 4 < 2);
    let bob = u16::from(app.frame % 60 < 30);
    let skin = if struck { Rgb(255.0, 255.0, 255.0) } else { gfx::actor_color(id) };
    for (row, line) in (2 + bob..).zip(assets::portrait(id).lines()) {
        let lead = line.len() - line.trim_start().len();
        let style = Style::new().fg(skin.color()).add_modifier(Modifier::BOLD);
        c.put(3 + shake + lead as u16, row, line.trim(), style);
    }
    let shown = f.peeked;
    let foe_hp = i32::from(w.estate.effective(foe, Slot::Hp));
    let foe_max = i32::from(w.estate.effective(foe, Slot::MaxHp));
    let numbers = if shown { format!("{foe_hp}/{foe_max}") } else { "??".into() };
    c.put(20, 4, "HP", BRIGHT);
    c.bar((23, 4, 20), foe_hp, foe_max, &format!(" {numbers}"), health(foe_hp, foe_max));
    if let Some(intent) = w.foe_intent(f) {
        c.put(20, 6, &format!("intent: {intent}"), WARN);
    }
    if f.foes.len() > 1 {
        c.put(20, 7, &format!("copies: {}", f.foes.len()), WARN);
    }
    let hp = i32::from(w.estate.effective(w.hero, Slot::Hp));
    let max = i32::from(w.estate.effective(w.hero, Slot::MaxHp));
    c.put(3, 10, "you", BRIGHT);
    let hurt = app.hero_hurt.is_some() && app.impact > 7;
    let color = if hurt { Rgb(255.0, 255.0, 255.0) } else { health(hp, max) };
    c.bar((8, 10, 30), hp, max, &format!(" {hp}/{max}"), color);
    if app.impact > 0 {
        // Damage numbers float up and vanish.
        let rise = u16::from(app.impact < 9) + u16::from(app.impact < 4);
        if let Some(n) = app.foe_hurt {
            c.put(17, 5 - rise, &format!("-{n}"), WARN.add_modifier(Modifier::BOLD));
        }
        if let Some(n) = app.hero_hurt {
            c.put(40, 10, &format!("-{n}"), FOE.add_modifier(Modifier::BOLD));
        }
    }
    c.put(3, 12, "[a] ATTACK        [d] DEFEND", PLAIN);
    c.put(3, 13, "[1] PEEK   1cyc   [2] PIN    2cyc", PLAIN);
    c.put(3, 14, &format!("[3] SWAP   {}cyc   [i] ITEM", w.swap_cost()), PLAIN);
    c.put(3, 15, "[f] FLEE", PLAIN);

    let x = PANEL_X + 1;
    c.put(x, 3, "slot   theirs      yours", DIM);
    for (row, slot) in (4..).zip(Slot::ALL) {
        let cell = |a| {
            let p = heap.ptr(a, slot).unwrap_or(Addr::NULL);
            let v = heap.stat(a, slot).map_or("SEGV".into(), |v| v.to_string());
            let pin = if heap.is_pinned(a, slot).unwrap_or(false) { "^" } else { " " };
            format!("{:04X}={v:>4}{pin}", p.0)
        };
        let theirs = if shown { cell(foe) } else { "????".into() };
        let style = if app.changed == Some(slot) { WARN } else { PLAIN };
        c.put(x, row, &format!("{:<6} {theirs:<11} {}", slot_name(slot), cell(w.hero)), style);
    }
    let bonus = w.atk_bonus();
    if bonus != 0 {
        c.put(x, 11, &format!("relics add +{bonus} to your ATK"), WARN);
    }
    for (row, line) in (12..).zip([
        "SWAP trades one row, for good.",
        "^ is pinned: cannot be traded.",
        "HP is never for sale.",
    ]) {
        c.put(x, row, line, DIM);
    }
}

/// A box over the left pane. Lines may be up to 42 characters.
fn popup(c: &mut Canvas, title: &str, lines: &[&str]) {
    let rule = format!("+{}+", "-".repeat(44));
    let edge = WARN.patch(BOX);
    c.put(1, 3, &rule, edge);
    c.put(1, 4, &format!("| {title:<42.42} |"), edge);
    c.put(1, 5, &rule, edge);
    for (row, line) in (6..).zip(lines) {
        c.put(1, row, &format!("| {line:<42.42} |"), PLAIN.patch(BOX));
        c.put(1, row, "|", edge);
        c.put(46, row, "|", edge);
    }
    c.put(1, 6 + lines.len() as u16, &rule, edge);
}

/// Whoever spoke last, face and all, on the half of the map you are not standing in.
fn speech(c: &mut Canvas, app: &App) {
    let Some((who, words)) = &app.speech else { return };
    let def = &app.world.content.actors[*who];
    let color = Style::new().fg(gfx::actor_color(&def.id).color()).patch(BOX);
    let top = if app.world.pos.1 >= 8 { 2 } else { 10 };
    let rule = format!("+{}+", "-".repeat(MAP_W - 2));
    c.put(1, top, &rule, color);
    for y in top + 1..top + 7 {
        c.put(1, y, &format!("|{}|", " ".repeat(MAP_W - 2)), color);
    }
    c.put(1, top + 7, &rule, color);
    c.put(4, top, &format!(" {} ", def.name), color.add_modifier(Modifier::BOLD));
    for (y, line) in (top + 1..top + 7).zip(assets::portrait(&def.id).lines()) {
        c.put(2, y, line, color.add_modifier(Modifier::BOLD));
    }
    for (y, line) in (top + 2..top + 7).zip(wrap(words, 27)) {
        c.put(18, y, line.trim(), BRIGHT.patch(BOX));
    }
}

fn menu(c: &mut Canvas, m: &Menu) {
    let lines: Vec<String> = m.options.iter().enumerate().map(|(n, o)| format!("{}  {o}", n + 1)).collect();
    popup(c, &m.title, &lines.iter().map(String::as_str).collect::<Vec<_>>());
}

fn bag(c: &mut Canvas, app: &App, dropping: bool) {
    let w = &app.world;
    let mut lines: Vec<String> = Vec::new();
    for (pocket, item, def) in w.bag() {
        let def = &w.content.items[def];
        let note = match def {
            ItemDef::Food { heal, .. } => format!("+{heal} HP x{}", w.charges(item)),
            ItemDef::Relic { .. } => "relic".into(),
        };
        lines.push(format!("{}  {:04X} {:<22} {note}", pocket + 1, item.0, def.name()));
    }
    if lines.is_empty() {
        lines.push("Eight pointers to nothing.".into());
    }
    lines.push(String::new());
    lines.push(if dropping { "x  use instead" } else { "x  drop instead" }.into());
    let title = if dropping { "BAG - drop which?" } else { "BAG - use which?" };
    popup(c, title, &lines.iter().map(String::as_str).collect::<Vec<_>>());
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split(' ') {
        let last = lines.last_mut().expect("never empty");
        if last.trim().is_empty() || last.len() + 1 + word.len() <= width {
            if !last.is_empty() || word.is_empty() {
                last.push(' ');
            }
            last.push_str(word);
        } else {
            lines.push(format!("   {word}"));
        }
    }
    lines
}

fn log(c: &mut Canvas, app: &App) {
    let mut rows: Vec<(String, Style)> = Vec::new();
    for (n, entry) in app.log.iter().enumerate().skip(app.log.len().saturating_sub(12)) {
        let style = match (n >= app.fresh, entry.as_bytes().get(1)) {
            (false, _) => DIM,
            (_, Some(b'!')) => WARN,
            _ => PLAIN,
        };
        rows.extend(wrap(entry, W as usize).into_iter().map(|l| (l, style)));
    }
    let skip = rows.len().saturating_sub(LOG_ROWS);
    for (y, (line, style)) in (18..).zip(&rows[skip..]) {
        c.put(0, y, line, *style);
    }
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

fn memory(c: &mut Canvas, app: &App, cursor: u16) {
    let w = &app.world;
    let heap = &w.estate.heap;
    let page = cursor & 0x0F00;
    let yours: Vec<Addr> = Slot::ALL.iter().filter_map(|&s| heap.ptr(w.hero, s).ok()).collect();
    c.put(1, 0, &format!("MEMORY  page {:02X}  {}", page >> 8, region(page)), BRIGHT);
    c.put(64, 0, "[ ] = yours", WARN);
    c.put(0, 1, &"-".repeat(80), DIM);
    for row in 0..16u16 {
        let (base, y) = (page + row * 16, 2 + row);
        c.put(1, y, &format!("{base:04X}:"), DIM);
        for col in 0..8u16 {
            let at = Addr(base + col * 2);
            let word = heap.read(at).map_or("----".into(), |v| format!("{v:04X}"));
            let mine = yours.contains(&at);
            let mut style = if mine { WARN } else { PLAIN };
            if at.0 == cursor {
                style = style.add_modifier(Modifier::REVERSED);
            }
            let text = match (at.0 == cursor, mine) {
                (true, _) => format!(">{word}<"),
                (_, true) => format!("[{word}]"),
                _ => format!(" {word} "),
            };
            c.put(7 + col * 6, y, &text, style);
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
        c.put(57, y, &note, DIM);
    }
    c.put(0, 18, &"-".repeat(80), DIM);
    if (0x0700..0x0A00).contains(&page) {
        c.put(8, 19, "HP    MAX   ATK   DEF   WIT   LUCK  GOLD  CANARY", DIM);
    }
    let value = match heap.read(Addr(cursor)) {
        Ok(v) => format!("{cursor:04X} = {v:04X}h = {}", v as i16),
        Err(fault) => fault.to_string(),
    };
    c.put(1, 20, &value, BRIGHT);
    let mut readers = Vec::new();
    for actor in w.estate.living() {
        for slot in Slot::ALL {
            if heap.ptr(actor, slot) == Ok(Addr(cursor)) {
                let who = if actor == w.hero {
                    "you".into()
                } else {
                    w.owner_name(Addr(BLOCKS.base + (actor.0 - 0x0100) / 2))
                };
                readers.push(format!("{who} ({})", slot_name(slot)));
            }
        }
    }
    if !readers.is_empty() {
        c.put(1, 21, &format!("Read by: {}", readers.join(", ")), PLAIN);
    }
    c.put(1, 23, "arrows move  PgUp/PgDn page  Enter follow pointer  Tab close", DIM);
}

/// Only used off screen: tests and headless mode.
pub fn to_text(buf: &Buffer, area: Rect) -> String {
    let row = |y| (area.left()..area.right()).map(|x| buf[(x, y)].symbol()).collect::<String>();
    (area.top()..area.bottom()).map(|y| row(y).trim_end().to_owned() + "\n").collect()
}
