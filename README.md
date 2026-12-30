# Compile Error: Inheritance

A dark comedy RPG where your stats are memory addresses, and cursed relics swap them with whoever is standing nearest.

## Play

You need Rust. The game opens in its own window.

```text
cargo run --release -p ce-game
```

Add `-- --mute` for silence, or `-- --seed 42` for a fixed game. Press `F1` in the game for help, `-` and `+` for volume, `m` to mute.

No music? Check that Windows itself is not muted. If the game cannot open a sound device, the title screen says so.

All six zones and four endings are playable. The game saves when you change zone, die or quit.

## For developers

Start with `AGENTS.md`. To see the game without opening a window:

```text
cargo run -p ce-game -- headless --keys "space down*2 right*4" --png shot.png
```
