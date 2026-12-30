//! Key presses in, intents out. Shared by the real game and headless mode.

use std::sync::Arc;

use ce_core::content::Content;
use ce_core::heap::{Addr, Slot};
use ce_core::leak::Pos;
use ce_core::world::{Dir, GameEvent, Intent, Mode, World, slot_name};
use ratatui::crossterm::event::KeyCode;

use crate::save::Slot as SaveSlot;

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
        }
    }

    pub fn with_save(mut self, save: Option<SaveSlot>) -> Self {
        self.can_continue = save.as_ref().is_some_and(SaveSlot::exists);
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
        if self.world.mode == Mode::Escheat {
            save.retire();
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
        let before = (self.world.zone, self.world.heir, self.world.mode == Mode::Escheat);
        for event in self.world.step(intent) {
            match event {
                GameEvent::Say(s) => self.log.push(format!(" > {s}")),
                GameEvent::Alert(s) => self.log.push(format!(" ! {s}")),
                GameEvent::Refused(s) => self.log.push(format!(" - {s}")),
                GameEvent::Speak(who, words) => {
                    self.log.push(format!(" > {}: {words}", self.world.content.actors[who].name));
                    self.speech = Some((who, words));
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
        if before != (self.world.zone, self.world.heir, self.world.mode == Mode::Escheat) {
            self.autosave();
        }
    }

    pub fn key(&mut self, key: KeyCode) {
        match self.screen {
            Screen::Title => match key {
                KeyCode::Char('q') | KeyCode::Esc => self.done = true,
                KeyCode::Char('c') | KeyCode::Enter if self.can_continue => self.resume(),
                KeyCode::Char('n') => self.screen = Screen::Play,
                _ if self.can_continue => {}
                _ => self.screen = Screen::Play,
            },
            Screen::Quit => match key {
                KeyCode::Char('y') => {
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

    fn memory_key(&mut self, key: KeyCode, cursor: u16) {
        let next = match key {
            KeyCode::Tab | KeyCode::Esc => return self.screen = Screen::Play,
            KeyCode::Up | KeyCode::Char('k') => cursor.wrapping_sub(0x10),
            KeyCode::Down | KeyCode::Char('j') => cursor.wrapping_add(0x10),
            KeyCode::Left | KeyCode::Char('h') => cursor.wrapping_sub(2),
            KeyCode::Right | KeyCode::Char('l') => cursor.wrapping_add(2),
            KeyCode::PageUp => cursor.wrapping_sub(0x100),
            KeyCode::PageDown => cursor.wrapping_add(0x100),
            KeyCode::Enter => match self.world.estate.heap.read(Addr(cursor)) {
                Ok(to) if (2..0x1000).contains(&to) => to & !1,
                _ => cursor,
            },
            _ => cursor,
        };
        self.screen = Screen::Memory { cursor: next & 0x0FFE };
    }

    fn bag_key(&mut self, key: KeyCode, dropping: bool) {
        match key {
            KeyCode::Char('x') => self.screen = Screen::Bag { dropping: !dropping },
            KeyCode::Char(c @ '1'..='8') => {
                let pocket = c as u16 - '1' as u16;
                self.screen = Screen::Play;
                self.act(if dropping { Intent::DropItem(pocket) } else { Intent::UseItem(pocket) });
            }
            _ => self.screen = Screen::Play,
        }
    }

    fn play_key(&mut self, key: KeyCode) {
        if let Some(verb) = self.choosing.take() {
            if let KeyCode::Char(c @ '1'..='6') = key {
                let slot = Slot::ALL[c as usize - '1' as usize];
                self.act(match verb {
                    Verb::Pin => Intent::Pin(slot),
                    Verb::Swap => Intent::Swap(slot),
                });
            }
            return;
        }
        match key {
            KeyCode::Tab => {
                let cell = self.world.estate.heap.ptr(self.world.hero, Slot::Atk).map_or(0x0700, |a| a.0);
                self.screen = Screen::Memory { cursor: cell };
                return;
            }
            KeyCode::F(1) | KeyCode::Char('?') => return self.screen = Screen::Help,
            _ => {}
        }
        let intent = match self.world.mode {
            Mode::Explore => match key {
                KeyCode::Up | KeyCode::Char('k') => Intent::Move(Dir::Up),
                KeyCode::Down | KeyCode::Char('j') => Intent::Move(Dir::Down),
                KeyCode::Left | KeyCode::Char('h') => Intent::Move(Dir::Left),
                KeyCode::Right | KeyCode::Char('l') => Intent::Move(Dir::Right),
                KeyCode::Char('e') | KeyCode::Enter => Intent::Interact,
                KeyCode::Char('.') | KeyCode::Char(' ') => Intent::Wait,
                KeyCode::Char('i') => {
                    self.act(Intent::OpenBag);
                    return self.screen = Screen::Bag { dropping: false };
                }
                KeyCode::Esc => return self.screen = Screen::Quit,
                _ => return,
            },
            Mode::Combat(_) => match key {
                KeyCode::Char('a') => Intent::Attack,
                KeyCode::Char('d') => Intent::Defend,
                KeyCode::Char('f') => Intent::Flee,
                KeyCode::Char('1') => Intent::Peek,
                KeyCode::Char('2') => return self.choosing = Some(Verb::Pin),
                KeyCode::Char('3') => return self.choosing = Some(Verb::Swap),
                KeyCode::Char('i') => return self.screen = Screen::Bag { dropping: false },
                KeyCode::Esc => return self.screen = Screen::Quit,
                _ => return,
            },
            Mode::Menu(_) => match key {
                KeyCode::Char(c @ '1'..='9') => Intent::Choose(c as usize - '1' as usize),
                KeyCode::Esc => Intent::Cancel,
                _ => return,
            },
            Mode::Escheat => return self.done = matches!(key, KeyCode::Char('q') | KeyCode::Esc),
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
                    " arrows/hjkl move  e interact  . wait  i bag  Tab memory  F1 help  Esc quit".into()
                }
                Mode::Combat(_) => " choose an action   Tab memory  F1 help".into(),
                Mode::Menu(_) => " press a number   Esc leave (where leaving is permitted)".into(),
                Mode::Escheat => " q quit".into(),
            },
        }
    }
}
