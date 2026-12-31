//! Floating GPUI Command Palette (`Ctrl+Shift+P`) with clean sub-sections
//! (`Window Shape`, `Theme`, `Backdrop`, `Environment Variables`) and full
//! mouse wheel scrolling + mouse hover/click support.

use crate::config::{TerminalProfile, Theme, WindowBackdrop, WindowShape, THEME_PRESETS};
use crate::settings::TextInput;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PalettePage {
    #[default]
    Root,
    Profiles,
    WindowShapes,
    Themes,
    Backdrops,
    EnvVars,
}

impl PalettePage {
    pub fn prompt(self) -> &'static str {
        match self {
            Self::Root => ">",
            Self::Profiles => "profile >",
            Self::WindowShapes => "shape >",
            Self::Themes => "theme >",
            Self::Backdrops => "backdrop >",
            Self::EnvVars => "env >",
        }
    }
}

#[derive(Clone, Debug)]
pub enum PaletteAction {
    OpenSettings,
    OpenPage(PalettePage),
    NewTab,
    NewTabWithProfile(TerminalProfile),
    NewWindow,
    CloseTab,
    ClearScrollback,
    ToggleAlwaysOnTop,
    ToggleDropdown,
    CycleCursorTrail,
    ToggleFullscreen,
    ToggleLinuxSyntax,
    ReloadConfig,
    CheckForUpdates,
    QuitApp,
    ApplyTheme(String),
    ApplyShape(WindowShape),
    ApplyBackdrop(WindowBackdrop),
    Close,
}

#[derive(Clone, Debug)]
pub struct PaletteItem {
    pub label: String,
    pub active: bool,
    pub submenu: bool,
    pub action: PaletteAction,
}

