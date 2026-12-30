//! Draws `App` into exactly 80x24 characters of printable ASCII.

use ce_core::combat::Fight;
use ce_core::content::{ItemDef, MAP_H, MAP_W, Thing};
use ce_core::heap::{Addr, BLOCKS, ROM_BASE, Slot};
use ce_core::world::{Kind, MAX_HEIRS, Menu, Mode, slot_name};
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use crate::app::{App, Screen};
use crate::assets;

pub const W: u16 = 80;
pub const H: u16 = 24;
const PANEL_X: u16 = 48;
const LOG_ROWS: usize = 5;

const PLAIN: Style = Style::new();
const DIM: Style = Style::new().fg(Color::DarkGray);
const BRIGHT: Style = Style::new().add_modifier(Modifier::BOLD);
const WARN: Style = Style::new().fg(Color::Yellow);
const FOE: Style = Style::new().fg(Color::Red);
const FRIEND: Style = Style::new().fg(Color::Cyan);

struct Canvas<'a> {
    buf: &'a mut Buffer,
    origin: (u16, u16),
}

impl Canvas<'_> {
    fn put(&mut self, x: u16, y: u16, text: &str, style: Style) {
        if x < W && y < H {
            let room = (W - x) as usize;
            self.buf.set_stringn(self.origin.0 + x, self.origin.1 + y, text, room, style);
        }
    }
}

pub fn draw(frame: &mut Frame, app: &App) {
    let area = frame.area();
    if area.width < W || area.height < H {
        let text = "Terminal too small: need 80x24. The estate is one page; this is less.";
        frame.buffer_mut().set_stringn(area.x, area.y, text, area.width as usize, PLAIN);
        return;
    }
    let origin = (area.x + (area.width - W) / 2, area.y + (area.height - H) / 2);
    let c = &mut Canvas { buf: frame.buffer_mut(), origin };
    match app.screen {
        Screen::Title => title(c),
        Screen::Help => help(c),
        Screen::Memory { cursor } => memory(c, app, cursor),
        _ => play(c, app),
    }
}

fn title(c: &mut Canvas) {
    for (n, line) in (4..).zip(assets::LOGO.lines()) {
        c.put(11, n, line, BRIGHT);
    }
    c.put(20, 13, "error[E0106]: missing lifetime specifier", FOE);
    c.put(15, 15, "Your great-aunt has died. You are next in the list.", PLAIN);
    c.put(15, 18, "any key  accept the inheritance", PLAIN);
    c.put(15, 19, "q        decline it", DIM);
}

fn help(c: &mut Canvas) {
    let lines = [
        "HOW TO INHERIT",
        "",
        "You do not HAVE stats. You have pointers to cells that hold them.",
        "The panel shows each pointer, what it reads, and whose cell it is.",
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
        "Enemies are in red. Walk into people to talk to them.",
        "The Notary, in Heapsborough, can put a pointer back.",
    ];
    for (n, line) in (3..).zip(lines) {
        c.put(6, n, line, if n == 3 { BRIGHT } else { PLAIN });
    }
    c.put(6, 21, "any key  back to the paperwork", DIM);
}

fn frame_panes(c: &mut Canvas, right: &str) {
    let rule = format!("+{}+", "-".repeat(MAP_W));
    c.put(0, 1, &format!("{rule}{:-<31}+", format!("-- {right} ")), DIM);
    c.put(0, 17, &format!("{rule}{}+", "-".repeat(31)), DIM);
    for y in 2..17 {
        for x in [0, 47, 79] {
            c.put(x, y, "|", DIM);
        }
    }
}

