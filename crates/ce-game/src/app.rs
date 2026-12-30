//! Keys and clicks in, intents out. Shared by the real game and headless mode.

use std::sync::Arc;

use ce_core::content::{Content, ItemDef};
use ce_core::heap::{Addr, Slot};
use ce_core::leak::Pos;
use ce_core::world::{Dir, Ending, GameEvent, Intent, MenuKind, Mode, World, slot_name};
use ce_synth::Effect;

use crate::save::Slot as SaveSlot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Tab,
    Esc,
    Enter,
    PageUp,
    PageDown,
    Help,
    Char(char),
}

impl Key {
    /// WASD and the arrows are the same thing everywhere.
    pub fn direction(self) -> Option<Dir> {
        Some(match self {
            Key::Up | Key::Char('w') => Dir::Up,
            Key::Down | Key::Char('s') => Dir::Down,
            Key::Left | Key::Char('a') => Dir::Left,
            Key::Right | Key::Char('d') => Dir::Right,
            _ => return None,
        })
    }

    fn confirms(self) -> bool {
        matches!(self, Key::Enter | Key::Char('e' | ' '))
    }
}

/// Something on screen that the mouse can be over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    /// The same as pressing a key.
    Key(Key),
    /// The nth of `App::choices`.
    Pick(usize),
    Tile(Pos),
    /// An address in the memory viewer.
    Cell(u16),
}

/// Where a click is sending the hero. People move, so they are followed.
#[derive(Clone, Copy, Debug)]
enum Goal {
    Tile(Pos),
    Who(Addr),
}

pub const VERBS: [&str; 7] = ["ATTACK", "DEFEND", "ITEM", "FLEE", "PEEK", "PIN", "SWAP"];

pub enum Screen {
    Title,
    Play,
    Memory { cursor: u16 },
    Bag { dropping: bool },
    Quests,
    Help,
    Pause,
}

/// PIN and SWAP need a slot before they become an intent.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Pin,
    Swap,
}

pub struct App {
    pub world: World,
    pub screen: Screen,
    pub log: Vec<String>,
    /// Index of the first line added by the latest key press.
    pub fresh: usize,
    pub choosing: Option<Verb>,
    /// Slot changed by the last action, and how many frames it still flashes for.
    pub changed: Option<Slot>,
    pub flash: u8,
    pub done: bool,
    /// Animation clock. Only `tick` moves it, so headless frames are repeatable.
    pub frame: u32,
    /// Where the last leak went.
    pub beam: Option<Pos>,
    /// Index into `content.actors`, and the words.
    pub speech: Option<(usize, String)>,
    /// Damage numbers from the last round, and frames left to show them.
    pub foe_hurt: Option<i16>,
    pub hero_hurt: Option<i16>,
    pub impact: u8,
    save: Option<SaveSlot>,
    pub can_continue: bool,
    pub notice: String,
    pub spoke_at: u32,
    volume: u8,
    muted: bool,
    /// Reduced flashing.
    pub calm: bool,
    /// For the audio thread to pick up.
    pub sound: Option<Effect>,
    /// Whoever signed the will in an earlier game.
    pub predecessor: Option<String>,
    /// Which of `choices` is highlighted.
    pub focus: Option<usize>,
    pub hover: Option<Click>,
    walk: Option<Goal>,
    /// A direction just pressed, one still down, and frames until the next step may be taken.
    pressed: Option<Dir>,
    held: Option<Dir>,
    rest: u32,
    /// Holding a key has run into something. Nothing more happens until it is pressed again.
    halted: bool,
}

/// Animation frames per step, however the hero is told to walk: about six tiles a second.
pub const PACE: u32 = 5;
const FLASH_FRAMES: u8 = 24; // about 800 ms at 33 ms a frame
pub const IMPACT_FRAMES: u8 = 14;

impl App {
    pub fn new(content: Arc<Content>, seed: u64) -> Self {
        let zone = &content.zones[0];
        let log = vec![format!(" ! {}", zone.title), format!(" > {}", zone.arrival)];
        Self {
            world: World::new(content, seed),
            screen: Screen::Title,
            log,
            fresh: 0,
            choosing: None,
            changed: None,
            flash: 0,
            done: false,
            frame: 0,
            beam: None,
            speech: None,
            foe_hurt: None,
            hero_hurt: None,
            impact: 0,
            save: None,
            can_continue: false,
            notice: String::new(),
            spoke_at: 0,
            volume: 7,
            muted: false,
            calm: false,
            sound: None,
            predecessor: None,
            focus: Some(0),
            hover: None,
            walk: None,
            pressed: None,
            held: None,
            rest: 0,
            halted: false,
        }
    }

