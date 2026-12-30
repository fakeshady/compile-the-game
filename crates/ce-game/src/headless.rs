//! Plays the game without a window, so agents and tests can see what it looks like.

use anyhow::{Context, bail};

use crate::app::{App, Key, Screen};
use crate::scene::View;

/// "right*12 e tab" -> keys. Single characters stand for themselves.
pub fn parse_keys(text: &str) -> anyhow::Result<Vec<Key>> {
    let mut keys = Vec::new();
    for token in text.split_whitespace() {
        let (name, count) = match token.split_once('*') {
            Some((name, n)) => (name, n.parse().with_context(|| format!("bad repeat in {token}"))?),
            None => (token, 1),
        };
        let key = match name {
            "up" => Key::Up,
            "down" => Key::Down,
            "left" => Key::Left,
            "right" => Key::Right,
            "tab" => Key::Tab,
            "esc" => Key::Esc,
            "enter" => Key::Enter,
            "space" => Key::Char(' '),
            "pgup" => Key::PageUp,
            "pgdn" => Key::PageDown,
            "f1" => Key::Help,
            _ if name.chars().count() == 1 => Key::Char(name.chars().next().expect("one char")),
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

/// For looking at a fight without finding it first.
pub fn pick_fight(app: &mut App, id: &str, weak: bool) -> anyhow::Result<()> {
    let w = &mut app.world;
    let def = w.content.actor(id);
    let Some(foe) = w.entities.iter_mut().find(|e| Some(e.def) == def) else { bail!("nobody called {id}") };
    let addr = foe.addr;
    (foe.zone, foe.pos) = (w.zone, (w.pos.0 + 1, w.pos.1));
    if weak {
        w.estate.heap.set_stat(addr, ce_core::heap::Slot::Hp, 1)?;
    }
    app.screen = Screen::Play;
    app.key(Key::Right);
    Ok(())
}

/// The current screen after `ticks` animation frames.
pub fn picture(app: &mut App, ticks: u32) -> anyhow::Result<View> {
    let mut view = View::new(app)?;
    for _ in 0..ticks {
        app.tick();
        view.tick(app);
    }
    view.draw(app);
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets;

    fn play(keys: &str) -> App {
        let mut app = App::new(assets::content().unwrap(), 1);
        for key in parse_keys(keys).unwrap() {
            app.key(key);
        }
        app
    }

    const TO_GOOSE: &str = "space down*2 right*12 down*3 right*9 down*2 e";
    const GOOSE_TO_RING: &str = "up*2 left*9 up*3 right*18 up*4 right*3";

    #[test]
    fn the_goose_route_by_keyboard() {
        let app = play(&format!("{TO_GOOSE} {GOOSE_TO_RING}"));
        let log = app.log.join("\n");
        assert!(log.contains("your ATK was exchanged with GOOSE's. 6 -> 18"), "{log}");
        assert!(app.beam.is_some() && app.flash > 0 && app.leaks() == 1);
    }

    /// Every screen draws, is not blank, and is the same picture twice.
    #[test]
    fn every_screen_draws() {
        let ring = format!("{TO_GOOSE} {GOOSE_TO_RING}");
        let screens = [
            String::new(),
            "space".into(),
            "space f1".into(),
            "space i".into(),
            "space esc".into(),
            "space tab".into(),
            "space tab pgdn*8".into(),
            "space tab pgup*7".into(),
            TO_GOOSE.into(),
            ring.clone(),
            format!("{ring} .*70 1"),
            format!("{ring} .*70 a"),
            "space down*2 right*30 up*4 right*3 .*70 d*60".into(),
        ];
        let mut pictures = Vec::new();
        for keys in &screens {
            let draw = || picture(&mut play(keys), 3).unwrap().canvas.px;
            let px = draw();
            assert_eq!(px, draw(), "{keys}: not repeatable");
            let colours: std::collections::BTreeSet<_> = px.iter().collect();
            assert!(colours.len() > 5, "{keys}: nearly blank");
            assert!(!pictures.contains(&px), "{keys}: same as an earlier screen");
            pictures.push(px);
        }
    }
}
