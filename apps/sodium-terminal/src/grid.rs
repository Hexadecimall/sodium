//! Cell-addressable VT100/xterm terminal grid.
//!
//! Includes full ConPTY / modern-TUI fidelity:
//! - Proper deferred auto-wrap (`pending_wrap`) so `cursor_col` stays strictly
//!   in `0..cols` (eliminating OOB slice panics on erase-in-line/display).
//! - ECH (`CSI Ps X`), REP (`CSI Ps b`), SU/SD (`CSI Ps S`/`T`), BCE
//!   (Background Color Erase), DECTCEM (`?25h`/`?25l`), DECSC/DECRC full state
//!   save/restore, colon-separated SGR (`38:2::R:G:B`, `4:x`), strikethrough,
//!   invisible text, OSC 0/2 title, and rectangular/linear text selection.

use std::collections::VecDeque;

use crate::config::Theme;
use crate::keyboard::KittyState;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub fn to_rgba(self, alpha: f32) -> gpui::Rgba {
        gpui::Rgba {
            r: self.0 as f32 / 255.0,
            g: self.1 as f32 / 255.0,
            b: self.2 as f32 / 255.0,
            a: alpha,
        }
    }

    pub fn to_hsla(self, alpha: f32) -> gpui::Hsla {
        self.to_rgba(alpha).into()
    }

    pub fn blend(self, other: Rgb, t: f32) -> Rgb {
        let lerp = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round().clamp(0.0, 255.0) as u8;
        Rgb(lerp(self.0, other.0), lerp(self.1, other.1), lerp(self.2, other.2))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub c: char,
    pub fg: Rgb,
    pub bg: Rgb,
    /// True if `bg` is the terminal's default background (so window opacity
    /// applies cleanly while explicit colored backgrounds stay visible).
    pub default_bg: bool,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub inverse: bool,
    pub faint: bool,
    pub invisible: bool,
}

#[derive(Clone, Copy)]
struct Attrs {
    fg: Rgb,
    bg: Rgb,
    default_fg: bool,
    default_bg: bool,
    fg_ansi_idx: Option<u8>,
    bold: bool,
    italic: bool,
    underline: bool,
    strikethrough: bool,
    inverse: bool,
    faint: bool,
    invisible: bool,
}

impl Attrs {
    fn fresh(theme: &Theme) -> Self {
        Self {
            fg: theme.foreground,
            bg: theme.background,
            default_fg: true,
            default_bg: true,
            fg_ansi_idx: None,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            inverse: false,
            faint: false,
            invisible: false,
        }
    }
}

#[derive(Clone, Copy)]
struct SavedCursor {
    row: usize,
    col: usize,
    pending_wrap: bool,
    attrs: Attrs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DynamicColorChange {
    Foreground(Option<Rgb>),
    Background(Option<Rgb>),
    Cursor(Option<Rgb>),
    SelectionBg(Option<Rgb>),
    Accent(Option<Rgb>),
    Palette(usize, Option<Rgb>),
    ResetAllPalette,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseMode {
    Normal, // ?1000
    Button, // ?1002
    Any,    // ?1003
}

/// Text selection endpoints in virtual-line coordinates (0 = oldest scrollback
/// line, `scrollback.len() + row` = live grid row).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: (usize, usize), // (virtual_row, col)
    pub focus: (usize, usize),
}

impl Selection {
    pub fn ordered(self) -> ((usize, usize), (usize, usize)) {
        if self.anchor <= self.focus {
            (self.anchor, self.focus)
        } else {
            (self.focus, self.anchor)
        }
    }

