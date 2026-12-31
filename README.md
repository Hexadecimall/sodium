# sodium

A native Windows implementation of the Arch Linux base + community tooling —
`ls` to `sudo`, including `pacman` — as real, fast `.exe`s, no WSL/MSYS
layer underneath.

## Layout

This is a Cargo workspace. Every tool is its own crate/binary.

- `crates/sodium-core` — shared primitives (color, terminal geometry, file
  classification) used by every applet.
- `crates/coreutils/` — the GNU/POSIX core (`ls`, ...). Start here for the
  pattern new applets should follow.
- `community-tools/` — placeholders for popular community tools (`fd`,
  `ripgrep`, ...) not yet ported.
- `gnu-collection/` — placeholder for the rest of the GNU/Arch base suite
  (`cat`, `cp`, `grep`, `sudo`, `usermod`, `pacman`, ...).
- `apps/sodium-terminal` — the GUI terminal front-end (egui + a PTY +
  VT100 parser today; see that crate's `main.rs` for the libghostty note).

## Building

```
cargo build --release
```

Each applet builds to its own binary in `target/release/`.

## Installing

```
# Windows (PowerShell)
.\install.ps1          # normal PowerShell -> installs just for you
.\install.ps1           # as Administrator  -> installs system-wide

# Linux / macOS
./install.sh            # normal user -> installs just for you
sudo ./install.sh       # as root     -> installs system-wide
```

Either script builds the workspace in release mode, installs the binaries
onto your `PATH`, and registers "sodium terminal" so it's searchable —
Start Menu on Windows, your app launcher's `.desktop` entries on Linux,
Spotlight via a minimal `.app` bundle on macOS.

## Status

Implemented applets: `ls` (`-l -a -1 -r -H`, color, multi-column grid),
`cat` (`-n`), `pwd`, `echo` (`-n -e`), `cp` (`-r`), `mv`, `rm` (`-r -f`).
Everything else is scaffolding — add a crate under `crates/coreutils/` or
`gnu-collection/` following the `ls`/`cat` layout to bring a new tool online.

`sodium-terminal` is a real cell-grid terminal emulator (GPU-rendered via
`wgpu`/egui, vsync-paced by default — see `fps_limit` below): multi-tab
(Ctrl+T new tab, Ctrl+W close, Ctrl+Tab/Ctrl+Shift+Tab switch — each tab is
a fully independent PTY/grid/parser), PTY-backed shells, cursor addressing,
SGR colors/256-color/truecolor, erase-in-line/display, scroll regions
(DECSTBM) and insert/delete line/character, alternate screen buffer
(vim/htop/less/neovim), full keyboard modifiers (Ctrl/Alt/Shift on every
key, not just letters) plus Kitty's keyboard protocol (push/pop/query,
`CSI u` disambiguation), bracketed paste, a non-flickering typing-aware
blinking cursor, mouse support (xterm SGR protocol — click/drag/scroll,
respecting whichever tracking mode the running app requested via
`?1000`/`?1002`/`?1003`), Unicode wide-character support (CJK/most emoji
correctly reserve 2 columns instead of overlapping the next cell — combining
marks are not yet merged into the base character, though), a scoped subset
of the Kitty graphics/image protocol (direct-payload PNG/RGB/RGBA display,
not the file-based transfer modes or animation), OSC 52 clipboard
(`ESC]52;...` sets the system clipboard; clipboard *reads* are intentionally
not answered, that would hand clipboard contents to any program that asks),
synchronized-output mode (`?2026`, tracked for API completeness — sodium's
render model, which only ever paints once per frame regardless, doesn't
have the tearing problem this exists to prevent, so it's a no-op beyond
that), a bundled Nerd Font baked into the binary (icon glyphs for
nvim-tree/lualine/etc. — no install required), and a `~/.sodium-config`
theme/font/performance file (auto-created on first run, `[theme] name =
tokyonight-storm` and other presets supported). Written against
`portable-pty`/`vte`/`eframe` rather than platform-specific APIs, so it
should build on Linux/macOS as-is, though it's only been run on Windows so
far — see `apps/sodium-terminal/src/main.rs` for the libghostty note.

Known gaps: Kitty graphics' animation frames; combining-character merging.
