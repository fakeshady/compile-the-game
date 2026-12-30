//! Four-voice chiptune synth. Pure: no devices, no threads, no clocks.

pub const SAMPLE_RATE: u32 = 44_100;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wave {
    Pulse(f32),
    Triangle,
    Noise,
}

/// "C-4", "F#3" -> Hz. "---" (rest) and "..." (hold) are handled by the sequencer.
pub fn note_hz(name: &str) -> Option<f32> {
    let b = name.as_bytes();
    if b.len() != 3 {
        return None;
    }
    let semitone = match (b[0], b[1]) {
        (b'C', b'-') => 0,
        (b'C', b'#') => 1,
        (b'D', b'-') => 2,
        (b'D', b'#') => 3,
        (b'E', b'-') => 4,
        (b'F', b'-') => 5,
        (b'F', b'#') => 6,
        (b'G', b'-') => 7,
        (b'G', b'#') => 8,
        (b'A', b'-') => 9,
        (b'A', b'#') => 10,
        (b'B', b'-') => 11,
        _ => return None,
    };
    let octave = (b[2] as char).to_digit(10)? as i32;
    let midi = (octave + 1) * 12 + semitone;
    Some(440.0 * 2f32.powf((midi - 69) as f32 / 12.0))
}

#[derive(Clone, Debug)]
pub struct Voice {
    pub wave: Wave,
    pub hz: f32,
    pub gain: f32,
    pub decay: f32,
    phase: f32,
    env: f32,
    lfsr: u16,
}

impl Voice {
    pub fn new(wave: Wave, gain: f32, decay: f32) -> Self {
        Self { wave, hz: 0.0, gain, decay, phase: 0.0, env: 0.0, lfsr: 1 }
    }

    pub fn trigger(&mut self, hz: f32) {
        self.hz = hz;
        self.env = 1.0;
    }
    pub fn release(&mut self) {
        self.env = 0.0;
    }

    pub fn next_sample(&mut self) -> f32 {
        self.phase += self.hz / SAMPLE_RATE as f32;
        if self.phase >= 1.0 {
            self.phase = self.phase.fract();
            // 15-bit LFSR, clocked once per period, like the NES noise channel.
            let bit = (self.lfsr ^ (self.lfsr >> 1)) & 1;
            self.lfsr = (self.lfsr >> 1) | (bit << 14);
        }
        let raw = match self.wave {
            Wave::Pulse(duty) => {
                if self.phase < duty {
                    1.0
                } else {
                    -1.0
                }
            }
            // 16 amplitude levels: the audible stair-steps are the point.
            Wave::Triangle => ((1.0 - 4.0 * (self.phase - 0.5).abs()) * 7.5).round() / 7.5,
            Wave::Noise => {
                if self.lfsr & 1 == 0 {
                    1.0
                } else {
                    -1.0
                }
            }
        };
        let out = raw * self.env * self.gain;
        self.env = (self.env - self.decay / SAMPLE_RATE as f32).max(0.0);
        out
    }
}

/// Text tracker: one line per row, four columns (pulse A, pulse B, triangle, noise).
pub struct Song {
    rows: Vec<[Cell; 4]>,
    samples_per_row: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Cell {
    Note(f32),
    Rest,
    Hold,
}

impl Song {
    /// Rows, plus three header lines: `bpm 112`, `pattern A` and `order A A B`.
    /// `bpm` counts quarter notes; one row is a sixteenth. Without `order`, patterns play as written.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut bpm = 0;
        let mut order: Vec<String> = Vec::new();
        let mut patterns: Vec<(String, Vec<[Cell; 4]>)> = vec![(String::new(), Vec::new())];
        for (n, line) in text.lines().enumerate() {
            let words: Vec<&str> = line.split(';').next().unwrap_or("").split_whitespace().collect();
            let at = |what: String| format!("line {}: {what}", n + 1);
            match words[..] {
                [] => {}
                ["bpm", v] => bpm = v.parse().map_err(|_| at(format!("bad bpm `{v}`")))?,
                ["pattern", name] => patterns.push((name.into(), Vec::new())),
                ["order", ref names @ ..] => order = names.iter().map(|s| (*s).to_owned()).collect(),
                _ => {
                    let cells = words.iter().map(|&c| match c {
                        "---" => Ok(Cell::Rest),
                        "..." => Ok(Cell::Hold),
                        _ => note_hz(c).map(Cell::Note).ok_or_else(|| at(format!("bad note `{c}`"))),
                    });
                    let cells = cells.collect::<Result<Vec<_>, _>>()?;
                    let row = cells.try_into().map_err(|_| at("need 4 columns".into()))?;
                    patterns.last_mut().expect("starts with one").1.push(row);
                }
            }
        }
        let mut rows = Vec::new();
        if order.is_empty() {
            rows = patterns.into_iter().flat_map(|p| p.1).collect();
        } else {
            for name in &order {
                let found = patterns.iter().find(|p| p.0 == *name);
                rows.extend(&found.ok_or(format!("order names a missing pattern `{name}`"))?.1);
            }
        }
        if rows.is_empty() || bpm == 0 {
            return Err("empty song or no bpm".into());
        }
        Ok(Self { rows, samples_per_row: SAMPLE_RATE * 60 / bpm / 4 })
    }

