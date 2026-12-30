mod app;
mod assets;
mod audio;
mod gfx;
mod headless;
mod save;
mod ui;

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clap::{Parser, Subcommand};
use ratatui::crossterm::event::{self, Event, KeyEventKind};

use crate::app::App;
use crate::audio::Audio;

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
    /// Run without a terminal, for tests and agents.
    Headless {
        /// For example "space down*2 right*12 e tab"
        #[arg(long, default_value = "")]
        keys: String,
        /// Start in this zone (1 is the first) instead of at the title.
        #[arg(long)]
        zone: Option<usize>,
        /// Print the last frame.
        #[arg(long)]
        frame: bool,
        /// Print the last frame in colour, after this many animation frames.
        #[arg(long)]
        ansi: Option<u32>,
        /// Print the state hash.
        #[arg(long)]
        hash: bool,
    },
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let content = assets::content()?;
    if let Some(Command::Headless { keys, zone, frame, ansi, hash }) = cli.command {
        let mut app = App::new(content, cli.seed.unwrap_or(1));
        if let Some(n) = zone {
            headless::jump(&mut app, n)?;
        }
        for key in headless::parse_keys(&keys)? {
            app.key(key);
        }
        if frame {
            print!("{}", headless::frame(&app)?);
        }
        if let Some(ticks) = ansi {
            (0..ticks).for_each(|_| app.tick());
            print!("{}", headless::ansi(&app)?);
        }
        if hash {
            println!("{:016x}", app.world.state_hash());
        }
        return Ok(());
    }
    let clock = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
    let app = App::new(content, cli.seed.unwrap_or(clock)).with_save(save::Slot::default_location());
    let song = ce_synth::Song::parse(112, assets::TITLE_SONG).map_err(anyhow::Error::msg)?;
    let audio = (!cli.mute).then(|| Audio::open(song));
    run(app, audio)
}

fn run(mut app: App, audio: Option<Audio>) -> anyhow::Result<()> {
    // `run` enters raw mode and the alternate screen, and restores both even on panic.
    ratatui::run(|terminal| {
        let mut next = Instant::now();
        while !app.done {
            // Animate at 30 frames a second, but answer key presses straight away.
            let now = Instant::now();
            if now >= next {
                app.tick();
                next = now + FRAME;
            }
            terminal.draw(|f| ui::draw(f, &app))?;
            if !event::poll(next.saturating_duration_since(Instant::now()))? {
                continue;
            }
            // Windows reports key releases too; acting on them would double every key.
            if let Event::Key(key) = event::read()?
                && key.kind != KeyEventKind::Release
            {
                app.key(key.code);
                if let Some(audio) = &audio {
                    audio.set_corruption(app.leaks());
                }
            }
        }
        Ok(())
    })
}
