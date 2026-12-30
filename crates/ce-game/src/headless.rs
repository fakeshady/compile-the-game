//! Plays the game without a terminal, so agents and tests can see what it looks like.

use std::fmt::Write;

use anyhow::{Context, bail};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::KeyCode;
use ratatui::style::Color;

use crate::app::{App, Screen};
use crate::ui;

/// "right*12 e tab" -> keys. Single characters stand for themselves.
pub fn parse_keys(text: &str) -> anyhow::Result<Vec<KeyCode>> {
    let mut keys = Vec::new();
    for token in text.split_whitespace() {
        let (name, count) = match token.split_once('*') {
            Some((name, n)) => (name, n.parse().with_context(|| format!("bad repeat in {token}"))?),
            None => (token, 1),
        };
        let key = match name {
            "up" => KeyCode::Up,
            "down" => KeyCode::Down,
            "left" => KeyCode::Left,
            "right" => KeyCode::Right,
            "tab" => KeyCode::Tab,
            "esc" => KeyCode::Esc,
            "enter" => KeyCode::Enter,
            "space" => KeyCode::Char(' '),
            "pgup" => KeyCode::PageUp,
            "pgdn" => KeyCode::PageDown,
            "f1" => KeyCode::F(1),
            _ if name.chars().count() == 1 => KeyCode::Char(name.chars().next().expect("one char")),
            _ => bail!("unknown key {name}"),
        };
        keys.extend(std::iter::repeat_n(key, count));
    }
    Ok(keys)
}

/// For looking at a zone without playing up to it.
pub fn jump(app: &mut App, zone: usize) -> anyhow::Result<()> {
    let at = zone.checked_sub(1).and_then(|z| {
        let find = |glyph| app.world.content.find(z, glyph);
        find('@').or_else(|| find('<')).map(|pos| (z, pos))
    });
    let Some((zone, pos)) = at else { bail!("there is no zone {zone}") };
    (app.world.zone, app.world.pos) = (zone, pos);
    app.screen = Screen::Play;
    Ok(())
}

pub fn frame(app: &App) -> anyhow::Result<String> {
    let mut terminal = Terminal::new(TestBackend::new(ui::W, ui::H))?;
    terminal.draw(|f| ui::draw(f, app))?;
    let buf = terminal.backend().buffer();
    Ok(ui::to_text(buf, buf.area))
}

/// The same frame with 24-bit colour escapes.
pub fn ansi(app: &App) -> anyhow::Result<String> {
    let mut terminal = Terminal::new(TestBackend::new(ui::W, ui::H))?;
    terminal.draw(|f| ui::draw(f, app))?;
    let buf = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..ui::H {
        for x in 0..ui::W {
            let cell = &buf[(x, y)];
            for (layer, color) in [(38, cell.fg), (48, cell.bg)] {
                if let Color::Rgb(r, g, b) = color {
                    write!(out, "\x1b[{layer};2;{r};{g};{b}m")?;
                }
            }
            out.push_str(cell.symbol());
        }
        out.push_str("\x1b[0m\n");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets;

    fn play(keys: &str) -> String {
        let mut app = App::new(assets::content().unwrap(), 1);
        let mut last = frame(&app).unwrap();
        for key in parse_keys(keys).unwrap() {
            app.key(key);
            last = frame(&app).unwrap();
            assert!(last.bytes().all(|b| b == b'\n' || (0x20..0x7f).contains(&b)), "non-ASCII:\n{last}");
            assert!(last.lines().all(|l| l.len() <= 80) && last.lines().count() == 24, "bad size:\n{last}");
        }
        last
    }

    const TO_GOOSE: &str = "space down*2 right*12 down*3 right*9 down*2 e";
    const GOOSE_TO_RING: &str = "up*2 left*9 up*3 right*18 up*4 right*3";

    #[test]
    fn title() {
        insta::assert_snapshot!(play(""));
    }

    #[test]
    fn first_steps() {
        insta::assert_snapshot!(play("space down*2 right*4"));
    }

    #[test]
    fn talking_to_the_goose() {
        insta::assert_snapshot!(play(TO_GOOSE));
    }

    #[test]
    fn the_goose_leak() {
        insta::assert_snapshot!(play(&format!("{TO_GOOSE} {GOOSE_TO_RING}")));
    }

    #[test]
    fn memory_after_the_goose_leak() {
        insta::assert_snapshot!(play(&format!("{TO_GOOSE} {GOOSE_TO_RING} tab")));
    }

    #[test]
    fn combat_after_peeking() {
        insta::assert_snapshot!(play(&format!("{TO_GOOSE} {GOOSE_TO_RING} .*70 1")));
    }

    #[test]
    fn overlays_render() {
        for keys in ["space f1", "space i", "space esc", "space tab pgdn*8", "space tab pgup*7"] {
            play(keys);
        }
    }
}