pub fn build_page_items(page: PalettePage, theme: &Theme) -> Vec<PaletteItem> {
    match page {
        PalettePage::Root => vec![
            PaletteItem {
                label: "Open Settings".into(),
                active: false,
                submenu: false,
                action: PaletteAction::OpenSettings,
            },
            PaletteItem {
                label: "New Tab (Profile)  (Ctrl+Shift+O)".into(),
                active: false,
                submenu: true,
                action: PaletteAction::OpenPage(PalettePage::Profiles),
            },
            PaletteItem {
                label: format!("Window Shape  ({})", theme.window_shape.label()),
                active: false,
                submenu: true,
                action: PaletteAction::OpenPage(PalettePage::WindowShapes),
            },
            PaletteItem {
                label: format!("Theme  ({})", theme.name),
                active: false,
                submenu: true,
                action: PaletteAction::OpenPage(PalettePage::Themes),
            },
            PaletteItem {
                label: format!("Backdrop  ({})", theme.backdrop.label()),
                active: false,
                submenu: true,
                action: PaletteAction::OpenPage(PalettePage::Backdrops),
            },
            PaletteItem {
                label: format!("Toggle Dropdown ({})", theme.dropdown_hotkey),
                active: false,
                submenu: false,
                action: PaletteAction::ToggleDropdown,
            },
            PaletteItem {
                label: format!(
                    "Toggle Always on Top ({})",
                    if theme.always_on_top { "on" } else { "off" }
                ),
                active: false,
                submenu: false,
                action: PaletteAction::ToggleAlwaysOnTop,
            },
            PaletteItem {
                label: format!("Cursor Trail  ({})", theme.cursor_trail_style.label()),
                active: false,
                submenu: false,
                action: PaletteAction::CycleCursorTrail,
            },
            PaletteItem {
                label: "Toggle Fullscreen".into(),
                active: false,
                submenu: false,
                action: PaletteAction::ToggleFullscreen,
            },
            PaletteItem {
                label: format!(
                    "Toggle Linux Syntax ({})",
                    if theme.linux_syntax_mode { "on" } else { "off" }
                ),
                active: false,
                submenu: false,
                action: PaletteAction::ToggleLinuxSyntax,
            },
            PaletteItem {
                label: "New Tab".into(),
                active: false,
                submenu: false,
                action: PaletteAction::NewTab,
            },
            PaletteItem {
                label: "New Window".into(),
                active: false,
                submenu: false,
                action: PaletteAction::NewWindow,
            },
            PaletteItem {
                label: "Close Tab".into(),
                active: false,
                submenu: false,
                action: PaletteAction::CloseTab,
            },
            PaletteItem {
                label: "Clear Scrollback".into(),
                active: false,
                submenu: false,
                action: PaletteAction::ClearScrollback,
            },
            PaletteItem {
                label: "Environment Variables".into(),
                active: false,
                submenu: true,
                action: PaletteAction::OpenPage(PalettePage::EnvVars),
            },
            PaletteItem {
                label: "Reload Config".into(),
                active: false,
                submenu: false,
                action: PaletteAction::ReloadConfig,
            },
            PaletteItem {
                label: "Update Sodium".into(),
                active: false,
                submenu: false,
                action: PaletteAction::CheckForUpdates,
            },
            PaletteItem {
                label: "Quit Sodium".into(),
                active: false,
                submenu: false,
                action: PaletteAction::QuitApp,
            },
        ],
        PalettePage::Profiles => {
            let profiles = crate::config::discover_profiles(theme);
            let default_id = crate::config::active_default_profile_id(theme, &profiles);
            let (default_name, _) = crate::config::default_profile_summary(theme, &profiles);
            profiles
                .into_iter()
                .map(|prof| {
                    let is_default_entry = prof.id == "default";
                    let is_matching_default = default_id.as_deref() == Some(prof.id.as_str());
                    let label = if is_default_entry {
                        format!("Default  ({default_name})")
                    } else if is_matching_default && prof.is_custom {
                        format!("{}  (Default · Custom)", prof.label)
                    } else if is_matching_default {
                        format!("{}  (Default)", prof.label)
                    } else if prof.is_custom {
                        format!("{}  (Custom)", prof.label)
                    } else {
                        prof.label.clone()
                    };
                    PaletteItem {
                        label,
                        active: is_default_entry || is_matching_default,
                        submenu: false,
                        action: PaletteAction::NewTabWithProfile(prof),
                    }
                })
                .collect()
        }
        PalettePage::WindowShapes => WindowShape::ALL
            .iter()
            .map(|&shape| PaletteItem {
                label: shape.label().into(),
                active: theme.window_shape == shape,
                submenu: false,
                action: PaletteAction::ApplyShape(shape),
            })
            .collect(),
        PalettePage::Themes => {
            let mut items: Vec<PaletteItem> = THEME_PRESETS
                .iter()
                .map(|preset| PaletteItem {
                    label: preset.label.into(),
                    active: theme.name.eq_ignore_ascii_case(preset.id),
                    submenu: false,
                    action: PaletteAction::ApplyTheme(preset.id.into()),
                })
                .collect();
            for custom in crate::config::list_custom_themes() {
                items.push(PaletteItem {
                    label: format!("{} (Custom)", custom.label),
                    active: theme.name.eq_ignore_ascii_case(&custom.id),
                    submenu: false,
                    action: PaletteAction::ApplyTheme(custom.id),
                });
            }
            items
        }
        PalettePage::Backdrops => WindowBackdrop::ALL
            .iter()
            .map(|&bd| PaletteItem {
                label: bd.label().into(),
                active: theme.backdrop == bd,
                submenu: false,
                action: PaletteAction::ApplyBackdrop(bd),
            })
            .collect(),
        PalettePage::EnvVars => Vec::new(),
    }
}

pub const VISIBLE_ROWS: usize = 10;

#[derive(Default)]
pub struct PaletteState {
    pub open: bool,
    pub page: PalettePage,
    pub input: TextInput,
    pub selected: usize,
    pub scroll_offset: usize,
    pub anim_progress: f32,
    pub page_anim: f32,
}

impl PaletteState {
    pub fn toggle(&mut self) {
        self.open = !self.open;
        self.page = PalettePage::Root;
        self.input.clear();
        self.selected = 0;
        self.scroll_offset = 0;
        self.page_anim = 1.0;
    }