fn play(c: &mut Canvas, app: &App) {
    let w = &app.world;
    let zone = &w.content.zones[w.zone];
    if let Mode::Combat(fight) = &w.mode {
        let bar = gauge(i32::from(fight.cycles), 6, 6);
        c.put(0, 0, &format!(" COMBAT  round {}", fight.round), BRIGHT);
        c.put(60, 0, &format!("Cycles {bar} {}/6", fight.cycles), BRIGHT);
        let name = w.def(fight.acting()).map_or("", |d| &d.name);
        let head = if fight.peeked { format!("PEEK: {name}") } else { name.to_owned() };
        frame_panes(c, &head);
        combat(c, app, fight);
    } else {
        c.put(1, 0, "COMPILE ERROR: INHERITANCE", BRIGHT);
        c.put(33, 0, &format!("Zone {}: {}", w.zone + 1, zone.name), PLAIN);
        c.put(66, 0, &format!("Heir {} of {MAX_HEIRS}", w.heir), PLAIN);
        frame_panes(c, &format!("THE HEIR @ {:04X}", w.hero.0));
        map(c, app);
        hero_panel(c, app);
    }
    match (&app.screen, &w.mode) {
        (Screen::Bag { dropping }, _) => bag(c, app, *dropping),
        (Screen::Quit, _) => {
            popup(c, "LEAVE THE ESTATE?", &["Nothing is saved yet.", "", "y  leave", "other key  stay"])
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

fn map(c: &mut Canvas, app: &App) {
    let w = &app.world;
    let mut plot = |(x, y): (i16, i16), glyph: char, style| {
        c.put(1 + x as u16, 2 + y as u16, glyph.encode_utf8(&mut [0; 4]), style);
    };
    for y in 0..MAP_H as i16 {
        for x in 0..MAP_W as i16 {
            let t = w.content.terrain(w.zone, (x, y));
            plot((x, y), t, if t == '~' { FRIEND } else { DIM });
        }
    }
    for (&glyph, thing) in &w.content.zones[w.zone].things {
        let shown = match thing {
            Thing::Sign(_) => '?',
            Thing::Exit(..) => glyph,
            _ => continue,
        };
        if let Some(at) = w.content.find(w.zone, glyph) {
            plot(at, shown, WARN);
        }
    }
    for &(_, at, _) in w.floor.iter().filter(|f| f.0 == w.zone) {
        plot(at, '*', WARN);
    }
    for e in w.entities.iter().filter(|e| e.zone == w.zone) {
        match e.kind {
            Kind::Corpse => plot(e.pos, '%', DIM),
            Kind::Enemy => plot(e.pos, w.content.actors[e.def].glyph, FOE),
            Kind::Resident => plot(e.pos, w.content.actors[e.def].glyph, FRIEND),
        }
    }
    plot(w.pos, '@', BRIGHT);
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
    c.put(
        x,
        11,
        &format!("leaks  {leaks}/6    {}", gauge(leaks.into(), 6, 6)),
        if leaks > 0 { WARN } else { PLAIN },
    );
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
    for (row, line) in (3..).zip(assets::portrait(id).lines()) {
        c.put(3, row, line, FOE);
    }
    let shown = f.peeked;
    let foe_hp = i32::from(w.estate.effective(foe, Slot::Hp));
    let foe_max = i32::from(w.estate.effective(foe, Slot::MaxHp));
    let numbers = if shown { format!("{foe_hp}/{foe_max}") } else { "??".into() };
    c.put(20, 4, &format!("HP {} {numbers}", gauge(foe_hp, foe_max, 10)), PLAIN);
    if let Some(intent) = w.foe_intent(f) {
        c.put(20, 6, &format!("intent: {intent}"), WARN);
    }
    if f.foes.len() > 1 {
        c.put(20, 7, &format!("copies: {}", f.foes.len()), WARN);
    }
    let hp = i32::from(w.estate.effective(w.hero, Slot::Hp));
    let max = i32::from(w.estate.effective(w.hero, Slot::MaxHp));
    c.put(3, 10, &format!("you  HP {} {hp}/{max}", gauge(hp, max, 10)), BRIGHT);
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

fn gauge(value: i32, max: i32, width: i32) -> String {
    let filled = if value <= 0 { 0 } else { (value * width / max.max(1)).clamp(1, width) } as usize;
    format!("[{}{}]", "#".repeat(filled), "-".repeat(width as usize - filled))
}

/// A box over the left pane. Lines may be up to 42 characters.
fn popup(c: &mut Canvas, title: &str, lines: &[&str]) {
    let rule = format!("+{}+", "-".repeat(44));
    c.put(1, 3, &rule, WARN);
    c.put(1, 4, &format!("| {title:<42.42} |"), WARN);
    c.put(1, 5, &rule, WARN);
    for (row, line) in (6..).zip(lines) {
        c.put(1, row, &format!("| {line:<42.42} |"), PLAIN);
    }
    c.put(1, 6 + lines.len() as u16, &rule, WARN);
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