    pub fn contains(self, vrow: usize, col: usize) -> bool {
        let ((r0, c0), (r1, c1)) = self.ordered();
        if vrow < r0 || vrow > r1 {
            return false;
        }
        if r0 == r1 {
            col >= c0 && col <= c1
        } else if vrow == r0 {
            col >= c0
        } else if vrow == r1 {
            col <= c1
        } else {
            true
        }
    }
}

pub struct Grid {
    pub cols: usize,
    pub rows: usize,
    cells: Vec<Cell>,
    primary_cells: Option<Vec<Cell>>,
    primary_cursor: (usize, usize, bool),
    primary_attrs: Option<Attrs>,
    primary_saved_cursor: Option<SavedCursor>,
    primary_kitty: Option<KittyState>,
    pub scrollback: VecDeque<Vec<Cell>>,
    pub scrollback_pushed_total: u64,
    pub scrollback_evicted_total: u64,
    pub cursor_row: usize,
    pub cursor_col: usize,
    /// VT100 deferred auto-wrap: set after writing into `cols - 1`; the next
    /// printable character wraps to `(row + 1, 0)` while cursor moves / erases
    /// clear it without jumping out of bounds.
    pending_wrap: bool,
    /// Last printed character for `CSI Ps b` (REP).
    last_printed: Option<char>,
    attrs: Attrs,
    saved_cursor: SavedCursor,
    pub max_scrollback: usize,
    pub theme: Theme,
    pub kitty_keyboard: KittyState,
    pub bracketed_paste: bool,
    scroll_top: usize,
    scroll_bottom: usize,
    pub mouse_mode: Option<MouseMode>,
    pub mouse_sgr: bool,
    pub app_cursor_keys: bool,
    pub auto_wrap: bool,
    pub cursor_visible: bool,
    pub synchronized_update: bool,
    pub title: Option<String>,
    pub bell_count: u64,
    pub pending_color_changes: Vec<DynamicColorChange>,
    palette_256_overrides: [Option<Rgb>; 256],
    last_narrow_cell: Option<(usize, usize)>,
}

impl Grid {
    pub fn new(cols: usize, rows: usize, theme: Theme) -> Self {
        let attrs = Attrs::fresh(&theme);
        let blank = Cell {
            c: ' ',
            fg: theme.foreground,
            bg: theme.background,
            default_bg: true,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            inverse: false,
            faint: false,
            invisible: false,
        };
        let max_scrollback = theme.scrollback_lines;
        Self {
            cols,
            rows,
            cells: vec![blank; cols * rows],
            primary_cells: None,
            primary_cursor: (0, 0, false),
            primary_attrs: None,
            primary_saved_cursor: None,
            primary_kitty: None,
            scrollback: VecDeque::new(),
            scrollback_pushed_total: 0,
            scrollback_evicted_total: 0,
            cursor_row: 0,
            cursor_col: 0,
            pending_wrap: false,
            last_printed: None,
            attrs,
            saved_cursor: SavedCursor {
                row: 0,
                col: 0,
                pending_wrap: false,
                attrs,
            },
            max_scrollback,
            theme,
            kitty_keyboard: KittyState::default(),
            bracketed_paste: false,
            scroll_top: 0,
            scroll_bottom: rows.saturating_sub(1),
            mouse_mode: None,
            mouse_sgr: false,
            app_cursor_keys: false,
            auto_wrap: true,
            cursor_visible: true,
            synchronized_update: false,
            title: None,
            bell_count: 0,
            pending_color_changes: Vec::new(),
            palette_256_overrides: [None; 256],
            last_narrow_cell: None,
        }
    }

    pub fn is_alt_screen(&self) -> bool {
        self.primary_cells.is_some()
    }

    pub fn set_osc_palette(&mut self, idx: usize, rgb: Option<Rgb>) {
        if idx < 256 {
            self.palette_256_overrides[idx] = rgb;
        }
        if idx < 16 {
            // Queue the palette change for `apply_osc_color_changes -> update_theme`
            // without prematurely mutating `self.theme.palette[idx]`, so
            // `update_theme`'s `old_palette` check remaps existing cells in-place!
            self.pending_color_changes
                .push(DynamicColorChange::Palette(idx, rgb));
        }
    }

    pub fn reset(&mut self) {
        self.primary_cells = None;
        self.primary_attrs = None;
        self.primary_saved_cursor = None;
        self.primary_kitty = None;
        self.attrs = Attrs::fresh(&self.theme);
        self.saved_cursor = SavedCursor {
            row: 0,
            col: 0,
            pending_wrap: false,
            attrs: self.attrs,
        };
        let blank = self.blank_cell();
        self.cells.fill(blank);
        self.cursor_row = 0;
        self.cursor_col = 0;
        self.pending_wrap = false;
        self.auto_wrap = true;
        self.last_narrow_cell = None;
        self.scroll_top = 0;
        self.scroll_bottom = self.rows.saturating_sub(1);
        self.mouse_mode = None;
        self.mouse_sgr = false;
        self.app_cursor_keys = false;
        self.bracketed_paste = false;
        self.cursor_visible = true;
        self.synchronized_update = false;
        self.kitty_keyboard = KittyState::default();
    }

    pub fn clear_palette_overrides(&mut self) {
        self.palette_256_overrides = [None; 256];
    }

    pub fn reset_all_osc_palette(&mut self) {
        self.palette_256_overrides = [None; 256];
        self.pending_color_changes
            .push(DynamicColorChange::ResetAllPalette);
    }

    pub fn update_theme(&mut self, theme: Theme) {
        let old_bg = self.theme.background;
        let old_fg = self.theme.foreground;
        let old_palette = self.theme.palette;
        self.max_scrollback = theme.scrollback_lines;
        if self.scrollback.len() > self.max_scrollback {
            let excess = self.scrollback.len() - self.max_scrollback;
            self.scrollback.drain(0..excess);
            self.scrollback_evicted_total =
                self.scrollback_evicted_total.saturating_add(excess as u64);
        }
        let remap_cell = |cell: &mut Cell| {
            if cell.default_bg {
                cell.bg = theme.background;
            } else if cell.inverse && cell.bg == old_fg {
                cell.bg = theme.foreground;
            } else if let Some(i) = old_palette.iter().position(|&c| c == cell.bg) {
                cell.bg = theme.palette[i];
            }
            if cell.fg == old_fg && !cell.inverse {
                cell.fg = theme.foreground;
            } else if cell.inverse && cell.fg == old_bg {
                cell.fg = theme.background;
            } else if let Some(i) = old_palette.iter().position(|&c| c == cell.fg) {
                cell.fg = theme.palette[i];
            }
        };
        // Refresh default fg/bg and ANSI palette cells in-place across the
        // screen and scrollback so shell profiles & theme switches recolor
        // everything immediately!
        for cell in &mut self.cells {
            remap_cell(cell);
        }
        if let Some(primary) = &mut self.primary_cells {
            for cell in primary.iter_mut() {
                remap_cell(cell);
            }
        }
        for row in &mut self.scrollback {
            for cell in row.iter_mut() {
                remap_cell(cell);
            }
        }
        let update_attrs = |a: &mut Attrs| {
            if a.default_fg {
                a.fg = theme.foreground;
            } else if let Some(idx) = a.fg_ansi_idx {
                a.fg = theme.palette[(idx as usize).min(15)];
            }
            if a.default_bg {
                a.bg = theme.background;
            }
        };
        update_attrs(&mut self.attrs);
        update_attrs(&mut self.saved_cursor.attrs);
        if let Some(pa) = &mut self.primary_attrs {
            update_attrs(pa);
        }
        if let Some(ps) = &mut self.primary_saved_cursor {
            update_attrs(&mut ps.attrs);
        }
        self.theme = theme;
    }

