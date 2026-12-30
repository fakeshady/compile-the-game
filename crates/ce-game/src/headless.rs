//! Plays the game without a window, so agents and tests can see what it looks like.

use anyhow::{Context, bail};

use crate::app::{App, Key, Screen};
use crate::scene::View;

#[derive(Clone, Copy, Debug)]
pub enum Input {
    Key(Key),
    /// Left button, in canvas pixels.
    Click(i32, i32),
    Hover(i32, i32),
    /// Right button.
    Back,
}

/// Feeds input to the game the way the window does. A walk started by a click is finished first.
pub fn play(app: &mut App, inputs: &[Input]) -> anyhow::Result<()> {
    let mut view = View::new(app)?;
    for &input in inputs {
        match input {
            Input::Key(key) => app.key(key),
            Input::Back => app.back(),
            Input::Click(x, y) | Input::Hover(x, y) => {
                for _ in 0..60 {
                    view.tick(app); // let the camera catch up
                }
                view.draw(app);
                let what = view.at((x, y));
                app.point_at(what);
                if let (Input::Click(..), Some(what)) = (input, what) {
                    app.click(what);
                }
                while app.is_walking() {
                    app.stride();
                }
            }
        }
    }
    Ok(())
}

/// "right*12 e tab click:300,120 back" -> input. Single characters stand for themselves.
pub fn parse_keys(text: &str) -> anyhow::Result<Vec<Input>> {
    let mut keys = Vec::new();
    for token in text.split_whitespace() {
        let (name, count) = match token.split_once('*') {
            Some((name, n)) => (name, n.parse().with_context(|| format!("bad repeat in {token}"))?),
            None => (token, 1),
        };
        let point = |at: &str| -> anyhow::Result<(i32, i32)> {
            let (x, y) = at.split_once(',').with_context(|| format!("bad position in {token}"))?;
            Ok((x.parse()?, y.parse()?))
        };
        if let Some(at) = name.strip_prefix("click:") {
            let (x, y) = point(at)?;
            keys.extend(std::iter::repeat_n(Input::Click(x, y), count));
            continue;
        }
        if let Some(at) = name.strip_prefix("hover:") {
            let (x, y) = point(at)?;
            keys.push(Input::Hover(x, y));
            continue;
        }
        if name == "back" {
            keys.push(Input::Back);
            continue;
        }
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
        keys.extend(std::iter::repeat_n(Input::Key(key), count));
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

    fn played(keys: &str) -> App {
        let mut app = App::new(assets::content().unwrap(), 1);
        super::play(&mut app, &parse_keys(keys).unwrap()).unwrap();
        app
    }

    const TO_GOOSE: &str = "space down*2 right*12 down*3 right*9 down*2 e";
    const GOOSE_TO_RING: &str = "up*2 left*9 up*3 right*18 up*4 right*3";

    #[test]
    fn the_goose_route_by_keyboard() {
        let app = played(&format!("{TO_GOOSE} {GOOSE_TO_RING}"));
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
            "space j".into(),
            "space hover:200,120".into(),
            "space tab pgup*7".into(),
            TO_GOOSE.into(),
            ring.clone(),
            format!("{ring} .*70 5"),
            format!("{ring} .*70 1"),
            "space down*2 right*30 up*4 right*3 .*70 2*30".into(),
        ];
        let mut pictures = Vec::new();
        for keys in &screens {
            let draw = || picture(&mut played(keys), 3).unwrap().canvas.px;
            let px = draw();
            assert_eq!(px, draw(), "{keys}: not repeatable");
            let colours: std::collections::BTreeSet<_> = px.iter().collect();
            assert!(colours.len() > 5, "{keys}: nearly blank");
            assert!(!pictures.contains(&px), "{keys}: same as an earlier screen");
            pictures.push(px);
        }
    }

    #[test]
    fn wasd_and_arrows_are_the_same() {
        let arrows = played(&format!("{TO_GOOSE} {GOOSE_TO_RING}"));
        let letters = format!("{TO_GOOSE} {GOOSE_TO_RING}")
            .replace("up", "w")
            .replace("down", "s")
            .replace("left", "a")
            .replace("right", "d");
        assert_eq!(arrows.world.state_hash(), played(&letters).world.state_hash());
    }

    /// The whole opening without touching the keyboard.
    #[test]
    fn the_mouse_is_enough() {
        let mut app = played("click:120,170");
        assert!(matches!(app.screen, Screen::Play), "the title can be clicked");
        // Whatever is standing on a tile, wherever the camera is.
        let click_on = |app: &mut App, at: (i16, i16)| {
            let mut view = View::new(app).unwrap();
            for _ in 0..60 {
                view.tick(app);
            }
            view.draw(app);
            let spot = (0..440)
                .flat_map(|x| (0..240).map(move |y| (x, y)))
                .find(|&p| view.at(p) == Some(crate::app::Click::Tile(at)));
            let (x, y) = spot.expect("on screen");
            super::play(app, &[Input::Click(x, y)]).unwrap();
        };
        click_on(&mut app, (20, 7));
        assert_eq!(app.world.pos, (20, 7));
        let goose = |app: &App| {
            let def = app.world.content.actor("goose").unwrap();
            app.world.entities.iter().find(|e| e.def == def).unwrap().clone()
        };
        let at = goose(&app).pos;
        click_on(&mut app, at);
        assert!(goose(&app).tracking, "clicking the goose talks to it: {}", app.log.join("\n"));
        assert!(app.speech.is_some());
        super::play(&mut app, &parse_keys("j back i back").unwrap()).unwrap();
        assert!(matches!(app.screen, Screen::Play), "the right button backs out");
    }

    /// Holding a key walks at one steady speed, and a tap is one step.
    #[test]
    fn walking_has_a_constant_speed() {
        use crate::app::PACE;
        use ce_core::world::Dir;
        let mut app = played("space s*2 d*2"); // on the way to the corridor's long wall
        let mut steps = Vec::new();
        app.press(Dir::Left);
        for frame in 0..60u32 {
            app.hold(Some(Dir::Left));
            let before = app.world.pos;
            app.tick();
            app.pace();
            if app.world.pos != before {
                steps.push(frame);
            }
        }
        assert!(steps.len() >= 5, "{steps:?}");
        assert!(steps.windows(2).all(|p| p[1] - p[0] == PACE), "uneven: {steps:?}");
        let bumps = app.log.iter().filter(|l| l.contains("load-bearing")).count();
        assert_eq!(bumps, 1, "leaning on a wall says so once");

        app.hold(None);
        // Tapping very quickly is no faster than holding, and one tap is one step.
        let x = app.world.pos.0;
        for _ in 0..4 * PACE {
            app.press(Dir::Right);
            app.tick();
            app.pace();
        }
        assert!(app.world.pos.0 - x <= 5);
        (0..20).for_each(|_| app.pace());
        let x = app.world.pos.0;
        app.press(Dir::Right);
        (0..20).for_each(|_| app.pace());
        assert_eq!(app.world.pos.0, x + 1);
    }

    #[test]
    fn hammering_enter_cannot_choose_an_inheritance() {
        let mut app = played("space");
        let hero = app.world.hero;
        app.world.estate.heap.set_stat(hero, ce_core::heap::Slot::Hp, 0).unwrap();
        super::play(&mut app, &parse_keys("space enter*5 e*5").unwrap()).unwrap();
        assert_eq!(app.world.heir, 1);
        super::play(&mut app, &parse_keys("s s enter").unwrap()).unwrap();
        assert_eq!(app.world.heir, 2);
    }
}
