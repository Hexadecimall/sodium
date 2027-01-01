//! `~/.sodium-config` — human-readable INI config backing Sodium's live
//! Settings Studio (zero hand-editing required, but still clean & readable).
//!
//! Supports 14 built-in base themes, full Kitty-class typography/cursor/behavior
//! customization, rich window shaping & backdrop controls, first-class shell
//! profiles (PowerShell, Ark, Zsh, Bash, Fish, Nushell, WSL, Custom), and
//! Sodium's Linux-syntax compatibility toggle.

use std::path::PathBuf;

use crate::grid::Rgb;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorShape {
    Bar,
    Block,
    Underline,
    HollowBlock,
}

impl CursorShape {
    pub const ALL: &'static [CursorShape] = &[
        CursorShape::Bar,
        CursorShape::Block,
        CursorShape::Underline,
        CursorShape::HollowBlock,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Bar => "bar",
            Self::Block => "block",
            Self::Underline => "underline",
            Self::HollowBlock => "hollow",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Bar => "Bar",
            Self::Block => "Block",
            Self::Underline => "Underline",
            Self::HollowBlock => "Hollow",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "bar" | "beam" | "ibeam" => Some(Self::Bar),
            "block" => Some(Self::Block),
            "underline" | "line" => Some(Self::Underline),
            "hollow" | "hollow-block" | "outline" => Some(Self::HollowBlock),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorTrailStyle {
    Off,
    Sharp,
    Tapered,
    Soft,
}

impl CursorTrailStyle {
    pub const ALL: &'static [CursorTrailStyle] = &[
        CursorTrailStyle::Off,
        CursorTrailStyle::Sharp,
        CursorTrailStyle::Tapered,
        CursorTrailStyle::Soft,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Sharp => "sharp",
            Self::Tapered => "tapered",
            Self::Soft => "soft",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Sharp => "Sharp",
            Self::Tapered => "Tapered",
            Self::Soft => "Soft",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "off" | "none" | "false" => Some(Self::Off),
            "sharp" | "solid" | "crisp" | "true" => Some(Self::Sharp),
            "tapered" | "blade" | "comet" => Some(Self::Tapered),
            "soft" | "blur" | "glow" => Some(Self::Soft),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowShape {
    Native,
    Rounded,
    Sharp,
    Soft,
    Pill,
    Chamfered,
    Notched,
}

impl WindowShape {
    pub const ALL: &'static [WindowShape] = &[
        WindowShape::Native,
        WindowShape::Rounded,
        WindowShape::Sharp,
        WindowShape::Soft,
        WindowShape::Pill,
        WindowShape::Chamfered,
        WindowShape::Notched,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Rounded => "rounded",
            Self::Sharp => "sharp",
            Self::Soft => "soft",
            Self::Pill => "pill",
            Self::Chamfered => "chamfered",
            Self::Notched => "notched",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Native => "Default",
            Self::Rounded => "Rounded",
            Self::Sharp => "Sharp",
            Self::Soft => "Smooth",
            Self::Pill => "Capsule",
            Self::Chamfered => "Beveled",
            Self::Notched => "Cut",
        }
    }

