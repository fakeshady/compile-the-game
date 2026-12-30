mod app;
mod assets;
mod audio;
mod headless;
mod ui;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use clap::{Parser, Subcommand};
use ratatui::crossterm::event::{self, Event, KeyEventKind};

use crate::app::App;
use crate::audio::Audio;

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
        /// Print the last frame.
        #[arg(long)]
        frame: bool,
        /// Print the state hash.
        #[arg(long)]
        hash: bool,
    },
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let content = assets::content()?;
    if let Some(Command::Headless { keys, frame, hash }) = cli.command {
        let mut app = App::new(content, cli.seed.unwrap_or(1));
        for key in headless::parse_keys(&keys)? {
            app.key(key);
        }
        if frame {
            print!("{}", headless::frame(&app)?);
        }
        if hash {
            println!("{:016x}", app.world.state_hash());
        }
        return Ok(());
    }
    let clock = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
    let app = App::new(content, cli.seed.unwrap_or(clock));
    let song = ce_synth::Song::parse(112, assets::TITLE_SONG).map_err(anyhow::Error::msg)?;
    let audio = (!cli.mute).then(|| Audio::open(song));
    run(app, audio)
}

fn run(mut app: App, audio: Option<Audio>) -> anyhow::Result<()> {
    // `run` enters raw mode and the alternate screen, and restores both even on panic.
    ratatui::run(|terminal| {
        let mut dirty = true;
        while !app.done {
            if dirty {
                terminal.draw(|f| ui::draw(f, &app))?;
            }
            dirty = app.tick();
            if !event::poll(Duration::from_millis(33))? {
                continue;
            }
            match event::read()? {
                // Windows reports key releases too; acting on them would double every key.
                Event::Key(key) if key.kind != KeyEventKind::Release => app.key(key.code),
                Event::Resize(..) => {}
                _ => continue,
            }
            dirty = true;
            if let Some(audio) = &audio {
                audio.set_corruption(app.leaks());
            }
        }
        Ok(())
    })
}
