//! Keyboard encoding for GPUI [`gpui::Keystroke`] -> VT100/xterm + Kitty
//! keyboard protocol byte streams.
//!
//! Reference: <https://sw.kovidgoyal.net/kitty/keyboard-protocol/>

use gpui::{Keystroke, Modifiers};

#[derive(Default, Clone, Copy)]
pub struct KittyFlags(pub u8);

impl KittyFlags {
    pub const DISAMBIGUATE: u8 = 0b00001;
    pub const REPORT_ALL_KEYS_AS_ESCAPES: u8 = 0b01000;
    pub const REPORT_TEXT: u8 = 0b10000;
}

#[derive(Default)]
pub struct KittyState {
    stack: Vec<KittyFlags>,
}

impl KittyState {
    pub fn current(&self) -> KittyFlags {
        self.stack.last().copied().unwrap_or_default()
    }

    pub fn push(&mut self, flags: u8) {
        self.stack.push(KittyFlags(flags));
    }

    pub fn pop(&mut self, n: usize) {
        for _ in 0..n.max(1) {
            self.stack.pop();
        }
    }

    /// Kitty `CSI = flags ; mode u`:
    /// mode 1 (default) = replace, mode 2 = bitwise OR, mode 3 = bitwise AND NOT.
    pub fn set_with_mode(&mut self, flags: u8, mode: u16) {
        let cur = self.current().0;
        let next = match mode {
            2 => cur | flags,
            3 => cur & !flags,
            _ => flags,
        };
        if let Some(top) = self.stack.last_mut() {
            top.0 = next;
        } else {
            self.stack.push(KittyFlags(next));
        }
    }
}

fn has_any_mod(m: Modifiers) -> bool {
    m.shift || m.alt || m.control || m.platform
}

fn modifier_code(m: Modifiers) -> u8 {
    1 + (m.shift as u8) + (m.alt as u8) * 2 + (m.control as u8) * 4 + (m.platform as u8) * 8
}

fn csi_u(code: u32, modifiers: Modifiers, text: Option<&str>, report_text: bool) -> Vec<u8> {
    let m = modifier_code(modifiers);
    if report_text {
        if let Some(txt) = text {
            let cps: Vec<String> = txt.chars().map(|c| (c as u32).to_string()).collect();
            if !cps.is_empty() {
                return format!("\x1b[{code};{m};{}u", cps.join(":")).into_bytes();
            }
        }
    }
    if m == 1 {
        format!("\x1b[{code}u").into_bytes()
    } else {
        format!("\x1b[{code};{m}u").into_bytes()
    }
}

/// Encodes a GPUI [`Keystroke`] into bytes to send to the PTY.
pub fn encode(
    ks: &Keystroke,
    kitty: KittyFlags,
    app_cursor_keys: bool,
) -> Option<Vec<u8>> {
    // Windows AltGr (Ctrl+Alt on international layouts): GPUI delivers the
    // composed printable character (`@`, `{`, `}`, `[`, `]`, `\`, `|`, `~`, `€`)
    // in `key_char` with `control && alt`. Pass it straight through!
    if ks.modifiers.control && ks.modifiers.alt && !ks.modifiers.platform {
        if let Some(ch_str) = ks.key_char.as_deref() {
            if !ch_str.is_empty() && ch_str.chars().all(|c| !c.is_control()) {
                return Some(ch_str.as_bytes().to_vec());
            }
        }
    }

    if kitty.0 & (KittyFlags::DISAMBIGUATE | KittyFlags::REPORT_ALL_KEYS_AS_ESCAPES) != 0 {
        if let Some(bytes) = encode_kitty(ks, kitty) {
            return Some(bytes);
        }
    }
    encode_legacy(ks, app_cursor_keys)
}