    fn blank_cell(&self) -> Cell {
        Cell {
            c: ' ',
            fg: self.theme.foreground,
            bg: self.theme.background,
            default_bg: true,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            inverse: false,
            faint: false,
            invisible: false,
        }
    }

    /// Background Color Erase (BCE) cell used by erase/delete/insert/scroll ops.
    fn erase_cell(&self) -> Cell {
        Cell {
            c: ' ',
            fg: self.attrs.fg,
            bg: self.attrs.bg,
            default_bg: self.attrs.default_bg,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            inverse: false,
            faint: false,
            invisible: false,
        }
    }

    pub fn blank_cell_for_scrollback(&self) -> Cell {
        self.blank_cell()
    }

    pub fn cell(&self, row: usize, col: usize) -> Cell {
        self.cells
            .get(row * self.cols + col)
            .copied()
            .unwrap_or_else(|| self.blank_cell())
    }

    fn push_scrollback_row(&mut self, row: Vec<Cell>) {
        if self.max_scrollback == 0 {
            return;
        }
        self.scrollback.push_back(row);
        self.scrollback_pushed_total = self.scrollback_pushed_total.wrapping_add(1);
        while self.scrollback.len() > self.max_scrollback {
            self.scrollback.pop_front();
            self.scrollback_evicted_total = self.scrollback_evicted_total.wrapping_add(1);
        }
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        let cols = cols.max(2);
        let rows = rows.max(2);
        if cols == self.cols && rows == self.rows {
            return;
        }
        // When shrinking vertically on primary screen, push overflow top rows
        // into scrollback so the bottom prompt & cursor are preserved!
        if self.primary_cells.is_none() && rows < self.rows && self.cursor_row >= rows {
            let overflow = (self.cursor_row + 1 - rows).min(self.rows - rows);
            for r in 0..overflow {
                let start = r * self.cols;
                let row = self.cells[start..start + self.cols].to_vec();
                self.push_scrollback_row(row);
            }
            let keep_rows = self.rows - overflow;
            self.cells.copy_within(overflow * self.cols..self.rows * self.cols, 0);
            let blank = self.blank_cell();
            for c in &mut self.cells[keep_rows * self.cols..] {
                *c = blank;
            }
            self.cursor_row = self.cursor_row.saturating_sub(overflow);
        }
        let blank = self.blank_cell();
        self.cells = reflow(&self.cells, self.cols, self.rows, cols, rows, blank);
        if let Some(parked) = &self.primary_cells {
            self.primary_cells = Some(reflow(parked, self.cols, self.rows, cols, rows, blank));
        }
        self.cols = cols;
        self.rows = rows;
        self.cursor_row = self.cursor_row.min(rows - 1);
        self.cursor_col = self.cursor_col.min(cols - 1);
        self.pending_wrap = false;
        self.scroll_top = 0;
        self.scroll_bottom = rows - 1;
    }

    pub fn set_scroll_region(&mut self, top: usize, bottom: usize) {
        let top = top.min(self.rows.saturating_sub(1));
        let bottom = bottom.min(self.rows.saturating_sub(1));
        if top < bottom {
            self.scroll_top = top;
            self.scroll_bottom = bottom;
        } else {
            self.scroll_top = 0;
            self.scroll_bottom = self.rows.saturating_sub(1);
        }
        self.cursor_row = self.scroll_top;
        self.cursor_col = 0;
        self.pending_wrap = false;
    }

    pub fn enter_alt_screen(&mut self) {
        if self.primary_cells.is_some() {
            return;
        }
        self.primary_cursor = (self.cursor_row, self.cursor_col, self.pending_wrap);
        self.primary_attrs = Some(self.attrs);
        self.primary_saved_cursor = Some(self.saved_cursor);
        self.primary_kitty = Some(std::mem::take(&mut self.kitty_keyboard));
        let blank = self.blank_cell();
        let alt = vec![blank; self.cols * self.rows];
        self.primary_cells = Some(std::mem::replace(&mut self.cells, alt));
        self.attrs = Attrs::fresh(&self.theme);
        self.saved_cursor = SavedCursor {
            row: 0,
            col: 0,
            pending_wrap: false,
            attrs: self.attrs,
        };
        self.cursor_row = 0;
        self.cursor_col = 0;
        self.pending_wrap = false;
        self.auto_wrap = true;
        self.last_narrow_cell = None;
        self.scroll_top = 0;
        self.scroll_bottom = self.rows.saturating_sub(1);
    }

