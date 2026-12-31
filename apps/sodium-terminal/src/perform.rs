//! `vte::Perform` implementation that drives a [`crate::grid::Grid`] from a
//! parsed VT100/ANSI/ConPTY byte stream.

use vte::{Params, Perform as VtePerform};

use crate::grid::{DynamicColorChange, Grid, Rgb};

pub struct Perform<'a> {
    pub grid: &'a mut Grid,
    pub responses: &'a mut Vec<u8>,
    pub clipboard: &'a mut Option<String>,
}

fn param(params: &Params, idx: usize, default: u16) -> u16 {
    params
        .iter()
        .nth(idx)
        .and_then(|group| group.first().copied())
        .filter(|&v| v != 0)
        .unwrap_or(default)
}

fn param_raw(params: &Params, idx: usize) -> Option<u16> {
    params.iter().nth(idx).and_then(|group| group.first().copied())
}

impl<'a> VtePerform for Perform<'a> {
    fn print(&mut self, c: char) {
        self.grid.print(c);
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            b'\n' | 0x0b | 0x0c => self.grid.newline(),
            b'\r' => self.grid.carriage_return(),
            0x08 => self.grid.backspace(),
            b'\t' => self.grid.tab(),
            0x07 => self.grid.bell_count = self.grid.bell_count.wrapping_add(1),
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], _ignore: bool, c: char) {
        if intermediates == [b'?'] && matches!(c, 'h' | 'l') {
            let enable = c == 'h';
            for group in params.iter() {
                match group.first().copied() {
                    Some(1049 | 47 | 1047) => {
                        if enable {
                            self.grid.enter_alt_screen();
                        } else {
                            self.grid.exit_alt_screen();
                        }
                    }
                    Some(2004) => self.grid.bracketed_paste = enable,
                    Some(1000) => {
                        if enable {
                            self.grid.mouse_mode = Some(crate::grid::MouseMode::Normal);
                        } else if self.grid.mouse_mode == Some(crate::grid::MouseMode::Normal) {
                            self.grid.mouse_mode = None;
                        }
                    }
                    Some(1002) => {
                        if enable {
                            self.grid.mouse_mode = Some(crate::grid::MouseMode::Button);
                        } else if self.grid.mouse_mode == Some(crate::grid::MouseMode::Button) {
                            self.grid.mouse_mode = None;
                        }
                    }
                    Some(1003) => {
                        if enable {
                            self.grid.mouse_mode = Some(crate::grid::MouseMode::Any);
                        } else if self.grid.mouse_mode == Some(crate::grid::MouseMode::Any) {
                            self.grid.mouse_mode = None;
                        }
                    }
                    Some(1006) => self.grid.mouse_sgr = enable,
                    Some(1) => self.grid.app_cursor_keys = enable,
                    Some(7) => self.grid.auto_wrap = enable,
                    Some(25) => self.grid.cursor_visible = enable,
                    Some(2026) => self.grid.synchronized_update = enable,
                    _ => {}
                }
            }
            return;
        }

        // Kitty keyboard protocol: `CSI > flags u`, `CSI < Ps u`, `CSI = flags ; mode u`, `CSI ? u`.
        if c == 'u' && !intermediates.is_empty() {
            match intermediates[0] {
                b'>' => self.grid.kitty_keyboard.push(param_raw(params, 0).unwrap_or(0) as u8),
                b'<' => self.grid.kitty_keyboard.pop(param(params, 0, 1) as usize),
                b'=' => {
                    let flags = param_raw(params, 0).unwrap_or(0) as u8;
                    let mode = param(params, 1, 1);
                    self.grid.kitty_keyboard.set_with_mode(flags, mode);
                }
                b'?' => {
                    let flags = self.grid.kitty_keyboard.current().0;
                    self.responses
                        .extend_from_slice(format!("\x1b[?{flags}u").as_bytes());
                }
                _ => {}
            }
            return;
        }

        // XTVERSION (`CSI > q` / `CSI > 0 q`) — advertise Sodium version cleanly.
        if c == 'q' && intermediates == [b'>'] {
            self.responses.extend_from_slice(
                format!("\x1bP>|sodium {}\x1b\\", env!("CARGO_PKG_VERSION")).as_bytes(),
            );
            return;
        }

        match c {
            'A' if intermediates.is_empty() => self.grid.cursor_up(param(params, 0, 1) as usize),
            'B' if intermediates.is_empty() => self.grid.cursor_down(param(params, 0, 1) as usize),
            'C' | 'a' if intermediates.is_empty() => {
                self.grid.cursor_forward(param(params, 0, 1) as usize)
            }
            'D' if intermediates.is_empty() => self.grid.cursor_back(param(params, 0, 1) as usize),
            'H' | 'f' if intermediates.is_empty() => {
                let row = param(params, 0, 1).saturating_sub(1) as usize;
                let col = param(params, 1, 1).saturating_sub(1) as usize;
                self.grid.cursor_to(row, col);
            }
            'G' | '`' if intermediates.is_empty() => {
                let col = param(params, 0, 1).saturating_sub(1) as usize;
                self.grid.cursor_to(self.grid.cursor_row, col);
            }
            'd' if intermediates.is_empty() => {
                let row = param(params, 0, 1).saturating_sub(1) as usize;
                self.grid.cursor_to(row, self.grid.cursor_col);
            }
            'E' if intermediates.is_empty() => {
                self.grid.cursor_down(param(params, 0, 1) as usize);
                self.grid.carriage_return();
            }
            'F' if intermediates.is_empty() => {
                self.grid.cursor_up(param(params, 0, 1) as usize);
                self.grid.carriage_return();
            }
            'J' if intermediates.is_empty() => {
                self.grid.erase_in_display(param_raw(params, 0).unwrap_or(0))
            }
            'K' if intermediates.is_empty() => {
                self.grid.erase_in_line(param_raw(params, 0).unwrap_or(0))
            }
            // ECH — Erase Character (ConPTY emits this constantly for PSReadLine clears!)
            'X' if intermediates.is_empty() => {
                self.grid.erase_chars(param(params, 0, 1) as usize)
            }
            // REP — Repeat Preceding Graphic Character
            'b' if intermediates.is_empty() => {
                self.grid.repeat_last_char(param(params, 0, 1) as usize)
            }
            // SU / SD — Scroll Up / Scroll Down
            'S' if intermediates.is_empty() => self.grid.scroll_up(param(params, 0, 1) as usize),
            'T' if intermediates.is_empty() => self.grid.scroll_down(param(params, 0, 1) as usize),
            'P' if intermediates.is_empty() => {
                self.grid.delete_chars(param(params, 0, 1) as usize)
            }
            '@' if intermediates.is_empty() => {
                self.grid.insert_chars(param(params, 0, 1) as usize)
            }
            'L' if intermediates.is_empty() => {
                self.grid.insert_lines(param(params, 0, 1) as usize)
            }
            'M' if intermediates.is_empty() => {
                self.grid.delete_lines(param(params, 0, 1) as usize)
            }
            'r' if intermediates.is_empty() => {
                let top = param(params, 0, 1).saturating_sub(1) as usize;
                let bottom = param_raw(params, 1)
                    .filter(|&b| b != 0)
                    .map(|b| b.saturating_sub(1) as usize)
                    .unwrap_or(usize::MAX);
                self.grid.set_scroll_region(top, bottom);
            }
            'm' if intermediates.is_empty() => {
                let groups: Vec<&[u16]> = params.iter().collect();
                self.grid.sgr_groups(&groups);
            }
            's' if intermediates.is_empty() => self.grid.save_cursor(),
            'u' if intermediates.is_empty() => self.grid.restore_cursor(),
            'n' if intermediates.is_empty() && param_raw(params, 0) == Some(5) => {
                // Device Status Report: terminal OK.
                self.responses.extend_from_slice(b"\x1b[0n");
            }
            'n' if intermediates.is_empty() && param_raw(params, 0) == Some(6) => {
                let report = format!(
                    "\x1b[{};{}R",
                    self.grid.cursor_row + 1,
                    self.grid.cursor_col + 1
                );
                self.responses.extend_from_slice(report.as_bytes());
            }
            // XTWINOPS `CSI 18 t`: report terminal size in characters (`\x1b[8;rows;colst`).
            't' if intermediates.is_empty() && param_raw(params, 0) == Some(18) => {
                let report = format!("\x1b[8;{};{}t", self.grid.rows, self.grid.cols);
                self.responses.extend_from_slice(report.as_bytes());
            }
            'c' if intermediates.is_empty() => {
                self.responses
                    .extend_from_slice(b"\x1b[?64;1;2;6;9;15;18;21;22c");
            }
            'c' if intermediates == [b'>'] => {
                self.responses.extend_from_slice(b"\x1b[>0;276;0c");
            }
            _ => {}
        }
    }

    fn osc_dispatch(&mut self, params: &[&[u8]], bell_terminated: bool) {
        let term = if bell_terminated { "\x07" } else { "\x1b\\" };
        match params.first().copied() {
            Some(b"0") | Some(b"2") => {
                if let Some(raw_title) = params.get(1) {
                    if let Ok(title) = std::str::from_utf8(raw_title) {
                        let trimmed = title.trim();
                        if !trimmed.is_empty() {
                            self.grid.title = Some(trimmed.to_string());
                        }
                    }
                }
            }
            // OSC 4 ; index ; color [; index ; color ...] — dynamic ANSI palette
            Some(b"4") => {
                let mut i = 1;
                while i + 1 < params.len() {
                    if let (Ok(idx_str), Ok(spec)) = (
                        std::str::from_utf8(params[i]),
                        std::str::from_utf8(params[i + 1]),
                    ) {
                        if let Ok(idx) = idx_str.trim().parse::<usize>() {
                            if idx < 256 {
                                let spec = spec.trim();
                                if spec == "?" {
                                    let rgb = self.grid.palette_256(idx as u16);
                                    let resp = format!("\x1b]4;{idx};{}{term}", format_osc_color(rgb));
                                    self.responses.extend_from_slice(resp.as_bytes());
                                } else if let Some(rgb) = parse_osc_color(spec) {
                                    self.grid.set_osc_palette(idx, Some(rgb));
                                }
                            }
                        }
                    }
                    i += 2;
                }
            }
            // OSC 10/11/12/17 — dynamic foreground, background, cursor, selection bg
            // Supports xterm chaining (e.g. `OSC 10;#fg;#bg;#cur ST`) and `?` queries.
            Some(b"10") | Some(b"11") | Some(b"12") | Some(b"17") => {
                let start_code: u32 = match params[0] {
                    b"10" => 10,
                    b"11" => 11,
                    b"12" => 12,
                    _ => 17,
                };
                for (offset, raw) in params[1..].iter().enumerate() {
                    let code = start_code + offset as u32;
                    let Ok(spec) = std::str::from_utf8(raw) else {
                        continue;
                    };
                    let spec = spec.trim();
                    if spec == "?" {
                        let pending_rgb = self
                            .grid
                            .pending_color_changes
                            .iter()
                            .rev()
                            .find_map(|ch| match (code, ch) {
                                (10, DynamicColorChange::Foreground(c)) => *c,
                                (11, DynamicColorChange::Background(c)) => *c,
                                (12, DynamicColorChange::Cursor(c)) => *c,
                                (17, DynamicColorChange::SelectionBg(c)) => *c,
                                _ => None,
                            });
                        let rgb = pending_rgb.or_else(|| match code {
                            10 => Some(self.grid.theme.foreground),
                            11 => Some(self.grid.theme.background),
                            12 => Some(self.grid.theme.cursor),
                            17 => Some(self.grid.theme.selection_bg),
                            _ => None,
                        });
                        if let Some(rgb) = rgb {
                            let resp = format!("\x1b]{code};{}{term}", format_osc_color(rgb));
                            self.responses.extend_from_slice(resp.as_bytes());
                        }
                    } else if let Some(rgb) = parse_osc_color(spec) {
                        // Queue without prematurely overwriting `self.grid.theme`,
                        // so `update_theme` remaps existing screen & scrollback
                        // cells cleanly on the very same frame!
                        match code {
                            10 => self
                                .grid
                                .pending_color_changes
                                .push(DynamicColorChange::Foreground(Some(rgb))),
                            11 => self
                                .grid
                                .pending_color_changes
                                .push(DynamicColorChange::Background(Some(rgb))),
                            12 => self
                                .grid
                                .pending_color_changes
                                .push(DynamicColorChange::Cursor(Some(rgb))),
                            17 => self
                                .grid
                                .pending_color_changes
                                .push(DynamicColorChange::SelectionBg(Some(rgb))),
                            _ => {}
                        }
                    }
                }
            }
            // OSC 104 [; idx ...] — reset palette index(es) or entire palette
            Some(b"104") => {
                if params.len() <= 1 || params[1].is_empty() {
                    self.grid.reset_all_osc_palette();
                } else {
                    for raw in &params[1..] {
                        if let Ok(s) = std::str::from_utf8(raw) {
                            if let Ok(idx) = s.trim().parse::<usize>() {
                                self.grid.set_osc_palette(idx, None);
                            }
                        }
                    }
                }
            }
            // OSC 110/111/112/117 — reset fg / bg / cursor / selection bg to theme base
            Some(b"110") => self
                .grid
                .pending_color_changes
                .push(DynamicColorChange::Foreground(None)),
            Some(b"111") => self
                .grid
                .pending_color_changes
                .push(DynamicColorChange::Background(None)),
            Some(b"112") => self
                .grid
                .pending_color_changes
                .push(DynamicColorChange::Cursor(None)),
            Some(b"117") => self
                .grid
                .pending_color_changes
                .push(DynamicColorChange::SelectionBg(None)),
            // OSC 708 — border / accent color (used by pywal / wallust / matugen)
            Some(b"708") => {
                if let Some(raw) = params.get(1) {
                    if let Ok(spec) = std::str::from_utf8(raw) {
                        if let Some(rgb) = parse_osc_color(spec) {
                            self.grid
                                .pending_color_changes
                                .push(DynamicColorChange::Accent(Some(rgb)));
                        }
                    }
                }
            }
            // OSC 1337 ; SetColors=key=RRGGBB,... — iTerm2 dynamic profile colors
            Some(b"1337") => {
                if let Some(raw) = params.get(1) {
                    if let Ok(payload) = std::str::from_utf8(raw) {
                        if let Some(rest) = payload.strip_prefix("SetColors=") {
                            for pair in rest.split([',', ' ']) {
                                let Some((k, v)) = pair.split_once('=') else {
                                    continue;
                                };
                                let Some(rgb) = parse_osc_color(v) else {
                                    continue;
                                };
                                match k.trim().to_ascii_lowercase().as_str() {
                                    "fg" => self
                                        .grid
                                        .pending_color_changes
                                        .push(DynamicColorChange::Foreground(Some(rgb))),
                                    "bg" => self
                                        .grid
                                        .pending_color_changes
                                        .push(DynamicColorChange::Background(Some(rgb))),
                                    "curbg" | "cursor" => self
                                        .grid
                                        .pending_color_changes
                                        .push(DynamicColorChange::Cursor(Some(rgb))),
                                    "selbg" => self
                                        .grid
                                        .pending_color_changes
                                        .push(DynamicColorChange::SelectionBg(Some(rgb))),
                                    "tab" | "accent" => self
                                        .grid
                                        .pending_color_changes
                                        .push(DynamicColorChange::Accent(Some(rgb))),
                                    "black" => self.grid.set_osc_palette(0, Some(rgb)),
                                    "red" => self.grid.set_osc_palette(1, Some(rgb)),
                                    "green" => self.grid.set_osc_palette(2, Some(rgb)),
                                    "yellow" => self.grid.set_osc_palette(3, Some(rgb)),
                                    "blue" => self.grid.set_osc_palette(4, Some(rgb)),
                                    "magenta" => self.grid.set_osc_palette(5, Some(rgb)),
                                    "cyan" => self.grid.set_osc_palette(6, Some(rgb)),
                                    "white" => self.grid.set_osc_palette(7, Some(rgb)),
                                    "br_black" => self.grid.set_osc_palette(8, Some(rgb)),
                                    "br_red" => self.grid.set_osc_palette(9, Some(rgb)),
                                    "br_green" => self.grid.set_osc_palette(10, Some(rgb)),
                                    "br_yellow" => self.grid.set_osc_palette(11, Some(rgb)),
                                    "br_blue" => self.grid.set_osc_palette(12, Some(rgb)),
                                    "br_magenta" => self.grid.set_osc_palette(13, Some(rgb)),
                                    "br_cyan" => self.grid.set_osc_palette(14, Some(rgb)),
                                    "br_white" => self.grid.set_osc_palette(15, Some(rgb)),
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
            Some(b"52") => {
                if let Some(payload) = params.get(2) {
                    if *payload != b"?" {
                        if let Ok(decoded) =
                            base64::Engine::decode(&base64::engine::general_purpose::STANDARD, payload)
                        {
                            if let Ok(text) = String::from_utf8(decoded) {
                                *self.clipboard = Some(text);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], _ignore: bool, byte: u8) {
        if !intermediates.is_empty() {
            return;
        }
        match byte {
            b'7' => self.grid.save_cursor(),
            b'8' => self.grid.restore_cursor(),
            b'M' => self.grid.reverse_index(),
            b'D' => self.grid.newline(),
            b'E' => {
                self.grid.newline();
                self.grid.carriage_return();
            }
            b'c' => self.grid.reset(),
            _ => {}
        }
    }
}

fn format_osc_color(rgb: Rgb) -> String {
    format!(
        "rgb:{0:02x}{0:02x}/{1:02x}{1:02x}/{2:02x}{2:02x}",
        rgb.0, rgb.1, rgb.2
    )
}

fn parse_hex_component(s: &str) -> Option<u8> {
    let val = u32::from_str_radix(s, 16).ok()?;
    match s.len() {
        1 => Some((val * 0x11) as u8),
        2 => Some(val as u8),
        3 => Some(((val * 255 + 0x7ff) / 0xfff) as u8),
        4 => Some((val >> 8) as u8),
        _ => None,
    }
}

/// Parses X11/xterm OSC color specifications:
/// `#RGB`, `#RRGGBB`, `#RRRGGGBBB`, `#RRRRGGGGBBBB`,
/// `rgb:R/G/B`..`rgb:RRRR/GGGG/BBBB`, `rgbi:r/g/b`, and bare `RRGGBB`.
fn parse_osc_color(raw: &str) -> Option<Rgb> {
    let s = raw.trim();
    if let Some(rest) = s.strip_prefix("rgb:").or_else(|| s.strip_prefix("RGB:")) {
        let mut parts = rest.split('/');
        let r = parse_hex_component(parts.next()?)?;
        let g = parse_hex_component(parts.next()?)?;
        let b = parse_hex_component(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        return Some(Rgb(r, g, b));
    }
    if let Some(rest) = s.strip_prefix("rgbi:").or_else(|| s.strip_prefix("RGBi:")) {
        let mut parts = rest.split('/');
        let r = (parts.next()?.parse::<f32>().ok()?.clamp(0.0, 1.0) * 255.0).round() as u8;
        let g = (parts.next()?.parse::<f32>().ok()?.clamp(0.0, 1.0) * 255.0).round() as u8;
        let b = (parts.next()?.parse::<f32>().ok()?.clamp(0.0, 1.0) * 255.0).round() as u8;
        if parts.next().is_some() {
            return None;
        }
        return Some(Rgb(r, g, b));
    }
    let hex = s.strip_prefix('#').unwrap_or(s);
    if !hex.is_ascii() {
        return None;
    }
    match hex.len() {
        3 => Some(Rgb(
            parse_hex_component(&hex[0..1])?,
            parse_hex_component(&hex[1..2])?,
            parse_hex_component(&hex[2..3])?,
        )),
        6 => Some(Rgb(
            u8::from_str_radix(&hex[0..2], 16).ok()?,
            u8::from_str_radix(&hex[2..4], 16).ok()?,
            u8::from_str_radix(&hex[4..6], 16).ok()?,
        )),
        9 => Some(Rgb(
            parse_hex_component(&hex[0..3])?,
            parse_hex_component(&hex[3..6])?,
            parse_hex_component(&hex[6..9])?,
        )),
        12 => Some(Rgb(
            parse_hex_component(&hex[0..4])?,
            parse_hex_component(&hex[4..8])?,
            parse_hex_component(&hex[8..12])?,
        )),
        _ => None,
    }
}
