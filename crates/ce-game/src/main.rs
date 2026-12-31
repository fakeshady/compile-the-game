#![cfg_attr(feature = "package", windows_subsystem = "windows")]

mod app;
mod assets;
mod audio;
mod canvas;
mod headless;
mod icon;
mod save;
mod scene;
mod sprites;

use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ce_core::bot::{self, Bot};
use ce_core::world::Dir;
use clap::{Parser, Subcommand};
use minifb::{CursorStyle, KeyRepeat, MouseButton, MouseMode, Scale, ScaleMode, Window, WindowOptions};

use crate::app::{App, Click, Key, Screen};
use crate::audio::Audio;
use crate::scene::View;

const FRAME: Duration = Duration::from_millis(33);

#[derive(Parser)]
#[command(name = "ce-game", about = "Compile Error: Inheritance. A dark comedy RPG about pointers.")]
struct Cli {
    /// Play a fixed seed instead of a random one.
    #[arg(long, global = true)]
    seed: Option<u64>,
    /// No sound.
    #[arg(long)]
    mute: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Let bots play whole games, and print the balance report.
    Sim {
        #[arg(long, default_value_t = 500)]
        runs: u64,
    },
    /// Write the goose as a Windows icon file.
    #[command(hide = true)]
    Icon { file: PathBuf },
    /// Run without a window, for tests and agents.
    Headless {
        /// For example "space s*2 d*12 e tab click:300,120 back"
        #[arg(long, default_value = "")]
        keys: String,
        /// Start in this zone (1 is the first) instead of at the title.
        #[arg(long)]
        zone: Option<usize>,
        /// Start in a fight with this enemy, by its id in actors.ron.
        #[arg(long)]
        fight: Option<String>,
        /// That enemy has 1 HP, to see what happens after it.
        #[arg(long)]
        weak: bool,
        /// Save the last screen as a PNG.
        #[arg(long)]
        png: Option<PathBuf>,
        /// Animation frames to run before the picture is taken.
        #[arg(long, default_value_t = 3)]
        ticks: u32,
        /// Print the message log.
        #[arg(long)]
        log: bool,
        /// Print the state hash.
        #[arg(long)]
        hash: bool,
    },
}

fn main() -> anyhow::Result<()> {
    if cfg!(feature = "package") {
        // Without a console, a crash would otherwise leave no trace at all.
        std::panic::set_hook(Box::new(|crash| leave_a_note(&crash.to_string())));
    }
    start().inspect_err(|e| {
        if cfg!(feature = "package") {
            leave_a_note(&format!("{e:?}"));
        }
    })
}

fn leave_a_note(problem: &str) {
    let _ = std::fs::write(std::env::temp_dir().join("ce-game-error.txt"), problem);
}

fn start() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let content = assets::content()?;
    if let Some(Command::Headless { keys, zone, fight, weak, png, ticks, log, hash }) = cli.command {
        let mut app = App::new(content, cli.seed.unwrap_or(1));
        if let Some(n) = zone {
            headless::jump(&mut app, n)?;
        }
        if let Some(id) = fight {
            headless::pick_fight(&mut app, &id, weak)?;
        }
        headless::play(&mut app, &headless::parse_keys(&keys)?)?;
        if let Some(path) = png {
            std::fs::write(path, headless::picture(&mut app, ticks)?.canvas.png()?)?;
        }
        if log {
            println!("{}", app.log.join("\n"));
        }
        if hash {
            println!("{:016x}", app.world.state_hash());
        }
        return Ok(());
    }
    if let Some(Command::Icon { file }) = cli.command {
        std::fs::write(file, icon::ico(sprites::Sheet::load()?.get("goose"))?)?;
        return Ok(());
    }
    if let Some(Command::Sim { runs }) = cli.command {
        report(&content, runs);
        return Ok(());
    }
    let clock = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
    let mut app = App::new(content, cli.seed.unwrap_or(clock)).with_save(save::Slot::default_location());
    let audio = if cli.mute { None } else { Some(Audio::open(assets::songs()?)) };
    if let Some(problem) = audio.as_ref().and_then(|a| a.problem.clone()) {
        app.notice = problem;
    }
    run(app, audio)
}

fn report(content: &std::sync::Arc<ce_core::content::Content>, runs: u64) {
    for bot in [Bot::Careful, Bot::Greedy, Bot::Random] {
        let s = bot::simulate(content, bot, runs);
        println!("{bot:?}: {} of {} finished, median heir {}", s.finished, s.runs, s.heirs);
        println!("  stuck: {} {:?}", s.stuck.len(), s.stuck.first());
        if bot != Bot::Random {
            let rounds: Vec<String> =
                s.rounds.iter().map(|(n, r, b)| format!("{n}{} {r}", if *b { "*" } else { "" })).collect();
            println!("  median rounds (* boss): {}", rounds.join(", "));
            for (who, n) in s.deaths.iter().take(12) {
                println!("  {n:>5} deaths to {who}");
            }
        }
    }
}