    pub fn loop_samples(&self) -> usize {
        self.rows.len() * self.samples_per_row as usize
    }
}

pub struct Player {
    song: Song,
    voices: [Voice; 4],
    row: usize,
    tick: u32,
    corruption: u8,
}

impl Player {
    pub fn new(song: Song) -> Self {
        let voices = [
            Voice::new(Wave::Pulse(0.25), 0.20, 2.5),
            Voice::new(Wave::Pulse(0.50), 0.14, 3.5),
            Voice::new(Wave::Triangle, 0.30, 1.2),
            Voice::new(Wave::Noise, 0.10, 14.0),
        ];
        Self { song, voices, row: 0, tick: 0, corruption: 0 }
    }

    /// Back to the first note, with the voices silent.
    pub fn rewind(&mut self) {
        (self.row, self.tick) = (0, 0);
        for v in &mut self.voices {
            (v.hz, v.phase, v.env, v.lfsr) = (0.0, 0.0, 0.0, 1);
        }
    }

    /// 0..=6: how many of the hero's six stat pointers are not their own.
    pub fn set_corruption(&mut self, leaked: u8) {
        self.corruption = leaked.min(6);
    }

    /// Pointer leaks reach the band too: voices start reading each other's columns.
    fn column_for(&self, voice: usize) -> usize {
        match (self.corruption, voice) {
            (2.., 0) => 1,
            (2.., 1) => 0,
            _ => voice,
        }
    }
}

impl Iterator for Player {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.tick == 0 {
            // Six leaks: every eighth row is off by one.
            let slip = usize::from(self.corruption >= 6 && self.row % 8 == 7);
            let row = self.song.rows[(self.row + slip) % self.song.rows.len()];
            let detune = 1.0 + 0.004 * self.corruption as f32;
            for v in 0..4 {
                let mut cell = row[self.column_for(v)];
                // Four leaks: the bass also reads pulse B's column, two octaves down.
                if v == 2 && self.corruption >= 4 && matches!(cell, Cell::Hold) {
                    cell = if let Cell::Note(hz) = row[1] { Cell::Note(hz / 4.0) } else { cell };
                }
                match cell {
                    Cell::Note(hz) => self.voices[v].trigger(if v == 1 { hz * detune } else { hz }),
                    Cell::Rest => self.voices[v].release(),
                    Cell::Hold => {}
                }
            }
            self.row = (self.row + 1) % self.song.rows.len();
        }
        self.tick = (self.tick + 1) % self.song.samples_per_row;
        Some(self.voices.iter_mut().map(Voice::next_sample).sum::<f32>().clamp(-1.0, 1.0))
    }
}

/// Sound effects, quietest news first. When several happen at once the last one listed wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Effect {
    Page,
    Denied,
    Heal,
    Honk,
    Hit,
    Hurt,
    Leak,
    LevelUp,
    Death,
}

impl Effect {
    pub const ALL: [Effect; 9] = [
        Self::Page,
        Self::Denied,
        Self::Heal,
        Self::Honk,
        Self::Hit,
        Self::Hurt,
        Self::Leak,
        Self::LevelUp,
        Self::Death,
    ];