    pub fn exit_alt_screen(&mut self) {
        let Some(primary) = self.primary_cells.take() else { return };
        self.cells = primary;
        (self.cursor_row, self.cursor_col, self.pending_wrap) = self.primary_cursor;
        if let Some(a) = self.primary_attrs.take() {
            self.attrs = a;
        }
        if let Some(sc) = self.primary_saved_cursor.take() {
            self.saved_cursor = sc;
        }
        if let Some(kk) = self.primary_kitty.take() {
            self.kitty_keyboard = kk;
        }
        self.cursor_row = self.cursor_row.min(self.rows.saturating_sub(1));
        self.cursor_col = self.cursor_col.min(self.cols.saturating_sub(1));
        self.scroll_top = 0;
        self.scroll_bottom = self.rows.saturating_sub(1);
    }

    fn idx(&self, row: usize, col: usize) -> usize {
        row * self.cols + col
    }

    fn current_attrs_cell(&self, c: char) -> Cell {
        let a = self.attrs;
        let effective_fg = if self.theme.bold_is_bright && a.bold {
            if let Some(idx) = a.fg_ansi_idx {
                if idx < 8 {
                    self.theme.palette[(idx + 8) as usize]
                } else {
                    a.fg
                }
            } else {
                a.fg
            }
        } else {
            a.fg
        };

        Cell {
            c,
            fg: if a.inverse { a.bg } else { effective_fg },
            bg: if a.inverse { effective_fg } else { a.bg },
            default_bg: !a.inverse && a.default_bg,
            bold: a.bold,
            italic: a.italic,
            underline: a.underline,
            strikethrough: a.strikethrough,
            inverse: a.inverse,
            faint: a.faint,
            invisible: a.invisible,
        }
    }

    /// Clears the partner half if overwriting/erasing half of a 2-cell wide char.
    fn clear_wide_partner(&mut self, row: usize, col: usize) {
        let row_start = row * self.cols;
        let idx = row_start + col;
        if idx >= self.cells.len() {
            return;
        }
        let blank = self.erase_cell();
        if self.cells[idx].c == '\0' && col > 0 {
            self.cells[idx - 1] = blank;
        } else if col + 1 < self.cols && self.cells[idx + 1].c == '\0' {
            self.cells[idx + 1] = blank;
        }
    }

    pub fn print(&mut self, c: char) {
        // Unicode Variation Selector-16 (`U+FE0F`) promotes a preceding narrow
        // emoji-capable symbol (`⚙`, `⏱`, `⚠`, `☀`, `❄`, `✈`, `❤`, etc.) to
        // 2-cell Emoji Presentation so it never overlaps the next character!
        if c == '\u{FE0F}' {
            if let Some((r, col)) = self.last_narrow_cell.take() {
                if r == self.cursor_row && col + 1 < self.cols {
                    let prev_c = self.cells[r * self.cols + col].c;
                    if is_vs16_emoji_symbol(prev_c) {
                        self.clear_wide_partner(r, col + 1);
                        let cont_idx = r * self.cols + col + 1;
                        self.cells[cont_idx] = self.current_attrs_cell('\0');
                        if col + 2 >= self.cols {
                            self.cursor_col = self.cols.saturating_sub(1);
                            self.pending_wrap = self.auto_wrap;
                        } else {
                            self.cursor_col = col + 2;
                        }
                    }
                }
            }
            return;
        }

        // `㉿` (U+327F) is widely used in Kali/Ark prompts as a single-cell
        // separator glyph (rendered 1 cell wide in Nerd Fonts & Windows ConPTY),
        // even though Unicode EAW classifies it as Wide (2) — keeping it 1 cell
        // prevents an awkward blank gap in `user㉿host` and prevents 1-column
        // right-edge clipping on full-width status bars!
        let raw_width = if c == '\u{327F}' {
            1
        } else {
            unicode_width::UnicodeWidthChar::width(c).unwrap_or(1)
        };
        // Zero-width characters (combining marks, VS15, ZWJ U+200D) must not
        // advance the cursor or shift TUI borders.
        if raw_width == 0 {
            return;
        }
        let width = raw_width.min(2);
        self.last_printed = Some(c);
        self.last_narrow_cell = None;

        if self.pending_wrap {
            self.pending_wrap = false;
            if self.auto_wrap {
                self.cursor_col = 0;
                self.newline();
            }
        }
        if width == 2 && self.cursor_col + 1 >= self.cols {
            if self.auto_wrap {
                self.clear_wide_partner(self.cursor_row, self.cursor_col);
                let idx = self.idx(self.cursor_row, self.cursor_col);
                self.cells[idx] = self.erase_cell();
                self.cursor_col = 0;
                self.newline();
            } else {
                return;
            }
        }

        let write_row = self.cursor_row;
        let write_col = self.cursor_col;
        self.clear_wide_partner(write_row, write_col);
        let idx = self.idx(write_row, write_col);
        self.cells[idx] = self.current_attrs_cell(c);

        if width == 2 {
            if write_col + 1 < self.cols {
                self.clear_wide_partner(write_row, write_col + 1);
                let next_idx = self.idx(write_row, write_col + 1);
                self.cells[next_idx] = self.current_attrs_cell('\0');
            }
            if write_col + 2 >= self.cols {
                self.cursor_col = self.cols.saturating_sub(1);
                self.pending_wrap = self.auto_wrap;
            } else {
                self.cursor_col = write_col + 2;
            }
        } else {
            self.last_narrow_cell = Some((write_row, write_col));
            if write_col + 1 >= self.cols {
                self.cursor_col = self.cols.saturating_sub(1);
                self.pending_wrap = self.auto_wrap;
            } else {
                self.cursor_col = write_col + 1;
            }
        }
    }