    pub fn with_save(mut self, save: Option<SaveSlot>) -> Self {
        self.can_continue = save.as_ref().is_some_and(SaveSlot::exists);
        self.predecessor = save.as_ref().and_then(SaveSlot::read_legacy);
        if let Some(who) = &self.predecessor {
            self.log.push(format!(" > The deceased, this time, is {who}."));
        }
        self.save = save;
        self
    }

    /// One 33 ms animation frame. Never touches the world.
    pub fn tick(&mut self) {
        self.frame = self.frame.wrapping_add(1);
        self.flash = self.flash.saturating_sub(1);
        self.impact = self.impact.saturating_sub(1);
    }

    fn autosave(&mut self) {
        let Some(save) = &self.save else { return };
        if self.world.mode.is_over() {
            save.retire();
            if let Mode::Ended(Ending::Inherit, _) = self.world.mode {
                let w = &self.world;
                let stat = |s| w.estate.effective(w.hero, s);
                save.write_legacy(&format!(
                    "Heir {} v0.{} (ATK {}, DEF {}, WIT {}, LUCK {})",
                    w.heir,
                    w.version,
                    stat(Slot::Atk),
                    stat(Slot::Def),
                    stat(Slot::Wit),
                    stat(Slot::Luck)
                ));
            }
        } else if let Err(e) = save.write(&self.world) {
            self.log.push(format!(" - Could not save: {e}"));
        }
    }

    fn resume(&mut self) {
        let Some(save) = &self.save else { return };
        match save.read(self.world.content.clone()) {
            Ok(world) => {
                self.world = world;
                self.log = vec![" > You pick up where you left off. The paperwork has been waiting.".into()];
                self.screen = Screen::Play;
            }
            Err(e) => {
                self.notice = match save.set_aside() {
                    Ok(()) => format!("Could not load: {e}. The file was kept."),
                    Err(_) => format!("Could not load: {e}."),
                };
                self.can_continue = save.exists();
            }
        }
    }

    fn act(&mut self, intent: Intent) {
        self.fresh = self.log.len();
        self.changed = None;
        (self.beam, self.speech, self.foe_hurt, self.hero_hurt) = (None, None, None, None);
        let was_dead = matches!(&self.world.mode, Mode::Menu(m) if m.kind == MenuKind::Probate);
        let before = (self.world.zone, self.world.heir, self.world.mode.is_over());
        let health = |w: &World| w.estate.effective(w.hero, Slot::Hp);
        let (hp, version, goose) =
            (health(&self.world), self.world.version, self.world.content.actor("goose"));
        let mut sound = None;
        for event in self.world.step(intent) {
            sound = sound.max(match &event {
                GameEvent::Refused(_) => Some(Effect::Denied),
                GameEvent::Speak(who, _) if Some(*who) == goose => Some(Effect::Honk),
                GameEvent::Speak(..) => Some(Effect::Page),
                GameEvent::Leaked(..) => Some(Effect::Leak),
                GameEvent::Hit { hero: true, .. } => Some(Effect::Hurt),
                GameEvent::Hit { .. } => Some(Effect::Hit),
                GameEvent::Alert(s) if s.starts_with("QUEST DONE") => Some(Effect::LevelUp),
                GameEvent::Say(_) | GameEvent::Alert(_) => None,
            });
            match event {
                GameEvent::Say(s) => self.log.push(format!(" > {s}")),
                GameEvent::Alert(s) => self.log.push(format!(" ! {s}")),
                GameEvent::Refused(s) => self.log.push(format!(" - {s}")),
                GameEvent::Speak(who, words) => {
                    self.log.push(format!(" > {}: {words}", self.world.content.actors[who].name));
                    self.speech = Some((who, words));
                    self.spoke_at = self.frame;
                }
                GameEvent::Hit { hero, damage } => {
                    *(if hero { &mut self.hero_hurt } else { &mut self.foe_hurt }) = Some(damage);
                    self.impact = IMPACT_FRAMES;
                }
                GameEvent::Leaked(slot, at) => {
                    self.changed = slot;
                    self.beam = at;
                    self.flash = FLASH_FRAMES;
                }
            }
        }
        let dead = self.world.mode == Mode::Escheat
            || matches!(&self.world.mode, Mode::Menu(m) if m.kind == MenuKind::Probate);
        if dead && !was_dead {
            sound = Some(Effect::Death);
        } else if self.world.version > version {
            sound = Some(Effect::LevelUp);
        } else if self.world.heir == before.1 && health(&self.world) > hp {
            sound = sound.max(Some(Effect::Heal));
        }
        self.sound = sound.or(self.sound);
        if before != (self.world.zone, self.world.heir, self.world.mode.is_over()) {
            self.autosave();
        }
    }