fn translate(key: minifb::Key) -> Option<Key> {
    use minifb::Key as K;
    Some(match key {
        K::Up => Key::Up,
        K::Down => Key::Down,
        K::Left => Key::Left,
        K::Right => Key::Right,
        K::Tab => Key::Tab,
        K::Escape => Key::Esc,
        K::Enter | K::NumPadEnter => Key::Enter,
        K::PageUp => Key::PageUp,
        K::PageDown => Key::PageDown,
        K::F1 => Key::Help,
        K::Space => Key::Char(' '),
        K::Period => Key::Char('.'),
        K::Minus | K::NumPadMinus => Key::Char('-'),
        K::Equal | K::NumPadPlus => Key::Char('+'),
        K::Key1 | K::NumPad1 => Key::Char('1'),
        K::Key2 | K::NumPad2 => Key::Char('2'),
        K::Key3 | K::NumPad3 => Key::Char('3'),
        K::Key4 | K::NumPad4 => Key::Char('4'),
        K::Key5 | K::NumPad5 => Key::Char('5'),
        K::Key6 | K::NumPad6 => Key::Char('6'),
        K::Key7 | K::NumPad7 => Key::Char('7'),
        K::Key8 | K::NumPad8 => Key::Char('8'),
        K::Key9 | K::NumPad9 => Key::Char('9'),
        K::A => Key::Char('a'),
        K::D => Key::Char('d'),
        K::E => Key::Char('e'),
        K::I => Key::Char('i'),
        K::J => Key::Char('j'),
        K::M => Key::Char('m'),
        K::R => Key::Char('r'),
        K::S => Key::Char('s'),
        K::W => Key::Char('w'),
        _ => return None,
    })
}

/// Window coordinates to canvas pixels. The picture is centred, with bars if the shape is wrong.
fn to_canvas((mx, my): (f32, f32), (ww, wh): (usize, usize)) -> Option<(i32, i32)> {
    let (ww, wh, w, h) = (ww as f32, wh as f32, canvas::W as f32, canvas::H as f32);
    let scale = (ww / w).min(wh / h);
    let x = ((mx - (ww - w * scale) / 2.0) / scale).floor();
    let y = ((my - (wh - h * scale) / 2.0) / scale).floor();
    ((0.0..w).contains(&x) && (0.0..h).contains(&y)).then_some((x as i32, y as i32))
}

fn run(mut app: App, audio: Option<Audio>) -> anyhow::Result<()> {
    let options = WindowOptions {
        resize: true,
        scale: Scale::X2,
        scale_mode: ScaleMode::AspectRatioStretch,
        ..WindowOptions::default()
    };
    let (w, h) = (canvas::W as usize, canvas::H as usize);
    let mut window = Window::new("Compile Error: Inheritance", w, h, options)?;
    icon::show(&mut window);
    window.set_target_fps(60);
    let mut view = View::new(&app)?;
    let mut next = Instant::now();
    let mut mouse = (None, false, false);
    // Directions being held, oldest first. The newest one wins.
    let mut held: Vec<Dir> = Vec::new();
    while !app.done {
        if !window.is_open() {
            // Closing the window is a perfectly good way to leave.
            app.leave();
            break;
        }
        let now = Instant::now();
        if now >= next {
            app.tick();
            app.pace();
            view.tick(&app);
            // Measured from when it was due, or steps would come at uneven intervals.
            next = (next + FRAME).max(now);
        }
        let fresh: Vec<Key> =
            window.get_keys_pressed(KeyRepeat::No).into_iter().filter_map(translate).collect();
        for key in fresh {
            match key.direction() {
                Some(dir) if app.exploring() => {
                    held.retain(|&d| d != dir);
                    held.push(dir);
                    app.press(dir);
                }
                _ => app.key(key),
            }
        }
        let down = window.get_keys();
        held.retain(|&d| down.iter().any(|&k| translate(k).and_then(Key::direction) == Some(d)));
        if !window.is_active() {
            // Another window will get the key-up, so nothing counts as held any more.
            held.clear();
        }
        app.hold(held.last().copied());
        // The left button acts when pressed. Holding it does nothing more.
        let at = window.get_unscaled_mouse_pos(MouseMode::Discard);
        let at = at.and_then(|p| to_canvas(p, window.get_size()));
        let (left, right) =
            (window.get_mouse_down(MouseButton::Left), window.get_mouse_down(MouseButton::Right));
        let under = at.and_then(|p| view.at(p));
        if at != mouse.0 {
            app.point_at(under);
        }
        if left
            && !mouse.1
            && let Some(what) = under
        {
            app.click(what);
        }
        if right && !mouse.2 {
            app.back();
        }
        mouse = (at, left, right);
        if let Some((_, turn)) = window.get_scroll_wheel()
            && matches!(app.screen, Screen::Memory { .. })
        {
            app.key(if turn > 0.0 { Key::PageUp } else { Key::PageDown });
        }
        window.set_cursor_style(match under {
            Some(Click::Tile(_)) => CursorStyle::Crosshair,
            _ => CursorStyle::Arrow,
        });
        if let Some(audio) = &audio {
            audio.update(app.track(), app.leaks(), app.volume());
            if let Some(effect) = app.sound.take() {
                audio.play(effect);
            }
        }
        view.draw(&app);
        window.update_with_buffer(&view.canvas.px, w, h)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::to_canvas;

    #[test]
    fn the_mouse_lands_on_the_right_pixel_in_any_window() {
        assert_eq!(to_canvas((0.0, 0.0), (1280, 720)), Some((0, 0)));
        assert_eq!(to_canvas((1279.0, 719.0), (1280, 720)), Some((639, 359)));
        // Bars left and right, then above and below.
        assert_eq!(to_canvas((99.0, 10.0), (1480, 720)), None);
        assert_eq!(to_canvas((100.0, 10.0), (1480, 720)), Some((0, 5)));
        assert_eq!(to_canvas((640.0, 410.0), (1280, 820)), Some((320, 180)));
        assert_eq!(to_canvas((640.0, 40.0), (1280, 820)), None);
    }
}