    pub fn default_radius(self) -> f32 {
        match self {
            Self::Native => 0.0,
            Self::Rounded => 12.0,
            Self::Sharp => 0.0,
            Self::Soft => 22.0,
            Self::Pill => 34.0,
            Self::Chamfered => 18.0,
            Self::Notched => 20.0,
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "native" | "default" | "os" => Some(Self::Native),
            "rounded" => Some(Self::Rounded),
            "sharp" | "rect" | "square" => Some(Self::Sharp),
            "soft" => Some(Self::Soft),
            "pill" | "capsule" => Some(Self::Pill),
            "chamfered" | "cut" | "bevel" | "octagon" => Some(Self::Chamfered),
            "notched" | "cyber" | "hud" => Some(Self::Notched),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowBackdrop {
    Opaque,
    Transparent,
    Blurred,
    Mica,
    MicaAlt,
}

impl WindowBackdrop {
    pub const ALL: &'static [WindowBackdrop] = &[
        WindowBackdrop::Opaque,
        WindowBackdrop::Transparent,
        WindowBackdrop::Blurred,
        WindowBackdrop::Mica,
        WindowBackdrop::MicaAlt,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Opaque => "opaque",
            Self::Transparent => "transparent",
            Self::Blurred => "blurred",
            Self::Mica => "mica",
            Self::MicaAlt => "mica-alt",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Opaque => "Opaque",
            Self::Transparent => "Transparent",
            Self::Blurred => "Acrylic",
            Self::Mica => "Mica",
            Self::MicaAlt => "Mica Alt",
        }
    }

    pub fn to_gpui(self) -> gpui::WindowBackgroundAppearance {
        match self {
            Self::Opaque => gpui::WindowBackgroundAppearance::Opaque,
            // On Windows, `Blurred` uses modern Win11 `DWMWA_SYSTEMBACKDROP_TYPE`
            // (applied in `win32::apply_backdrop`) over a Transparent GPUI surface
            // to avoid GPUI's legacy Win10 `SetWindowCompositionAttribute` titlebar glitch.
            #[cfg(target_os = "windows")]
            Self::Transparent | Self::Blurred => gpui::WindowBackgroundAppearance::Transparent,
            #[cfg(target_os = "windows")]
            Self::Mica => gpui::WindowBackgroundAppearance::MicaBackdrop,
            #[cfg(target_os = "windows")]
            Self::MicaAlt => gpui::WindowBackgroundAppearance::MicaAltBackdrop,
            // On macOS & Linux, `Blurred`, `Mica`, and `MicaAlt` all map to native
            // compositor blur (`NSVisualEffectView` vibrancy on macOS, Wayland blur on Linux)
            // because `MicaBackdrop`/`MicaAltBackdrop` are Windows-only in GPUI.
            #[cfg(not(target_os = "windows"))]
            Self::Transparent => gpui::WindowBackgroundAppearance::Transparent,
            #[cfg(not(target_os = "windows"))]
            Self::Blurred | Self::Mica | Self::MicaAlt => gpui::WindowBackgroundAppearance::Blurred,
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "opaque" | "solid" => Some(Self::Opaque),
            "transparent" | "alpha" => Some(Self::Transparent),
            "blurred" | "blur" | "acrylic" => Some(Self::Blurred),
            "mica" => Some(Self::Mica),
            "mica-alt" | "mica_alt" | "micaalt" => Some(Self::MicaAlt),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorderStyle {
    Subtle,
    Accent,
    Glow,
    Hidden,
}

impl BorderStyle {
    pub const ALL: &'static [BorderStyle] = &[
        BorderStyle::Subtle,
        BorderStyle::Accent,
        BorderStyle::Glow,
        BorderStyle::Hidden,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Subtle => "subtle",
            Self::Accent => "accent",
            Self::Glow => "glow",
            Self::Hidden => "hidden",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Subtle => "Subtle",
            Self::Accent => "Accent",
            Self::Glow => "Bright",
            Self::Hidden => "None",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "subtle" => Some(Self::Subtle),
            "accent" => Some(Self::Accent),
            "glow" | "neon" => Some(Self::Glow),
            "hidden" | "none" => Some(Self::Hidden),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChromeMode {
    Native,
    Minimal,
    Frameless,
}

impl ChromeMode {
    pub const ALL: &'static [ChromeMode] = &[
        ChromeMode::Native,
        ChromeMode::Minimal,
        ChromeMode::Frameless,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Minimal => "minimal",
            Self::Frameless => "frameless",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Native => "Native",
            Self::Minimal => "Compact",
            Self::Frameless => "Frameless",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "native" | "integrated" | "full" | "normal" => Some(Self::Native),
            "minimal" | "compact" => Some(Self::Minimal),
            "frameless" | "hidden" | "none" => Some(Self::Frameless),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellProfile {
    Auto,
    Pwsh,
    PowerShell,
    Cmd,
    GitBash,
    Ark,
    Zsh,
    Bash,
    Fish,
    Nushell,
    Wsl,
    Custom,
}

impl ShellProfile {
    pub const ALL: &'static [ShellProfile] = &[
        ShellProfile::Auto,
        ShellProfile::Ark,
        ShellProfile::Pwsh,
        ShellProfile::PowerShell,
        ShellProfile::GitBash,
        ShellProfile::Wsl,
        ShellProfile::Cmd,
        ShellProfile::Zsh,
        ShellProfile::Bash,
        ShellProfile::Fish,
        ShellProfile::Nushell,
        ShellProfile::Custom,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Pwsh => "pwsh",
            Self::PowerShell => "powershell",
            Self::Cmd => "cmd",
            Self::GitBash => "git-bash",
            Self::Ark => "ark",
            Self::Zsh => "zsh",
            Self::Bash => "bash",
            Self::Fish => "fish",
            Self::Nushell => "nu",
            Self::Wsl => "wsl",
            Self::Custom => "custom",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Ark => "Ark",
            Self::Pwsh => "PowerShell 7",
            Self::PowerShell => "PowerShell",
            Self::Cmd => "Command Prompt",
            Self::GitBash => "Git Bash",
            Self::Zsh => "Zsh",
            Self::Bash => "Bash",
            Self::Fish => "Fish",
            Self::Nushell => "Nushell",
            Self::Wsl => "WSL",
            Self::Custom => "Custom",
        }
    }

    pub fn default_command(self) -> Option<&'static str> {
        match self {
            Self::Auto | Self::Custom | Self::GitBash => None,
            Self::Pwsh => Some("pwsh.exe"),
            Self::PowerShell => Some("powershell.exe"),
            Self::Cmd => Some("cmd.exe"),
            Self::Ark => Some(if cfg!(windows) { "ark.exe" } else { "ark" }),
            Self::Zsh => Some(if cfg!(windows) { "zsh.exe" } else { "zsh" }),
            Self::Bash => Some(if cfg!(windows) { "bash.exe" } else { "bash" }),
            Self::Fish => Some(if cfg!(windows) { "fish.exe" } else { "fish" }),
            Self::Nushell => Some(if cfg!(windows) { "nu.exe" } else { "nu" }),
            Self::Wsl => Some("wsl.exe"),
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "pwsh" | "pwsh.exe" => Some(Self::Pwsh),
            "powershell" | "powershell.exe" => Some(Self::PowerShell),
            "cmd" | "cmd.exe" => Some(Self::Cmd),
            "git-bash" | "gitbash" | "git bash" => Some(Self::GitBash),
            "ark" | "ark.exe" | "arkshell" => Some(Self::Ark),
            "zsh" | "zsh.exe" => Some(Self::Zsh),
            "bash" | "bash.exe" => Some(Self::Bash),
            "fish" | "fish.exe" => Some(Self::Fish),
            "nu" | "nu.exe" | "nushell" => Some(Self::Nushell),
            "wsl" | "wsl.exe" => Some(Self::Wsl),
            "custom" => Some(Self::Custom),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabBarMode {
    Auto,
    Always,
    Hidden,
}

impl TabBarMode {
    pub const ALL: &'static [TabBarMode] = &[
        TabBarMode::Auto,
        TabBarMode::Always,
        TabBarMode::Hidden,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Always => "always",
            Self::Hidden => "hidden",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Always => "Always",
            Self::Hidden => "Hidden",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "always" => Some(Self::Always),
            "hidden" | "never" => Some(Self::Hidden),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropdownPosition {
    Top,
    Bottom,
    Left,
    Right,
    Center,
}

impl DropdownPosition {
    pub const ALL: &'static [DropdownPosition] = &[
        DropdownPosition::Top,
        DropdownPosition::Bottom,
        DropdownPosition::Left,
        DropdownPosition::Right,
        DropdownPosition::Center,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Bottom => "bottom",
            Self::Left => "left",
            Self::Right => "right",
            Self::Center => "center",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Top => "Top",
            Self::Bottom => "Bottom",
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Center => "Center",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "top" => Some(Self::Top),
            "bottom" => Some(Self::Bottom),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "center" => Some(Self::Center),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ThemePresetMeta {
    pub id: &'static str,
    pub label: &'static str,
}

pub const THEME_PRESETS: &[ThemePresetMeta] = &[
    ThemePresetMeta { id: "tokyonight-storm", label: "Tokyo Night Storm" },
    ThemePresetMeta { id: "tokyonight-night", label: "Tokyo Night" },
    ThemePresetMeta { id: "catppuccin-mocha", label: "Catppuccin Mocha" },
    ThemePresetMeta { id: "catppuccin-frappe", label: "Catppuccin Frappe" },
    ThemePresetMeta { id: "dracula", label: "Dracula" },
    ThemePresetMeta { id: "gruvbox-dark", label: "Gruvbox Dark" },
    ThemePresetMeta { id: "nord", label: "Nord" },
    ThemePresetMeta { id: "rose-pine", label: "Rose Pine" },
    ThemePresetMeta { id: "kanagawa", label: "Kanagawa" },
    ThemePresetMeta { id: "one-dark", label: "One Dark" },
    ThemePresetMeta { id: "solarized-dark", label: "Solarized Dark" },
    ThemePresetMeta { id: "monokai-pro", label: "Monokai Pro" },
    ThemePresetMeta { id: "phosphor", label: "Phosphor" },
    ThemePresetMeta { id: "obsidian", label: "True Black" },
];

#[derive(Clone, Debug)]
pub struct Theme {
    pub name: String,
    // Colors
    pub background: Rgb,
    pub foreground: Rgb,
    pub cursor: Rgb,
    pub accent: Rgb,
    pub selection_bg: Rgb,
    pub palette: [Rgb; 16],

    // Typography
    pub font_family: String,
    pub font_size: f32,
    pub line_height: f32,
    pub ligatures: bool,
    pub bold_is_bright: bool,

    // Cursor
    pub cursor_shape: CursorShape,
    pub cursor_blink: bool,
    pub cursor_blink_ms: u32,
    pub cursor_trail_style: CursorTrailStyle,
    pub cursor_trail_speed: f32,
    pub cursor_trail_stretch: f32,
    pub cursor_trail_opacity: f32,

    // Window & Shape
    pub always_on_top: bool,
    pub window_shape: WindowShape,
    pub corner_radius: f32,
    pub backdrop: WindowBackdrop,
    pub opacity: f32,
    pub padding: f32,
    pub border_width: f32,
    pub border_style: BorderStyle,
    pub chrome_mode: ChromeMode,
    pub tab_bar_mode: TabBarMode,

    // Quick Dropdown (configurable global hotkey, default Alt+`)
    pub dropdown_position: DropdownPosition,
    pub dropdown_size_percent: u32,
    pub dropdown_autohide: bool,
    pub keep_in_background: bool,
    pub dropdown_hotkey: String,

    // Shell & Sodium Linux Syntax
    pub shell_profile: ShellProfile,
    pub shell_path: Option<String>,
    pub shell_args: String,
    pub linux_syntax_mode: bool,

    // Behavior & Performance
    pub scrollback_lines: usize,
    pub scroll_lines_per_notch: usize,
    pub copy_on_select: bool,
    pub right_click_paste: bool,
    pub visual_bell: bool,
    pub fps_limit: u32,
}

impl Default for Theme {
    fn default() -> Self {
        Self::tokyonight_storm_no_purple()
    }
}

impl Theme {
    /// Applies only the color palette/name from a preset, preserving the user's
    /// typography, shell, window shape, and behavior preferences.
    pub fn apply_color_preset(&mut self, id: &str) -> bool {
        let Some(p) = Self::preset(id) else {
            return false;
        };
        self.name = p.name;
        self.background = p.background;
        self.foreground = p.foreground;
        self.cursor = p.cursor;
        self.accent = p.accent;
        self.selection_bg = p.selection_bg;
        self.palette = p.palette;
        true
    }

    pub fn preset(name: &str) -> Option<Theme> {
        match name.to_lowercase().replace(['_', ' '], "-").as_str() {
            "default" | "tokyonight-storm" | "tokyo-night-storm" | "tokyonight" => {
                Some(Self::tokyonight_storm_no_purple())
            }
            "tokyonight-night" | "tokyo-night" => Some(Self::tokyonight_night()),
            "catppuccin-mocha" | "mocha" => Some(Self::catppuccin_mocha()),
            "catppuccin-frappe" | "frappe" => Some(Self::catppuccin_frappe()),
            "dracula" => Some(Self::dracula()),
            "gruvbox-dark" | "gruvbox" => Some(Self::gruvbox_dark()),
            "nord" => Some(Self::nord()),
            "rose-pine" | "rosepine" => Some(Self::rose_pine()),
            "kanagawa" | "kanagawa-wave" => Some(Self::kanagawa()),
            "one-dark" | "onedark" => Some(Self::one_dark()),
            "solarized-dark" | "solarized" => Some(Self::solarized_dark()),
            "monokai-pro" | "monokai" => Some(Self::monokai_pro()),
            "phosphor" | "matrix" | "crt" => Some(Self::phosphor()),
            "obsidian" | "oled" | "pitch-black" => Some(Self::obsidian()),
            _ => load_custom_theme(name),
        }
    }

    fn base_with_colors(
        name: &str,
        background: Rgb,
        foreground: Rgb,
        cursor: Rgb,
        accent: Rgb,
        selection_bg: Rgb,
        palette: [Rgb; 16],
    ) -> Self {
        Self {
            name: name.to_string(),
            background,
            foreground,
            cursor,
            accent,
            selection_bg,
            palette,
            font_family: "JetBrainsMono Nerd Font Mono".to_string(),
            font_size: 14.0,
            line_height: 1.22,
            ligatures: true,
            bold_is_bright: false,
            cursor_shape: CursorShape::Bar,
            cursor_blink: true,
            cursor_blink_ms: 530,
            cursor_trail_style: CursorTrailStyle::Sharp,
            cursor_trail_speed: 14.0,
            cursor_trail_stretch: 1.6,
            cursor_trail_opacity: 0.48,
            always_on_top: true,
            window_shape: WindowShape::Native,
            corner_radius: 0.0,
            backdrop: WindowBackdrop::Opaque,
            opacity: 1.0,
            padding: 6.0,
            border_width: 0.0,
            border_style: BorderStyle::Hidden,
            chrome_mode: ChromeMode::Native,
            tab_bar_mode: TabBarMode::Auto,
            dropdown_position: DropdownPosition::Top,
            dropdown_size_percent: 45,
            dropdown_autohide: false,
            keep_in_background: true,
            dropdown_hotkey: "Alt+`".to_string(),
            shell_profile: ShellProfile::Auto,
            shell_path: None,
            shell_args: String::new(),
            linux_syntax_mode: true,
            scrollback_lines: 10_000,
            scroll_lines_per_notch: 3,
            copy_on_select: false,
            right_click_paste: true,
            visual_bell: true,
            fps_limit: 0,
        }
    }

    pub fn tokyonight_storm_no_purple() -> Theme {
        Self::base_with_colors(
            "tokyonight-storm",
            Rgb(0x1e, 0x21, 0x30),
            Rgb(0xa9, 0xb1, 0xd6),
            Rgb(0x6b, 0xb8, 0xdd),
            Rgb(0x6c, 0x94, 0xe0),
            Rgb(0x2e, 0x3c, 0x64),
            [
                Rgb(0x16, 0x18, 0x1f),
                Rgb(0xe0, 0x69, 0x7e),
                Rgb(0x8b, 0xba, 0x62),
                Rgb(0xd1, 0xa3, 0x5f),
                Rgb(0x6c, 0x94, 0xe0),
                Rgb(0x3a, 0x8c, 0x99),
                Rgb(0x6b, 0xb8, 0xdd),
                Rgb(0x97, 0xa0, 0xc0),
                Rgb(0x56, 0x5f, 0x89),
                Rgb(0xe0, 0x69, 0x7e),
                Rgb(0x8b, 0xba, 0x62),
                Rgb(0xd1, 0xa3, 0x5f),
                Rgb(0x6c, 0x94, 0xe0),
                Rgb(0x6f, 0xb8, 0xcf),
                Rgb(0x6b, 0xb8, 0xdd),
                Rgb(0xa9, 0xb1, 0xd6),
            ],
        )
    }

    pub fn tokyonight_night() -> Theme {
        Self::base_with_colors(
            "tokyonight-night",
            Rgb(0x1a, 0x1b, 0x26),
            Rgb(0xc0, 0xca, 0xf5),
            Rgb(0xc0, 0xca, 0xf5),
            Rgb(0x7a, 0xa2, 0xf7),
            Rgb(0x28, 0x34, 0x57),
            [
                Rgb(0x15, 0x16, 0x1e),
                Rgb(0xf7, 0x76, 0x8e),
                Rgb(0x9e, 0xce, 0x6a),
                Rgb(0xe0, 0xaf, 0x68),
                Rgb(0x7a, 0xa2, 0xf7),
                Rgb(0xbb, 0x9a, 0xf7),
                Rgb(0x7d, 0xcf, 0xff),
                Rgb(0xa9, 0xb1, 0xd6),
                Rgb(0x41, 0x48, 0x68),
                Rgb(0xf7, 0x76, 0x8e),
                Rgb(0x9e, 0xce, 0x6a),
                Rgb(0xe0, 0xaf, 0x68),
                Rgb(0x7a, 0xa2, 0xf7),
                Rgb(0xbb, 0x9a, 0xf7),
                Rgb(0x7d, 0xcf, 0xff),
                Rgb(0xc0, 0xca, 0xf5),
            ],
        )
    }

    pub fn catppuccin_mocha() -> Theme {
        Self::base_with_colors(
            "catppuccin-mocha",
            Rgb(0x1e, 0x1e, 0x2e),
            Rgb(0xcd, 0xd6, 0xf4),
            Rgb(0xf5, 0xe0, 0xdc),
            Rgb(0x89, 0xb4, 0xfa),
            Rgb(0x45, 0x47, 0x5a),
            [
                Rgb(0x45, 0x47, 0x5a),
                Rgb(0xf3, 0x8b, 0xa8),
                Rgb(0xa6, 0xe3, 0xa1),
                Rgb(0xf9, 0xe2, 0xaf),
                Rgb(0x89, 0xb4, 0xfa),
                Rgb(0xf5, 0xc2, 0xe7),
                Rgb(0x94, 0xe2, 0xd5),
                Rgb(0xba, 0xc2, 0xde),
                Rgb(0x58, 0x5b, 0x70),
                Rgb(0xf3, 0x8b, 0xa8),
                Rgb(0xa6, 0xe3, 0xa1),
                Rgb(0xf9, 0xe2, 0xaf),
                Rgb(0x89, 0xb4, 0xfa),
                Rgb(0xf5, 0xc2, 0xe7),
                Rgb(0x94, 0xe2, 0xd5),
                Rgb(0xa6, 0xad, 0xc8),
            ],
        )
    }

    pub fn catppuccin_frappe() -> Theme {
        Self::base_with_colors(
            "catppuccin-frappe",
            Rgb(0x30, 0x34, 0x46),
            Rgb(0xc6, 0xd0, 0xf5),
            Rgb(0xf2, 0xd5, 0xcf),
            Rgb(0x8c, 0xaa, 0xee),
            Rgb(0x51, 0x57, 0x6d),
            [
                Rgb(0x51, 0x57, 0x6d),
                Rgb(0xe7, 0x82, 0x84),
                Rgb(0xa6, 0xd1, 0x89),
                Rgb(0xe5, 0xc8, 0x90),
                Rgb(0x8c, 0xaa, 0xee),
                Rgb(0xf4, 0xb8, 0xe4),
                Rgb(0x81, 0xc8, 0xbe),
                Rgb(0xb5, 0xbf, 0xe2),
                Rgb(0x62, 0x68, 0x80),
                Rgb(0xe7, 0x82, 0x84),
                Rgb(0xa6, 0xd1, 0x89),
                Rgb(0xe5, 0xc8, 0x90),
                Rgb(0x8c, 0xaa, 0xee),
                Rgb(0xf4, 0xb8, 0xe4),
                Rgb(0x81, 0xc8, 0xbe),
                Rgb(0xa5, 0xad, 0xce),
            ],
        )
    }

    pub fn dracula() -> Theme {
        Self::base_with_colors(
            "dracula",
            Rgb(0x28, 0x2a, 0x36),
            Rgb(0xf8, 0xf8, 0xf2),
            Rgb(0xf8, 0xf8, 0xf2),
            Rgb(0xbd, 0x93, 0xf9),
            Rgb(0x44, 0x47, 0x5a),
            [
                Rgb(0x21, 0x22, 0x2c),
                Rgb(0xff, 0x55, 0x55),
                Rgb(0x50, 0xfa, 0x7b),
                Rgb(0xf1, 0xfa, 0x8c),
                Rgb(0xbd, 0x93, 0xf9),
                Rgb(0xff, 0x79, 0xc6),
                Rgb(0x8b, 0xe9, 0xfd),
                Rgb(0xf8, 0xf8, 0xf2),
                Rgb(0x62, 0x72, 0xa4),
                Rgb(0xff, 0x6e, 0x6e),
                Rgb(0x69, 0xff, 0x94),
                Rgb(0xff, 0xff, 0xa5),
                Rgb(0xd6, 0xac, 0xff),
                Rgb(0xff, 0x92, 0xdf),
                Rgb(0xa4, 0xff, 0xff),
                Rgb(0xff, 0xff, 0xff),
            ],
        )
    }

    pub fn gruvbox_dark() -> Theme {
        Self::base_with_colors(
            "gruvbox-dark",
            Rgb(0x28, 0x28, 0x28),
            Rgb(0xeb, 0xdb, 0xb2),
            Rgb(0xfe, 0x80, 0x19),
            Rgb(0xfa, 0xbd, 0x2f),
            Rgb(0x50, 0x49, 0x45),
            [
                Rgb(0x28, 0x28, 0x28),
                Rgb(0xcc, 0x24, 0x1d),
                Rgb(0x98, 0x97, 0x1a),
                Rgb(0xd7, 0x99, 0x21),
                Rgb(0x45, 0x85, 0x88),
                Rgb(0xb1, 0x62, 0x86),
                Rgb(0x68, 0x9d, 0x6a),
                Rgb(0xa8, 0x99, 0x84),
                Rgb(0x92, 0x83, 0x74),
                Rgb(0xfb, 0x49, 0x34),
                Rgb(0xb8, 0xbb, 0x26),
                Rgb(0xfa, 0xbd, 0x2f),
                Rgb(0x83, 0xa5, 0x98),
                Rgb(0xd3, 0x86, 0x9b),
                Rgb(0x8e, 0xc0, 0x7c),
                Rgb(0xeb, 0xdb, 0xb2),
            ],
        )
    }

    pub fn nord() -> Theme {
        Self::base_with_colors(
            "nord",
            Rgb(0x2e, 0x34, 0x40),
            Rgb(0xd8, 0xde, 0xe9),
            Rgb(0x88, 0xc0, 0xd0),
            Rgb(0x88, 0xc0, 0xd0),
            Rgb(0x43, 0x4c, 0x5e),
            [
                Rgb(0x3b, 0x42, 0x52),
                Rgb(0xbf, 0x61, 0x6a),
                Rgb(0xa3, 0xbe, 0x8c),
                Rgb(0xeb, 0xcb, 0x8b),
                Rgb(0x81, 0xa1, 0xc1),
                Rgb(0xb4, 0x8e, 0xad),
                Rgb(0x88, 0xc0, 0xd0),
                Rgb(0xe5, 0xe9, 0xf0),
                Rgb(0x4c, 0x56, 0x6a),
                Rgb(0xbf, 0x61, 0x6a),
                Rgb(0xa3, 0xbe, 0x8c),
                Rgb(0xeb, 0xcb, 0x8b),
                Rgb(0x81, 0xa1, 0xc1),
                Rgb(0xb4, 0x8e, 0xad),
                Rgb(0x8f, 0xbc, 0xbb),
                Rgb(0xec, 0xef, 0xf4),
            ],
        )
    }

    pub fn rose_pine() -> Theme {
        Self::base_with_colors(
            "rose-pine",
            Rgb(0x19, 0x17, 0x24),
            Rgb(0xe0, 0xde, 0xf4),
            Rgb(0xeb, 0xbc, 0xba),
            Rgb(0xeb, 0xbc, 0xba),
            Rgb(0x40, 0x3d, 0x52),
            [
                Rgb(0x26, 0x23, 0x3a),
                Rgb(0xeb, 0x6f, 0x92),
                Rgb(0x31, 0x74, 0x8f),
                Rgb(0xf6, 0xc1, 0x77),
                Rgb(0x9c, 0xcf, 0xd8),
                Rgb(0xc4, 0xa7, 0xe7),
                Rgb(0xeb, 0xbc, 0xba),
                Rgb(0xe0, 0xde, 0xf4),
                Rgb(0x6e, 0x6a, 0x86),
                Rgb(0xeb, 0x6f, 0x92),
                Rgb(0x31, 0x74, 0x8f),
                Rgb(0xf6, 0xc1, 0x77),
                Rgb(0x9c, 0xcf, 0xd8),
                Rgb(0xc4, 0xa7, 0xe7),
                Rgb(0xeb, 0xbc, 0xba),
                Rgb(0xe0, 0xde, 0xf4),
            ],
        )
    }

    pub fn kanagawa() -> Theme {
        Self::base_with_colors(
            "kanagawa",
            Rgb(0x1f, 0x1f, 0x28),
            Rgb(0xdc, 0xd7, 0xba),
            Rgb(0xc8, 0xc0, 0x93),
            Rgb(0x7e, 0x9c, 0xd8),
            Rgb(0x2d, 0x4f, 0x67),
            [
                Rgb(0x09, 0x06, 0x18),
                Rgb(0xc3, 0x40, 0x43),
                Rgb(0x76, 0x94, 0x6a),
                Rgb(0xc0, 0xa3, 0x6e),
                Rgb(0x7e, 0x9c, 0xd8),
                Rgb(0x95, 0x7f, 0xb8),
                Rgb(0x6a, 0x95, 0x89),
                Rgb(0xc8, 0xc0, 0x93),
                Rgb(0x72, 0x71, 0x69),
                Rgb(0xe8, 0x24, 0x24),
                Rgb(0x98, 0xbb, 0x6c),
                Rgb(0xe6, 0xc3, 0x84),
                Rgb(0x7f, 0xb4, 0xca),
                Rgb(0x93, 0x8a, 0xa9),
                Rgb(0x7a, 0xa8, 0x9f),
                Rgb(0xdc, 0xd7, 0xba),
            ],
        )
    }

    pub fn one_dark() -> Theme {
        Self::base_with_colors(
            "one-dark",
            Rgb(0x28, 0x2c, 0x34),
            Rgb(0xab, 0xb2, 0xbf),
            Rgb(0x52, 0x8b, 0xff),
            Rgb(0x61, 0xaf, 0xef),
            Rgb(0x3e, 0x44, 0x51),
            [
                Rgb(0x28, 0x2c, 0x34),
                Rgb(0xe0, 0x6c, 0x75),
                Rgb(0x98, 0xc3, 0x79),
                Rgb(0xe5, 0xc0, 0x7b),
                Rgb(0x61, 0xaf, 0xef),
                Rgb(0xc6, 0x78, 0xdd),
                Rgb(0x56, 0xb6, 0xc2),
                Rgb(0xab, 0xb2, 0xbf),
                Rgb(0x5c, 0x63, 0x70),
                Rgb(0xe0, 0x6c, 0x75),
                Rgb(0x98, 0xc3, 0x79),
                Rgb(0xe5, 0xc0, 0x7b),
                Rgb(0x61, 0xaf, 0xef),
                Rgb(0xc6, 0x78, 0xdd),
                Rgb(0x56, 0xb6, 0xc2),
                Rgb(0xff, 0xff, 0xff),
            ],
        )
    }

    pub fn solarized_dark() -> Theme {
        Self::base_with_colors(
            "solarized-dark",
            Rgb(0x00, 0x2b, 0x36),
            Rgb(0x83, 0x94, 0x96),
            Rgb(0x93, 0xa1, 0xa1),
            Rgb(0x26, 0x8b, 0xd2),
            Rgb(0x07, 0x36, 0x42),
            [
                Rgb(0x07, 0x36, 0x42),
                Rgb(0xdc, 0x32, 0x2f),
                Rgb(0x85, 0x99, 0x00),
                Rgb(0xb5, 0x89, 0x00),
                Rgb(0x26, 0x8b, 0xd2),
                Rgb(0xd3, 0x36, 0x82),
                Rgb(0x2a, 0xa1, 0x98),
                Rgb(0xee, 0xe8, 0xd5),
                Rgb(0x58, 0x6e, 0x75),
                Rgb(0xcb, 0x4b, 0x16),
                Rgb(0x58, 0x6e, 0x75),
                Rgb(0x65, 0x7b, 0x83),
                Rgb(0x83, 0x94, 0x96),
                Rgb(0x6c, 0x71, 0xc4),
                Rgb(0x93, 0xa1, 0xa1),
                Rgb(0xfd, 0xf6, 0xe3),
            ],
        )
    }

    pub fn monokai_pro() -> Theme {
        Self::base_with_colors(
            "monokai-pro",
            Rgb(0x2d, 0x2a, 0x2e),
            Rgb(0xfc, 0xfc, 0xfa),
            Rgb(0xff, 0xd8, 0x66),
            Rgb(0xff, 0xd8, 0x66),
            Rgb(0x49, 0x46, 0x4e),
            [
                Rgb(0x40, 0x3e, 0x41),
                Rgb(0xff, 0x61, 0x88),
                Rgb(0xa9, 0xdc, 0x76),
                Rgb(0xff, 0xd8, 0x66),
                Rgb(0xfc, 0x98, 0x67),
                Rgb(0xab, 0x9d, 0xf2),
                Rgb(0x78, 0xdc, 0xe8),
                Rgb(0xfc, 0xfc, 0xfa),
                Rgb(0x72, 0x70, 0x72),
                Rgb(0xff, 0x61, 0x88),
                Rgb(0xa9, 0xdc, 0x76),
                Rgb(0xff, 0xd8, 0x66),
                Rgb(0xfc, 0x98, 0x67),
                Rgb(0xab, 0x9d, 0xf2),
                Rgb(0x78, 0xdc, 0xe8),
                Rgb(0xfc, 0xfc, 0xfa),
            ],
        )
    }

    pub fn phosphor() -> Theme {
        Self::base_with_colors(
            "phosphor",
            Rgb(0x06, 0x0c, 0x08),
            Rgb(0x39, 0xff, 0x88),
            Rgb(0x66, 0xff, 0xaa),
            Rgb(0x39, 0xff, 0x88),
            Rgb(0x14, 0x3d, 0x24),
            [
                Rgb(0x0b, 0x16, 0x0e),
                Rgb(0xff, 0x55, 0x55),
                Rgb(0x39, 0xff, 0x88),
                Rgb(0xca, 0xff, 0x70),
                Rgb(0x28, 0xc7, 0x8c),
                Rgb(0x52, 0xe5, 0xb8),
                Rgb(0x55, 0xff, 0xcc),
                Rgb(0xb8, 0xff, 0xd0),
                Rgb(0x2e, 0x66, 0x45),
                Rgb(0xff, 0x77, 0x77),
                Rgb(0x66, 0xff, 0xaa),
                Rgb(0xe0, 0xff, 0x99),
                Rgb(0x45, 0xe8, 0xaa),
                Rgb(0x77, 0xf5, 0xd0),
                Rgb(0x88, 0xff, 0xdd),
                Rgb(0xe6, 0xff, 0xf0),
            ],
        )
    }

    pub fn obsidian() -> Theme {
        Self::base_with_colors(
            "obsidian",
            Rgb(0x00, 0x00, 0x00),
            Rgb(0xec, 0xef, 0xf4),
            Rgb(0x38, 0xbd, 0xf8),
            Rgb(0x38, 0xbd, 0xf8),
            Rgb(0x1e, 0x29, 0x3b),
            [
                Rgb(0x11, 0x13, 0x18),
                Rgb(0xf8, 0x71, 0x71),
                Rgb(0x4a, 0xde, 0x80),
                Rgb(0xfb, 0xbf, 0x24),
                Rgb(0x60, 0xa5, 0xfa),
                Rgb(0x38, 0xbd, 0xf8),
                Rgb(0x22, 0xd3, 0xee),
                Rgb(0xe2, 0xe8, 0xf0),
                Rgb(0x47, 0x55, 0x69),
                Rgb(0xfc, 0xa5, 0xa5),
                Rgb(0x86, 0xef, 0xac),
                Rgb(0xfd, 0xe0, 0x47),
                Rgb(0x93, 0xc5, 0xfd),
                Rgb(0x7d, 0xd3, 0xfc),
                Rgb(0x67, 0xe8, 0xf9),
                Rgb(0xff, 0xff, 0xff),
            ],
        )
    }

    /// Resolves the actual shell executable + optional args for spawning a tab.
    pub fn resolved_shell(&self) -> (String, Vec<String>) {
        let mut args = split_shell_args(&self.shell_args);
        let exe = match self.shell_profile {
            ShellProfile::Custom => self
                .shell_path
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(detect_shell),
            ShellProfile::Auto => detect_shell(),
            ShellProfile::GitBash => {
                if args.is_empty() {
                    args = vec!["--login".into(), "-i".into()];
                }
                detect_git_bash()
                    .or_else(|| self.shell_path.clone().filter(|s| !s.trim().is_empty()))
                    .unwrap_or_else(detect_shell)
            }
            other => {
                let candidate = other.default_command().unwrap_or("pwsh.exe");
                if command_exists(candidate) {
                    candidate.to_string()
                } else {
                    self.shell_path
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(detect_shell)
                }
            }
        };
        (exe, args)
    }
}

/// Splits a shell argument string on whitespace while honoring double/single
/// quotes and preserving Windows backslashes verbatim (so paths like
/// `--custom-config="C:\Users\name\My Dir\ark.toml"` stay intact).
pub fn split_shell_args(raw: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut in_token = false;

    for ch in raw.chars() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
            }
            Some(_) => {
                cur.push(ch);
                in_token = true;
            }
            None => {
                if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                    in_token = true;
                } else if ch.is_whitespace() {
                    if in_token {
                        args.push(std::mem::take(&mut cur));
                        in_token = false;
                    }
                } else {
                    cur.push(ch);
                    in_token = true;
                }
            }
        }
    }
    if in_token {
        args.push(cur);
    }
    args
}

pub const PALETTE_KEYS: [&str; 16] = [
    "black",
    "red",
    "green",
    "yellow",
    "blue",
    "magenta",
    "cyan",
    "white",
    "bright_black",
    "bright_red",
    "bright_green",
    "bright_yellow",
    "bright_blue",
    "bright_magenta",
    "bright_cyan",
    "bright_white",
];

impl Theme {
    pub fn save(&self) -> std::io::Result<()> {
        let path = config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, self.to_ini())?;
        if std::fs::rename(&tmp, &path).is_err() {
            std::fs::write(&path, self.to_ini())?;
            let _ = std::fs::remove_file(&tmp);
        }
        Ok(())
    }

    pub fn load_or_create_default() -> Self {
        let path = config_path();
        match std::fs::read_to_string(&path) {
            Ok(contents) => Theme::parse(&contents),
            Err(_) => {
                let theme = Theme::default();
                let _ = theme.save();
                theme
            }
        }
    }

    fn parse(contents: &str) -> Self {
        let mut theme = Theme::default();
        let mut section = "";
        for raw_line in contents.lines() {
            let line = raw_line.trim();
            if line.starts_with('[') && line.ends_with(']') {
                section = &line[1..line.len() - 1];
                continue;
            }
            if section == "theme" {
                if let Some((key, value)) = line.split_once('=') {
                    if key.trim() == "name" {
                        if let Some(preset) = Theme::preset(value.trim()) {
                            theme = preset;
                        }
                    }
                }
            }
        }

        let mut section = "";
        for raw_line in contents.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                section = &line[1..line.len() - 1];
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            let key = key.trim();
            let value = value.trim();

            match section {
                "font" => match key {
                    "family" if !value.is_empty() => theme.font_family = value.to_string(),
                    "size" => {
                        if let Ok(size) = value.parse::<f32>() {
                            theme.font_size = size.clamp(8.0, 40.0);
                        }
                    }
                    "line_height" => {
                        if let Ok(lh) = value.parse::<f32>() {
                            theme.line_height = lh.clamp(0.9, 2.0);
                        }
                    }
                    "ligatures" => theme.ligatures = value.eq_ignore_ascii_case("true"),
                    "bold_is_bright" => theme.bold_is_bright = value.eq_ignore_ascii_case("true"),
                    _ => {}
                },
                "cursor" => match key {
                    "blink" => theme.cursor_blink = value.eq_ignore_ascii_case("true"),
                    "blink_ms" => {
                        if let Ok(ms) = value.parse::<u32>() {
                            theme.cursor_blink_ms = ms.clamp(150, 2000);
                        }
                    }
                    "shape" => {
                        if let Some(shape) = CursorShape::parse(value) {
                            theme.cursor_shape = shape;
                        }
                    }
                    "trail_style" | "motion_blur" | "trail" | "smear" => {
                        if let Some(style) = CursorTrailStyle::parse(value) {
                            theme.cursor_trail_style = style;
                        }
                    }
                    "trail_speed" => {
                        if let Ok(spd) = value.parse::<f32>() {
                            theme.cursor_trail_speed = spd.clamp(4.0, 50.0);
                        }
                    }
                    "trail_stretch" => {
                        if let Ok(st) = value.parse::<f32>() {
                            theme.cursor_trail_stretch = st.clamp(0.5, 3.5);
                        }
                    }
                    "trail_opacity" => {
                        if let Ok(op) = value.parse::<f32>() {
                            theme.cursor_trail_opacity = op.clamp(0.10, 1.0);
                        }
                    }
                    _ => {}
                },
                "performance" => {
                    if key == "fps_limit" {
                        if let Ok(fps) = value.parse::<u32>() {
                            theme.fps_limit = fps;
                        }
                    }
                }
                "shell" => match key {
                    "profile" => {
                        if let Some(p) = ShellProfile::parse(value) {
                            theme.shell_profile = p;
                        }
                    }
                    "path" if !value.is_empty() => theme.shell_path = Some(value.to_string()),
                    "args" => theme.shell_args = value.to_string(),
                    "linux_syntax_mode" => {
                        theme.linux_syntax_mode = value.eq_ignore_ascii_case("true");
                    }
                    _ => {}
                },
                "window" => match key {
                    "always_on_top" => theme.always_on_top = value.eq_ignore_ascii_case("true"),
                    "shape" => {
                        if let Some(s) = WindowShape::parse(value) {
                            theme.window_shape = s;
                        }
                    }
                    "corner_radius" => {
                        if let Ok(r) = value.parse::<f32>() {
                            theme.corner_radius = r.clamp(0.0, 48.0);
                        }
                    }
                    "backdrop" => {
                        if let Some(b) = WindowBackdrop::parse(value) {
                            theme.backdrop = b;
                        }
                    }
                    "opacity" => {
                        if let Ok(o) = value.parse::<f32>() {
                            theme.opacity = o.clamp(0.2, 1.0);
                        }
                    }
                    "padding" => {
                        if let Ok(p) = value.parse::<f32>() {
                            theme.padding = p.clamp(0.0, 40.0);
                        }
                    }
                    "border_width" => {
                        if let Ok(w) = value.parse::<f32>() {
                            theme.border_width = w.clamp(0.0, 6.0);
                        }
                    }
                    "border_style" => {
                        if let Some(bs) = BorderStyle::parse(value) {
                            theme.border_style = bs;
                        }
                    }
                    "chrome_mode" => {
                        if let Some(cm) = ChromeMode::parse(value) {
                            theme.chrome_mode = cm;
                        }
                    }
                    "tab_bar_mode" => {
                        if let Some(tm) = TabBarMode::parse(value) {
                            theme.tab_bar_mode = tm;
                        }
                    }
                    _ => {}
                },
                "dropdown" => match key {
                    "position" => {
                        if let Some(p) = DropdownPosition::parse(value) {
                            theme.dropdown_position = p;
                        }
                    }
                    "size_percent" => {
                        if let Ok(pct) = value.parse::<u32>() {
                            theme.dropdown_size_percent = pct.clamp(20, 90);
                        }
                    }
                    "autohide" => theme.dropdown_autohide = value.eq_ignore_ascii_case("true"),
                    "keep_in_background" => {
                        theme.keep_in_background = value.eq_ignore_ascii_case("true");
                    }
                    "hotkey" if !value.is_empty() => {
                        theme.dropdown_hotkey = value.to_string();
                    }
                    _ => {}
                },
                "behavior" => match key {
                    "scrollback_lines" => {
                        if let Ok(n) = value.parse::<usize>() {
                            theme.scrollback_lines = n.clamp(500, 100_000);
                        }
                    }
                    "scroll_lines_per_notch" => {
                        if let Ok(n) = value.parse::<usize>() {
                            theme.scroll_lines_per_notch = n.clamp(1, 20);
                        }
                    }
                    "copy_on_select" => theme.copy_on_select = value.eq_ignore_ascii_case("true"),
                    "right_click_paste" => {
                        theme.right_click_paste = value.eq_ignore_ascii_case("true");
                    }
                    "visual_bell" => theme.visual_bell = value.eq_ignore_ascii_case("true"),
                    _ => {}
                },
                "colors" => match key {
                    "background" => {
                        if let Some(rgb) = parse_hex(value) {
                            theme.background = rgb;
                        }
                    }
                    "foreground" => {
                        if let Some(rgb) = parse_hex(value) {
                            theme.foreground = rgb;
                        }
                    }
                    "cursor" => {
                        if let Some(rgb) = parse_hex(value) {
                            theme.cursor = rgb;
                        }
                    }
                    "accent" => {
                        if let Some(rgb) = parse_hex(value) {
                            theme.accent = rgb;
                        }
                    }
                    "selection_bg" => {
                        if let Some(rgb) = parse_hex(value) {
                            theme.selection_bg = rgb;
                        }
                    }
                    _ => {
                        if let Some(idx) = PALETTE_KEYS.iter().position(|&k| k == key) {
                            if let Some(rgb) = parse_hex(value) {
                                theme.palette[idx] = rgb;
                            }
                        }
                    }
                },
                _ => {}
            }
        }
        theme
    }

    fn to_ini(&self) -> String {
        let mut s = String::new();
        s.push_str("# ~/.sodium-config — Sodium Terminal configuration\n\n");
        s.push_str("[theme]\n");
        s.push_str(&format!("name = {}\n\n", self.name));

        s.push_str("[font]\n");
        s.push_str(&format!("family = {}\n", self.font_family));
        s.push_str(&format!("size = {:.1}\n", self.font_size));
        s.push_str(&format!("line_height = {:.2}\n", self.line_height));
        s.push_str(&format!("ligatures = {}\n", self.ligatures));
        s.push_str(&format!("bold_is_bright = {}\n\n", self.bold_is_bright));

        s.push_str("[cursor]\n");
        s.push_str(&format!("shape = {}\n", self.cursor_shape.id()));
        s.push_str(&format!("blink = {}\n", self.cursor_blink));
        s.push_str(&format!("blink_ms = {}\n", self.cursor_blink_ms));
        s.push_str(&format!("trail_style = {}\n", self.cursor_trail_style.id()));
        s.push_str(&format!("trail_speed = {:.0}\n", self.cursor_trail_speed));
        s.push_str(&format!("trail_stretch = {:.1}\n", self.cursor_trail_stretch));
        s.push_str(&format!("trail_opacity = {:.2}\n\n", self.cursor_trail_opacity));

        s.push_str("[window]\n");
        s.push_str(&format!("always_on_top = {}\n", self.always_on_top));
        s.push_str(&format!("shape = {}\n", self.window_shape.id()));
        s.push_str(&format!("corner_radius = {:.0}\n", self.corner_radius));
        s.push_str(&format!("backdrop = {}\n", self.backdrop.id()));
        s.push_str(&format!("opacity = {:.2}\n", self.opacity));
        s.push_str(&format!("padding = {:.0}\n", self.padding));
        s.push_str(&format!("border_width = {:.1}\n", self.border_width));
        s.push_str(&format!("border_style = {}\n", self.border_style.id()));
        s.push_str(&format!("chrome_mode = {}\n", self.chrome_mode.id()));
        s.push_str(&format!("tab_bar_mode = {}\n\n", self.tab_bar_mode.id()));

        s.push_str("[dropdown]\n");
        s.push_str(&format!("position = {}\n", self.dropdown_position.id()));
        s.push_str(&format!("size_percent = {}\n", self.dropdown_size_percent));
        s.push_str(&format!("autohide = {}\n", self.dropdown_autohide));
        s.push_str(&format!("keep_in_background = {}\n", self.keep_in_background));
        s.push_str(&format!("hotkey = {}\n\n", self.dropdown_hotkey));

        s.push_str("[shell]\n");
        s.push_str(&format!("profile = {}\n", self.shell_profile.id()));
        s.push_str(&format!("path = {}\n", self.shell_path.clone().unwrap_or_default()));
        s.push_str(&format!("args = {}\n", self.shell_args));
        s.push_str(&format!("linux_syntax_mode = {}\n\n", self.linux_syntax_mode));

        s.push_str("[behavior]\n");
        s.push_str(&format!("scrollback_lines = {}\n", self.scrollback_lines));
        s.push_str(&format!("scroll_lines_per_notch = {}\n", self.scroll_lines_per_notch));
        s.push_str(&format!("copy_on_select = {}\n", self.copy_on_select));
        s.push_str(&format!("right_click_paste = {}\n", self.right_click_paste));
        s.push_str(&format!("visual_bell = {}\n\n", self.visual_bell));

        s.push_str("[performance]\n");
        s.push_str(&format!("fps_limit = {}\n\n", self.fps_limit));

        s.push_str("[colors]\n");
        s.push_str(&format!("background = {}\n", hex(self.background)));
        s.push_str(&format!("foreground = {}\n", hex(self.foreground)));
        s.push_str(&format!("cursor = {}\n", hex(self.cursor)));
        s.push_str(&format!("accent = {}\n", hex(self.accent)));
        s.push_str(&format!("selection_bg = {}\n", hex(self.selection_bg)));
        for (i, key) in PALETTE_KEYS.iter().enumerate() {
            s.push_str(&format!("{key} = {}\n", hex(self.palette[i])));
        }
        s
    }
}

/// Pure-Rust `PATH` lookup (zero subprocess spawns — never flashes a Windows
/// Terminal / console window and finishes in <0.2ms).
pub fn command_exists(cmd: &str) -> bool {
    let p = std::path::Path::new(cmd);
    if p.is_absolute() || cmd.contains('/') || cmd.contains('\\') {
        return p.is_file();
    }
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    for dir in std::env::split_paths(&path_var) {
        if dir.join(cmd).is_file() {
            return true;
        }
        #[cfg(windows)]
        if p.extension().is_none() && dir.join(format!("{cmd}.exe")).is_file() {
            return true;
        }
    }
    false
}

pub fn detect_shell() -> String {
    if cfg!(windows) {
        if command_exists("pwsh.exe") {
            "pwsh.exe".to_string()
        } else {
            "powershell.exe".to_string()
        }
    } else {
        std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string())
    }
}

/// Pure-filesystem Git Bash detector (zero subprocess spawns).
pub fn detect_git_bash() -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    let mut candidates = Vec::new();
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        candidates.push(PathBuf::from(&pf).join(r"Git\bin\bash.exe"));
        candidates.push(PathBuf::from(&pf).join(r"Git\usr\bin\bash.exe"));
    }
    if let Some(pf86) = std::env::var_os("ProgramFiles(x86)") {
        candidates.push(PathBuf::from(&pf86).join(r"Git\bin\bash.exe"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(PathBuf::from(&local).join(r"Programs\Git\bin\bash.exe"));
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            if dir.join("git.exe").is_file() {
                if let Some(parent) = dir.parent() {
                    candidates.push(parent.join(r"bin\bash.exe"));
                    candidates.push(parent.join(r"usr\bin\bash.exe"));
                }
            }
        }
    }
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalProfile {
    pub id: String,
    pub label: String,
    pub command: String,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub is_custom: bool,
}

pub fn custom_profiles_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_default();
    home.join(".sodium-profiles")
}