    pub fn volume(&self) -> u8 {
        if self.muted { 0 } else { self.volume }
    }

    /// Which song suits what is going on. Indexes `assets::songs`.
    pub fn track(&self) -> usize {
        if matches!(self.screen, Screen::Title) {
            return 0;
        }
        match &self.world.mode {
            Mode::Combat(f) if self.world.def(f.foes[0]).is_some_and(|d| d.boss) => 8,
            Mode::Combat(_) => 7,
            Mode::Menu(m) if matches!(m.kind, MenuKind::Probate | MenuKind::Keepsake(..)) => 9,
            Mode::Escheat => 9,
            Mode::Ended(..) => 10,
            _ => 1 + self.world.zone,
        }
    }

    /// Closing the window: save, unless there is no game in progress.
    pub fn leave(&mut self) {
        if !matches!(self.screen, Screen::Title) {
            self.autosave();
        }
    }

    pub fn key(&mut self, key: Key) {
        self.walk = None;
        let before = self.place();
        match key {
            Key::Char('m') => self.mute(),
            Key::Char('-') => self.louder(false),
            Key::Char('+') => self.louder(true),
            Key::Char('r') => self.reduce_flashing(),
            _ => self.game_key(key),
        }
        self.settle(&before);
    }

    /// The mouse, once the screen has worked out what is under it.
    pub fn click(&mut self, what: Click) {
        self.walk = None;
        let before = self.place();
        match what {
            Click::Key(key) => return self.key(key),
            Click::Pick(n) => self.pick(n),
            Click::Cell(at) => match self.screen {
                Screen::Memory { cursor } if cursor == at => self.memory_key(Key::Enter, cursor),
                _ => self.screen = Screen::Memory { cursor: at },
            },
            Click::Tile(at) if at == self.world.pos => self.act(Intent::Wait),
            Click::Tile(at) => {
                let w = &self.world;
                self.walk = match w.entities.iter().find(|e| e.zone == w.zone && e.pos == at) {
                    Some(e) => Some(Goal::Who(e.addr)),
                    None if w.content.walkable(w.zone, at) || w.content.terrain(w.zone, at) == '~' => {
                        Some(Goal::Tile(at))
                    }
                    None => None,
                };
            }
        }
        self.settle(&before);
    }

    /// The right button: back out of whatever this is.
    pub fn back(&mut self) {
        if self.walk.take().is_none()
            && !self.exploring()
            && !matches!(self.screen, Screen::Title)
            && !self.world.mode.is_over()
        {
            self.key(Key::Esc);
        }
    }

    /// The mouse moved onto something. Resting it there does nothing, so the keys keep working.
    pub fn point_at(&mut self, what: Option<Click>) {
        if let Some(Click::Pick(n)) = what {
            self.focus = Some(n);
        }
        self.hover = what;
    }

    pub fn is_walking(&self) -> bool {
        self.walk.is_some()
    }

    pub fn exploring(&self) -> bool {
        matches!(self.screen, Screen::Play) && self.world.mode == Mode::Explore
    }

    /// A direction key went down. Remembered until the next step, so a quick tap is never lost.
    pub fn press(&mut self, dir: Dir) {
        self.walk = None;
        self.pressed = Some(dir);
        self.halted = false;
    }

    /// Which direction key is down right now.
    pub fn hold(&mut self, dir: Option<Dir>) {
        if dir != self.held {
            self.held = dir;
            self.halted = false;
        }
    }

    /// Once per animation frame. All real-time walking happens here, at one steady speed.
    pub fn pace(&mut self) {
        self.rest = self.rest.saturating_sub(1);
        if !self.exploring() {
            self.pressed = None;
            return;
        }
        if self.rest > 0 {
            return;
        }
        if let Some(dir) = self.pressed.take().or(self.held.filter(|_| !self.halted)) {
            let (pos, zone) = (self.world.pos, self.world.zone);
            self.key(match dir {
                Dir::Up => Key::Up,
                Dir::Down => Key::Down,
                Dir::Left => Key::Left,
                Dir::Right => Key::Right,
            });
            // Do not lean on walls, or hear a story twice, or walk straight back out of a door.
            self.halted = self.world.pos == pos || self.world.zone != zone || self.speech.is_some();
            self.rest = PACE;
        } else if self.is_walking() {
            self.stride();
            self.rest = PACE;
        }
    }