    /// REP (`CSI Ps b`) — repeat the most recently printed character `n` times.
    /// ConPTY uses this aggressively for space padding/clearing.
    pub fn repeat_last_char(&mut self, n: usize) {
        let Some(c) = self.last_printed else { return };
        let count = n.min(self.cols * self.rows);
        for _ in 0..count {
            self.print(c);
        }
    }

    pub fn newline(&mut self) {
        self.pending_wrap = false;
        if self.cursor_row == self.scroll_bottom {
            self.scroll_up_region(1, true);
        } else if self.cursor_row + 1 < self.rows {
            self.cursor_row += 1;
        }
    }

    pub fn reverse_index(&mut self) {
        self.pending_wrap = false;
        if self.cursor_row == self.scroll_top {
            self.scroll_down_region(1);
        } else if self.cursor_row > 0 {
            self.cursor_row -= 1;
        }
    }

    /// `CSI Ps S` (SU) — scroll region up by `n` lines.
    pub fn scroll_up(&mut self, n: usize) {
        self.scroll_up_region(n, true);
    }

    /// `CSI Ps T` (SD) — scroll region down by `n` lines.
    pub fn scroll_down(&mut self, n: usize) {
        self.scroll_down_region(n);
    }

    fn scroll_up_region(&mut self, n: usize, record_scrollback: bool) {
        let (top, bottom) = (self.scroll_top, self.scroll_bottom.min(self.rows - 1));
        if top > bottom || n == 0 {
            return;
        }
        let region_height = bottom - top + 1;
        let count = n.min(region_height);
        let blank = self.erase_cell();
        let save_to_history = record_scrollback
            && top == 0
            && bottom == self.rows - 1
            && self.primary_cells.is_none();

        if save_to_history {
            for r in 0..count {
                let start = r * self.cols;
                let row: Vec<Cell> = self.cells[start..start + self.cols].to_vec();
                self.push_scrollback_row(row);
            }
        }
        if count < region_height {
            let src_start = (top + count) * self.cols;
            let src_end = (bottom + 1) * self.cols;
            let dst_start = top * self.cols;
            self.cells.copy_within(src_start..src_end, dst_start);
        }
        let blank_start = (bottom + 1 - count) * self.cols;
        let blank_end = (bottom + 1) * self.cols;
        for c in &mut self.cells[blank_start..blank_end] {
            *c = blank;
        }
    }

    fn scroll_down_region(&mut self, n: usize) {
        let (top, bottom) = (self.scroll_top, self.scroll_bottom.min(self.rows - 1));
        if top > bottom || n == 0 {
            return;
        }
        let region_height = bottom - top + 1;
        let count = n.min(region_height);
        let blank = self.erase_cell();
        if count < region_height {
            let src_start = top * self.cols;
            let src_end = (bottom + 1 - count) * self.cols;
            let dst_start = (top + count) * self.cols;
            self.cells.copy_within(src_start..src_end, dst_start);
        }
        let blank_start = top * self.cols;
        let blank_end = (top + count) * self.cols;
        for c in &mut self.cells[blank_start..blank_end] {
            *c = blank;
        }
    }

    pub fn insert_lines(&mut self, n: usize) {
        self.pending_wrap = false;
        if self.cursor_row < self.scroll_top || self.cursor_row > self.scroll_bottom {
            return;
        }
        let saved_top = self.scroll_top;
        self.scroll_top = self.cursor_row;
        self.scroll_down_region(n);
        self.scroll_top = saved_top;
    }

    pub fn delete_lines(&mut self, n: usize) {
        self.pending_wrap = false;
        if self.cursor_row < self.scroll_top || self.cursor_row > self.scroll_bottom {
            return;
        }
        let saved_top = self.scroll_top;
        self.scroll_top = self.cursor_row;
        self.scroll_up_region(n, false);
        self.scroll_top = saved_top;
    }

    pub fn carriage_return(&mut self) {
        self.pending_wrap = false;
        self.cursor_col = 0;
    }

