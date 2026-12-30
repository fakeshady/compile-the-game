mod app;
mod assets;
mod audio;
mod canvas;
mod headless;
mod save;
mod scene;
mod sprites;

use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clap::{Parser, Subcommand};
use minifb::{KeyRepeat, Scale, ScaleMode, Window, WindowOptions};

use crate::app::{App, Key};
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
    /// Run without a window, for tests and agents.
    Headless {
        /// For example "space down*2 right*12 e tab"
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
        for key in headless::parse_keys(&keys)? {
            app.key(key);
        }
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
    let clock = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
    let mut app = App::new(content, cli.seed.unwrap_or(clock)).with_save(save::Slot::default_location());
    let audio = if cli.mute { None } else { Some(Audio::open(assets::songs()?)) };
    if let Some(problem) = audio.as_ref().and_then(|a| a.problem.clone()) {
        app.notice = problem;
    }
    run(app, audio)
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
        K::A => Key::Char('a'),
        K::C => Key::Char('c'),
        K::D => Key::Char('d'),
        K::E => Key::Char('e'),
        K::F => Key::Char('f'),
        K::H => Key::Char('h'),
        K::I => Key::Char('i'),
        K::J => Key::Char('j'),
        K::K => Key::Char('k'),
        K::L => Key::Char('l'),
        K::M => Key::Char('m'),
        K::N => Key::Char('n'),
        K::Q => Key::Char('q'),
        K::R => Key::Char('r'),
        K::X => Key::Char('x'),
        K::Y => Key::Char('y'),
        _ => return None,
    })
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
    window.set_target_fps(60);
    let mut view = View::new(&app)?;
    let mut next = Instant::now();
    while !app.done {
        if !window.is_open() {
            // Closing the window is a perfectly good way to leave.
            app.leave();
            break;
        }
        let now = Instant::now();
        if now >= next {
            app.tick();
            view.tick(&app);
            next = now + FRAME;
        }
        for key in window.get_keys_pressed(KeyRepeat::Yes).into_iter().filter_map(translate) {
            // Only walking repeats while held: nobody should attack or choose twice by accident.
            let walking = matches!(key, Key::Up | Key::Down | Key::Left | Key::Right);
            if walking
                || window.get_keys_pressed(KeyRepeat::No).into_iter().filter_map(translate).any(|k| k == key)
            {
                app.key(key);
            }
        }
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