pub fn save_custom_profile(
    label: &str,
    command: &str,
    args_str: &str,
    cwd: Option<&str>,
) -> std::io::Result<String> {
    let clean_label = label.trim();
    let clean_cmd = command.trim();
    let id = slugify_theme_name(clean_label);
    if id.is_empty() || clean_cmd.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Profile name and command are required",
        ));
    }
    let dir = custom_profiles_dir();
    std::fs::create_dir_all(&dir)?;
    let mut s = String::new();
    s.push_str("# Sodium terminal profile\n");
    s.push_str("[profile]\n");
    s.push_str(&format!("label = {clean_label}\n"));
    s.push_str(&format!("command = {clean_cmd}\n"));
    s.push_str(&format!("args = {}\n", args_str.trim()));
    if let Some(dir_str) = cwd.map(str::trim).filter(|v| !v.is_empty()) {
        s.push_str(&format!("cwd = {dir_str}\n"));
    }
    let path = dir.join(format!("{id}.ini"));
    let tmp = dir.join(format!("{id}.ini.tmp"));
    std::fs::write(&tmp, &s)?;
    if std::fs::rename(&tmp, &path).is_err() {
        std::fs::write(&path, &s)?;
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(id)
}

pub fn delete_custom_profile(id: &str) -> std::io::Result<()> {
    let slug = slugify_theme_name(id);
    if slug.is_empty() {
        return Ok(());
    }
    let path = custom_profiles_dir().join(format!("{slug}.ini"));
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

pub fn list_custom_profiles() -> Vec<TerminalProfile> {
    let dir = custom_profiles_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("ini") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Ok(contents) = std::fs::read_to_string(&path) else {
            continue;
        };
        let mut label = stem.replace('-', " ");
        let mut command = String::new();
        let mut args_raw = String::new();
        let mut cwd = None;
        for raw_line in contents.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') || line.starts_with('[') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else { continue };
            match k.trim() {
                "label" if !v.trim().is_empty() => label = v.trim().to_string(),
                "command" => command = v.trim().to_string(),
                "args" => args_raw = v.trim().to_string(),
                "cwd" if !v.trim().is_empty() => cwd = Some(v.trim().to_string()),
                _ => {}
            }
        }
        if !command.is_empty() {
            out.push(TerminalProfile {
                id: format!("custom-{stem}"),
                label,
                command,
                args: split_shell_args(&args_raw),
                cwd,
                is_custom: true,
            });
        }
    }
    out.sort_by(|a, b| a.label.to_ascii_lowercase().cmp(&b.label.to_ascii_lowercase()));
    out
}