    pub fn open_page(&mut self, page: PalettePage) {
        self.open = true;
        self.page = page;
        self.input.clear();
        self.selected = 0;
        self.scroll_offset = 0;
        self.page_anim = 1.0;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.page = PalettePage::Root;
        self.input.clear();
        self.selected = 0;
        self.scroll_offset = 0;
    }

    pub fn enter_page(&mut self, page: PalettePage) {
        self.page = page;
        self.input.clear();
        self.selected = 0;
        self.scroll_offset = 0;
        self.page_anim = 0.0;
    }

    pub fn is_visible(&self) -> bool {
        self.open || self.anim_progress > 0.01
    }

    pub fn is_animating(&self) -> bool {
        let target = if self.open { 1.0 } else { 0.0 };
        (self.anim_progress - target).abs() > 0.005 || (1.0 - self.page_anim).abs() > 0.005
    }

    pub fn tick_anim(&mut self, dt_secs: f32) -> bool {
        let mut changed = false;
        let target = if self.open { 1.0 } else { 0.0 };
        let diff = target - self.anim_progress;
        if diff.abs() > 0.004 {
            let speed = if self.open { 18.0 } else { 22.0 };
            let step = 1.0 - (-speed * dt_secs).exp();
            self.anim_progress = (self.anim_progress + diff * step).clamp(0.0, 1.0);
            if (target - self.anim_progress).abs() <= 0.006 {
                self.anim_progress = target;
            }
            changed = true;
        }
        if self.page_anim < 1.0 {
            let step = 1.0 - (-20.0 * dt_secs).exp();
            self.page_anim = (self.page_anim + (1.0 - self.page_anim) * step).min(1.0);
            if (1.0 - self.page_anim) <= 0.006 {
                self.page_anim = 1.0;
            }
            changed = true;
        }
        changed
    }

    pub fn back_or_close(&mut self) {
        if self.page != PalettePage::Root {
            self.enter_page(PalettePage::Root);
        } else {
            self.close();
        }
    }

    pub fn filtered_items(&self, theme: &Theme) -> Vec<PaletteItem> {
        let q = self.input.text.trim().to_lowercase();
        let all = build_page_items(self.page, theme);
        if q.is_empty() {
            return all;
        }
        all.into_iter()
            .filter(|item| item.label.to_lowercase().contains(&q))
            .collect()
    }

    pub fn filtered_env_vars(&self) -> Vec<(String, String)> {
        let q = self.input.text.trim().to_lowercase();
        let mut vars: Vec<(String, String)> = std::env::vars()
            .filter(|(k, v)| {
                q.is_empty()
                    || k.to_lowercase().contains(&q)
                    || v.to_lowercase().contains(&q)
            })
            .collect();
        vars.sort_by(|a, b| a.0.cmp(&b.0));
        vars
    }

    pub fn ensure_selected_visible(&mut self, total: usize) {
        if total == 0 {
            self.selected = 0;
            self.scroll_offset = 0;
            return;
        }
        self.selected = self.selected.min(total - 1);
        if self.selected < self.scroll_offset {
            self.scroll_offset = self.selected;
        } else if self.selected >= self.scroll_offset + VISIBLE_ROWS {
            self.scroll_offset = self.selected + 1 - VISIBLE_ROWS;
        }
        let max_scroll = total.saturating_sub(VISIBLE_ROWS);
        self.scroll_offset = self.scroll_offset.min(max_scroll);
    }

    pub fn scroll_by(&mut self, delta_rows: isize, total: usize) {
        let max_scroll = total.saturating_sub(VISIBLE_ROWS);
        if delta_rows < 0 {
            self.scroll_offset = self.scroll_offset.saturating_sub((-delta_rows) as usize);
        } else {
            self.scroll_offset = (self.scroll_offset + delta_rows as usize).min(max_scroll);
        }
        if total > 0 {
            let min_vis = self.scroll_offset;
            let max_vis = (self.scroll_offset + VISIBLE_ROWS.saturating_sub(1)).min(total - 1);
            self.selected = self.selected.clamp(min_vis, max_vis);
        }
    }
}