fn encode_kitty(ks: &Keystroke, kitty: KittyFlags) -> Option<Vec<u8>> {
    let key = ks.key.as_str();
    let m = ks.modifiers;
    let report_all = (kitty.0 & KittyFlags::REPORT_ALL_KEYS_AS_ESCAPES) != 0;
    let report_text = (kitty.0 & KittyFlags::REPORT_TEXT) != 0;

    let arrow_or_nav = match key {
        "up" => Some('A'),
        "down" => Some('B'),
        "right" => Some('C'),
        "left" => Some('D'),
        "home" => Some('H'),
        "end" => Some('F'),
        _ => None,
    };
    if let Some(final_byte) = arrow_or_nav {
        let code = modifier_code(m);
        return Some(if code == 1 {
            format!("\x1b[{final_byte}").into_bytes()
        } else {
            format!("\x1b[1;{code}{final_byte}").into_bytes()
        });
    }

    // F1-F4: unmodified uses SS3 (`ESC O P/Q/R/S`) so they never collide with
    // CSI P (DCH) or CSI R (CPR).
    let ss3 = match key {
        "f1" => Some('P'),
        "f2" => Some('Q'),
        "f3" => Some('R'),
        "f4" => Some('S'),
        _ => None,
    };
    if let Some(final_byte) = ss3 {
        let code = modifier_code(m);
        return Some(if code == 1 {
            format!("\x1bO{final_byte}").into_bytes()
        } else {
            format!("\x1b[1;{code}{final_byte}").into_bytes()
        });
    }

    let tilde = match key {
        "insert" => Some(2),
        "delete" => Some(3),
        "pageup" => Some(5),
        "pagedown" => Some(6),
        "f5" => Some(15),
        "f6" => Some(17),
        "f7" => Some(18),
        "f8" => Some(19),
        "f9" => Some(20),
        "f10" => Some(21),
        "f11" => Some(23),
        "f12" => Some(24),
        _ => None,
    };
    if let Some(code) = tilde {
        let mc = modifier_code(m);
        return Some(if mc == 1 {
            format!("\x1b[{code}~").into_bytes()
        } else {
            format!("\x1b[{code};{mc}~").into_bytes()
        });
    }

    match key {
        "escape" => return Some(csi_u(27, m, None, false)),
        "enter" if has_any_mod(m) || report_all => return Some(csi_u(13, m, None, false)),
        "tab" if has_any_mod(m) || report_all => return Some(csi_u(9, m, None, false)),
        "backspace" if has_any_mod(m) || report_all => return Some(csi_u(127, m, None, false)),
        "space" if m.control || m.alt || m.platform || report_all => {
            return Some(csi_u(32, m, Some(" "), report_text));
        }
        _ => {}
    }

    if m.control || m.alt || m.platform || report_all {
        let mut chars = key.chars();
        if let (Some(ch), None) = (chars.next(), chars.next()) {
            return Some(csi_u(
                ch.to_ascii_lowercase() as u32,
                m,
                ks.key_char.as_deref(),
                report_text,
            ));
        }
    }

    None
}