/// Discovers all available terminal profiles on this machine (Default shell,
/// every installed WSL distro like Ubuntu, Git Bash, PowerShell 7, Windows
/// PowerShell, Command Prompt, Ark/Zsh/Fish/Nushell, and user custom profiles).
pub fn discover_profiles(theme: &Theme) -> Vec<TerminalProfile> {
    let mut out = Vec::new();
    let (def_cmd, def_args) = theme.resolved_shell();
    out.push(TerminalProfile {
        id: "default".into(),
        label: format!("Default ({})", theme.shell_profile.label()),
        command: def_cmd,
        args: def_args,
        cwd: None,
        is_custom: false,
    });

    // 1. Auto-discovered WSL distros (Ubuntu, Debian, Arch, Kali, etc.)
    if cfg!(windows) {
        let distros = crate::win32::list_wsl_distros();
        for distro in distros {
            let slug = slugify_theme_name(&distro);
            out.push(TerminalProfile {
                id: format!("wsl-{slug}"),
                label: format!("{distro} (WSL)"),
                command: "wsl.exe".into(),
                args: vec!["-d".into(), distro],
                cwd: None,
                is_custom: false,
            });
        }

        // 2. Git Bash
        if let Some(git_bash) = detect_git_bash() {
            out.push(TerminalProfile {
                id: "git-bash".into(),
                label: "Git Bash".into(),
                command: git_bash,
                args: vec!["--login".into(), "-i".into()],
                cwd: None,
                is_custom: false,
            });
        }

        // 3. PowerShell 7, Windows PowerShell, Command Prompt
        if command_exists("pwsh.exe") {
            out.push(TerminalProfile {
                id: "pwsh".into(),
                label: "PowerShell 7".into(),
                command: "pwsh.exe".into(),
                args: Vec::new(),
                cwd: None,
                is_custom: false,
            });
        }
        out.push(TerminalProfile {
            id: "powershell".into(),
            label: "Windows PowerShell".into(),
            command: "powershell.exe".into(),
            args: Vec::new(),
            cwd: None,
            is_custom: false,
        });
        out.push(TerminalProfile {
            id: "cmd".into(),
            label: "Command Prompt".into(),
            command: "cmd.exe".into(),
            args: Vec::new(),
            cwd: None,
            is_custom: false,
        });
        if command_exists("ark.exe") {
            out.push(TerminalProfile {
                id: "ark".into(),
                label: "Ark".into(),
                command: "ark.exe".into(),
                args: Vec::new(),
                cwd: None,
                is_custom: false,
            });
        }
    } else {
        for (id, label, cmd) in [
            ("zsh", "Zsh", "zsh"),
            ("bash", "Bash", "bash"),
            ("fish", "Fish", "fish"),
            ("nu", "Nushell", "nu"),
            ("ark", "Ark", "ark"),
        ] {
            let resolved = if command_exists(cmd) {
                Some(cmd.to_string())
            } else {
                [
                    format!("/opt/homebrew/bin/{cmd}"),
                    format!("/usr/local/bin/{cmd}"),
                    format!("/usr/bin/{cmd}"),
                    format!("/bin/{cmd}"),
                ]
                .into_iter()
                .find(|p| std::path::Path::new(p).is_file())
            };
            if let Some(exe) = resolved {
                out.push(TerminalProfile {
                    id: id.into(),
                    label: label.into(),
                    command: exe,
                    args: Vec::new(),
                    cwd: None,
                    is_custom: false,
                });
            }
        }
    }

    // 4. User-created custom profiles (`~/.sodium-profiles/*.ini`)
    out.extend(list_custom_profiles());
    out
}

