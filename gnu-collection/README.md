# GNU collection (planned)

Native Rust ports of the rest of the GNU coreutils / Arch base suite that
aren't in `crates/coreutils/` yet (`cat`, `cp`, `mv`, `rm`, `grep`, `sudo`,
`usermod`, `pacman`, ...). Each tool is its own workspace member with its own
`Cargo.toml` and `[[bin]]`, sharing `sodium-core` — see
`crates/coreutils/ls` for the pattern to copy.
