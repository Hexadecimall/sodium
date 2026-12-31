//! State and metadata for Sodium's live GPUI Settings Studio (`Ctrl+,` or
//! `Ctrl+Shift+P` -> "Open Settings Studio").
//!
//! Every control edits the live `Theme` immediately, updates GPUI/Win32 in real
//! time (including OS window reshaping, backdrop material, colors, and font),
//! and persists straight to `~/.sodium-config` so users never have to hand-edit
//! a config file.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    Themes,
    WindowShape,
    Typography,
    Shell,
    Behavior,
    Colors,
}

impl SettingsTab {
    pub const ALL: &'static [SettingsTab] = &[
        SettingsTab::Themes,
        SettingsTab::WindowShape,
        SettingsTab::Typography,
        SettingsTab::Shell,
        SettingsTab::Behavior,
        SettingsTab::Colors,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Themes => "Themes",
            Self::WindowShape => "Window & Shape",
            Self::Typography => "Font & Cursor",
            Self::Shell => "Shell & Profiles",
            Self::Behavior => "Behavior",
            Self::Colors => "Colors",
        }
    }
}

/// Which text input inside Settings currently has keyboard focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTextField {
    FontFamily,
    ShellPath,
    ShellArgs,
    CustomThemeName,
    NewProfileName,
    NewProfileCommand,
    NewProfileArgs,
    HexColor(ColorSlot),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorSlot {
    Background,
    Foreground,
    Cursor,
    Accent,
    SelectionBg,
    Ansi(usize),
}

impl ColorSlot {
    pub fn label(self) -> String {
        match self {
            Self::Background => "Background".into(),
            Self::Foreground => "Foreground".into(),
            Self::Cursor => "Cursor".into(),
            Self::Accent => "Accent".into(),
            Self::SelectionBg => "Selection BG".into(),
            Self::Ansi(i) => format!("ANSI {i:02}"),
        }
    }
}

/// Reusable single-line text input with character-indexed cursor, `Ctrl+A`
/// select-all state, word navigation, word deletion, and clipboard editing.
#[derive(Default, Clone, Debug)]
pub struct TextInput {
    pub text: String,
    pub cursor: usize,
    pub select_all: bool,
}

impl TextInput {
    pub fn len_chars(&self) -> usize {
        self.text.chars().count()
    }

    fn byte_index(&self, char_idx: usize) -> usize {
        self.text
            .char_indices()
            .nth(char_idx)
            .map(|(b, _)| b)
            .unwrap_or(self.text.len())
    }