/// Finds a profile by ID, exact label, or fuzzy substring (for `--profile ubuntu`,
/// `--profile git-bash`, `--profile pwsh`, etc.).
pub fn find_profile(theme: &Theme, query: &str) -> Option<TerminalProfile> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return None;
    }
    let profiles = discover_profiles(theme);
    profiles
        .iter()
        .find(|p| p.id.eq_ignore_ascii_case(&q) || p.label.eq_ignore_ascii_case(&q))
        .or_else(|| {
            profiles.iter().find(|p| {
                p.id.to_ascii_lowercase().contains(&q)
                    || p.label.to_ascii_lowercase().contains(&q)
            })
        })
        .cloned()
}

fn same_shell_exe(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        let trimmed = s.trim().trim_matches('"');
        if cfg!(windows) {
            trimmed.to_ascii_lowercase()
        } else {
            trimmed.to_string()
        }
    };
    let na = norm(a);
    let nb = norm(b);
    if na == nb {
        return true;
    }
    let stem = |s: &str| {
        std::path::Path::new(s)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(s)
            .to_string()
    };
    stem(&na) == stem(&nb)
}

/// Returns the ID of the discovered/custom profile that matches the active
/// default shell (exact command+args match first, then executable match).
pub fn active_default_profile_id(theme: &Theme, profiles: &[TerminalProfile]) -> Option<String> {
    let (def_cmd, def_args) = theme.resolved_shell();
    if let Some(exact) = profiles.iter().find(|p| {
        p.id != "default" && same_shell_exe(&def_cmd, &p.command) && def_args == p.args
    }) {
        return Some(exact.id.clone());
    }
    profiles
        .iter()
        .find(|p| p.id != "default" && same_shell_exe(&def_cmd, &p.command))
        .map(|p| p.id.clone())
}