    pub fn backspace(&mut self) {
        self.pending_wrap = false;
        if self.cursor_col > 0 {
            self.cursor_col -= 1;
        }
    }

    pub fn tab(&mut self) {
        self.pending_wrap = false;
        let next = ((self.cursor_col / 8) + 1) * 8;
        self.cursor_col = next.min(self.cols.saturating_sub(1));
    }

    pub fn cursor_up(&mut self, n: usize) {
        self.pending_wrap = false;
        self.cursor_row = self.cursor_row.saturating_sub(n);
    }

    pub fn cursor_down(&mut self, n: usize) {
        self.pending_wrap = false;
        self.cursor_row = (self.cursor_row + n).min(self.rows - 1);
    }

    pub fn cursor_forward(&mut self, n: usize) {
        self.pending_wrap = false;
        self.cursor_col = (self.cursor_col + n).min(self.cols - 1);
    }

    pub fn cursor_back(&mut self, n: usize) {
        self.pending_wrap = false;
        self.cursor_col = self.cursor_col.saturating_sub(n);
    }

    pub fn cursor_to(&mut self, row: usize, col: usize) {
        self.pending_wrap = false;
        self.cursor_row = row.min(self.rows - 1);
        self.cursor_col = col.min(self.cols - 1);
    }

    pub fn save_cursor(&mut self) {
        self.saved_cursor = SavedCursor {
            row: self.cursor_row,
            col: self.cursor_col,
            pending_wrap: self.pending_wrap,
            attrs: self.attrs,
        };
    }

    pub fn restore_cursor(&mut self) {
        self.cursor_row = self.saved_cursor.row.min(self.rows - 1);
        self.cursor_col = self.saved_cursor.col.min(self.cols - 1);
        self.pending_wrap = self.saved_cursor.pending_wrap;
        self.attrs = self.saved_cursor.attrs;
    }

    /// Erase in display: 0 = cursor..end, 1 = start..cursor, 2 = screen, 3 = scrollback only.
    pub fn erase_in_display(&mut self, mode: u16) {
        self.pending_wrap = false;
        let blank = self.erase_cell();
        match mode {
            0 => {
                self.clear_wide_partner(self.cursor_row, self.cursor_col);
                let from = self.idx(self.cursor_row, self.cursor_col).min(self.cells.len());
                for cell in &mut self.cells[from..] {
                    *cell = blank;
                }
            }
            1 => {
                if !self.cells.is_empty() {
                    self.clear_wide_partner(self.cursor_row, self.cursor_col);
                    let to = self.idx(self.cursor_row, self.cursor_col).min(self.cells.len() - 1);
                    for cell in &mut self.cells[..=to] {
                        *cell = blank;
                    }
                }
            }
            2 => {
                self.cells.iter_mut().for_each(|c| *c = blank);
            }
            3 => {
                self.scrollback.clear();
            }
            _ => {}
        }
    }

    /// Erase in line: 0 = cursor..end, 1 = start..cursor, 2 = whole line.
    pub fn erase_in_line(&mut self, mode: u16) {
        self.pending_wrap = false;
        let blank = self.erase_cell();
        let row_start = self.cursor_row * self.cols;
        let col = self.cursor_col.min(self.cols.saturating_sub(1));
        match mode {
            0 => {
                self.clear_wide_partner(self.cursor_row, col);
                for c in &mut self.cells[row_start + col..row_start + self.cols] {
                    *c = blank;
                }
            }
            1 => {
                self.clear_wide_partner(self.cursor_row, col);
                for c in &mut self.cells[row_start..=row_start + col] {
                    *c = blank;
                }
            }
            2 => {
                for c in &mut self.cells[row_start..row_start + self.cols] {
                    *c = blank;
                }
            }
            _ => {}
        }
    }

    /// ECH (`CSI Ps X`) — erase `n` characters starting at cursor without moving cursor.
    /// Windows ConPTY emits this constantly when clearing PSReadLine ghost text!
    pub fn erase_chars(&mut self, n: usize) {
        self.pending_wrap = false;
        let row_start = self.cursor_row * self.cols;
        let start = row_start + self.cursor_col.min(self.cols.saturating_sub(1));
        let end = (start + n).min(row_start + self.cols);
        let blank = self.erase_cell();
        for c in &mut self.cells[start..end] {
            *c = blank;
        }
    }

    pub fn delete_chars(&mut self, n: usize) {
        self.pending_wrap = false;
        let row_start = self.cursor_row * self.cols;
        let row_end = row_start + self.cols;
        let start = row_start + self.cursor_col.min(self.cols.saturating_sub(1));
        let n = n.min(row_end.saturating_sub(start));
        self.cells.copy_within(start + n..row_end, start);
        let blank = self.erase_cell();
        for c in &mut self.cells[row_end - n..row_end] {
            *c = blank;
        }
    }

    pub fn insert_chars(&mut self, n: usize) {
        self.pending_wrap = false;
        let row_start = self.cursor_row * self.cols;
        let row_end = row_start + self.cols;
        let start = row_start + self.cursor_col.min(self.cols.saturating_sub(1));
        let n = n.min(row_end.saturating_sub(start));
        self.cells.copy_within(start..row_end - n, start + n);
        let blank = self.erase_cell();
        for c in &mut self.cells[start..start + n] {
            *c = blank;
        }
    }

