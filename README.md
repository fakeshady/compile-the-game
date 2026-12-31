# Compile Error: Inheritance

A dark comedy RPG where your stats are memory addresses, and cursed relics swap them with whoever is standing nearest.

## Play

You need Rust. The game opens in its own window.

```text
cargo run --release -p ce-game
```

Add `-- --mute` for silence, or `-- --seed 42` for a fixed game. Press `F1` in the game for help, `-` and `+` for volume, `m` to mute.

| | Keyboard | Mouse |
|---|---|---|
| Move | WASD or arrows | click where to go |
| Talk, confirm | `E`, `Enter` | click them, or the choice |
| Wait a turn | `Space` | click yourself |
| Fight | A/D to highlight and `E`, or `1` to `7` | click a button |
| Bag, quests, memory | `I`, `J`, `Tab` | buttons along the bottom |
| Back, menu | `Esc` | right click goes back |

A `!` over someone's head means they have a quest for you. A `?` means a quest is waiting on them.

No music? Check that Windows itself is not muted. If the game cannot open a sound device, the title screen says so.

All six zones, eleven quests and four endings are playable. The game saves when you change zone, die or quit.

## Give it to a friend

```text
powershell -ExecutionPolicy Bypass -File tools\package.ps1
```

This makes two files in `dist`. Send either one:

- `Compile-Error-Inheritance-Setup.exe`, a normal installer. It needs no administrator rights. Making it needs [Inno Setup 6](https://jrsoftware.org/isinfo.php).
- `compile-error-inheritance-windows.zip`, to unzip and play.

Both need 64-bit Windows 10 or 11.

## For developers

Start with `AGENTS.md`. To see the game without opening a window:

```text
cargo run -p ce-game -- headless --keys "space down*2 right*4" --png shot.png
```

To let bots play whole games and print a balance report:

```text
cargo run --release -p ce-game -- sim --runs 500
```