/// Human-readable `(profile_name, full_command_line)` for the active default shell.
pub fn default_profile_summary(theme: &Theme, profiles: &[TerminalProfile]) -> (String, String) {
    let (def_cmd, def_args) = theme.resolved_shell();
    let full_cmd = if def_args.is_empty() {
        def_cmd.clone()
    } else {
        format!("{def_cmd} {}", def_args.join(" "))
    };
    if let Some(id) = active_default_profile_id(theme, profiles) {
        if let Some(p) = profiles.iter().find(|p| p.id == id) {
            return (p.label.clone(), full_cmd);
        }
    }
    (theme.shell_profile.label().to_string(), full_cmd)
}

pub fn config_path() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_default();
    home.join(".sodium-config")
}

pub fn custom_themes_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_default();
    home.join(".sodium-themes")
}

#[derive(Clone, Debug)]
pub struct CustomThemeEntry {
    pub id: String,
    pub label: String,
    pub theme: Theme,
}

fn slugify_theme_name(name: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if (ch == '-' || ch == '_' || ch == ' ') && !slug.is_empty() && !last_dash {
            slug.push('-');
            last_dash = true;
        }
    }
    slug.trim_end_matches('-').to_string()
}

pub fn save_custom_theme(label: &str, theme: &Theme) -> std::io::Result<String> {
    let clean_label = label.trim();
    let id = slugify_theme_name(clean_label);
    if id.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Theme name must contain letters or numbers",
        ));
    }
    let dir = custom_themes_dir();
    std::fs::create_dir_all(&dir)?;
    let mut s = String::new();
    s.push_str("# Sodium custom color theme\n");
    s.push_str("[theme]\n");
    s.push_str(&format!("label = {clean_label}\n\n"));
    s.push_str("[colors]\n");
    s.push_str(&format!("background = {}\n", hex(theme.background)));
    s.push_str(&format!("foreground = {}\n", hex(theme.foreground)));
    s.push_str(&format!("cursor = {}\n", hex(theme.cursor)));
    s.push_str(&format!("accent = {}\n", hex(theme.accent)));
    s.push_str(&format!("selection_bg = {}\n", hex(theme.selection_bg)));
    for (i, key) in PALETTE_KEYS.iter().enumerate() {
        s.push_str(&format!("{key} = {}\n", hex(theme.palette[i])));
    }
    let path = dir.join(format!("{id}.ini"));
    let tmp = dir.join(format!("{id}.ini.tmp"));
    std::fs::write(&tmp, &s)?;
    if std::fs::rename(&tmp, &path).is_err() {
        std::fs::write(&path, &s)?;
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(id)
}