    /// Wave, then notes as (start Hz, end Hz, milliseconds). At most 400 ms in all.
    fn score(self) -> (Wave, &'static [(f32, f32, u32)]) {
        match self {
            Self::Page => (Wave::Noise, &[(9000.0, 5000.0, 45)]),
            Self::Denied => (Wave::Pulse(0.5), &[(150.0, 150.0, 60), (110.0, 110.0, 90)]),
            Self::Heal => (Wave::Triangle, &[(523.0, 523.0, 70), (659.0, 659.0, 70), (784.0, 784.0, 120)]),
            Self::Honk => (Wave::Pulse(0.25), &[(330.0, 290.0, 90), (300.0, 230.0, 160)]),
            Self::Hit => (Wave::Noise, &[(12000.0, 2000.0, 110)]),
            Self::Hurt => (Wave::Pulse(0.5), &[(240.0, 70.0, 180)]),
            Self::Leak => (Wave::Pulse(0.25), &[(440.0, 880.0, 160), (880.0, 440.0, 200)]),
            Self::LevelUp => (
                Wave::Pulse(0.5),
                &[(440.0, 440.0, 80), (554.0, 554.0, 80), (659.0, 659.0, 80), (880.0, 880.0, 160)],
            ),
            Self::Death => (Wave::Triangle, &[(330.0, 311.0, 130), (247.0, 233.0, 130), (165.0, 82.0, 140)]),
        }
    }
}

/// Plays one effect at a time, then silence.
pub struct EffectPlayer {
    voice: Voice,
    notes: &'static [(f32, f32, u32)],
    tick: u32,
}

impl Default for EffectPlayer {
    fn default() -> Self {
        Self { voice: Voice::new(Wave::Noise, 0.28, 3.0), notes: &[], tick: 0 }
    }
}

impl EffectPlayer {
    pub fn play(&mut self, effect: Effect) {
        let (wave, notes) = effect.score();
        self.voice = Voice::new(wave, 0.28, 3.0);
        (self.notes, self.tick) = (notes, 0);
    }

    pub fn is_playing(&self) -> bool {
        !self.notes.is_empty()
    }

    pub fn next_sample(&mut self) -> f32 {
        let Some(&(from, to, ms)) = self.notes.first() else { return 0.0 };
        let length = ms * SAMPLE_RATE / 1000;
        if self.tick == 0 {
            self.voice.trigger(from);
        }
        self.voice.hz = from + (to - from) * self.tick as f32 / length as f32;
        self.tick += 1;
        // Fade out the last few milliseconds, so notes do not click.
        let fade = ((length - self.tick) as f32 / 200.0).min(1.0);
        if self.tick >= length {
            (self.notes, self.tick) = (&self.notes[1..], 0);
        }
        self.voice.next_sample() * fade
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TITLE: &str = include_str!("../../ce-game/assets/music/title.trk");

    #[test]
    fn a4_is_440() {
        assert!((note_hz("A-4").unwrap() - 440.0).abs() < 0.01);
        assert_eq!(note_hz("H-4"), None);
    }

    #[test]
    fn title_is_audible_deterministic_and_never_clips() {
        let render = |leaks| {
            let song = Song::parse(TITLE).unwrap();
            let len = song.loop_samples();
            let mut p = Player::new(song);
            p.set_corruption(leaks);
            p.take(len).collect::<Vec<f32>>()
        };
        let clean = render(0);
        assert_eq!(clean, render(0));
        assert_ne!(clean, render(3));
        let peak = clean.iter().fold(0f32, |m, s| m.max(s.abs()));
        let rms = (clean.iter().map(|s| s * s).sum::<f32>() / clean.len() as f32).sqrt();
        assert!(peak < 1.0, "peak {peak}");
        assert!(rms > 0.05, "rms {rms}");
        eprintln!(
            "rows={} secs={:.1} peak={peak:.2} rms={rms:.2}",
            clean.len(),
            clean.len() as f32 / 44100.0
        );
    }

    #[test]
    fn errors_name_the_line() {
        assert!(Song::parse("bpm 120\nC-4 --- ---").err().unwrap().contains("line 2"));
    }

    #[test]
    fn effects_are_short_audible_and_end_in_silence() {
        for effect in Effect::ALL {
            let mut p = EffectPlayer::default();
            p.play(effect);
            let (mut n, mut peak) = (0, 0f32);
            while p.is_playing() {
                peak = peak.max(p.next_sample().abs());
                n += 1;
            }
            assert!(n <= SAMPLE_RATE * 4 / 10, "{effect:?} lasts {n} samples");
            assert!((0.05..0.6).contains(&peak), "{effect:?} peaks at {peak}");
            assert_eq!(p.next_sample(), 0.0);
        }
    }
}