    /// One step of a walk started by a click. Stops as soon as anything happens.
    pub fn stride(&mut self) {
        let before = self.place();
        self.walk_on();
        self.settle(&before);
    }

    fn walk_on(&mut self) {
        let Some(goal) = self.walk else { return };
        self.walk = None;
        let w = &self.world;
        if w.mode != Mode::Explore || !matches!(self.screen, Screen::Play) {
            return;
        }
        let (from, zone) = (w.pos, w.zone);
        let to = match goal {
            Goal::Tile(at) => at,
            Goal::Who(who) => match w.entity(who).filter(|e| e.zone == zone) {
                Some(e) if e.pos.0.abs_diff(from.0) + e.pos.1.abs_diff(from.1) == 1 => {
                    let at = e.pos;
                    return self.act(Intent::InteractAt(at));
                }
                Some(e) => e.pos,
                None => return,
            },
        };
        let dir = match w.route(to).map(|(x, y)| (x - from.0, y - from.1)) {
            Some((0, -1)) => Dir::Up,
            Some((0, 1)) => Dir::Down,
            Some((-1, 0)) => Dir::Left,
            Some(_) => Dir::Right,
            None => return self.remark("There is no clear way there.".into()),
        };
        self.act(Intent::Move(dir));
        let w = &self.world;
        let quiet = self.log.len() == self.fresh && w.zone == zone && w.pos != from;
        if quiet && w.pos != to {
            self.walk = Some(goal);
        }
    }

    // --- settings ------------------------------------------------------------

    fn mute(&mut self) {
        self.muted = !self.muted;
        self.remark(format!("Music: {}", self.volume_text()));
    }

    fn louder(&mut self, up: bool) {
        if up {
            (self.volume, self.muted) = ((self.volume + 1).min(10), false);
        } else {
            self.volume = self.volume.saturating_sub(1);
        }
        self.remark(format!("Music: {}", self.volume_text()));
    }

    fn reduce_flashing(&mut self) {
        self.calm = !self.calm;
        self.remark(format!("Reduced flashing: {}", if self.calm { "on" } else { "off" }));
    }

    fn volume_text(&self) -> String {
        if self.muted { "muted".into() } else { format!("{}/10", self.volume) }
    }

    fn remark(&mut self, text: String) {
        if !matches!(self.screen, Screen::Title) {
            self.log.push(format!(" - {text}"));
        }
        self.notice = text;
    }

    // --- choosing from lists -------------------------------------------------

    /// Identifies the list on screen, so the highlight starts afresh on a new one.
    fn place(&self) -> String {
        let screen = std::mem::discriminant(&self.screen);
        let title = if let Mode::Menu(m) = &self.world.mode { &m.title } else { "" };
        let mode = std::mem::discriminant(&self.world.mode);
        format!("{screen:?} {mode:?} {title} {:?} {}", self.choosing.map(|v| v as u8), self.world.heir)
    }

    fn settle(&mut self, before: &str) {
        if self.place() != before {
            // Big decisions start with nothing highlighted, so hammering Enter cannot make them.
            let weighty = match &self.world.mode {
                Mode::Menu(m) => !matches!(m.kind, MenuKind::Shop | MenuKind::Notary(_)),
                mode => mode.is_over(),
            };
            let playing = matches!(self.screen, Screen::Play);
            self.focus = if playing && weighty { None } else { Some(0) };
        }
    }