pub fn delete_custom_theme(id: &str) -> std::io::Result<()> {
    let slug = slugify_theme_name(id);
    if slug.is_empty() {
        return Ok(());
    }
    let path = custom_themes_dir().join(format!("{slug}.ini"));
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

fn parse_custom_theme_file(id: &str, contents: &str) -> CustomThemeEntry {
    let mut theme = Theme::default();
    theme.name = id.to_string();
    let mut label = id.replace('-', " ");
    let mut section = "";
    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = &line[1..line.len() - 1];
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let key = key.trim();
        let value = value.trim();
        match section {
            "theme" if key == "label" && !value.is_empty() => label = value.to_string(),
            "colors" => match key {
                "background" => {
                    if let Some(rgb) = parse_hex(value) {
                        theme.background = rgb;
                    }
                }
                "foreground" => {
                    if let Some(rgb) = parse_hex(value) {
                        theme.foreground = rgb;
                    }
                }
                "cursor" => {
                    if let Some(rgb) = parse_hex(value) {
                        theme.cursor = rgb;
                    }
                }
                "accent" => {
                    if let Some(rgb) = parse_hex(value) {
                        theme.accent = rgb;
                    }
                }
                "selection_bg" => {
                    if let Some(rgb) = parse_hex(value) {
                        theme.selection_bg = rgb;
                    }
                }
                _ => {
                    if let Some(idx) = PALETTE_KEYS.iter().position(|&k| k == key) {
                        if let Some(rgb) = parse_hex(value) {
                            theme.palette[idx] = rgb;
                        }
                    }
                }
            },
            _ => {}
        }
    }
    CustomThemeEntry {
        id: id.to_string(),
        label,
        theme,
    }
}

pub fn load_custom_theme(id: &str) -> Option<Theme> {
    let slug = slugify_theme_name(id);
    if slug.is_empty() {
        return None;
    }
    let path = custom_themes_dir().join(format!("{slug}.ini"));
    let contents = std::fs::read_to_string(path).ok()?;
    Some(parse_custom_theme_file(&slug, &contents).theme)
}

pub fn list_custom_themes() -> Vec<CustomThemeEntry> {
    let dir = custom_themes_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("ini") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if let Ok(contents) = std::fs::read_to_string(&path) {
            out.push(parse_custom_theme_file(stem, &contents));
        }
    }
    out.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()));
    out
}

pub fn parse_hex(value: &str) -> Option<Rgb> {
    let value = value.trim().trim_start_matches('#');
    if value.len() != 6 || !value.is_ascii() {
        return None;
    }
    let r = u8::from_str_radix(&value[0..2], 16).ok()?;
    let g = u8::from_str_radix(&value[2..4], 16).ok()?;
    let b = u8::from_str_radix(&value[4..6], 16).ok()?;
    Some(Rgb(r, g, b))
}

pub fn hex(rgb: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb.0, rgb.1, rgb.2)
}
