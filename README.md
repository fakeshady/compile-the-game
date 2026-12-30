# Compile Error: Inheritance

A dark comedy RPG where your stats are memory addresses, and cursed relics swap them with whoever is standing nearest.

## Play

You need Rust. Use a terminal of at least 80 x 24.

```text
cargo run --release -p ce-game
```

Add `-- --mute` for silence, or `-- --seed 42` for a fixed game. Press `F1` in the game for help.

Zones 1 to 3 are playable so far. The game saves when you change zone, die or quit.

It looks best in Windows Terminal, or any terminal with 24-bit colour.

## For developers

Start with `AGENTS.md`. To see the game without a terminal:

```text
cargo run -p ce-game -- headless --keys "space down*2 right*4" --frame
```