    pub fn set(&mut self, value: impl Into<String>) {
        self.text = value.into();
        self.cursor = self.len_chars();
        self.select_all = false;
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.select_all = false;
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn insert_str(&mut self, s: &str) {
        let clean: String = s
            .chars()
            .map(|c| if c == '\r' || c == '\n' || c == '\t' { ' ' } else { c })
            .filter(|c| !c.is_control())
            .collect();
        if clean.is_empty() {
            return;
        }
        if self.select_all {
            self.text.clear();
            self.cursor = 0;
            self.select_all = false;
        }
        let pos = self.cursor.min(self.len_chars());
        let byte = self.byte_index(pos);
        self.text.insert_str(byte, &clean);
        self.cursor = pos + clean.chars().count();
    }

    pub fn backspace(&mut self) -> bool {
        if self.select_all {
            self.clear();
            return true;
        }
        if self.cursor == 0 {
            return false;
        }
        let end = self.byte_index(self.cursor);
        let start = self.byte_index(self.cursor - 1);
        self.text.drain(start..end);
        self.cursor -= 1;
        true
    }

    pub fn delete_forward(&mut self) -> bool {
        if self.select_all {
            self.clear();
            return true;
        }
        let len = self.len_chars();
        if self.cursor >= len {
            return false;
        }
        let start = self.byte_index(self.cursor);
        let end = self.byte_index(self.cursor + 1);
        self.text.drain(start..end);
        true
    }

    pub fn delete_word_backward(&mut self) -> bool {
        if self.select_all {
            self.clear();
            return true;
        }
        if self.cursor == 0 {
            return false;
        }
        let chars: Vec<char> = self.text.chars().collect();
        let mut i = self.cursor.min(chars.len());
        while i > 0 && chars[i - 1].is_whitespace() {
            i -= 1;
        }
        while i > 0 && !chars[i - 1].is_whitespace() {
            i -= 1;
        }
        let start = self.byte_index(i);
        let end = self.byte_index(self.cursor);
        self.text.drain(start..end);
        self.cursor = i;
        true
    }

    pub fn delete_word_forward(&mut self) -> bool {
        if self.select_all {
            self.clear();
            return true;
        }
        let chars: Vec<char> = self.text.chars().collect();
        let mut i = self.cursor.min(chars.len());
        if i >= chars.len() {
            return false;
        }
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        while i < chars.len() && !chars[i].is_whitespace() {
            i += 1;
        }
        let start = self.byte_index(self.cursor);
        let end = self.byte_index(i);
        self.text.drain(start..end);
        true
    }

    pub fn move_left(&mut self, word: bool) {
        if self.select_all {
            self.select_all = false;
            self.cursor = 0;
            return;
        }
        if self.cursor == 0 {
            return;
        }
        if !word {
            self.cursor -= 1;
            return;
        }
        let chars: Vec<char> = self.text.chars().collect();
        let mut i = self.cursor.min(chars.len());
        while i > 0 && chars[i - 1].is_whitespace() {
            i -= 1;
        }
        while i > 0 && !chars[i - 1].is_whitespace() {
            i -= 1;
        }
        self.cursor = i;
    }

    pub fn move_right(&mut self, word: bool) {
        let len = self.len_chars();
        if self.select_all {
            self.select_all = false;
            self.cursor = len;
            return;
        }
        if self.cursor >= len {
            return;
        }
        if !word {
            self.cursor += 1;
            return;
        }
        let chars: Vec<char> = self.text.chars().collect();
        let mut i = self.cursor;
        while i < len && chars[i].is_whitespace() {
            i += 1;
        }
        while i < len && !chars[i].is_whitespace() {
            i += 1;
        }
        self.cursor = i;
    }

    pub fn move_home(&mut self) {
        self.select_all = false;
        self.cursor = 0;
    }

    pub fn move_end(&mut self) {
        self.select_all = false;
        self.cursor = self.len_chars();
    }

    pub fn split_at_cursor(&self) -> (&str, &str) {
        let byte = self.byte_index(self.cursor.min(self.len_chars()));
        (&self.text[..byte], &self.text[byte..])
    }
}

#[derive(Default)]
pub struct SettingsState {
    pub open: bool,
    pub tab: SettingsTab,
    pub active_input: Option<SettingsTextField>,
    pub input: TextInput,
    pub original_value: String,
    pub new_profile_name: String,
    pub new_profile_command: String,
    pub new_profile_args: String,
    pub recording_dropdown_hotkey: bool,
    pub status_message: Option<String>,
    pub anim_progress: f32,
    pub tab_anim: f32,
    /// Per-toggle sliding switch animations (`id -> (current_0_to_1, target_0_or_1)`).
    pub toggle_anims: std::cell::RefCell<std::collections::HashMap<&'static str, (f32, f32)>>,
}

impl SettingsState {
    pub fn open_studio(&mut self) {
        self.open = true;
        self.active_input = None;
        self.input.clear();
        self.original_value.clear();
        self.recording_dropdown_hotkey = false;
        self.status_message = None;
        self.tab_anim = 1.0;
    }

    pub fn begin_input(&mut self, field: SettingsTextField, initial: impl Into<String>) {
        let initial_str = initial.into();
        self.active_input = Some(field);
        self.original_value = initial_str.clone();
        self.input.set(initial_str);
        self.recording_dropdown_hotkey = false;
        self.status_message = None;
    }

    pub fn cancel_input(&mut self) {
        self.active_input = None;
        self.input.clear();
        self.original_value.clear();
        self.status_message = None;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.active_input = None;
        self.input.clear();
        self.original_value.clear();
        self.recording_dropdown_hotkey = false;
        self.status_message = None;
    }

    pub fn toggle(&mut self) {
        if self.open {
            self.close();
        } else {
            self.open_studio();
        }
    }