    /// Everything that can be picked right now, by keyboard or mouse, in order.
    pub fn choices(&self) -> Vec<String> {
        let own = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        match self.screen {
            Screen::Title if self.can_continue => {
                own(&["Continue the inheritance", "New game (replaces the saved one)", "Decline it"])
            }
            Screen::Title => own(&["Accept the inheritance", "Decline it"]),
            Screen::Pause => vec![
                "Back to the estate".into(),
                "How to play".into(),
                format!("Music down  (now {})", self.volume_text()),
                "Music up".into(),
                (if self.muted { "Unmute" } else { "Mute" }).into(),
                format!("Reduced flashing: {}", if self.calm { "on" } else { "off" }),
                "Save and leave".into(),
            ],
            Screen::Bag { dropping } => {
                let w = &self.world;
                let mut list: Vec<String> = (w.bag().into_iter())
                    .map(|(_, item, def)| {
                        let def = &w.content.items[def];
                        let note = match def {
                            ItemDef::Food { heal, .. } => format!("+{heal} HP x{}", w.charges(item)),
                            ItemDef::Relic { .. } => "relic".into(),
                        };
                        format!("{:<22} {note}", def.name())
                    })
                    .collect();
                list.push(
                    (if dropping { "(use something instead)" } else { "(drop something instead)" }).into(),
                );
                list.push("(close the bag)".into());
                list
            }
            Screen::Help | Screen::Quests | Screen::Memory { .. } => Vec::new(),
            Screen::Play => match &self.world.mode {
                Mode::Explore => Vec::new(),
                Mode::Combat(_) if self.choosing.is_some() => {
                    Slot::ALL.map(|s| slot_name(s).to_owned()).to_vec()
                }
                Mode::Combat(_) => own(&VERBS),
                Mode::Menu(menu) => {
                    let mut list = menu.options.clone();
                    if matches!(menu.kind, MenuKind::Shop | MenuKind::Notary(_)) {
                        list.push("(leave)".into());
                    }
                    list
                }
                Mode::Escheat | Mode::Ended(..) => own(&["Close the estate"]),
            },
        }
    }

    fn pick(&mut self, n: usize) {
        if n >= self.choices().len() {
            return;
        }
        self.focus = Some(n);
        match self.screen {
            Screen::Title => match (self.can_continue, n) {
                (true, 0) => self.resume(),
                (true, 1) | (false, 0) => self.screen = Screen::Play,
                _ => self.done = true,
            },
            Screen::Pause => match n {
                0 => self.screen = Screen::Play,
                1 => self.screen = Screen::Help,
                2 => self.louder(false),
                3 => self.louder(true),
                4 => self.mute(),
                5 => self.reduce_flashing(),
                _ => {
                    self.autosave();
                    self.done = true;
                }
            },
            Screen::Bag { dropping } => {
                let bag = self.world.bag();
                match bag.get(n) {
                    Some(&(pocket, ..)) => {
                        self.screen = Screen::Play;
                        self.act(if dropping { Intent::DropItem(pocket) } else { Intent::UseItem(pocket) });
                    }
                    None if n == bag.len() => self.screen = Screen::Bag { dropping: !dropping },
                    None => self.screen = Screen::Play,
                }
            }
            Screen::Help | Screen::Quests | Screen::Memory { .. } => {}
            Screen::Play => match &self.world.mode {
                Mode::Explore => {}
                Mode::Combat(_) => match (self.choosing.take(), n) {
                    (Some(Verb::Pin), _) => self.act(Intent::Pin(Slot::ALL[n])),
                    (Some(Verb::Swap), _) => self.act(Intent::Swap(Slot::ALL[n])),
                    (None, 0) => self.act(Intent::Attack),
                    (None, 1) => self.act(Intent::Defend),
                    (None, 2) => self.screen = Screen::Bag { dropping: false },
                    (None, 3) => self.act(Intent::Flee),
                    (None, 4) => self.act(Intent::Peek),
                    (None, 5) => self.choosing = Some(Verb::Pin),
                    (None, _) => self.choosing = Some(Verb::Swap),
                },
                Mode::Menu(menu) if n == menu.options.len() => self.act(Intent::Cancel),
                Mode::Menu(_) => self.act(Intent::Choose(n)),
                Mode::Escheat | Mode::Ended(..) => self.done = true,
            },
        }
    }

    // --- keys ----------------------------------------------------------------

    fn game_key(&mut self, key: Key) {
        match self.screen {
            Screen::Help => self.screen = Screen::Play,
            Screen::Memory { cursor } => self.memory_key(key, cursor),
            Screen::Quests => {
                if key.confirms() || matches!(key, Key::Esc | Key::Char('j')) {
                    self.screen = Screen::Play;
                }
            }
            Screen::Play if self.world.mode == Mode::Explore => self.explore_key(key),
            _ => self.list_key(key),
        }
    }