fn encode_legacy(ks: &Keystroke, app_cursor_keys: bool) -> Option<Vec<u8>> {
    let key = ks.key.as_str();
    let m = ks.modifiers;

    // Plain control keys (no modifiers).
    if !has_any_mod(m) {
        match key {
            "enter" => return Some(vec![b'\r']),
            "backspace" => return Some(vec![0x7f]),
            "tab" => return Some(vec![b'\t']),
            "escape" => return Some(vec![0x1b]),
            _ => {}
        }
    }

    // Shift+Backspace: send DEL (0x7f) just like standard Backspace so holding
    // Shift while correcting uppercase text works seamlessly.
    if key == "backspace" && m.shift && !m.control && !m.alt {
        return Some(vec![0x7f]);
    }

    // Shift+Escape -> ESC
    if key == "escape" && m.shift && !m.control && !m.alt {
        return Some(vec![0x1b]);
    }

    // Shift+Tab -> Backtab (CSI Z)
    if key == "tab" && m.shift && !m.control && !m.alt {
        return Some(b"\x1b[Z".to_vec());
    }

    // Shift+Enter / Alt+Enter / Ctrl+Enter
    if key == "enter" && !m.platform {
        if m.alt && !m.control {
            return Some(vec![0x1b, b'\r']);
        }
        if m.shift && !m.control && !m.alt {
            return Some(vec![0x1b, b'\r']);
        }
        if m.control && !m.alt {
            return Some(vec![b'\n']);
        }
    }

    // Ctrl+Backspace / Alt+Backspace / Ctrl+Alt+Backspace
    if key == "backspace" && !m.platform {
        if m.control && m.alt {
            return Some(vec![0x1b, 0x08]);
        }
        if m.control {
            return Some(vec![0x08]);
        }
        if m.alt {
            return Some(vec![0x1b, 0x7f]);
        }
    }

    // Arrows (DECCKM aware)
    let arrow = match key {
        "up" => Some('A'),
        "down" => Some('B'),
        "right" => Some('C'),
        "left" => Some('D'),
        _ => None,
    };
    if let Some(final_byte) = arrow {
        let mc = modifier_code(m);
        if app_cursor_keys && mc == 1 {
            return Some(format!("\x1bO{final_byte}").into_bytes());
        }
        return Some(if mc == 1 {
            format!("\x1b[{final_byte}").into_bytes()
        } else {
            format!("\x1b[1;{mc}{final_byte}").into_bytes()
        });
    }

    // Home / End
    let nav = match key {
        "home" => Some('H'),
        "end" => Some('F'),
        _ => None,
    };
    if let Some(final_byte) = nav {
        let mc = modifier_code(m);
        return Some(if mc == 1 {
            format!("\x1b[{final_byte}").into_bytes()
        } else {
            format!("\x1b[1;{mc}{final_byte}").into_bytes()
        });
    }

    // Tilde keys
    let tilde = match key {
        "insert" => Some(2),
        "delete" => Some(3),
        "pageup" => Some(5),
        "pagedown" => Some(6),
        "f5" => Some(15),
        "f6" => Some(17),
        "f7" => Some(18),
        "f8" => Some(19),
        "f9" => Some(20),
        "f10" => Some(21),
        "f11" => Some(23),
        "f12" => Some(24),
        _ => None,
    };
    if let Some(code) = tilde {
        let mc = modifier_code(m);
        return Some(if mc == 1 {
            format!("\x1b[{code}~").into_bytes()
        } else {
            format!("\x1b[{code};{mc}~").into_bytes()
        });
    }

    // F1-F4
    let ss3 = match key {
        "f1" => Some('P'),
        "f2" => Some('Q'),
        "f3" => Some('R'),
        "f4" => Some('S'),
        _ => None,
    };
    if let Some(final_byte) = ss3 {
        let mc = modifier_code(m);
        return Some(if mc == 1 {
            format!("\x1bO{final_byte}").into_bytes()
        } else {
            format!("\x1b[1;{mc}{final_byte}").into_bytes()
        });
    }

    // Ctrl+key -> C0 control codes
    if m.control && !m.platform {
        if let Some(byte) = ctrl_byte(key) {
            return Some(if m.alt { vec![0x1b, byte] } else { vec![byte] });
        }
    }

    // Alt+key -> ESC + char (Meta sends Escape)
    if m.alt && !m.control && !m.platform {
        if let Some(ch_str) = ks.key_char.as_deref() {
            if !ch_str.is_empty() {
                let mut out = vec![0x1b];
                out.extend_from_slice(ch_str.as_bytes());
                return Some(out);
            }
        }
        if key == "space" {
            return Some(vec![0x1b, b' ']);
        }
        let mut chars = key.chars();
        if let (Some(ch), None) = (chars.next(), chars.next()) {
            let mut out = vec![0x1b];
            if m.shift && ch.is_ascii_alphabetic() {
                out.push(ch.to_ascii_uppercase() as u8);
            } else {
                let mut buf = [0u8; 4];
                out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
            }
            return Some(out);
        }
    }

    // Printable character (GPUI provides the shifted/composed character in `key_char`)
    if !m.control && !m.alt && !m.platform {
        if let Some(ch_str) = ks.key_char.as_deref() {
            if !ch_str.is_empty() {
                return Some(ch_str.as_bytes().to_vec());
            }
        }
        if key == "space" {
            return Some(b" ".to_vec());
        }
    }

    None
}

fn ctrl_byte(key: &str) -> Option<u8> {
    if key.len() == 1 {
        let b = key.as_bytes()[0];
        if b.is_ascii_alphabetic() {
            return Some((b.to_ascii_uppercase() - b'A') + 1);
        }
    }
    Some(match key {
        "space" | "@" | "2" => 0x00,
        "[" => 0x1b,
        "\\" => 0x1c,
        "]" => 0x1d,
        "^" | "6" => 0x1e,
        "_" | "-" | "/" => 0x1f,
        _ => return None,
    })
}
