use std::sync::Arc;

use ce_core::content::Content;
use ce_synth::Song;

const MAPS: &[(&str, &str)] = &[
    ("reading_room", include_str!("../assets/maps/reading_room.map")),
    ("the_stack", include_str!("../assets/maps/the_stack.map")),
    ("heapsborough", include_str!("../assets/maps/heapsborough.map")),
    ("cemetery", include_str!("../assets/maps/cemetery.map")),
    ("basement", include_str!("../assets/maps/basement.map")),
    ("devnull", include_str!("../assets/maps/devnull.map")),
];

pub fn content() -> anyhow::Result<Arc<Content>> {
    let loaded = Content::load(
        include_str!("../assets/content/actors.ron"),
        include_str!("../assets/content/items.ron"),
        include_str!("../assets/content/zones.ron"),
        include_str!("../assets/content/quests.ron"),
        MAPS,
    );
    loaded.map(Arc::new).map_err(|bad| anyhow::anyhow!("broken content:\n{}", bad.join("\n")))
}

/// In the order `App::track` expects.
pub fn songs() -> anyhow::Result<Vec<Song>> {
    let files = [
        ("title", include_str!("../assets/music/title.trk")),
        ("reading_room", include_str!("../assets/music/reading_room.trk")),
        ("heapsborough", include_str!("../assets/music/heapsborough.trk")),
        ("stack", include_str!("../assets/music/stack.trk")),
        ("cemetery", include_str!("../assets/music/cemetery.trk")),
        ("basement", include_str!("../assets/music/basement.trk")),
        ("devnull", include_str!("../assets/music/devnull.trk")),
        ("combat", include_str!("../assets/music/combat.trk")),
        ("boss", include_str!("../assets/music/boss.trk")),
        ("probate", include_str!("../assets/music/probate.trk")),
        ("ending", include_str!("../assets/music/ending.trk")),
    ];
    files
        .iter()
        .map(|(name, text)| Song::parse(text).map_err(|e| anyhow::anyhow!("{name}.trk: {e}")))
        .collect()
}

#[cfg(test)]
mod tests {
    use ce_synth::Player;

    /// Every song is audible, never clips however corrupted, and repeats exactly.
    #[test]
    fn the_soundtrack_is_healthy() {
        for (n, song) in super::songs().unwrap().into_iter().enumerate() {
            let len = song.loop_samples();
            assert!(len > 44_100 * 4, "song {n} is under four seconds");
            let mut player = Player::new(song);
            for leaks in [0, 1, 6] {
                player.rewind();
                player.set_corruption(leaks);
                let audio: Vec<f32> = player.by_ref().take(len).collect();
                let peak = audio.iter().fold(0f32, |m, s| m.max(s.abs()));
                let rms = (audio.iter().map(|s| s * s).sum::<f32>() / len as f32).sqrt();
                assert!(peak < 1.0 && (0.05..0.35).contains(&rms), "song {n} leaks {leaks}: {peak} {rms}");
                player.rewind();
                assert!(player.by_ref().take(len).eq(audio), "song {n} does not repeat");
            }
        }
    }
}
