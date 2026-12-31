//! xterm SGR mouse protocol (`CSI < Cb ; Cx ; Cy M/m`) — the modern mouse
//! reporting encoding (no coordinate size limit, unlike the old X10/UTF-8
//! encodings), used when an app requests it via `CSI ?1006h` alongside a
//! tracking mode (`?1000`/`?1002`/`?1003`).
//!
//! Reference: <https://invisible-island.net/xterm/ctlseqs/ctlseqs.html#h2-Mouse-Tracking>

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
    /// No button involved — a pure-motion report (`?1003`).
    None,
    ScrollUp,
    ScrollDown,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Modifiers {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
}

/// Encodes a mouse event in either SGR (`?1006`, `sgr == true`) or legacy
/// X10/normal (`\x1b[M<cb+32><x+32><y+32>`, `sgr == false`) format.
/// `col`/`row` are 1-indexed cell coordinates.
pub fn encode(
    button: Button,
    col: usize,
    row: usize,
    modifiers: Modifiers,
    motion: bool,
    release: bool,
    sgr: bool,
) -> Vec<u8> {
    let mut cb: u32 = match button {
        Button::Left => 0,
        Button::Middle => 1,
        Button::Right => 2,
        Button::None => 3,
        Button::ScrollUp => 64,
        Button::ScrollDown => 65,
    };
    if motion {
        cb += 32;
    }
    if modifiers.shift {
        cb += 4;
    }
    if modifiers.alt {
        cb += 8;
    }
    if modifiers.ctrl {
        cb += 16;
    }
    if sgr {
        let final_byte = if release { 'm' } else { 'M' };
        format!("\x1b[<{cb};{col};{row}{final_byte}").into_bytes()
    } else {
        // Legacy X10/Normal encoding: release sends button code 3 (no button).
        let legacy_cb = if release && !matches!(button, Button::ScrollUp | Button::ScrollDown) {
            (cb & !3) | 3
        } else {
            cb
        };
        let b = (legacy_cb.min(223) as u8).saturating_add(32);
        let x = (col.clamp(1, 223) as u8).saturating_add(32);
        let y = (row.clamp(1, 223) as u8).saturating_add(32);
        vec![0x1b, b'[', b'M', b, x, y]
    }
}
