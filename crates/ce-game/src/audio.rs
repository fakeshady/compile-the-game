use std::num::NonZero;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use ce_synth::{Player, SAMPLE_RATE, Song};
use rodio::{DeviceSinkBuilder, MixerDeviceSink, Source};

struct ChipSource {
    player: Player,
    corruption: Arc<AtomicU8>,
    n: u32,
}

impl Iterator for ChipSource {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        // Audio callback: no locks, no allocation, no I/O. Poll control state every 256 samples.
        if self.n.is_multiple_of(256) {
            self.player
                .set_corruption(self.corruption.load(Ordering::Relaxed));
        }
        self.n = self.n.wrapping_add(1);
        self.player.next()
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
    corruption: Arc<AtomicU8>,
    _sink: Option<MixerDeviceSink>,
}

impl Audio {
    /// No sound card is not an error. The game must run silently on CI and over SSH.
    pub fn open(song: Song) -> Self {
        let corruption = Arc::new(AtomicU8::new(0));
        let sink = DeviceSinkBuilder::open_default_sink().ok().map(|mut sink| {
            sink.log_on_drop(false); // otherwise rodio prints over the TUI on exit
            sink.mixer().add(ChipSource {
                player: Player::new(song),
                corruption: corruption.clone(),
                n: 0,
            });
            sink
        });
        Self {
            corruption,
            _sink: sink,
        }
    }

    pub fn set_corruption(&self, leaked: u8) {
        self.corruption.store(leaked, Ordering::Relaxed);
    }
}