    pub fn select_tab(&mut self, tab: SettingsTab) {
        if self.tab != tab {
            self.tab = tab;
            self.active_input = None;
            self.input.clear();
            self.original_value.clear();
            self.recording_dropdown_hotkey = false;
            self.status_message = None;
            self.tab_anim = 0.0;
        }
    }

    pub fn is_visible(&self) -> bool {
        self.open || self.anim_progress > 0.01
    }

    pub fn toggle_progress(&self, id: &'static str, on: bool) -> f32 {
        let target = if on { 1.0 } else { 0.0 };
        let mut map = self.toggle_anims.borrow_mut();
        let entry = map.entry(id).or_insert((target, target));
        entry.1 = target;
        entry.0
    }

    pub fn is_animating(&self) -> bool {
        let target = if self.open { 1.0 } else { 0.0 };
        let toggles_moving = self
            .toggle_anims
            .borrow()
            .values()
            .any(|&(cur, tgt)| (cur - tgt).abs() > 0.005);
        toggles_moving
            || (self.anim_progress - target).abs() > 0.005
            || (1.0 - self.tab_anim).abs() > 0.005
    }

    pub fn tick_anim(&mut self, dt_secs: f32) -> bool {
        let mut changed = false;
        let target = if self.open { 1.0 } else { 0.0 };
        let diff = target - self.anim_progress;
        if diff.abs() > 0.004 {
            let speed = if self.open { 17.0 } else { 22.0 };
            let step = 1.0 - (-speed * dt_secs).exp();
            self.anim_progress = (self.anim_progress + diff * step).clamp(0.0, 1.0);
            if (target - self.anim_progress).abs() <= 0.006 {
                self.anim_progress = target;
            }
            changed = true;
        }
        if self.tab_anim < 1.0 {
            let step = 1.0 - (-20.0 * dt_secs).exp();
            self.tab_anim = (self.tab_anim + (1.0 - self.tab_anim) * step).min(1.0);
            if (1.0 - self.tab_anim) <= 0.006 {
                self.tab_anim = 1.0;
            }
            changed = true;
        }
        let toggle_step = 1.0 - (-24.0 * dt_secs).exp();
        for (cur, tgt) in self.toggle_anims.borrow_mut().values_mut() {
            let d = *tgt - *cur;
            if d.abs() > 0.004 {
                *cur = (*cur + d * toggle_step).clamp(0.0, 1.0);
                if (*tgt - *cur).abs() <= 0.006 {
                    *cur = *tgt;
                }
                changed = true;
            }
        }
        changed
    }
}

pub const FONT_PRESETS: &[&str] = &[
    "JetBrainsMono Nerd Font Mono",
    "Cascadia Mono",
    "Cascadia Code",
    "Consolas",
    "Fira Code",
    "Iosevka",
];

pub const QUICK_COLOR_SWATCHES: &[(&str, crate::grid::Rgb)] = &[
    ("Void", crate::grid::Rgb(0x00, 0x00, 0x00)),
    ("Storm", crate::grid::Rgb(0x1e, 0x21, 0x30)),
    ("Night", crate::grid::Rgb(0x1a, 0x1b, 0x26)),
    ("Mocha", crate::grid::Rgb(0x1e, 0x1e, 0x2e)),
    ("Nord", crate::grid::Rgb(0x2e, 0x34, 0x40)),
    ("Gruvbox", crate::grid::Rgb(0x28, 0x28, 0x28)),
    ("Cyan", crate::grid::Rgb(0x6b, 0xb8, 0xdd)),
    ("Blue", crate::grid::Rgb(0x6c, 0x94, 0xe0)),
    ("Teal", crate::grid::Rgb(0x3a, 0x8c, 0x99)),
    ("Mint", crate::grid::Rgb(0x39, 0xff, 0x88)),
    ("Amber", crate::grid::Rgb(0xfa, 0xbd, 0x2f)),
    ("Coral", crate::grid::Rgb(0xf3, 0x8b, 0xa8)),
    ("Rose", crate::grid::Rgb(0xeb, 0xbc, 0xba)),
    ("Snow", crate::grid::Rgb(0xec, 0xef, 0xf4)),
];