    /// Full SGR handler supporting both semicolon (`38;2;R;G;B`) and colon
    /// (`38:2::R:G:B`, `4:3`) subparameters.
    pub fn sgr_groups(&mut self, groups: &[&[u16]]) {
        if groups.is_empty() {
            self.attrs = Attrs::fresh(&self.theme);
            return;
        }
        let mut i = 0;
        while i < groups.len() {
            let g = groups[i];
            let code = g.first().copied().unwrap_or(0);
            match code {
                0 => self.attrs = Attrs::fresh(&self.theme),
                1 => self.attrs.bold = true,
                2 => self.attrs.faint = true,
                3 => self.attrs.italic = true,
                4 => {
                    // `4` or `4:1..5` enables underline; `4:0` disables it.
                    let sub = g.get(1).copied().unwrap_or(1);
                    self.attrs.underline = sub != 0;
                }
                7 => self.attrs.inverse = true,
                8 => self.attrs.invisible = true,
                9 => self.attrs.strikethrough = true,
                22 => {
                    self.attrs.bold = false;
                    self.attrs.faint = false;
                }
                23 => self.attrs.italic = false,
                24 => self.attrs.underline = false,
                27 => self.attrs.inverse = false,
                28 => self.attrs.invisible = false,
                29 => self.attrs.strikethrough = false,
                30..=37 => {
                    let idx = (code - 30) as u8;
                    self.attrs.fg = self.theme.palette[idx as usize];
                    self.attrs.default_fg = false;
                    self.attrs.fg_ansi_idx = Some(idx);
                }
                39 => {
                    self.attrs.fg = self.theme.foreground;
                    self.attrs.default_fg = true;
                    self.attrs.fg_ansi_idx = None;
                }
                40..=47 => {
                    self.attrs.bg = self.theme.palette[(code - 40) as usize];
                    self.attrs.default_bg = false;
                }
                49 => {
                    self.attrs.bg = self.theme.background;
                    self.attrs.default_bg = true;
                }
                90..=97 => {
                    let idx = (code - 90 + 8) as u8;
                    self.attrs.fg = self.theme.palette[idx as usize];
                    self.attrs.default_fg = false;
                    self.attrs.fg_ansi_idx = Some(idx);
                }
                100..=107 => {
                    self.attrs.bg = self.theme.palette[(code - 100 + 8) as usize];
                    self.attrs.default_bg = false;
                }
                38 | 48 => {
                    let target_fg = code == 38;
                    if g.len() >= 3 {
                        // Colon form: `38:5:N` or `38:2:CS:R:G:B` or `38:2:R:G:B`
                        let rgb = if g[1] == 5 {
                            Some(self.palette_256(g[2]))
                        } else if g[1] == 2 && g.len() >= 6 {
                            Some(Rgb(g[3] as u8, g[4] as u8, g[5] as u8))
                        } else if g[1] == 2 && g.len() >= 5 {
                            Some(Rgb(g[2] as u8, g[3] as u8, g[4] as u8))
                        } else {
                            None
                        };
                        if let Some(rgb) = rgb {
                            if target_fg {
                                self.attrs.fg = rgb;
                                self.attrs.default_fg = false;
                                self.attrs.fg_ansi_idx = None;
                            } else {
                                self.attrs.bg = rgb;
                                self.attrs.default_bg = false;
                            }
                        }
                    } else {
                        // Semicolon form: `38;5;N` or `38;2;R;G;B`
                        let mode = groups.get(i + 1).and_then(|x| x.first()).copied();
                        if mode == Some(5) {
                            if let Some(n) = groups.get(i + 2).and_then(|x| x.first()).copied() {
                                let rgb = self.palette_256(n);
                                if target_fg {
                                    self.attrs.fg = rgb;
                                    self.attrs.default_fg = false;
                                    self.attrs.fg_ansi_idx = None;
                                } else {
                                    self.attrs.bg = rgb;
                                    self.attrs.default_bg = false;
                                }
                            }
                            i += 2;
                        } else if mode == Some(2) {
                            let r = groups.get(i + 2).and_then(|x| x.first()).copied();
                            let g_ch = groups.get(i + 3).and_then(|x| x.first()).copied();
                            let b = groups.get(i + 4).and_then(|x| x.first()).copied();
                            if let (Some(r), Some(g_ch), Some(b)) = (r, g_ch, b) {
                                let rgb = Rgb(r as u8, g_ch as u8, b as u8);
                                if target_fg {
                                    self.attrs.fg = rgb;
                                    self.attrs.default_fg = false;
                                    self.attrs.fg_ansi_idx = None;
                                } else {
                                    self.attrs.bg = rgb;
                                    self.attrs.default_bg = false;
                                }
                            }
                            i += 4;
                        }
                    }
                }
                // SGR 58 (underline color, colon or semicolon form) & 59 (reset):
                // consume sub-arguments so `58;2;R;G;B` / `58;5;N` never corrupt
                // subsequent cell attributes (faint/bold/inverse/fg/bg)!
                58 => {
                    if g.len() == 1 {
                        let mode = groups.get(i + 1).and_then(|x| x.first()).copied();
                        if mode == Some(5) {
                            i += 2;
                        } else if mode == Some(2) {
                            i += 4;
                        }
                    }
                }
                59 => {}
                _ => {}
            }
            i += 1;
        }
    }

