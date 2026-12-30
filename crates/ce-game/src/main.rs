mod audio;

use std::time::Duration;

use ratatui::Frame;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind};
use ratatui::symbols::border;
use ratatui::widgets::{Block, Paragraph};

/// House style: every glyph we draw is printable 7-bit ASCII.
const ASCII: border::Set = border::Set {
    top_left: "+",
    top_right: "+",
    bottom_left: "+",
    bottom_right: "+",
    vertical_left: "|",
    vertical_right: "|",
    horizontal_top: "-",
    horizontal_bottom: "-",
};

fn draw(frame: &mut Frame) {
    let body = Paragraph::new(
        "error[E0106]: missing lifetime specifier\n\n  press q to decline the inheritance",
    );
    frame.render_widget(
        body.block(
            Block::bordered()
                .border_set(ASCII)
                .title(" COMPILE ERROR: INHERITANCE "),
        ),
        frame.area(),
    );
}

fn main() -> anyhow::Result<()> {
    let audio = audio::Audio::open(
        ce_synth::Song::parse(112, include_str!("../assets/music/title.trk"))
            .map_err(anyhow::Error::msg)?,
    );
    // `run` enters raw mode + the alternate screen and restores both, even on panic.
    ratatui::run(|terminal| {
        loop {
            terminal.draw(draw)?;
            if !event::poll(Duration::from_millis(33))? {
                continue;
            }
            // Windows reports key release events too; ignoring them prevents double input.
            if let Event::Key(key) = event::read()?
                && key.kind == KeyEventKind::Press
            {
                match key.code {
                    KeyCode::Char('q') => return Ok(()),
                    KeyCode::Char(c) => audio.set_corruption(c.to_digit(10).unwrap_or(0) as u8),
                    _ => {}
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn title_renders_headless() {
        let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
        t.draw(draw).unwrap();
        let cells = t.backend().buffer().content();
        let text: String = cells.iter().map(|c| c.symbol()).collect();
        assert!(text.contains("missing lifetime specifier"));
        assert!(
            text.bytes().all(|b| (0x20..0x7f).contains(&b)),
            "non-ASCII glyph on screen"
        );
    }
}