    /// Move the highlight, confirm it, or press an item's number.
    fn list_key(&mut self, key: Key) {
        let count = self.choices().len();
        if let Some(dir) = key.direction() {
            let back = matches!(dir, Dir::Up | Dir::Left);
            self.focus = Some(match self.focus {
                None => 0,
                Some(n) if back => (n + count - 1) % count,
                Some(n) => (n + 1) % count,
            });
            return;
        }
        match key {
            _ if key.confirms() => {
                if let Some(n) = self.focus {
                    self.pick(n);
                }
            }
            Key::Char(c @ '1'..='9') => self.pick(c as usize - '1' as usize),
            Key::Esc => match self.screen {
                Screen::Title => self.done = true,
                Screen::Play if self.choosing.take().is_some() => {}
                Screen::Play => match self.world.mode {
                    Mode::Menu(_) => self.act(Intent::Cancel),
                    Mode::Escheat | Mode::Ended(..) => self.done = true,
                    _ => self.screen = Screen::Pause,
                },
                _ => self.screen = Screen::Play,
            },
            Key::Char('i') if matches!(self.screen, Screen::Bag { .. }) => self.screen = Screen::Play,
            _ if matches!(self.screen, Screen::Play) && !self.world.mode.is_over() => self.look_key(key),
            _ => {}
        }
    }

    fn memory_key(&mut self, key: Key, cursor: u16) {
        let next = match (key.direction(), key) {
            (Some(Dir::Up), _) => cursor.wrapping_sub(0x10),
            (Some(Dir::Down), _) => cursor.wrapping_add(0x10),
            (Some(Dir::Left), _) => cursor.wrapping_sub(2),
            (Some(Dir::Right), _) => cursor.wrapping_add(2),
            (_, Key::Tab | Key::Esc) => return self.screen = Screen::Play,
            (_, Key::PageUp) => cursor.wrapping_sub(0x100),
            (_, Key::PageDown) => cursor.wrapping_add(0x100),
            _ if key.confirms() => match self.world.estate.heap.read(Addr(cursor)) {
                Ok(to) if (2..0x1000).contains(&to) => to & !1,
                _ => cursor,
            },
            _ => cursor,
        };
        self.screen = Screen::Memory { cursor: next & 0x0FFE };
    }

    /// Screens that can be opened from anywhere in the game.
    fn look_key(&mut self, key: Key) {
        match key {
            Key::Tab => {
                let cell = self.world.estate.heap.ptr(self.world.hero, Slot::Atk).map_or(0x0700, |a| a.0);
                self.screen = Screen::Memory { cursor: cell };
            }
            Key::Help | Key::Char('?') => self.screen = Screen::Help,
            Key::Char('j') => self.screen = Screen::Quests,
            Key::Char('i') if matches!(self.world.mode, Mode::Combat(_)) => {
                self.choosing = None;
                self.screen = Screen::Bag { dropping: false };
            }
            _ => {}
        }
    }

    fn explore_key(&mut self, key: Key) {
        if let Some(dir) = key.direction() {
            return self.act(Intent::Move(dir));
        }
        match key {
            Key::Char('e') | Key::Enter => self.act(Intent::Interact),
            Key::Char('.' | ' ') => self.act(Intent::Wait),
            Key::Char('i') => {
                self.act(Intent::OpenBag);
                self.screen = Screen::Bag { dropping: false };
            }
            Key::Esc => self.screen = Screen::Pause,
            _ => self.look_key(key),
        }
    }

    pub fn leaks(&self) -> u8 {
        self.world.estate.leak_count(self.world.hero)
    }

    /// The row along the bottom: a reminder, then things to press or click.
    pub fn buttons(&self) -> (&'static str, Vec<(&'static str, Key)>) {
        let look = [("Tab memory", Key::Tab), ("J quests", Key::Char('j')), ("F1 help", Key::Help)];
        let with = |first: &[(&'static str, Key)]| {
            let mut all = first.to_vec();
            all.extend(look);
            all.push(("Esc menu", Key::Esc));
            all
        };
        match &self.world.mode {
            _ if !matches!(self.screen, Screen::Play) => ("WASD or mouse to choose, E to confirm", vec![]),
            Mode::Combat(_) if self.choosing.is_some() => ("Which stat?", vec![("Esc back", Key::Esc)]),
            Mode::Combat(_) => ("WASD + E, or click", with(&[])),
            Mode::Explore => (
                "WASD or click",
                with(&[
                    ("E talk", Key::Char('e')),
                    ("Space wait", Key::Char(' ')),
                    ("I bag", Key::Char('i')),
                ]),
            ),
            _ => ("WASD or mouse to choose, E to confirm", vec![]),
        }
    }
}
