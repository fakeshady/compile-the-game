//! Key presses in, intents out. Shared by the real game and headless mode.

use std::sync::Arc;

use ce_core::content::Content;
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

pub enum Screen {
    Title,
    Play,
    Memory { cursor: u16 },
    Bag { dropping: bool },
    Help,
    Quit,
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
}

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
        if dead {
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
            Mode::Menu(m) if m.kind == MenuKind::Probate => 9,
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
        match key {
            Key::Char('m') => self.muted = !self.muted,
            Key::Char('-') => self.volume = self.volume.saturating_sub(1),
            Key::Char('+') => (self.volume, self.muted) = ((self.volume + 1).min(10), false),
            Key::Char('r') => {
                self.calm = !self.calm;
                let state = if self.calm { "on" } else { "off" };
                return self.remark(format!("Reduced flashing: {state}"));
            }
            _ => return self.game_key(key),
        }
        let level = if self.muted { "muted".into() } else { format!("{}/10", self.volume) };
        self.remark(format!("Music: {level}"));
    }

    fn remark(&mut self, text: String) {
        if !matches!(self.screen, Screen::Title) {
            self.log.push(format!(" - {text}"));
        }
        self.notice = text;
    }

    fn game_key(&mut self, key: Key) {
        match self.screen {
            Screen::Title => match key {
                Key::Char('q') | Key::Esc => self.done = true,
                Key::Char('c') | Key::Enter if self.can_continue => self.resume(),
                Key::Char('n') => self.screen = Screen::Play,
                _ if self.can_continue => {}
                _ => self.screen = Screen::Play,
            },
            Screen::Quit => match key {
                Key::Char('y') => {
                    self.autosave();
                    self.done = true;
                }
                _ => self.screen = Screen::Play,
            },
            Screen::Help => self.screen = Screen::Play,
            Screen::Memory { cursor } => self.memory_key(key, cursor),
            Screen::Bag { dropping } => self.bag_key(key, dropping),
            Screen::Play => self.play_key(key),
        }
    }

    fn memory_key(&mut self, key: Key, cursor: u16) {
        let next = match key {
            Key::Tab | Key::Esc => return self.screen = Screen::Play,
            Key::Up | Key::Char('k') => cursor.wrapping_sub(0x10),
            Key::Down | Key::Char('j') => cursor.wrapping_add(0x10),
            Key::Left | Key::Char('h') => cursor.wrapping_sub(2),
            Key::Right | Key::Char('l') => cursor.wrapping_add(2),
            Key::PageUp => cursor.wrapping_sub(0x100),
            Key::PageDown => cursor.wrapping_add(0x100),
            Key::Enter => match self.world.estate.heap.read(Addr(cursor)) {
                Ok(to) if (2..0x1000).contains(&to) => to & !1,
                _ => cursor,
            },
            _ => cursor,
        };
        self.screen = Screen::Memory { cursor: next & 0x0FFE };
    }

    fn bag_key(&mut self, key: Key, dropping: bool) {
        match key {
            Key::Char('x') => self.screen = Screen::Bag { dropping: !dropping },
            Key::Char(c @ '1'..='8') => {
                let pocket = c as u16 - '1' as u16;
                self.screen = Screen::Play;
                self.act(if dropping { Intent::DropItem(pocket) } else { Intent::UseItem(pocket) });
            }
            _ => self.screen = Screen::Play,
        }
    }

    fn play_key(&mut self, key: Key) {
        if let Some(verb) = self.choosing.take() {
            if let Key::Char(c @ '1'..='6') = key {
                let slot = Slot::ALL[c as usize - '1' as usize];
                self.act(match verb {
                    Verb::Pin => Intent::Pin(slot),
                    Verb::Swap => Intent::Swap(slot),
                });
            }
            return;
        }
        match key {
            Key::Tab => {
                let cell = self.world.estate.heap.ptr(self.world.hero, Slot::Atk).map_or(0x0700, |a| a.0);
                self.screen = Screen::Memory { cursor: cell };
                return;
            }
            Key::Help | Key::Char('?') => return self.screen = Screen::Help,
            _ => {}
        }
        let intent = match self.world.mode {
            Mode::Explore => match key {
                Key::Up | Key::Char('k') => Intent::Move(Dir::Up),
                Key::Down | Key::Char('j') => Intent::Move(Dir::Down),
                Key::Left | Key::Char('h') => Intent::Move(Dir::Left),
                Key::Right | Key::Char('l') => Intent::Move(Dir::Right),
                Key::Char('e') | Key::Enter => Intent::Interact,
                Key::Char('.') | Key::Char(' ') => Intent::Wait,
                Key::Char('i') => {
                    self.act(Intent::OpenBag);
                    return self.screen = Screen::Bag { dropping: false };
                }
                Key::Esc => return self.screen = Screen::Quit,
                _ => return,
            },
            Mode::Combat(_) => match key {
                Key::Char('a') => Intent::Attack,
                Key::Char('d') => Intent::Defend,
                Key::Char('f') => Intent::Flee,
                Key::Char('1') => Intent::Peek,
                Key::Char('2') => return self.choosing = Some(Verb::Pin),
                Key::Char('3') => return self.choosing = Some(Verb::Swap),
                Key::Char('i') => return self.screen = Screen::Bag { dropping: false },
                Key::Esc => return self.screen = Screen::Quit,
                _ => return,
            },
            Mode::Menu(_) => match key {
                Key::Char(c @ '1'..='9') => Intent::Choose(c as usize - '1' as usize),
                Key::Esc => Intent::Cancel,
                _ => return,
            },
            Mode::Escheat | Mode::Ended(..) => return self.done = matches!(key, Key::Char('q') | Key::Esc),
        };
        self.act(intent);
    }

    pub fn leaks(&self) -> u8 {
        self.world.estate.leak_count(self.world.hero)
    }

    pub fn prompt(&self) -> String {
        match self.choosing {
            Some(verb) => {
                let slots: Vec<String> =
                    (1..).zip(Slot::ALL).map(|(n, s)| format!("{n} {}", slot_name(s))).collect();
                let verb = if verb == Verb::Pin { "PIN" } else { "SWAP" };
                format!(" {verb} which?  {}   other: back", slots.join("  "))
            }
            None => match self.world.mode {
                Mode::Explore => {
                    " arrows move  e talk  . wait  i bag  Tab memory  F1 help  -+ volume  Esc quit".into()
                }
                Mode::Combat(_) => " choose an action   Tab memory  F1 help".into(),
                Mode::Menu(_) => " press a number   Esc leave (where leaving is permitted)".into(),
                Mode::Escheat | Mode::Ended(..) => " q quit".into(),
            },
        }
    }
}
