//! Key presses in, intents out. Shared by the real game and headless mode.

use std::sync::Arc;

use ce_core::content::Content;
use ce_core::heap::{Addr, Slot};
use ce_core::world::{Dir, GameEvent, Intent, Mode, World, slot_name};
use ratatui::crossterm::event::KeyCode;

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
}

const FLASH_FRAMES: u8 = 12; // about 400 ms at 33 ms a frame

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
        }
    }

    /// Returns true if something on screen changed.
    pub fn tick(&mut self) -> bool {
        let was = self.flash;
        self.flash = was.saturating_sub(1);
        was > 0
    }

    fn act(&mut self, intent: Intent) {
        self.fresh = self.log.len();
        self.changed = None;
        for event in self.world.step(intent) {
            match event {
                GameEvent::Say(s) => self.log.push(format!(" > {s}")),
                GameEvent::Alert(s) => self.log.push(format!(" ! {s}")),
                GameEvent::Refused(s) => self.log.push(format!(" - {s}")),
                GameEvent::Leaked(slot) => {
                    self.changed = slot;
                    self.flash = FLASH_FRAMES;
                }
            }
        }
    }

    pub fn key(&mut self, key: KeyCode) {
        match self.screen {
            Screen::Title => match key {
                KeyCode::Char('q') | KeyCode::Esc => self.done = true,
                _ => self.screen = Screen::Play,
            },
            Screen::Quit => match key {
                KeyCode::Char('y') => self.done = true,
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
