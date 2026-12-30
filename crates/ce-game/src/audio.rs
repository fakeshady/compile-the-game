use std::num::NonZero;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::time::Duration;

use ce_synth::{Effect, EffectPlayer, Player, SAMPLE_RATE, Song};
use rodio::{DeviceSinkBuilder, MixerDeviceSink, Source};

/// Shared with the audio thread. Atomics only: the callback must never wait.
struct Controls {
    corruption: AtomicU8,
    track: AtomicUsize,
    volume: AtomicU8,
    /// Position in `Effect::ALL` plus one; 0 when there is nothing new to play.
    effect: AtomicU8,
}

struct ChipSource {
    players: Vec<Player>,
    controls: Arc<Controls>,
    playing: usize,
    fade: f32,
    volume: f32,
    n: u32,
    effects: EffectPlayer,
    /// Music dips under sound effects.
    duck: f32,
}

const FADE_STEP: f32 = 1.0 / (SAMPLE_RATE as f32 * 0.15);

impl Iterator for ChipSource {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if self.n.is_multiple_of(256) {
            self.volume = f32::from(self.controls.volume.load(Ordering::Relaxed)) / 10.0;
            let leaks = self.controls.corruption.load(Ordering::Relaxed);
            self.players[self.playing].set_corruption(leaks);
            let asked = self.controls.effect.swap(0, Ordering::Relaxed);
            if let Some(&effect) = usize::from(asked).checked_sub(1).and_then(|n| Effect::ALL.get(n)) {
                self.effects.play(effect);
            }
        }
        self.n = self.n.wrapping_add(1);
        let wanted = self.controls.track.load(Ordering::Relaxed);
        if wanted == self.playing {
            self.fade = (self.fade + FADE_STEP).min(1.0);
        } else {
            self.fade -= FADE_STEP;
            if self.fade <= 0.0 {
                self.fade = 0.0;
                self.playing = wanted;
                self.players[wanted].rewind();
            }
        }
        let floor = if self.effects.is_playing() { 0.7 } else { 1.0 };
        self.duck += (floor - self.duck) * 0.001;
        let music = self.players[self.playing].next()? * self.fade * self.duck;
        Some((music + self.effects.next_sample()).clamp(-1.0, 1.0) * self.volume)
    }
}

impl Source for ChipSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> NonZero<u16> {
        NonZero::<u16>::MIN
    }
    fn sample_rate(&self) -> NonZero<u32> {
        NonZero::new(SAMPLE_RATE).expect("non-zero")
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

pub struct Audio {
    controls: Arc<Controls>,
    tracks: usize,
    _sink: Option<MixerDeviceSink>,
    /// Why there is no sound, if there is none.
    pub problem: Option<String>,
}

impl Audio {
    /// No sound card is not fatal, but the player is told.
    pub fn open(songs: Vec<Song>) -> Self {
        let controls = Arc::new(Controls {
            corruption: AtomicU8::new(0),
            track: AtomicUsize::new(0),
            volume: AtomicU8::new(7),
            effect: AtomicU8::new(0),
        });
        let tracks = songs.len();
        let opened = DeviceSinkBuilder::open_default_sink();
        let problem = opened.as_ref().err().map(|e| format!("No sound: {e}"));
        let sink = opened.ok().map(|mut sink| {
            sink.log_on_drop(false);
            let players = songs.into_iter().map(Player::new).collect();
            let controls = controls.clone();
            sink.mixer().add(ChipSource {
                players,
                controls,
                playing: 0,
                fade: 0.0,
                volume: 0.0,
                n: 0,
                effects: EffectPlayer::default(),
                duck: 1.0,
            });
            sink
        });
        Self { controls, tracks, _sink: sink, problem }
    }

    pub fn update(&self, track: usize, leaks: u8, volume: u8) {
        self.controls.track.store(track.min(self.tracks - 1), Ordering::Relaxed);
        self.controls.corruption.store(leaks, Ordering::Relaxed);
        self.controls.volume.store(volume.min(10), Ordering::Relaxed);
    }

    pub fn play(&self, effect: Effect) {
        self.controls.effect.store(effect as u8 + 1, Ordering::Relaxed);
    }
}
