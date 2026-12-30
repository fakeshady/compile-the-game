use std::sync::Arc;

use ce_core::content::Content;

const MAPS: &[(&str, &str)] = &[
    ("reading_room", include_str!("../assets/maps/reading_room.map")),
    ("the_stack", include_str!("../assets/maps/the_stack.map")),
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
        "executor" => include_str!("../assets/art/executor.txt"),
        "mourner" => include_str!("../assets/art/mourner.txt"),
        "goose" => include_str!("../assets/art/goose.txt"),
        "baker" => include_str!("../assets/art/baker.txt"),
        "notary" => include_str!("../assets/art/notary.txt"),
        "orphan" => include_str!("../assets/art/orphan.txt"),
        "postmistress" => include_str!("../assets/art/postmistress.txt"),
        "cousin" => include_str!("../assets/art/cousin.txt"),
        "reverend" => include_str!("../assets/art/reverend.txt"),
        "pallbearer" => include_str!("../assets/art/pallbearer.txt"),
        "stack_frame" => include_str!("../assets/art/stack_frame.txt"),
        "undertaker" => include_str!("../assets/art/undertaker.txt"),
        _ => "",
    }
}

pub const LOGO: &str = include_str!("../assets/art/logo.txt");