    pub fn palette_256(&self, n: u16) -> Rgb {
        if (n as usize) < 256 {
            if let Some(override_rgb) = self.palette_256_overrides[n as usize] {
                return override_rgb;
            }
        }
        match n {
            0..=15 => self.theme.palette[n as usize],
            16..=231 => {
                let n = n - 16;
                let r = n / 36;
                let g = (n / 6) % 6;
                let b = n % 6;
                let scale = |v: u16| if v == 0 { 0 } else { 55 + v as u8 * 40 };
                Rgb(scale(r), scale(g), scale(b))
            }
            232..=255 => {
                let level = 8 + (n - 232) * 10;
                Rgb(level as u8, level as u8, level as u8)
            }
            _ => self.theme.foreground,
        }
    }

    /// Extracts selected text across scrollback + live grid rows.
    pub fn extract_selection(&self, sel: Selection) -> String {
        let ((r0, c0), (r1, c1)) = sel.ordered();
        let history_len = self.scrollback.len();
        let total_rows = history_len + self.rows;
        let mut out = String::new();

        let last_vrow = r1.min(total_rows.saturating_sub(1));
        for vrow in r0..=last_vrow {
            let mut start_col = if vrow == r0 { c0 } else { 0 };
            let end_col = if vrow == r1 { c1 } else { self.cols.saturating_sub(1) };
            let cell_at = |vr: usize, col: usize| -> Cell {
                if vr < history_len {
                    self.scrollback
                        .get(vr)
                        .and_then(|r| r.get(col))
                        .copied()
                        .unwrap_or_else(|| self.blank_cell())
                } else {
                    self.cell(vr - history_len, col)
                }
            };
            // If selection starts on the trailing half of a wide char, include its lead cell.
            if start_col > 0 && cell_at(vrow, start_col).c == '\0' {
                start_col -= 1;
            }
            let mut line = String::new();
            for col in start_col..=end_col.min(self.cols.saturating_sub(1)) {
                let cell = cell_at(vrow, col);
                if cell.c != '\0' {
                    line.push(cell.c);
                }
            }
            let trimmed = line.trim_end();
            out.push_str(trimmed);
            if vrow < last_vrow {
                out.push('\n');
            }
        }
        out
    }
}

/// Returns `true` for Unicode symbols/emoji whose text-default `unicode_width`
/// is 1 (e.g. `⏱` U+23F1, `⚙` U+2699, `⚠` U+26A0, `☀` U+2600, `❄` U+2744, `✈`
/// U+2708, `❤` U+2764), which widen to 2 cells under VS16 (`U+FE0F`) and must
/// use VS15 (`U+FE0E`) when constrained to a single column.
pub fn is_vs16_emoji_symbol(c: char) -> bool {
    let cp = c as u32;
    matches!(
        cp,
        0x231A..=0x231B
            | 0x23E9..=0x23FA
            | 0x25AA..=0x25AB
            | 0x25B6
            | 0x25C0
            | 0x25FB..=0x25FE
            | 0x2600..=0x27BF
            | 0x2934..=0x2935
            | 0x2B05..=0x2B07
            | 0x2B1B..=0x2B1C
            | 0x2B50
            | 0x2B55
            | 0x3030
            | 0x303D
            | 0x3297
            | 0x3299
    )
}

fn reflow(
    old: &[Cell],
    old_cols: usize,
    old_rows: usize,
    new_cols: usize,
    new_rows: usize,
    blank: Cell,
) -> Vec<Cell> {
    let mut new_cells = vec![blank; new_cols * new_rows];
    for r in 0..old_rows.min(new_rows) {
        for c in 0..old_cols.min(new_cols) {
            new_cells[r * new_cols + c] = old[r * old_cols + c];
        }
    }
    new_cells
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vs16_widens_emoji_symbol_to_two_cells() {
        let mut g = Grid::new(20, 4, Theme::default());
        g.print('⚙');
        g.print('\u{FE0F}');
        g.print('0');
        assert_eq!(g.cell(0, 0).c, '⚙');
        assert_eq!(g.cell(0, 1).c, '\0');
        assert_eq!(g.cell(0, 2).c, '0');
        assert_eq!(g.cursor_col, 3);
    }

    #[test]
    fn decawm_disabled_clamps_to_last_column_without_scrolling() {
        let mut g = Grid::new(4, 2, Theme::default());
        g.auto_wrap = false;
        g.cursor_to(1, 0);
        for ch in ['a', 'b', 'c', 'd', 'e'] {
            g.print(ch);
        }
        assert_eq!(g.cursor_row, 1);
        assert_eq!(g.cell(1, 3).c, 'e');
        assert_eq!(g.scrollback.len(), 0);
    }
}
