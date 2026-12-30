use std::sync::Arc;

use ce_core::content::Content;

const MAPS: &[(&str, &str)] = &[
    ("reading_room", include_str!("../assets/maps/reading_room.map")),
    ("heapsborough", include_str!("../assets/maps/heapsborough.map")),
];

pub const TITLE_SONG: &str = include_str!("../assets/music/title.trk");

pub fn content() -> anyhow::Result<Arc<Content>> {
    let loaded = Content::load(
        include_str!("../assets/content/actors.ron"),
        include_str!("../assets/content/items.ron"),
        include_str!("../assets/content/zones.ron"),
        MAPS,
    );
    loaded.map(Arc::new).map_err(|bad| anyhow::anyhow!("broken content:\n{}", bad.join("\n")))
}

pub fn portrait(actor: &str) -> &'static str {
    match actor {
        "process_server" => include_str!("../assets/art/process_server.txt"),
        "zombie_process" => include_str!("../assets/art/zombie_process.txt"),
        "undertaker" => include_str!("../assets/art/undertaker.txt"),
        _ => "",
    }
}

pub const LOGO: &str = include_str!("../assets/art/logo.txt");
