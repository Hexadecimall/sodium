#![cfg_attr(windows, windows_subsystem = "windows")]

//! sodium-terminal — GPU-accelerated native terminal powered by GPUI (Direct3D 11
//! + DirectWrite on Windows, Metal on macOS, wgpu on Linux), paired with
//! `portable-pty` and a ConPTY/Kitty-grade VT100 grid.

mod config;
mod grid;
mod ipc;
mod keyboard;
mod kitty_graphics;
mod mouse;
mod palette;
mod perform;
mod session;
mod settings;
mod ui_palette;
mod ui_settings;
mod updater;
mod win32;

use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    bounds, canvas, div, fill, point, prelude::*, px, quad, size, BorderStyle as GpuiBorderStyle,
    Bounds, ClipboardItem, Context, Corners, CursorStyle, FocusHandle, Font, FontFallbacks,
    FontFeatures, FontStyle, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Point, Render, ScrollDelta, ScrollEvent,
    SharedString, StrikethroughStyle, TextAlign, TextRun, TitlebarOptions, UnderlineStyle, Window,
    WindowBounds, WindowKind, WindowOptions,
};

use config::{
    BorderStyle, ChromeMode, CursorShape, CursorTrailStyle, DropdownPosition, TabBarMode, Theme,
    WindowShape,
};
use grid::{Cell, DynamicColorChange, Rgb, Selection};
use palette::{PaletteAction, PalettePage, PaletteState};
use session::{paste_clipboard_image_as_file, TerminalSession};
use settings::{SettingsState, SettingsTab, TextInput};

const NERD_FONT_REGULAR: &[u8] =
    include_bytes!("../fonts/3.5.1/JetBrainsMonoNerdFontMono-Regular.ttf");
const NERD_FONT_BOLD: &[u8] =
    include_bytes!("../fonts/3.5.1/JetBrainsMonoNerdFontMono-Bold.ttf");
const NERD_FONT_ITALIC: &[u8] =
    include_bytes!("../fonts/3.5.1/JetBrainsMonoNerdFontMono-Italic.ttf");
const NERD_FONT_BOLD_ITALIC: &[u8] =
    include_bytes!("../fonts/3.5.1/JetBrainsMonoNerdFontMono-BoldItalic.ttf");

fn log_error(msg: &str) {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    let path = home.join(".sodium-crash.log");
    let full = format!("---\n{msg}\n");
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| std::io::Write::write_all(&mut f, full.as_bytes()));
    eprintln!("{msg}");
}

fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log_error(&format!("{info}"));
        default_hook(info);
    }));
}

#[derive(Clone, Copy, Default)]
struct TerminalLayoutMetrics {
    origin: Point<Pixels>,
    cell_width: Pixels,
    cell_height: Pixels,
    cols: usize,
    rows: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct LastAppliedShape {
    shape: WindowShape,
    backdrop: config::WindowBackdrop,
    radius_tenths: i32,
    width_px: i32,
    height_px: i32,
    fullscreen: bool,
}

#[derive(Clone, Copy)]
struct FramelessResizeDrag {
    edge: win32::ResizeEdge,
    start_cursor: (i32, i32),
    start_rect: (i32, i32, i32, i32), // (l, t, r, b)
}

#[derive(Clone, Copy)]
struct DropdownAnim {
    showing: bool,
    started_at: Instant,
    duration_ms: f32,
    from: (i32, i32, i32, i32), // (x, y, w, h)
    to: (i32, i32, i32, i32),
}

/// Coordinates live state in unison between the main Sodium window and its
/// dedicated Ghostty-style Quick Dropdown window.
struct SharedCoordinator {
    theme_version: AtomicU64,
    theme: Mutex<Theme>,
    dropdown_exists: AtomicBool,
    dropdown_visible: AtomicBool,
    dropdown_toggle_signal: AtomicBool,
    dropdown_generation: AtomicU64,
    main_windows: AtomicUsize,
}

impl SharedCoordinator {
    fn new(theme: Theme) -> Arc<Self> {
        Arc::new(Self {
            theme_version: AtomicU64::new(1),
            theme: Mutex::new(theme),
            dropdown_exists: AtomicBool::new(false),
            dropdown_visible: AtomicBool::new(false),
            dropdown_toggle_signal: AtomicBool::new(false),
            dropdown_generation: AtomicU64::new(0),
            main_windows: AtomicUsize::new(0),
        })
    }

    fn publish_theme(&self, theme: &Theme) -> u64 {
        if let Ok(mut guard) = self.theme.lock() {
            *guard = theme.clone();
        }
        self.theme_version.fetch_add(1, Ordering::AcqRel) + 1
    }

    fn current_theme(&self) -> (u64, Theme) {
        let ver = self.theme_version.load(Ordering::Acquire);
        let theme = self
            .theme
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        (ver, theme)
    }
}

#[derive(Clone, Debug, Default)]
struct LaunchOptions {
    dir: Option<String>,
    profile: Option<String>,
    command: Option<(String, Vec<String>)>,
    background: bool,
    quit: bool,
    toggle_dropdown: bool,
    new_instance: bool,
}

fn parse_launch_options() -> LaunchOptions {
    let mut opts = LaunchOptions::default();
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--dir" | "-d" => {
                if let Some(val) = it.next() {
                    opts.dir = Some(val);
                }
            }
            "--profile" | "-p" => {
                if let Some(val) = it.next() {
                    opts.profile = Some(val);
                }
            }
            "--background" | "--daemon" => {
                opts.background = true;
            }
            "--quit" => {
                opts.quit = true;
            }
            "--toggle-dropdown" | "--dropdown" => {
                opts.toggle_dropdown = true;
            }
            "--new-instance" => {
                opts.new_instance = true;
            }
            "--" => {
                if let Some(cmd) = it.next() {
                    let rest: Vec<String> = it.collect();
                    opts.command = Some((cmd, rest));
                }
                break;
            }
            other if other.starts_with("--dir=") => {
                opts.dir = Some(other["--dir=".len()..].to_string());
            }
            other if other.starts_with("--profile=") => {
                opts.profile = Some(other["--profile=".len()..].to_string());
            }
            _ => {}
        }
    }
    opts
}

fn spawn_main_window(
    coordinator: Arc<SharedCoordinator>,
    launch: Option<LaunchOptions>,
    cx: &mut gpui::App,
) {
    let (_, theme) = coordinator.current_theme();
    // Increment BEFORE async `open_window` so the background daemon never sees
    // `main_windows == 0` while the first window is still initializing!
    coordinator.main_windows.fetch_add(1, Ordering::AcqRel);
    let window_bounds = WindowBounds::Windowed(Bounds::centered(
        None,
        size(px(1080.0), px(680.0)),
        cx,
    ));

    let kind = if cfg!(windows) && theme.always_on_top {
        WindowKind::PopUp
    } else {
        WindowKind::Normal
    };

    // On macOS, ALWAYS use a unified transparent titlebar with floating traffic
    // lights integrated cleanly into Sodium's themed top bar (never the clunky
    // opaque grey native macOS chrome!).
    let titlebar = if cfg!(target_os = "macos") {
        Some(TitlebarOptions {
            title: None,
            appears_transparent: true,
            traffic_light_position: Some(point(px(14.0), px(12.0))),
        })
    } else {
        Some(TitlebarOptions {
            title: Some(SharedString::from("Sodium")),
            appears_transparent: false,
            traffic_light_position: None,
        })
    };
    let options = WindowOptions {
        window_bounds: Some(window_bounds),
        titlebar,
        focus: true,
        // On Windows we start hidden so Win32 styles/backdrop/DWM apply before
        // `activate_window()` reveals it with zero white flash; on Linux/macOS
        // start visible directly for Wayland/X11/AppKit compatibility.
        show: !cfg!(windows),
        kind,
        is_movable: true,
        is_resizable: true,
        is_minimizable: true,
        app_id: Some("sodium-terminal".into()),
        window_background: theme.backdrop.to_gpui(),
        ..Default::default()
    };

    let coord_for_view = coordinator.clone();
    let open_task = cx.open_window(options, move |window, cx| {
        cx.new(|cx| SodiumApp::new(theme, coord_for_view, false, 0, launch, window, cx))
    });
    cx.spawn(async move |cx| {
        if let Err(err) = open_task.await {
            log_error(&format!("open_window failed: {err:?}"));
            coordinator.main_windows.fetch_sub(1, Ordering::AcqRel);
            let _ = cx;
        }
    })
    .detach();
}

fn spawn_dropdown_window(coordinator: Arc<SharedCoordinator>, cx: &mut gpui::App) {
    if coordinator.dropdown_exists.swap(true, Ordering::AcqRel) {
        coordinator
            .dropdown_toggle_signal
            .store(true, Ordering::Release);
        return;
    }

    let generation = coordinator
        .dropdown_generation
        .fetch_add(1, Ordering::AcqRel)
        + 1;
    let (_, theme) = coordinator.current_theme();
    let window_bounds = WindowBounds::Windowed(Bounds::centered(
        None,
        size(px(960.0), px(420.0)),
        cx,
    ));

    #[cfg(target_os = "linux")]
    let dropdown_kind = {
        use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
        let anchor = match theme.dropdown_position {
            DropdownPosition::Top => Anchor::TOP | Anchor::LEFT | Anchor::RIGHT,
            DropdownPosition::Bottom => Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            DropdownPosition::Left => Anchor::LEFT | Anchor::TOP | Anchor::BOTTOM,
            DropdownPosition::Right => Anchor::RIGHT | Anchor::TOP | Anchor::BOTTOM,
            DropdownPosition::Center => Anchor::empty(),
        };
        WindowKind::LayerShell(LayerShellOptions {
            namespace: "sodium-dropdown".to_string(),
            layer: Layer::Overlay,
            anchor,
            exclusive_zone: None,
            exclusive_edge: None,
            margin: Some((px(0.0), px(0.0), px(0.0), px(0.0))),
            keyboard_interactivity: KeyboardInteractivity::OnDemand,
        })
    };
    #[cfg(not(target_os = "linux"))]
    let dropdown_kind = WindowKind::PopUp;

    let bg_appearance = theme.backdrop.to_gpui();
    let make_dropdown_options = move |kind: WindowKind| WindowOptions {
        window_bounds: Some(window_bounds),
        // Always borderless / `titlebar: None` for the dropdown on all platforms:
        // on Windows this ensures GPUI's `WM_NCCALCSIZE` gives 100% full-bleed
        // client area (zero dead 16px/39px Acrylic overhang!), and on macOS/Linux
        // it yields a clean floating sheet with no titlebar chrome.
        titlebar: None,
        focus: true,
        show: !cfg!(windows),
        kind,
        is_movable: true,
        is_resizable: true,
        is_minimizable: false,
        app_id: Some("sodium-dropdown".into()),
        window_background: bg_appearance,
        ..Default::default()
    };

    let options = make_dropdown_options(dropdown_kind);
    let coord_for_view = coordinator.clone();
    let theme_for_view = theme.clone();
    let open_task = cx.open_window(options, move |window, cx| {
        cx.new(|cx| SodiumApp::new(theme_for_view, coord_for_view, true, generation, None, window, cx))
    });
    cx.spawn(async move |cx| {
        if let Err(err) = open_task.await {
            #[cfg(target_os = "linux")]
            {
                // Compositor doesn't support `zwlr_layer_shell_v1` (e.g. GNOME Mutter) —
                // fall back gracefully to a normal floating popup window!
                log_error(&format!(
                    "Wayland layer_shell unavailable ({err:?}), falling back to PopUp"
                ));
                let fallback_opts = make_dropdown_options(WindowKind::PopUp);
                let c2 = coordinator.clone();
                let t2 = theme.clone();
                let fb_task = cx.update(|cx| {
                    cx.open_window(fallback_opts, move |window, cx| {
                        cx.new(|cx| SodiumApp::new(t2, c2, true, generation, None, window, cx))
                    })
                });
                if fb_task.await.is_ok() {
                    return;
                }
            }
            log_error(&format!("dropdown open_window failed: {err:?}"));
            if coordinator.dropdown_generation.load(Ordering::Acquire) == generation {
                coordinator.dropdown_exists.store(false, Ordering::Release);
            }
            let _ = cx;
        }
    })
    .detach();
}

const FRAMELESS_HOVER_DWELL: Duration = Duration::from_millis(400);

#[derive(Clone, Copy)]
struct CursorTrailState {
    initialized: bool,
    last_session_id: u64,
    last_dims: (usize, usize, u32, u32),
    lead_x: f32,
    lead_y: f32,
    tail_x: f32,
    tail_y: f32,
    target_x: f32,
    target_y: f32,
    was_hidden: bool,
    last_tick: Instant,
}

impl Default for CursorTrailState {
    fn default() -> Self {
        Self {
            initialized: false,
            last_session_id: 0,
            last_dims: (0, 0, 0, 0),
            lead_x: 0.0,
            lead_y: 0.0,
            tail_x: 0.0,
            tail_y: 0.0,
            target_x: 0.0,
            target_y: 0.0,
            was_hidden: false,
            last_tick: Instant::now(),
        }
    }
}

impl CursorTrailState {
    fn snap_to(
        &mut self,
        session_id: u64,
        dims: (usize, usize, u32, u32),
        x: f32,
        y: f32,
    ) {
        self.initialized = true;
        self.last_session_id = session_id;
        self.last_dims = dims;
        self.lead_x = x;
        self.lead_y = y;
        self.tail_x = x;
        self.tail_y = y;
        self.target_x = x;
        self.target_y = y;
        self.was_hidden = false;
        self.last_tick = Instant::now();
    }

    fn sync_target(
        &mut self,
        session_id: u64,
        dims: (usize, usize, u32, u32),
        x: f32,
        y: f32,
        trail_enabled: bool,
    ) {
        if !trail_enabled
            || !self.initialized
            || self.last_session_id != session_id
            || self.last_dims != dims
        {
            self.snap_to(session_id, dims, x, y);
            return;
        }
        // If cursor was hidden during a ConPTY prompt redraw (`?25l` -> jump
        // -> `?25h`) and returned to the exact same cell, do NOT animate!
        if self.was_hidden {
            self.was_hidden = false;
            self.last_tick = Instant::now();
        }
        if (self.target_x - x).abs() > 0.1 || (self.target_y - y).abs() > 0.1 {
            if !self.is_animating() {
                self.last_tick = Instant::now();
            }
            self.target_x = x;
            self.target_y = y;
        }
    }

    fn mark_hidden(&mut self) {
        self.was_hidden = true;
    }

    fn is_animating(&self) -> bool {
        if !self.initialized {
            return false;
        }
        (self.lead_x - self.target_x).abs() > 0.25
            || (self.lead_y - self.target_y).abs() > 0.25
            || (self.tail_x - self.target_x).abs() > 0.25
            || (self.tail_y - self.target_y).abs() > 0.25
    }

    fn tick(&mut self, trail_speed: f32) -> bool {
        if !self.initialized || !self.is_animating() {
            return false;
        }
        let now = Instant::now();
        let dt = (now - self.last_tick).as_secs_f32().clamp(0.001, 0.032);
        self.last_tick = now;

        // Smooth 2-spring elastic physics: fast crisp leading spring (~18ms
        // glide so it animates smoothly instead of teleport-snapping!) +
        // elastic trailing whip controlled by `trail_speed` (default 14).
        let tail_spd = trail_speed.clamp(4.0, 50.0);
        let lead_spd = (tail_spd * 3.8).clamp(42.0, 95.0);
        let lead_alpha = 1.0 - (-lead_spd * dt).exp();
        let tail_alpha = 1.0 - (-tail_spd * dt).exp();

        self.lead_x += (self.target_x - self.lead_x) * lead_alpha;
        self.lead_y += (self.target_y - self.lead_y) * lead_alpha;
        self.tail_x += (self.target_x - self.tail_x) * tail_alpha;
        self.tail_y += (self.target_y - self.tail_y) * tail_alpha;

        if !self.is_animating() {
            self.lead_x = self.target_x;
            self.lead_y = self.target_y;
            self.tail_x = self.target_x;
            self.tail_y = self.target_y;
        }
        true
    }
}

/// Paints a sharp tapered comet/blade connecting tail `(tx, ty)` into the live
/// cursor rect `(lx, ly, w, h)` — single crisp polygon, zero fuzzy overlap!
fn paint_tapered_smear(
    window: &mut Window,
    tx: f32,
    ty: f32,
    lx: f32,
    ly: f32,
    w: f32,
    h: f32,
    color: gpui::Hsla,
) {
    let dx = lx - tx;
    let dy = ly - ty;
    if dx.abs() < 0.4 && dy.abs() < 0.4 {
        return;
    }
    let tcx = tx + w * 0.5;
    let tcy = ty + h * 0.5;
    let pts: [(f32, f32); 5] = if dx.abs() >= dy.abs() {
        if dx >= 0.0 {
            [(tx, tcy), (lx, ly), (lx + w, ly), (lx + w, ly + h), (lx, ly + h)]
        } else {
            [(tx + w, tcy), (lx + w, ly), (lx, ly), (lx, ly + h), (lx + w, ly + h)]
        }
    } else if dy >= 0.0 {
        [(tcx, ty), (lx, ly), (lx, ly + h), (lx + w, ly + h), (lx + w, ly)]
    } else {
        [(tcx, ty + h), (lx, ly + h), (lx, ly), (lx + w, ly), (lx + w, ly + h)]
    };

    let mut pb = PathBuilder::fill();
    pb.move_to(point(px(pts[0].0), px(pts[0].1)));
    for &(x, y) in &pts[1..] {
        pb.line_to(point(px(x), px(y)));
    }
    pb.close();
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

/// Paints a convex hull connecting two equal-size axis-aligned rectangles
/// `(x1, y1, w, h)` and `(x2, y2, w, h)` using GPUI's GPU-accelerated path fill.
fn paint_rect_smear(
    window: &mut Window,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    w: f32,
    h: f32,
    color: gpui::Hsla,
) {
    let dx = x2 - x1;
    let dy = y2 - y1;
    if dx.abs() < 0.25 && dy.abs() < 0.25 {
        return;
    }
    let pts: [(f32, f32); 6] = if dx >= 0.0 && dy >= 0.0 {
        [
            (x1, y1),
            (x1 + w, y1),
            (x2 + w, y2),
            (x2 + w, y2 + h),
            (x2, y2 + h),
            (x1, y1 + h),
        ]
    } else if dx >= 0.0 && dy < 0.0 {
        [
            (x1, y1),
            (x2, y2),
            (x2 + w, y2),
            (x2 + w, y2 + h),
            (x1 + w, y1 + h),
            (x1, y1 + h),
        ]
    } else if dx < 0.0 && dy >= 0.0 {
        [
            (x1, y1),
            (x1 + w, y1),
            (x1 + w, y1 + h),
            (x2 + w, y2 + h),
            (x2, y2 + h),
            (x2, y2),
        ]
    } else {
        [
            (x2, y2),
            (x2 + w, y2),
            (x1 + w, y1),
            (x1 + w, y1 + h),
            (x1, y1 + h),
            (x2, y2 + h),
        ]
    };

    let mut pb = PathBuilder::fill();
    pb.move_to(point(px(pts[0].0), px(pts[0].1)));
    for &(x, y) in &pts[1..] {
        pb.line_to(point(px(x), px(y)));
    }
    pb.close();
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

/// Returns true if `c` is rendered directly via pixel-snapped GPU geometry
/// (Unicode Block Elements U+2580..=U+259F, common Box Drawing U+2500..=U+257F,
/// and solid Powerline caps) instead of font glyphs, eliminating subpixel grid
/// seams & line-height mismatches.
#[inline]
fn is_custom_gpu_glyph(c: char) -> bool {
    matches!(
        c,
        '\u{2580}'..='\u{259F}'
            | '\u{E0B0}'
            | '\u{E0B2}'
            | '\u{E0B4}'
            | '\u{E0B6}'
            | '─'
            | '━'
            | '│'
            | '┃'
            | '┌'
            | '┐'
            | '└'
            | '┘'
            | '├'
            | '┤'
            | '┬'
            | '┴'
            | '┼'
            | '═'
            | '║'
            | '╔'
            | '╗'
            | '╚'
            | '╝'
            | '╠'
            | '╣'
            | '╦'
            | '╩'
            | '╬'
            | '╭'
            | '╮'
            | '╰'
            | '╯'
    )
}

/// Paints exact pixel-snapped GPU quads/paths for Unicode Block Elements and
/// solid Powerline prompt separators so adjacent blocks form a 100% seamless
/// solid shape with zero visible grid lines.
fn paint_custom_gpu_glyph(
    window: &mut Window,
    c: char,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    scale: f32,
    fg: Rgb,
) {
    let snap = |v: f32| (v * scale).round() / scale;
    let w = x1 - x0;
    let h = y1 - y0;
    let paint_box = |window: &mut Window, bx0: f32, by0: f32, bx1: f32, by1: f32, alpha: f32| {
        if bx1 > bx0 && by1 > by0 {
            window.paint_quad(fill(
                bounds(point(px(bx0), px(by0)), size(px(bx1 - bx0), px(by1 - by0))),
                fg.to_hsla(alpha),
            ));
        }
    };

    let mx = snap(x0 + w * 0.5);
    let my = snap(y0 + h * 0.5);

    match c {
        // Upper half
        '\u{2580}' => paint_box(window, x0, y0, x1, my, 1.0),
        // Lower 1/8 .. 7/8 & Full block (U+2588)
        '\u{2581}'..='\u{2588}' => {
            let eighths = (c as u32 - 0x2580) as f32;
            let top = if c == '\u{2588}' {
                y0
            } else {
                snap(y1 - h * (eighths / 8.0))
            };
            paint_box(window, x0, top, x1, y1, 1.0);
        }
        // Left 7/8 .. 1/8
        '\u{2589}'..='\u{258F}' => {
            let eighths = (0x2590 - c as u32) as f32;
            let right = snap(x0 + w * (eighths / 8.0));
            paint_box(window, x0, y0, right, y1, 1.0);
        }
        // Right half
        '\u{2590}' => paint_box(window, mx, y0, x1, y1, 1.0),
        // Shades: light / medium / dark
        '\u{2591}' => paint_box(window, x0, y0, x1, y1, 0.25),
        '\u{2592}' => paint_box(window, x0, y0, x1, y1, 0.50),
        '\u{2593}' => paint_box(window, x0, y0, x1, y1, 0.75),
        // Upper 1/8
        '\u{2594}' => paint_box(window, x0, y0, x1, snap(y0 + h / 8.0), 1.0),
        // Right 1/8
        '\u{2595}' => paint_box(window, snap(x1 - w / 8.0), y0, x1, y1, 1.0),
        // Quadrants (U+2596..=U+259F): bitmask (UL=1, UR=2, LL=4, LR=8)
        '\u{2596}'..='\u{259F}' => {
            let mask: u8 = match c {
                '\u{2596}' => 0b0100, // ▖ LL
                '\u{2597}' => 0b1000, // ▗ LR
                '\u{2598}' => 0b0001, // ▘ UL
                '\u{2599}' => 0b1101, // ▙ UL+LL+LR
                '\u{259A}' => 0b1001, // ▚ UL+LR
                '\u{259B}' => 0b0111, // ▛ UL+UR+LL
                '\u{259C}' => 0b1011, // ▜ UL+UR+LR
                '\u{259D}' => 0b0010, // ▝ UR
                '\u{259E}' => 0b0110, // ▞ UR+LL
                '\u{259F}' => 0b1110, // ▟ UR+LL+LR
                _ => 0,
            };
            if (mask & 0b0001) != 0 {
                paint_box(window, x0, y0, mx, my, 1.0);
            }
            if (mask & 0b0010) != 0 {
                paint_box(window, mx, y0, x1, my, 1.0);
            }
            if (mask & 0b0100) != 0 {
                paint_box(window, x0, my, mx, y1, 1.0);
            }
            if (mask & 0b1000) != 0 {
                paint_box(window, mx, my, x1, y1, 1.0);
            }
        }
        // Powerline right-pointing triangle ()
        '\u{E0B0}' => {
            let mut pb = PathBuilder::fill();
            pb.move_to(point(px(x0), px(y0)));
            pb.line_to(point(px(x1), px(y0 + h * 0.5)));
            pb.line_to(point(px(x0), px(y1)));
            pb.close();
            if let Ok(path) = pb.build() {
                window.paint_path(path, fg.to_hsla(1.0));
            }
        }
        // Powerline left-pointing triangle ()
        '\u{E0B2}' => {
            let mut pb = PathBuilder::fill();
            pb.move_to(point(px(x1), px(y0)));
            pb.line_to(point(px(x0), px(y0 + h * 0.5)));
            pb.line_to(point(px(x1), px(y1)));
            pb.close();
            if let Ok(path) = pb.build() {
                window.paint_path(path, fg.to_hsla(1.0));
            }
        }
        // Powerline right rounded pill cap () — full cell height, zero notch!
        '\u{E0B4}' => {
            let cy = y0 + h * 0.5;
            let ry = h * 0.5;
            let rx = w;
            let steps = 16;
            let mut pb = PathBuilder::fill();
            pb.move_to(point(px(x0), px(y0)));
            for i in 0..=steps {
                let angle = -std::f32::consts::FRAC_PI_2
                    + std::f32::consts::PI * (i as f32 / steps as f32);
                pb.line_to(point(px(x0 + rx * angle.cos()), px(cy + ry * angle.sin())));
            }
            pb.line_to(point(px(x0), px(y1)));
            pb.close();
            if let Ok(path) = pb.build() {
                window.paint_path(path, fg.to_hsla(1.0));
            }
        }
        // Powerline left rounded pill cap () — full cell height, zero notch!
        '\u{E0B6}' => {
            let cy = y0 + h * 0.5;
            let ry = h * 0.5;
            let rx = w;
            let steps = 16;
            let mut pb = PathBuilder::fill();
            pb.move_to(point(px(x1), px(y0)));
            for i in 0..=steps {
                let angle = -std::f32::consts::FRAC_PI_2
                    - std::f32::consts::PI * (i as f32 / steps as f32);
                pb.line_to(point(px(x1 + rx * angle.cos()), px(cy + ry * angle.sin())));
            }
            pb.line_to(point(px(x1), px(y1)));
            pb.close();
            if let Ok(path) = pb.build() {
                window.paint_path(path, fg.to_hsla(1.0));
            }
        }
        // Box Drawing (seamless across row boundaries at any line_height!)
        '─' | '━' | '│' | '┃' | '┌' | '┐' | '└' | '┘' | '├' | '┤' | '┬' | '┴' | '┼' | '╭'
        | '╮' | '╰' | '╯' => {
            let heavy = matches!(c, '━' | '┃');
            let t = snap((if heavy { 2.0_f32 } else { 1.0_f32 }).max(1.0 / scale));
            let hx0 = snap(mx - t * 0.5);
            let hx1 = snap(hx0 + t);
            let hy0 = snap(my - t * 0.5);
            let hy1 = snap(hy0 + t);
            let left = matches!(c, '─' | '━' | '┐' | '┘' | '┤' | '┬' | '┴' | '┼' | '╮' | '╯');
            let right = matches!(c, '─' | '━' | '┌' | '└' | '├' | '┬' | '┴' | '┼' | '╭' | '╰');
            let up = matches!(c, '│' | '┃' | '└' | '┘' | '├' | '┤' | '┴' | '┼' | '╰' | '╯');
            let down = matches!(c, '│' | '┃' | '┌' | '┐' | '├' | '┤' | '┬' | '┼' | '╭' | '╮');
            if left {
                paint_box(window, x0, hy0, hx1, hy1, 1.0);
            }
            if right {
                paint_box(window, hx0, hy0, x1, hy1, 1.0);
            }
            if up {
                paint_box(window, hx0, y0, hx1, hy1, 1.0);
            }
            if down {
                paint_box(window, hx0, hy0, hx1, y1, 1.0);
            }
        }
        '═' | '║' | '╔' | '╗' | '╚' | '╝' | '╠' | '╣' | '╦' | '╩' | '╬' => {
            let t = snap((1.0f32).max(1.0 / scale));
            let gap = snap((2.0f32).max(2.0 / scale));
            let lx0 = snap(mx - gap * 0.5 - t);
            let rx0 = snap(mx + gap * 0.5);
            let ty0 = snap(my - gap * 0.5 - t);
            let by0 = snap(my + gap * 0.5);
            let left = matches!(c, '═' | '╗' | '╝' | '╣' | '╦' | '╩' | '╬');
            let right = matches!(c, '═' | '╔' | '╚' | '╠' | '╦' | '╩' | '╬');
            let up = matches!(c, '║' | '╚' | '╝' | '╠' | '╣' | '╩' | '╬');
            let down = matches!(c, '║' | '╔' | '╗' | '╠' | '╣' | '╦' | '╬');
            if left {
                paint_box(window, x0, ty0, rx0 + t, ty0 + t, 1.0);
                paint_box(window, x0, by0, rx0 + t, by0 + t, 1.0);
            }
            if right {
                paint_box(window, lx0, ty0, x1, ty0 + t, 1.0);
                paint_box(window, lx0, by0, x1, by0 + t, 1.0);
            }
            if up {
                paint_box(window, lx0, y0, lx0 + t, by0 + t, 1.0);
                paint_box(window, rx0, y0, rx0 + t, by0 + t, 1.0);
            }
            if down {
                paint_box(window, lx0, ty0, lx0 + t, y1, 1.0);
                paint_box(window, rx0, ty0, rx0 + t, y1, 1.0);
            }
        }
        _ => {}
    }
}

fn shape_safe_inset(shape: WindowShape, corner_radius: f32) -> f32 {
    match shape {
        WindowShape::Native | WindowShape::Sharp => 0.0,
        WindowShape::Rounded | WindowShape::Soft | WindowShape::Pill => {
            // 1 - 1/sqrt(2) ~= 0.293 clears the rounded arc; add 6px breathing room.
            (corner_radius * 0.34 + 6.0).round()
        }
        WindowShape::Chamfered | WindowShape::Notched => {
            (corner_radius * 0.65 + 4.0).round()
        }
    }
}

#[derive(Clone, Copy)]
struct BaseColors {
    background: Rgb,
    foreground: Rgb,
    cursor: Rgb,
    accent: Rgb,
    selection_bg: Rgb,
    palette: [Rgb; 16],
}

impl BaseColors {
    fn from_theme(t: &Theme) -> Self {
        Self {
            background: t.background,
            foreground: t.foreground,
            cursor: t.cursor,
            accent: t.accent,
            selection_bg: t.selection_bg,
            palette: t.palette,
        }
    }
}

pub struct SodiumApp {
    pub sessions: Vec<TerminalSession>,
    pub active: usize,
    pub theme: Theme,
    base_colors: BaseColors,
    pub palette: PaletteState,
    pub settings: SettingsState,
    dirty_flag: Arc<AtomicBool>,
    wake_tx: async_channel::Sender<()>,
    focus_handle: FocusHandle,
    next_tab_number: usize,
    hwnd: Option<isize>,
    last_shape: Option<LastAppliedShape>,
    metrics: Rc<RefCell<TerminalLayoutMetrics>>,
    cursor_blink_state: bool,
    last_menu_input: Instant,
    menu_caret_blink_state: bool,
    // Frameless 0.4s hover-dwell state:
    // - Top edge dwell reveals the REAL native Windows 11 titlebar (WS_CAPTION)
    // - Side/bottom/corner hover animates a sleek translucent resize pill and
    //   launches Windows' native OS modal resize loop on drag!
    top_hover_since: Option<Instant>,
    top_hover_progress: f32,
    hover_caption_active: bool,
    edge_hover_since: Option<Instant>,
    hovered_edge: Option<win32::ResizeEdge>,
    active_resize_edge: Option<win32::ResizeEdge>,
    edge_hover_anim: f32,
    drag_resize: Option<FramelessResizeDrag>,
    // Zed-style elastic cursor trail state + synchronized update snapshot cache
    cursor_trail: Rc<RefCell<CursorTrailState>>,
    last_paint_snapshot: Rc<RefCell<Option<TerminalPaintData>>>,
    anim_wake_flag: Arc<AtomicBool>,
    // Mouse motion deduplication
    last_mouse_report: Option<(usize, usize, Option<MouseButton>)>,
    // Smooth UI animations
    scroll_pill_anim: f32,
    toast_anim: f32,
    coordinator: Arc<SharedCoordinator>,
    applied_theme_version: u64,
    is_dropdown: bool,
    dropdown_gen: u64,
    dropdown_gained_focus: bool,
    dropdown_anim: Option<DropdownAnim>,
    dropdown_shown_at: Option<Instant>,
    previous_foreground: Option<isize>,
    toast: Option<(String, Instant)>,
    update_rx: Option<std::sync::mpsc::Receiver<updater::UpdateOutcome>>,
}

impl SodiumApp {
    fn new(
        theme: Theme,
        coordinator: Arc<SharedCoordinator>,
        is_dropdown: bool,
        dropdown_gen: u64,
        launch: Option<LaunchOptions>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let dirty_flag = Arc::new(AtomicBool::new(true));
        let (wake_tx, wake_rx) = async_channel::bounded::<()>(64);
        let first = if let Some(opts) = launch {
            if let Some((cmd, args)) = opts.command {
                TerminalSession::spawn_custom(
                    &theme,
                    &cmd,
                    &args,
                    opts.dir.as_deref(),
                    cmd.clone(),
                    dirty_flag.clone(),
                    wake_tx.clone(),
                )
            } else if let Some(prof_query) = opts.profile {
                if let Some(prof) = config::find_profile(&theme, &prof_query) {
                    let cwd = opts.dir.or(prof.cwd);
                    TerminalSession::spawn_custom(
                        &theme,
                        &prof.command,
                        &prof.args,
                        cwd.as_deref(),
                        prof.label,
                        dirty_flag.clone(),
                        wake_tx.clone(),
                    )
                } else {
                    let (exe, args) = theme.resolved_shell();
                    TerminalSession::spawn_custom(
                        &theme,
                        &exe,
                        &args,
                        opts.dir.as_deref(),
                        "Tab 1".into(),
                        dirty_flag.clone(),
                        wake_tx.clone(),
                    )
                }
            } else if let Some(dir) = opts.dir {
                let (exe, args) = theme.resolved_shell();
                TerminalSession::spawn_custom(
                    &theme,
                    &exe,
                    &args,
                    Some(&dir),
                    "Tab 1".into(),
                    dirty_flag.clone(),
                    wake_tx.clone(),
                )
            } else {
                TerminalSession::spawn(
                    &theme,
                    "Tab 1".into(),
                    dirty_flag.clone(),
                    wake_tx.clone(),
                )
            }
        } else {
            TerminalSession::spawn(
                &theme,
                "Tab 1".into(),
                dirty_flag.clone(),
                wake_tx.clone(),
            )
        };
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let applied_theme_version = coordinator.theme_version.load(Ordering::Acquire);
        if is_dropdown {
            coordinator
                .dropdown_toggle_signal
                .store(false, Ordering::Release);
        }
        // Tell GPUI the swapchain alpha mode FIRST so our Win32 DWM/Acrylic
        // composition attributes below aren't immediately overwritten by GPUI!
        window.set_background_appearance(theme.backdrop.to_gpui());
        let hwnd = win32::extract_hwnd(window);
        if let Some(h) = hwnd {
            win32::winkey::register_window(h);
            let native_frame = !is_dropdown
                && theme.chrome_mode == ChromeMode::Native
                && theme.window_shape == WindowShape::Native;
            win32::init_window(
                h,
                if is_dropdown { true } else { theme.always_on_top },
                native_frame,
                !is_dropdown,
            );
            win32::apply_backdrop(h, theme.backdrop, native_frame, theme.background, theme.opacity);
            win32::sync_dwm_colors(h, &theme, native_frame);
        }

        let metrics = Rc::new(RefCell::new(TerminalLayoutMetrics {
            origin: point(px(0.0), px(0.0)),
            cell_width: px(8.4),
            cell_height: px(18.0),
            cols: session::INITIAL_COLS,
            rows: session::INITIAL_ROWS,
        }));

        // Zero-latency PTY wakeup task: fires the instant ConPTY emits ANY
        // output byte (~0.1ms) instead of waiting on a 16ms polling timer, so
        // typing and scrolling feel completely unrestricted & instantaneous!
        cx.spawn_in(window, async move |this, cx| {
            while wake_rx.recv().await.is_ok() {
                while wake_rx.try_recv().is_ok() {}
                let keep_going = this.update_in(cx, |app, window, cx| {
                    app.pump_pty_sessions(window, cx);
                });
                if keep_going.is_err() {
                    break;
                }
            }
        })
        .detach();

        let anim_wake_flag = Arc::new(AtomicBool::new(false));
        let anim_wake_for_loop = anim_wake_flag.clone();

        // Adaptive event-driven wake loop: ticks at ~120fps (8ms) while any UI
        // or cursor-trail animation is running, dropping back to a gentle
        // low-CPU 16ms idle poll when settled!
        cx.spawn_in(window, async move |this, cx| {
            let mut last_tick = Instant::now();
            let mut last_blink_tick = Instant::now();
            let mut fast_mode = false;
            loop {
                let wait_ms = if fast_mode || anim_wake_for_loop.swap(false, Ordering::AcqRel) {
                    8
                } else {
                    16
                };
                cx.background_executor()
                    .timer(Duration::from_millis(wait_ms))
                    .await;
                let now = Instant::now();
                let dt = (now - last_tick).as_secs_f32().clamp(0.001, 0.05);
                last_tick = now;
                let blink_due = last_blink_tick.elapsed() >= Duration::from_millis(240);
                if blink_due {
                    last_blink_tick = now;
                }

                let mut next_fast = false;
                let keep_going = this.update_in(cx, |app, window, cx| {
                    let mut needs_redraw = false;

                    // Keep Main window and Quick Dropdown window synced in unison
                    // whenever user themes, shapes, backdrops, or cursor settings change!
                    let latest_ver = app.coordinator.theme_version.load(Ordering::Acquire);
                    if latest_ver != app.applied_theme_version {
                        let (ver, shared_theme) = app.coordinator.current_theme();
                        app.applied_theme_version = ver;
                        app.base_colors = BaseColors::from_theme(&shared_theme);
                        app.apply_theme_local(shared_theme, true, window, cx);
                        needs_redraw = true;
                    }

                    // Foreground-targeted Win+T / Win+W (works in ANY focused Sodium
                    // window, including the Quick Dropdown, and never steals from other apps!)
                    if let Some(h) = app.hwnd {
                        if win32::winkey::take_win_t_for(h) {
                            app.new_tab();
                            needs_redraw = true;
                        }
                        if win32::winkey::take_win_w_for(h) {
                            app.close_active_tab(window, cx);
                            needs_redraw = true;
                        }
                    }

                    if app.is_dropdown {
                        if app
                            .coordinator
                            .dropdown_toggle_signal
                            .swap(false, Ordering::AcqRel)
                        {
                            app.toggle_self_dropdown(window, cx);
                            needs_redraw = true;
                        } else if app.coordinator.main_windows.load(Ordering::Acquire) == 0
                            && !app.theme.keep_in_background
                            && !app.coordinator.dropdown_visible.load(Ordering::Acquire)
                            && app.dropdown_anim.is_none()
                        {
                            window.remove_window();
                            cx.quit();
                            return;
                        }
                    }

                    // Advance smooth Ghostty-style dropdown slide animation in unison
                    if let Some(anim) = app.dropdown_anim {
                        next_fast = true;
                        if let Some(hwnd) = app.hwnd {
                            let t = (anim.started_at.elapsed().as_secs_f32() * 1000.0
                                / anim.duration_ms)
                                .clamp(0.0, 1.0);
                            let eased = if anim.showing {
                                1.0 - (1.0 - t).powi(3) // ease-out cubic
                            } else {
                                t.powi(2) // ease-in quad
                            };
                            let lerp = |a: i32, b: i32| {
                                (a as f32 + (b - a) as f32 * eased).round() as i32
                            };
                            let x = lerp(anim.from.0, anim.to.0);
                            let y = lerp(anim.from.1, anim.to.1);
                            let w = lerp(anim.from.2, anim.to.2);
                            let h = lerp(anim.from.3, anim.to.3);
                            win32::set_window_rect(hwnd, x, y, w, h);
                            if anim.from.2 != anim.to.2 || anim.from.3 != anim.to.3 {
                                app.last_shape = None;
                            }
                            if t >= 1.0 {
                                app.dropdown_anim = None;
                                if !anim.showing {
                                    let prev = app.previous_foreground.take();
                                    win32::hide_window_and_restore(hwnd, prev);
                                    if app.coordinator.dropdown_generation.load(Ordering::Acquire)
                                        == app.dropdown_gen
                                    {
                                        app.coordinator
                                            .dropdown_visible
                                            .store(false, Ordering::Release);
                                    }
                                }
                            }
                            needs_redraw = true;
                        } else {
                            app.dropdown_anim = None;
                        }
                    } else if app.is_dropdown && app.theme.dropdown_autohide {
                        if let (Some(hwnd), Some(shown_at)) = (app.hwnd, app.dropdown_shown_at) {
                            if win32::is_foreground_window(hwnd) {
                                app.dropdown_gained_focus = true;
                            } else if app.dropdown_gained_focus
                                && !app.palette.open
                                && !app.settings.open
                                && shown_at.elapsed() > Duration::from_millis(350)
                                && win32::is_window_visible(hwnd)
                            {
                                app.hide_self_dropdown();
                                needs_redraw = true;
                            }
                        }
                    }

                    if app.dirty_flag.swap(false, Ordering::AcqRel) {
                        if app.pump_pty_sessions(window, cx) {
                            needs_redraw = true;
                        }
                    }

                    let before = app.sessions.len();
                    app.sessions
                        .retain_mut(|s| !(s.pty_closed || s.shell_exited()));
                    if app.sessions.iter().any(|s| s.is_exiting()) {
                        next_fast = true;
                    }
                    if app.sessions.len() != before {
                        needs_redraw = true;
                        if app.sessions.is_empty() {
                            app.handle_window_closing(window, cx);
                            return;
                        }
                        if app.active >= app.sessions.len() {
                            app.active = app.sessions.len() - 1;
                        }
                    }

                    // Tick smooth animations: Command Palette, Settings, Elastic
                    // Cursor Trail, Scrollback Pill, and Toast!
                    if app.palette.tick_anim(dt) {
                        needs_redraw = true;
                        next_fast = true;
                    } else if app.palette.is_animating() {
                        next_fast = true;
                    }

                    if app.settings.tick_anim(dt) {
                        needs_redraw = true;
                        next_fast = true;
                    } else if app.settings.is_animating() {
                        next_fast = true;
                    }

                    if let Some(s) = app.sessions.get(app.active) {
                        let m = *app.metrics.borrow();
                        let dims = (
                            m.cols,
                            m.rows,
                            f32::from(m.cell_width).to_bits(),
                            f32::from(m.cell_height).to_bits(),
                        );
                        let tx = s.grid.cursor_col as f32 * f32::from(m.cell_width);
                        let ty = s.grid.cursor_row as f32 * f32::from(m.cell_height);
                        let trail_on = app.theme.cursor_trail_style != CursorTrailStyle::Off;
                        let cursor_live = s.grid.cursor_visible
                            && !s.is_sync_painting_paused()
                            && (s.scroll_offset == 0 || s.grid.is_alt_screen());
                        let mut trail = app.cursor_trail.borrow_mut();
                        if !trail_on {
                            trail.snap_to(s.id, dims, tx, ty);
                        } else if cursor_live {
                            trail.sync_target(s.id, dims, tx, ty, true);
                            if trail.tick(app.theme.cursor_trail_speed) {
                                needs_redraw = true;
                                next_fast = true;
                            } else if trail.is_animating() {
                                next_fast = true;
                            }
                        } else {
                            trail.mark_hidden();
                        }
                    }

                    let scroll_target = if app
                        .sessions
                        .get(app.active)
                        .is_some_and(|s| s.scroll_offset > 0 && !s.grid.is_alt_screen())
                    {
                        1.0
                    } else {
                        0.0
                    };
                    if (app.scroll_pill_anim - scroll_target).abs() > 0.005 {
                        let step = 1.0 - (-18.0 * dt).exp();
                        app.scroll_pill_anim =
                            (app.scroll_pill_anim + (scroll_target - app.scroll_pill_anim) * step)
                                .clamp(0.0, 1.0);
                        if (scroll_target - app.scroll_pill_anim).abs() <= 0.008 {
                            app.scroll_pill_anim = scroll_target;
                        }
                        needs_redraw = true;
                        next_fast = true;
                    }

                    if blink_due && !app.sessions.is_empty() {
                        let s = &app.sessions[app.active];
                        let now_vis = s.cursor_should_draw(
                            app.theme.cursor_blink,
                            app.theme.cursor_blink_ms,
                        );
                        if now_vis != app.cursor_blink_state {
                            app.cursor_blink_state = now_vis;
                            needs_redraw = true;
                        }
                        if app.palette.open || app.settings.active_input.is_some() {
                            let menu_vis = app.menu_caret_visible();
                            if menu_vis != app.menu_caret_blink_state {
                                app.menu_caret_blink_state = menu_vis;
                                needs_redraw = true;
                            }
                        }
                        if let Some(bell_at) = s.last_bell_at {
                            if bell_at.elapsed() < Duration::from_millis(220) {
                                needs_redraw = true;
                                next_fast = true;
                            }
                        }
                    }

                    // Check background GitHub updater result (also handle Disconnected!)
                    if let Some(rx) = &app.update_rx {
                        match rx.try_recv() {
                            Ok(outcome) => {
                                app.update_rx = None;
                                let msg = match outcome {
                                    updater::UpdateOutcome::UpToDate(tag) => {
                                        format!("Sodium {tag} is up to date")
                                    }
                                    updater::UpdateOutcome::Updated { tag } => {
                                        format!("Updated to {tag} — restart Sodium to apply")
                                    }
                                    updater::UpdateOutcome::DownloadedToTemp { tag, path } => {
                                        format!("Downloaded {tag} to {}", path.display())
                                    }
                                    updater::UpdateOutcome::NoMatchingAsset { tag } => {
                                        format!("Latest release {tag} has no binary asset for this OS")
                                    }
                                    updater::UpdateOutcome::NoReleasesYet(ver) => {
                                        format!("No GitHub releases published yet (running v{ver})")
                                    }
                                    updater::UpdateOutcome::Failed(err) => {
                                        format!("Update failed: {err}")
                                    }
                                };
                                app.show_toast(msg);
                                needs_redraw = true;
                                next_fast = true;
                            }
                            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                app.update_rx = None;
                                app.show_toast("Update check aborted");
                                needs_redraw = true;
                            }
                            Err(std::sync::mpsc::TryRecvError::Empty) => {}
                        }
                    }
                    if let Some((_, at)) = &app.toast {
                        let elapsed = at.elapsed().as_secs_f32();
                        let target = if elapsed < 5.6 { 1.0 } else { 0.0 };
                        if (app.toast_anim - target).abs() > 0.005 {
                            let step = 1.0 - (-16.0 * dt).exp();
                            app.toast_anim = (app.toast_anim + (target - app.toast_anim) * step)
                                .clamp(0.0, 1.0);
                            needs_redraw = true;
                            next_fast = true;
                        }
                        if elapsed > 6.0 && app.toast_anim <= 0.02 {
                            app.toast = None;
                            app.toast_anim = 0.0;
                            needs_redraw = true;
                        }
                    }

                    // Frameless 0.4s hover-dwell & pure 120fps global-cursor resize
                    // (ZERO WS_THICKFRAME toggle -> ZERO big top bar, ZERO release jump!)
                    if !app.is_dropdown
                        && app.is_frameless_mode()
                        && !window.is_fullscreen()
                        && !window.is_maximized()
                        && app.dropdown_anim.is_none()
                    {
                        if let (Some(hwnd), Some((cx_px, cy_px))) =
                            (app.hwnd, win32::get_cursor_pos())
                        {
                            let mouse_down = win32::is_left_mouse_down();

                            if let Some(drag) = app.drag_resize {
                                if mouse_down {
                                    next_fast = true;
                                    let dx = cx_px - drag.start_cursor.0;
                                    let dy = cy_px - drag.start_cursor.1;
                                    let (sl, st, sr, sb) = drag.start_rect;
                                    const MIN_W: i32 = 360;
                                    const MIN_H: i32 = 220;
                                    let mut nl = sl;
                                    let mut nt = st;
                                    let mut nr = sr;
                                    let mut nb = sb;
                                    match drag.edge {
                                        win32::ResizeEdge::Left => nl = (sl + dx).min(sr - MIN_W),
                                        win32::ResizeEdge::Right => nr = (sr + dx).max(sl + MIN_W),
                                        win32::ResizeEdge::Bottom => nb = (sb + dy).max(st + MIN_H),
                                        win32::ResizeEdge::TopLeft => {
                                            nl = (sl + dx).min(sr - MIN_W);
                                            nt = (st + dy).min(sb - MIN_H);
                                        }
                                        win32::ResizeEdge::TopRight => {
                                            nr = (sr + dx).max(sl + MIN_W);
                                            nt = (st + dy).min(sb - MIN_H);
                                        }
                                        win32::ResizeEdge::BottomLeft => {
                                            nl = (sl + dx).min(sr - MIN_W);
                                            nb = (sb + dy).max(st + MIN_H);
                                        }
                                        win32::ResizeEdge::BottomRight => {
                                            nr = (sr + dx).max(sl + MIN_W);
                                            nb = (sb + dy).max(st + MIN_H);
                                        }
                                    }
                                    let nw = nr - nl;
                                    let nh = nb - nt;
                                    win32::set_window_rect(hwnd, nl, nt, nw, nh);
                                    app.last_shape = None;
                                    needs_redraw = true;
                                } else {
                                    app.drag_resize = None;
                                    app.last_shape = None;
                                    needs_redraw = true;
                                }
                            } else if let Some((l, t, r, b)) = win32::get_window_rect(hwnd) {
                                let scale = window.scale_factor();
                                let over_us = win32::is_window_visible(hwnd)
                                    && win32::is_cursor_over_hwnd(hwnd);
                                let inside = over_us
                                    && cx_px >= l
                                    && cx_px <= r
                                    && cy_px >= t
                                    && cy_px <= b;

                                let top_trigger = (14.0 * scale).round() as i32;
                                let top_keep = (48.0 * scale).round() as i32;
                                let edge_pad = (12.0 * scale).round() as i32;
                                let corner_pad = (22.0 * scale).round() as i32;

                                let prev_cap = app.hover_caption_active;

                                if !mouse_down {
                                    let in_top_corner = inside
                                        && cy_px <= t + corner_pad
                                        && (cx_px <= l + corner_pad || cx_px >= r - corner_pad);
                                    let in_top = inside
                                        && !in_top_corner
                                        && cy_px
                                            <= t + if prev_cap { top_keep } else { top_trigger };
                                    if in_top {
                                        if !prev_cap {
                                            let since = *app
                                                .top_hover_since
                                                .get_or_insert_with(Instant::now);
                                            let prog = (since.elapsed().as_secs_f32()
                                                / FRAMELESS_HOVER_DWELL.as_secs_f32())
                                            .clamp(0.0, 1.0);
                                            if (prog - app.top_hover_progress).abs() > 0.005 {
                                                app.top_hover_progress = prog;
                                                needs_redraw = true;
                                            }
                                            next_fast = true;
                                            if since.elapsed() >= FRAMELESS_HOVER_DWELL {
                                                app.hover_caption_active = true;
                                                app.top_hover_progress = 0.0;
                                            }
                                        }
                                    } else {
                                        app.top_hover_since = None;
                                        app.hover_caption_active = false;
                                        if app.top_hover_progress > 0.005 {
                                            let step = 1.0 - (-20.0 * dt).exp();
                                            app.top_hover_progress *= 1.0 - step;
                                            if app.top_hover_progress < 0.01 {
                                                app.top_hover_progress = 0.0;
                                            }
                                            needs_redraw = true;
                                            next_fast = true;
                                        }
                                    }

                                    let detected_edge = if inside && !app.hover_caption_active {
                                        let near_l = cx_px <= l + edge_pad;
                                        let near_r = cx_px >= r - edge_pad;
                                        let near_b = cy_px >= b - edge_pad;
                                        let near_tl =
                                            cx_px <= l + corner_pad && cy_px <= t + corner_pad;
                                        let near_tr =
                                            cx_px >= r - corner_pad && cy_px <= t + corner_pad;
                                        let near_bl =
                                            cx_px <= l + corner_pad && cy_px >= b - corner_pad;
                                        let near_br =
                                            cx_px >= r - corner_pad && cy_px >= b - corner_pad;
                                        if near_tl {
                                            Some(win32::ResizeEdge::TopLeft)
                                        } else if near_tr {
                                            Some(win32::ResizeEdge::TopRight)
                                        } else if near_bl {
                                            Some(win32::ResizeEdge::BottomLeft)
                                        } else if near_br {
                                            Some(win32::ResizeEdge::BottomRight)
                                        } else if near_l {
                                            Some(win32::ResizeEdge::Left)
                                        } else if near_r {
                                            Some(win32::ResizeEdge::Right)
                                        } else if near_b {
                                            Some(win32::ResizeEdge::Bottom)
                                        } else {
                                            None
                                        }
                                    } else {
                                        None
                                    };

                                    if let Some(edge) = detected_edge {
                                        if app.hovered_edge != Some(edge) {
                                            app.hovered_edge = Some(edge);
                                            if app.active_resize_edge.is_none() {
                                                app.edge_hover_since = Some(Instant::now());
                                            }
                                        }
                                        let since = *app
                                            .edge_hover_since
                                            .get_or_insert_with(Instant::now);
                                        if since.elapsed() >= FRAMELESS_HOVER_DWELL {
                                            app.active_resize_edge = Some(edge);
                                        } else {
                                            next_fast = true;
                                        }
                                    } else {
                                        app.hovered_edge = None;
                                        app.edge_hover_since = None;
                                        app.active_resize_edge = None;
                                    }
                                }

                                let edge_target = if app.active_resize_edge.is_some()
                                    && !app.hover_caption_active
                                    && app.drag_resize.is_none()
                                {
                                    1.0
                                } else {
                                    0.0
                                };
                                if (app.edge_hover_anim - edge_target).abs() > 0.005 {
                                    let speed = if edge_target > 0.5 { 16.0 } else { 22.0 };
                                    let step = 1.0 - (-speed * dt).exp();
                                    app.edge_hover_anim = (app.edge_hover_anim
                                        + (edge_target - app.edge_hover_anim) * step)
                                        .clamp(0.0, 1.0);
                                    if (edge_target - app.edge_hover_anim).abs() <= 0.008 {
                                        app.edge_hover_anim = edge_target;
                                    }
                                    needs_redraw = true;
                                    next_fast = true;
                                }

                                if app.hover_caption_active != prev_cap {
                                    win32::set_frame_flags(
                                        hwnd,
                                        app.hover_caption_active,
                                        app.hover_caption_active,
                                    );
                                    win32::apply_backdrop(
                                        hwnd,
                                        app.theme.backdrop,
                                        app.hover_caption_active,
                                        app.theme.background,
                                        app.theme.opacity,
                                    );
                                    win32::sync_dwm_colors(
                                        hwnd,
                                        &app.theme,
                                        app.hover_caption_active,
                                    );
                                    app.last_shape = None;
                                    needs_redraw = true;
                                }
                            }
                        }
                    } else if app.hover_caption_active
                        || app.active_resize_edge.is_some()
                        || app.top_hover_progress > 0.0
                        || app.edge_hover_anim > 0.0
                        || app.drag_resize.is_some()
                    {
                        let had_caption = app.hover_caption_active;
                        app.top_hover_since = None;
                        app.top_hover_progress = 0.0;
                        app.hover_caption_active = false;
                        app.edge_hover_since = None;
                        app.hovered_edge = None;
                        app.active_resize_edge = None;
                        app.edge_hover_anim = 0.0;
                        app.drag_resize = None;
                        // Explicitly strip WS_CAPTION/WS_THICKFRAME if maximized or
                        // fullscreened while hover caption was active!
                        if had_caption && app.is_frameless_mode() {
                            if let Some(hwnd) = app.hwnd {
                                win32::set_frame_flags(hwnd, false, false);
                                win32::apply_backdrop(
                                    hwnd,
                                    app.theme.backdrop,
                                    false,
                                    app.theme.background,
                                    app.theme.opacity,
                                );
                                win32::sync_dwm_colors(hwnd, &app.theme, false);
                                app.last_shape = None;
                            }
                        }
                        needs_redraw = true;
                    }

                    if needs_redraw {
                        cx.notify();
                    }
                });
                fast_mode = next_fast;

                if keep_going.is_err() {
                    break;
                }
            }
        })
        .detach();

        let base_colors = BaseColors::from_theme(&theme);
        let mut app = Self {
            sessions: vec![first],
            active: 0,
            theme,
            base_colors,
            palette: PaletteState::default(),
            settings: SettingsState::default(),
            dirty_flag,
            wake_tx,
            focus_handle,
            next_tab_number: 2,
            hwnd,
            last_shape: None,
            metrics,
            cursor_blink_state: true,
            last_menu_input: Instant::now(),
            menu_caret_blink_state: true,
            top_hover_since: None,
            top_hover_progress: 0.0,
            hover_caption_active: false,
            edge_hover_since: None,
            hovered_edge: None,
            active_resize_edge: None,
            edge_hover_anim: 0.0,
            drag_resize: None,
            cursor_trail: Rc::new(RefCell::new(CursorTrailState::default())),
            last_paint_snapshot: Rc::new(RefCell::new(None)),
            anim_wake_flag,
            last_mouse_report: None,
            scroll_pill_anim: 0.0,
            toast_anim: 0.0,
            coordinator,
            applied_theme_version,
            is_dropdown,
            dropdown_gen,
            dropdown_gained_focus: false,
            dropdown_anim: None,
            dropdown_shown_at: None,
            previous_foreground: None,
            toast: None,
            update_rx: None,
        };
        if is_dropdown {
            app.show_self_dropdown(window, cx);
        } else {
            // Let GPUI apply `initial_placement` (exact centered 1080x680 +
            // `SetWindowPlacement` + `WM_SHOWWINDOW`) so `DrawCoordinator` wakes
            // up immediately and never opens at blank `CW_USEDEFAULT`!
            window.activate_window();
            window.focus(&app.focus_handle, cx);
            if let Some(h) = app.hwnd {
                let aot = app.theme.always_on_top;
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(16))
                        .await;
                    let _ = this.update_in(cx, |app, window, cx| {
                        win32::set_always_on_top(h, aot);
                        app.last_shape = None;
                        app.sync_window_shape(window);
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        app
    }

    pub fn show_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
        self.toast_anim = 0.0;
        self.anim_wake_flag.store(true, Ordering::Release);
    }

    fn handle_window_closing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_dropdown {
            if let Some(h) = self.hwnd {
                let prev = self.previous_foreground.take();
                win32::hide_window_and_restore(h, prev);
            }
            if self.coordinator.dropdown_generation.load(Ordering::Acquire) == self.dropdown_gen {
                self.coordinator
                    .dropdown_exists
                    .store(false, Ordering::Release);
                self.coordinator
                    .dropdown_visible
                    .store(false, Ordering::Release);
            }
            window.remove_window();
            if !self.theme.keep_in_background
                && self.coordinator.main_windows.load(Ordering::Acquire) == 0
            {
                cx.quit();
            }
        } else {
            window.remove_window();
            if !self.theme.keep_in_background
                && self.coordinator.main_windows.load(Ordering::Acquire) <= 1
                && !self.coordinator.dropdown_visible.load(Ordering::Acquire)
            {
                cx.quit();
            }
        }
    }

    fn dropdown_rects_for_area(
        &self,
        work_area: (i32, i32, i32, i32),
    ) -> ((i32, i32, i32, i32), (i32, i32, i32, i32)) {
        let (wl, wt, wr, wb) = work_area;
        let mw = (wr - wl).max(600);
        let mh = (wb - wt).max(400);
        let frac = (self.theme.dropdown_size_percent.clamp(20, 90) as f32) / 100.0;

        let (shown, hidden) = match self.theme.dropdown_position {
            DropdownPosition::Top => {
                let h = ((mh as f32) * frac).round() as i32;
                ((wl, wt, mw, h), (wl, wt - h, mw, h))
            }
            DropdownPosition::Bottom => {
                let h = ((mh as f32) * frac).round() as i32;
                ((wl, wb - h, mw, h), (wl, wb, mw, h))
            }
            DropdownPosition::Left => {
                let w = ((mw as f32) * frac).round() as i32;
                ((wl, wt, w, mh), (wl - w, wt, w, mh))
            }
            DropdownPosition::Right => {
                let w = ((mw as f32) * frac).round() as i32;
                ((wr - w, wt, w, mh), (wr, wt, w, mh))
            }
            DropdownPosition::Center => {
                let w = ((mw as f32) * 0.72).round() as i32;
                let h = ((mh as f32) * frac.max(0.5)).round() as i32;
                let x = wl + (mw - w) / 2;
                let y = wt + (mh - h) / 2;
                ((x, y, w, h), (x, wt - h, w, h))
            }
        };
        (hidden, shown)
    }

    fn show_self_dropdown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hwnd) = self.hwnd else {
            // Linux / macOS dropdown reveal via GPUI window activation
            self.coordinator
                .dropdown_visible
                .store(true, Ordering::Release);
            window.activate_window();
            window.focus(&self.focus_handle, cx);
            return;
        };
        let Some(area) = win32::monitor_work_area_at_cursor() else {
            return;
        };
        let (hidden, shown) = self.dropdown_rects_for_area(area);
        self.coordinator
            .dropdown_visible
            .store(true, Ordering::Release);
        self.dropdown_gained_focus = false;
        self.dropdown_shown_at = Some(Instant::now());
        self.previous_foreground = win32::get_foreground_window().filter(|&fg| fg != hwnd);
        win32::set_window_rect(hwnd, hidden.0, hidden.1, hidden.2, hidden.3);
        let scale = window.scale_factor();
        let radius_px = if self.theme.window_shape == WindowShape::Native {
            14.0 * scale
        } else {
            self.theme.corner_radius * scale
        };
        let shape = if self.theme.window_shape == WindowShape::Native {
            WindowShape::Rounded
        } else {
            self.theme.window_shape
        };
        win32::apply_window_shape(
            hwnd,
            shape,
            self.theme.backdrop,
            radius_px,
            shown.2,
            shown.3,
            false,
        );
        win32::show_and_focus(hwnd, true);
        window.focus(&self.focus_handle, cx);
        self.dropdown_anim = Some(DropdownAnim {
            showing: true,
            started_at: Instant::now(),
            duration_ms: 150.0,
            from: hidden,
            to: shown,
        });
        self.anim_wake_flag.store(true, Ordering::Release);
    }

    fn hide_self_dropdown(&mut self) {
        let Some(hwnd) = self.hwnd else { return };
        // Retract on the dropdown's OWN monitor (never fly sideways to another monitor!).
        let Some(area) = win32::monitor_work_area_for_hwnd(hwnd)
            .or_else(win32::monitor_work_area_at_cursor)
        else {
            let prev = self.previous_foreground.take();
            win32::hide_window_and_restore(hwnd, prev);
            if self.coordinator.dropdown_generation.load(Ordering::Acquire) == self.dropdown_gen {
                self.coordinator
                    .dropdown_visible
                    .store(false, Ordering::Release);
            }
            return;
        };
        let (hidden, shown) = self.dropdown_rects_for_area(area);
        let from = win32::get_window_rect(hwnd)
            .map(|(l, t, r, b)| (l, t, r - l, b - t))
            .unwrap_or(shown);
        self.dropdown_anim = Some(DropdownAnim {
            showing: false,
            started_at: Instant::now(),
            duration_ms: 115.0,
            from,
            to: hidden,
        });
        self.anim_wake_flag.store(true, Ordering::Release);
    }

    fn toggle_self_dropdown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hwnd) = self.hwnd else {
            let visible = self.coordinator.dropdown_visible.load(Ordering::Acquire);
            if visible {
                self.coordinator
                    .dropdown_visible
                    .store(false, Ordering::Release);
                window.minimize_window();
            } else {
                self.show_self_dropdown(window, cx);
            }
            return;
        };
        let effectively_visible = self
            .dropdown_anim
            .map(|a| a.showing)
            .unwrap_or_else(|| {
                win32::is_window_visible(hwnd)
                    && self.coordinator.dropdown_visible.load(Ordering::Acquire)
            });
        if effectively_visible {
            self.hide_self_dropdown();
        } else {
            self.show_self_dropdown(window, cx);
        }
    }

    pub fn toggle_dropdown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_dropdown {
            self.toggle_self_dropdown(window, cx);
        } else {
            spawn_dropdown_window(self.coordinator.clone(), cx);
        }
    }

    fn is_frameless_mode(&self) -> bool {
        self.is_dropdown
            || self.theme.chrome_mode != ChromeMode::Native
            || self.theme.window_shape != WindowShape::Native
    }

    fn apply_theme_local(
        &mut self,
        next: Theme,
        clear_osc_palette: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old_backdrop = self.theme.backdrop;
        let old_opacity = self.theme.opacity;
        let old_bg = self.theme.background;
        let old_hotkey = self.theme.dropdown_hotkey.clone();
        let old_aot = self.theme.always_on_top;
        let was_native = !self.is_dropdown
            && self.theme.chrome_mode == ChromeMode::Native
            && self.theme.window_shape == WindowShape::Native;
        let now_native = !self.is_dropdown
            && next.chrome_mode == ChromeMode::Native
            && next.window_shape == WindowShape::Native;
        let effective_native = now_native || self.hover_caption_active;

        if next.dropdown_hotkey != old_hotkey {
            win32::winkey::set_dropdown_hotkey(&next.dropdown_hotkey);
        }

        if next.backdrop != old_backdrop {
            window.set_background_appearance(next.backdrop.to_gpui());
        }
        if let Some(h) = self.hwnd {
            if !self.is_dropdown && next.always_on_top != old_aot {
                win32::set_always_on_top(h, next.always_on_top);
            }
            if !self.is_dropdown && now_native != was_native {
                self.hover_caption_active = false;
                win32::set_native_frame(h, now_native);
            }
            if next.backdrop != old_backdrop
                || now_native != was_native
                || (matches!(
                    next.backdrop,
                    config::WindowBackdrop::Blurred
                        | config::WindowBackdrop::Mica
                        | config::WindowBackdrop::MicaAlt
                ) && ((next.opacity - old_opacity).abs() > 0.005 || next.background != old_bg))
            {
                win32::apply_backdrop(
                    h,
                    next.backdrop,
                    effective_native,
                    next.background,
                    next.opacity,
                );
            }
            win32::sync_dwm_colors(h, &next, effective_native);

            if self.is_dropdown
                && (next.dropdown_position != self.theme.dropdown_position
                    || next.dropdown_size_percent != self.theme.dropdown_size_percent)
                && self.coordinator.dropdown_visible.load(Ordering::Acquire)
            {
                self.theme = next.clone();
                if let (Some((l, t, r, b)), Some(area)) = (
                    win32::get_window_rect(h),
                    win32::monitor_work_area_for_hwnd(h)
                        .or_else(win32::monitor_work_area_at_cursor),
                ) {
                    let (_, shown) = self.dropdown_rects_for_area(area);
                    self.dropdown_anim = Some(DropdownAnim {
                        showing: true,
                        started_at: Instant::now(),
                        duration_ms: 140.0,
                        from: (l, t, r - l, b - t),
                        to: shown,
                    });
                }
            }
        }
        for s in &mut self.sessions {
            if clear_osc_palette {
                s.grid.clear_palette_overrides();
            }
            s.grid.update_theme(next.clone());
        }
        self.theme = next;
        self.last_shape = None;
        cx.notify();
    }

    fn apply_osc_color_changes(
        &mut self,
        changes: Vec<DynamicColorChange>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut next = self.theme.clone();
        let base = self.base_colors;
        for ch in changes {
            match ch {
                DynamicColorChange::Foreground(opt) => {
                    next.foreground = opt.unwrap_or(base.foreground);
                }
                DynamicColorChange::Background(opt) => {
                    next.background = opt.unwrap_or(base.background);
                }
                DynamicColorChange::Cursor(opt) => {
                    next.cursor = opt.unwrap_or(base.cursor);
                }
                DynamicColorChange::SelectionBg(opt) => {
                    next.selection_bg = opt.unwrap_or(base.selection_bg);
                }
                DynamicColorChange::Accent(opt) => {
                    next.accent = opt.unwrap_or(base.accent);
                }
                DynamicColorChange::Palette(idx, opt) => {
                    if idx < 16 {
                        next.palette[idx] = opt.unwrap_or(base.palette[idx]);
                    }
                }
                DynamicColorChange::ResetAllPalette => {
                    next.palette = base.palette;
                }
            }
        }
        // Apply live across this window & its native Windows 11 titlebar/border
        // without clobbering `base_colors` or `~/.sodium-config`!
        self.apply_theme_local(next, false, window, cx);
    }

    pub fn apply_theme(
        &mut self,
        next: Theme,
        save: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.base_colors = BaseColors::from_theme(&next);
        self.applied_theme_version = self.coordinator.publish_theme(&next);
        self.apply_theme_local(next, true, window, cx);
        if save {
            let _ = self.theme.save();
        }
    }

    fn pump_pty_sessions(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        let mut osc_color_changes = Vec::new();
        for (idx, s) in self.sessions.iter_mut().enumerate() {
            if s.pump_output() {
                changed = true;
            }
            if let Some(text) = s.pending_clipboard.take() {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            if !s.grid.pending_color_changes.is_empty() {
                if idx == self.active {
                    osc_color_changes.append(&mut s.grid.pending_color_changes);
                } else {
                    s.grid.pending_color_changes.clear();
                }
            }
        }
        if !osc_color_changes.is_empty() {
            self.apply_osc_color_changes(osc_color_changes, window, cx);
            changed = true;
        }
        if changed {
            let paused = self
                .sessions
                .get(self.active)
                .is_some_and(|s| s.is_sync_painting_paused());
            if !paused {
                if let Some(s) = self.sessions.get(self.active) {
                    let m = *self.metrics.borrow();
                    let dims = (
                        m.cols,
                        m.rows,
                        f32::from(m.cell_width).to_bits(),
                        f32::from(m.cell_height).to_bits(),
                    );
                    let tx = s.grid.cursor_col as f32 * f32::from(m.cell_width);
                    let ty = s.grid.cursor_row as f32 * f32::from(m.cell_height);
                    let trail_on = self.theme.cursor_trail_style != CursorTrailStyle::Off;
                    let cursor_live =
                        s.grid.cursor_visible && (s.scroll_offset == 0 || s.grid.is_alt_screen());
                    let mut trail = self.cursor_trail.borrow_mut();
                    if !trail_on {
                        trail.snap_to(s.id, dims, tx, ty);
                    } else if cursor_live {
                        trail.sync_target(s.id, dims, tx, ty, true);
                        if trail.is_animating() {
                            self.anim_wake_flag.store(true, Ordering::Release);
                        }
                    } else {
                        trail.mark_hidden();
                    }
                }
                cx.notify();
            }
        }
        changed
    }

    pub fn new_tab(&mut self) {
        let label = format!("Tab {}", self.next_tab_number);
        self.next_tab_number += 1;
        let mut s = TerminalSession::spawn(
            &self.theme,
            label,
            self.dirty_flag.clone(),
            self.wake_tx.clone(),
        );
        let m = *self.metrics.borrow();
        if m.cols >= 10 && m.rows >= 4 {
            let pw = (m.cols as f32 * f32::from(m.cell_width)).round().min(u16::MAX as f32) as u16;
            let ph = (m.rows as f32 * f32::from(m.cell_height)).round().min(u16::MAX as f32) as u16;
            s.resize_grid(m.cols, m.rows, pw, ph);
        }
        self.sessions.push(s);
        self.active = self.sessions.len() - 1;
    }

    pub fn new_tab_with_profile(&mut self, profile: &config::TerminalProfile) {
        self.next_tab_number += 1;
        let mut s = TerminalSession::spawn_custom(
            &self.theme,
            &profile.command,
            &profile.args,
            profile.cwd.as_deref(),
            profile.label.clone(),
            self.dirty_flag.clone(),
            self.wake_tx.clone(),
        );
        let m = *self.metrics.borrow();
        if m.cols >= 10 && m.rows >= 4 {
            let pw = (m.cols as f32 * f32::from(m.cell_width)).round().min(u16::MAX as f32) as u16;
            let ph = (m.rows as f32 * f32::from(m.cell_height)).round().min(u16::MAX as f32) as u16;
            s.resize_grid(m.cols, m.rows, pw, ph);
        }
        self.sessions.push(s);
        self.active = self.sessions.len() - 1;
    }

    pub fn close_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sessions.is_empty() {
            return;
        }
        self.sessions.remove(self.active);
        if self.sessions.is_empty() {
            self.handle_window_closing(window, cx);
            return;
        }
        if self.active >= self.sessions.len() {
            self.active = self.sessions.len() - 1;
        }
    }

    pub fn close_tab_at(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx >= self.sessions.len() {
            return;
        }
        self.sessions.remove(idx);
        if self.sessions.is_empty() {
            self.handle_window_closing(window, cx);
            return;
        }
        if self.active >= self.sessions.len() {
            self.active = self.sessions.len() - 1;
        }
    }

    pub fn next_tab(&mut self) {
        if !self.sessions.is_empty() {
            self.active = (self.active + 1) % self.sessions.len();
        }
    }

    pub fn prev_tab(&mut self) {
        if !self.sessions.is_empty() {
            self.active = (self.active + self.sessions.len() - 1) % self.sessions.len();
        }
    }

    pub fn execute_palette_action(
        &mut self,
        action: PaletteAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            PaletteAction::OpenSettings => {
                self.palette.close();
                self.settings.open_studio();
            }
            PaletteAction::NewTab => {
                self.palette.close();
                self.new_tab();
            }
            PaletteAction::NewTabWithProfile(profile) => {
                self.palette.close();
                self.new_tab_with_profile(&profile);
            }
            PaletteAction::NewWindow => {
                self.palette.close();
                spawn_main_window(self.coordinator.clone(), None, cx);
            }
            PaletteAction::CloseTab => {
                self.palette.close();
                self.close_active_tab(window, cx);
            }
            PaletteAction::ClearScrollback => {
                self.palette.close();
                if let Some(s) = self.sessions.get_mut(self.active) {
                    s.clear_scrollback();
                }
            }
            PaletteAction::ToggleDropdown => {
                self.palette.close();
                self.toggle_dropdown(window, cx);
            }
            PaletteAction::CycleCursorTrail => {
                self.palette.close();
                let mut next = self.theme.clone();
                next.cursor_trail_style = match next.cursor_trail_style {
                    CursorTrailStyle::Off => CursorTrailStyle::Sharp,
                    CursorTrailStyle::Sharp => CursorTrailStyle::Tapered,
                    CursorTrailStyle::Tapered => CursorTrailStyle::Soft,
                    CursorTrailStyle::Soft => CursorTrailStyle::Off,
                };
                self.apply_theme(next, true, window, cx);
            }
            PaletteAction::ToggleAlwaysOnTop => {
                self.palette.close();
                let mut next = self.theme.clone();
                next.always_on_top = !next.always_on_top;
                self.apply_theme(next, true, window, cx);
            }
            PaletteAction::ToggleFullscreen => {
                self.palette.close();
                window.toggle_fullscreen();
            }
            PaletteAction::ToggleLinuxSyntax => {
                self.palette.close();
                let mut next = self.theme.clone();
                next.linux_syntax_mode = !next.linux_syntax_mode;
                self.apply_theme(next, true, window, cx);
            }
            PaletteAction::ReloadConfig => {
                self.palette.close();
                let loaded = Theme::load_or_create_default();
                self.apply_theme(loaded, false, window, cx);
            }
            PaletteAction::OpenPage(page) => {
                self.palette.enter_page(page);
            }
            PaletteAction::ApplyTheme(id) => {
                self.palette.close();
                let mut next = self.theme.clone();
                if next.apply_color_preset(&id) {
                    self.apply_theme(next, true, window, cx);
                }
            }
            PaletteAction::ApplyShape(shape) => {
                self.palette.close();
                let mut next = self.theme.clone();
                next.window_shape = shape;
                next.corner_radius = shape.default_radius();
                if shape == WindowShape::Native {
                    next.chrome_mode = ChromeMode::Native;
                } else if next.chrome_mode == ChromeMode::Native {
                    next.chrome_mode = ChromeMode::Frameless;
                }
                self.apply_theme(next, true, window, cx);
            }
            PaletteAction::ApplyBackdrop(bd) => {
                self.palette.close();
                let mut next = self.theme.clone();
                next.backdrop = bd;
                if bd != config::WindowBackdrop::Opaque && next.opacity > 0.94 {
                    next.opacity = 0.84;
                } else if bd == config::WindowBackdrop::Opaque {
                    next.opacity = 1.0;
                }
                self.apply_theme(next, true, window, cx);
            }
            PaletteAction::CheckForUpdates => {
                self.palette.close();
                if self.update_rx.is_none() {
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.update_rx = Some(rx);
                    self.toast = Some(("Checking GitHub releases...".into(), Instant::now()));
                    std::thread::spawn(move || {
                        let outcome = updater::check_and_update();
                        let _ = tx.send(outcome);
                    });
                }
            }
            PaletteAction::QuitApp => {
                self.palette.close();
                cx.quit();
            }
            PaletteAction::Close => self.palette.close(),
        }
        cx.notify();
    }

    fn sync_window_shape(&mut self, window: &Window) {
        let Some(hwnd) = self.hwnd else { return };
        if self.hover_caption_active {
            return;
        }
        let scale = window.scale_factor();
        // Use exact outer `GetWindowRect` pixel dimensions instead of GPUI's
        // rounded `viewport_size() * scale` to prevent 1px DPI clips or stale
        // post-caption height clips!
        let (width_px, height_px) = if let Some((l, t, r, b)) = win32::get_window_rect(hwnd) {
            (r - l, b - t)
        } else {
            let vp = window.viewport_size();
            (
                (f32::from(vp.width) * scale).round() as i32,
                (f32::from(vp.height) * scale).round() as i32,
            )
        };
        let fullscreen = window.is_fullscreen() || window.is_maximized();
        let effective_shape = if self.is_dropdown && self.theme.window_shape == WindowShape::Native
        {
            WindowShape::Rounded
        } else {
            self.theme.window_shape
        };
        let radius_px = if self.is_dropdown && self.theme.window_shape == WindowShape::Native {
            14.0 * scale
        } else {
            self.theme.corner_radius * scale
        };

        let next = LastAppliedShape {
            shape: effective_shape,
            backdrop: self.theme.backdrop,
            radius_tenths: (radius_px * 10.0).round() as i32,
            width_px,
            height_px,
            fullscreen,
        };
        if self.last_shape != Some(next) {
            win32::apply_window_shape(
                hwnd,
                effective_shape,
                self.theme.backdrop,
                radius_px,
                width_px,
                height_px,
                fullscreen,
            );
            self.last_shape = Some(next);
        }
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(s) = self.sessions.get(self.active) else {
            return false;
        };
        let Some(sel) = s.selection else {
            return false;
        };
        let text = s.grid.extract_selection(sel);
        if text.is_empty() {
            return false;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = self.sessions.get_mut(self.active) {
            let total_rows = s.grid.scrollback.len() + s.grid.rows;
            if total_rows > 0 && s.grid.cols > 0 {
                s.selection = Some(Selection {
                    anchor: (0, 0),
                    focus: (total_rows - 1, s.grid.cols - 1),
                });
                s.selecting = false;
                if self.theme.copy_on_select {
                    self.copy_selection(cx);
                }
                cx.notify();
            }
        }
    }

    fn paste_from_clipboard(&mut self, cx: &mut Context<Self>) {
        if let Some(item) = cx.read_from_clipboard() {
            if let Some(text) = item.text() {
                if let Some(s) = self.sessions.get_mut(self.active) {
                    s.paste_text(&text);
                }
            }
        }
    }

    fn point_to_cell(&self, pos: Point<Pixels>) -> Option<(usize, usize)> {
        let m = *self.metrics.borrow();
        let cw = f32::from(m.cell_width);
        let ch = f32::from(m.cell_height);
        if cw <= 0.0 || ch <= 0.0 || m.cols == 0 || m.rows == 0 {
            return None;
        }
        let rel_x = f32::from(pos.x - m.origin.x);
        let rel_y = f32::from(pos.y - m.origin.y);
        if rel_x < 0.0 || rel_y < 0.0 {
            return None;
        }
        let col = ((rel_x / cw).floor() as usize).min(m.cols.saturating_sub(1));
        let row = ((rel_y / ch).floor() as usize).min(m.rows.saturating_sub(1));
        Some((row, col))
    }

    pub fn menu_caret_visible(&self) -> bool {
        let elapsed = self.last_menu_input.elapsed().as_millis() as u64;
        if elapsed < 450 {
            return true;
        }
        ((elapsed - 450) / 530) % 2 == 0
    }

    /// Handles standard text-editing keyboard shortcuts (`Ctrl+V` paste,
    /// `Ctrl+C` copy, `Ctrl+X` cut, `Ctrl+A` select-all, `Ctrl+Backspace`/`W`
    /// word-delete, `Left`/`Right`/`Home`/`End`/`Delete`, printable input) for
    /// both Settings inputs and the Command Palette. Returns `true` if text changed.
    fn handle_text_input_key(
        input: &mut TextInput,
        ks: &gpui::Keystroke,
        cx: &mut Context<Self>,
    ) -> (bool, bool) {
        let key = ks.key.as_str();
        let m = ks.modifiers;
        let ctrl = m.control || m.platform;

        if ctrl && !m.alt {
            match key {
                "a" => {
                    input.select_all = !input.is_empty();
                    input.cursor = input.len_chars();
                    return (true, false);
                }
                "c" => {
                    if !input.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(input.text.clone()));
                    }
                    return (true, false);
                }
                "x" => {
                    if !input.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(input.text.clone()));
                        input.clear();
                        return (true, true);
                    }
                    return (true, false);
                }
                "v" => {
                    if let Some(item) = cx.read_from_clipboard() {
                        if let Some(text) = item.text() {
                            input.insert_str(&text);
                            return (true, true);
                        }
                    }
                    return (true, false);
                }
                "backspace" | "w" => {
                    let changed = input.delete_word_backward();
                    return (true, changed);
                }
                "delete" => {
                    let changed = input.delete_word_forward();
                    return (true, changed);
                }
                "left" => {
                    input.move_left(true);
                    return (true, false);
                }
                "right" => {
                    input.move_right(true);
                    return (true, false);
                }
                _ => return (false, false),
            }
        }

        match key {
            "backspace" => (true, input.backspace()),
            "delete" => (true, input.delete_forward()),
            "left" => {
                input.move_left(false);
                (true, false)
            }
            "right" => {
                input.move_right(false);
                (true, false)
            }
            "home" => {
                input.move_home();
                (true, false)
            }
            "end" => {
                input.move_end();
                (true, false)
            }
            _ if (!m.control && !m.alt && !m.platform)
                || (m.control && m.alt && !m.platform) =>
            {
                if let Some(ch) = ks.key_char.as_deref() {
                    if !ch.is_empty() && ch.chars().all(|c| !c.is_control()) {
                        input.insert_str(ch);
                        return (true, true);
                    }
                    (false, false)
                } else if key == "space" && !m.control && !m.alt {
                    input.insert_str(" ");
                    (true, true)
                } else {
                    (false, false)
                }
            }
            _ => (false, false),
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let key = ks.key.as_str();
        let m = ks.modifiers;
        let ctrl_or_cmd = m.control || m.platform;

        // Global app shortcuts
        if key == "p" && m.shift && ctrl_or_cmd {
            if self.settings.open {
                ui_settings::commit_settings_text_input(self, window, cx);
            }
            self.settings.close();
            self.palette.toggle();
            cx.notify();
            return;
        }
        if key == "o" && m.shift && ctrl_or_cmd {
            if self.settings.open {
                ui_settings::commit_settings_text_input(self, window, cx);
            }
            self.settings.close();
            if self.palette.open && self.palette.page == PalettePage::Profiles {
                self.palette.close();
            } else {
                self.palette.open_page(PalettePage::Profiles);
            }
            cx.notify();
            return;
        }
        if key == "," && ctrl_or_cmd && !m.shift && !m.alt {
            if self.settings.open {
                ui_settings::commit_settings_text_input(self, window, cx);
            }
            self.palette.close();
            self.settings.toggle();
            cx.notify();
            return;
        }
        if key == "f11" {
            window.toggle_fullscreen();
            cx.notify();
            return;
        }
        if (key == "t" && m.shift && ctrl_or_cmd)
            || (cfg!(target_os = "macos") && key == "t" && m.platform && !m.control && !m.alt)
        {
            self.new_tab();
            cx.notify();
            return;
        }
        if (key == "w" && m.shift && ctrl_or_cmd)
            || (cfg!(target_os = "macos") && key == "w" && m.platform && !m.control && !m.alt)
        {
            self.close_active_tab(window, cx);
            cx.notify();
            return;
        }
        if cfg!(target_os = "macos") && key == "n" && m.platform && !m.control && !m.alt {
            spawn_main_window(self.coordinator.clone(), None, cx);
            return;
        }
        if key == "tab" && ctrl_or_cmd {
            if m.shift {
                self.prev_tab();
            } else {
                self.next_tab();
            }
            cx.notify();
            return;
        }
        if (key == "=" || key == "+") && ctrl_or_cmd && !m.alt {
            let mut next = self.theme.clone();
            next.font_size = (next.font_size + 1.0).min(36.0);
            self.apply_theme(next, true, window, cx);
            return;
        }
        if key == "-" && ctrl_or_cmd && !m.alt {
            let mut next = self.theme.clone();
            next.font_size = (next.font_size - 1.0).max(8.0);
            self.apply_theme(next, true, window, cx);
            return;
        }
        if key == "0" && ctrl_or_cmd && !m.alt {
            let mut next = self.theme.clone();
            next.font_size = 14.0;
            self.apply_theme(next, true, window, cx);
            return;
        }

        // Settings keyboard ownership (hotkey recorder + full clipboard/nav
        // shortcuts + Tab / 1..6 tab switching when no input field is focused)
        if self.settings.open {
            if self.settings.recording_dropdown_hotkey {
                if key == "escape" {
                    self.settings.recording_dropdown_hotkey = false;
                    cx.notify();
                    return;
                }
                if let Some(spec) = format_recorded_hotkey(ks) {
                    self.settings.recording_dropdown_hotkey = false;
                    let mut next = self.theme.clone();
                    next.dropdown_hotkey = spec.clone();
                    self.settings.status_message = Some(format!("Dropdown keybind set to {spec}"));
                    self.apply_theme(next, true, window, cx);
                }
                return;
            }
            if key == "escape" {
                if self.settings.active_input.is_some() {
                    // Cancel editing cleanly (never traps on invalid hex!).
                    self.settings.cancel_input();
                } else {
                    self.settings.close();
                }
                cx.notify();
                return;
            }
            if self.settings.active_input.is_some() {
                self.last_menu_input = Instant::now();
                if key == "enter" {
                    ui_settings::commit_settings_text_input(self, window, cx);
                    cx.notify();
                    return;
                }
                let (handled, text_changed) =
                    Self::handle_text_input_key(&mut self.settings.input, ks, cx);
                if text_changed {
                    ui_settings::sync_live_settings_text_input(self, window, cx);
                }
                if handled {
                    cx.notify();
                }
                return;
            }
            // Tab / Shift+Tab / 1..6 switch Settings tabs cleanly
            if key == "tab" && !ctrl_or_cmd && !m.alt {
                let tabs = SettingsTab::ALL;
                let cur = tabs
                    .iter()
                    .position(|&t| t == self.settings.tab)
                    .unwrap_or(0);
                let next_idx = if m.shift {
                    (cur + tabs.len() - 1) % tabs.len()
                } else {
                    (cur + 1) % tabs.len()
                };
                self.settings.select_tab(tabs[next_idx]);
                cx.notify();
                return;
            }
            if !ctrl_or_cmd && !m.alt && !m.shift {
                if let Some(idx) = match key {
                    "1" => Some(0),
                    "2" => Some(1),
                    "3" => Some(2),
                    "4" => Some(3),
                    "5" => Some(4),
                    "6" => Some(5),
                    _ => None,
                } {
                    if let Some(&tab) = SettingsTab::ALL.get(idx) {
                        self.settings.select_tab(tab);
                        cx.notify();
                    }
                }
            }
            return;
        }

        // Command Palette keyboard ownership (full clipboard/navigation shortcuts)
        if self.palette.open {
            self.last_menu_input = Instant::now();
            let item_count = if self.palette.page == PalettePage::EnvVars {
                self.palette.filtered_env_vars().len()
            } else {
                self.palette.filtered_items(&self.theme).len()
            };
            match key {
                "escape" => self.palette.back_or_close(),
                "down" => {
                    if item_count > 0 {
                        self.palette.selected = (self.palette.selected + 1) % item_count;
                        self.palette.ensure_selected_visible(item_count);
                    }
                }
                "up" => {
                    if item_count > 0 {
                        self.palette.selected =
                            (self.palette.selected + item_count - 1) % item_count;
                        self.palette.ensure_selected_visible(item_count);
                    }
                }
                "tab" if !ctrl_or_cmd && !m.alt => {
                    if item_count > 0 {
                        self.palette.selected = if m.shift {
                            (self.palette.selected + item_count - 1) % item_count
                        } else {
                            (self.palette.selected + 1) % item_count
                        };
                        self.palette.ensure_selected_visible(item_count);
                    }
                }
                "pagedown" => {
                    if item_count > 0 {
                        self.palette.selected =
                            (self.palette.selected + 5).min(item_count.saturating_sub(1));
                        self.palette.ensure_selected_visible(item_count);
                    }
                }
                "pageup" => {
                    if item_count > 0 {
                        self.palette.selected = self.palette.selected.saturating_sub(5);
                        self.palette.ensure_selected_visible(item_count);
                    }
                }
                "enter" => {
                    if self.palette.page == PalettePage::EnvVars {
                        let vars = self.palette.filtered_env_vars();
                        let sel = self.palette.selected.min(vars.len().saturating_sub(1));
                        if let Some((k, v)) = vars.get(sel) {
                            cx.write_to_clipboard(ClipboardItem::new_string(format!("{k}={v}")));
                            self.show_toast("Copied env var to clipboard");
                            self.palette.close();
                            cx.notify();
                            return;
                        }
                    } else {
                        let items = self.palette.filtered_items(&self.theme);
                        let sel = self.palette.selected.min(items.len().saturating_sub(1));
                        if let Some(item) = items.get(sel) {
                            let action = item.action.clone();
                            self.execute_palette_action(action, window, cx);
                            return;
                        }
                    }
                }
                "backspace"
                    if !ctrl_or_cmd
                        && self.palette.input.is_empty()
                        && self.palette.page != PalettePage::Root =>
                {
                    self.palette.enter_page(PalettePage::Root);
                }
                _ => {
                    let (_, text_changed) =
                        Self::handle_text_input_key(&mut self.palette.input, ks, cx);
                    if text_changed {
                        self.palette.selected = 0;
                        self.palette.scroll_offset = 0;
                    }
                }
            }
            cx.notify();
            return;
        }

        // Terminal clipboard & selection shortcuts
        if key == "a" && ctrl_or_cmd && !m.alt {
            let in_alt_screen = self
                .sessions
                .get(self.active)
                .is_some_and(|s| s.grid.is_alt_screen());
            // Ctrl+Shift+A always selects everything; Ctrl+A selects everything
            // in normal shell mode while still forwarding \x01 inside TUIs
            // (vim/tmux/htop) so TUI bindings keep working!
            if m.shift || !in_alt_screen {
                self.select_all(cx);
                return;
            }
        }
        if key == "c" && m.shift && ctrl_or_cmd {
            self.copy_selection(cx);
            cx.notify();
            return;
        }
        // Smart Ctrl+C: if text is selected (e.g. after Ctrl+A or mouse drag),
        // copy it and clear selection; otherwise forward SIGINT (^C) to the PTY!
        if key == "c" && ctrl_or_cmd && !m.shift && !m.alt {
            if self.copy_selection(cx) {
                if let Some(s) = self.sessions.get_mut(self.active) {
                    s.selection = None;
                }
                cx.notify();
                return;
            }
        }
        if key == "v" && m.shift && ctrl_or_cmd {
            self.paste_from_clipboard(cx);
            cx.notify();
            return;
        }
        // Alt+V: paste clipboard image as temp PNG file path if clipboard has
        // an image; otherwise fall through so Alt+V still reaches Emacs/nano/tmux!
        if key == "v" && m.alt && !m.control && !m.platform {
            if let Some(path) = paste_clipboard_image_as_file() {
                if let Some(s) = self.sessions.get_mut(self.active) {
                    s.paste_text(&path);
                }
                cx.notify();
                return;
            }
        }
        // Ctrl+V: paste text (Windows standard in modern terminals)
        if key == "v" && ctrl_or_cmd && !m.shift && !m.alt {
            self.paste_from_clipboard(cx);
            cx.notify();
            return;
        }

        // Forward encoded keystroke to active PTY
        if let Some(s) = self.sessions.get_mut(self.active) {
            let kitty = s.grid.kitty_keyboard.current();
            let app_keys = s.grid.app_cursor_keys;
            if let Some(bytes) = keyboard::encode(ks, kitty, app_keys) {
                s.write_input(&bytes);
                self.cursor_blink_state = true;
                cx.notify();
            }
        }
    }

    fn handle_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        if self.palette.open || self.settings.open || self.sessions.is_empty() {
            return;
        }
        let Some((row, col)) = self.point_to_cell(event.position) else {
            return;
        };
        let s = &mut self.sessions[self.active];

        if s.grid.mouse_mode.is_some() && !event.modifiers.shift {
            let btn = match event.button {
                MouseButton::Left => mouse::Button::Left,
                MouseButton::Right => mouse::Button::Right,
                MouseButton::Middle => mouse::Button::Middle,
                _ => return,
            };
            let mods = mouse::Modifiers {
                shift: event.modifiers.shift,
                alt: event.modifiers.alt,
                ctrl: event.modifiers.control,
            };
            let bytes = mouse::encode(
                btn,
                col + 1,
                row + 1,
                mods,
                false,
                false,
                s.grid.mouse_sgr,
            );
            s.write_input(&bytes);
            cx.notify();
            return;
        }

        match event.button {
            MouseButton::Left => {
                let vrow = s.visible_virtual_row(row);
                if event.click_count >= 2 {
                    // Double-click selects the word under the cursor (wide-char safe).
                    let mut left = col;
                    if left > 0 && s.visible_cell(row, left).c == '\0' {
                        left -= 1;
                    }
                    let mut right = col;
                    if right + 1 < s.grid.cols && s.visible_cell(row, right + 1).c == '\0' {
                        right += 1;
                    }
                    let is_word = |c: char| !c.is_whitespace();
                    while left > 0 && is_word(s.visible_cell(row, left - 1).c) {
                        left -= 1;
                    }
                    while right + 1 < s.grid.cols && is_word(s.visible_cell(row, right + 1).c) {
                        right += 1;
                    }
                    s.selection = Some(Selection {
                        anchor: (vrow, left),
                        focus: (vrow, right),
                    });
                    s.selecting = false;
                    if self.theme.copy_on_select {
                        self.copy_selection(cx);
                    }
                } else {
                    s.selection = Some(Selection {
                        anchor: (vrow, col),
                        focus: (vrow, col),
                    });
                    s.selecting = true;
                }
                cx.notify();
            }
            MouseButton::Right => {
                if self.theme.right_click_paste {
                    self.paste_from_clipboard(cx);
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    fn handle_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.palette.open || self.settings.open || self.sessions.is_empty() {
            return;
        }
        let Some((row, col)) = self.point_to_cell(event.position) else {
            return;
        };
        let s = &mut self.sessions[self.active];

        if let Some(mode) = s.grid.mouse_mode {
            if !event.modifiers.shift {
                if mode == grid::MouseMode::Normal {
                    return;
                }
                let held = match event.pressed_button {
                    Some(MouseButton::Left) => Some(mouse::Button::Left),
                    Some(MouseButton::Right) => Some(mouse::Button::Right),
                    Some(MouseButton::Middle) => Some(mouse::Button::Middle),
                    _ => None,
                };
                if mode == grid::MouseMode::Button && held.is_none() {
                    return;
                }
                let report_key = (row, col, event.pressed_button);
                if self.last_mouse_report == Some(report_key) {
                    return;
                }
                self.last_mouse_report = Some(report_key);
                let mods = mouse::Modifiers {
                    shift: event.modifiers.shift,
                    alt: event.modifiers.alt,
                    ctrl: event.modifiers.control,
                };
                let bytes = mouse::encode(
                    held.unwrap_or(mouse::Button::None),
                    col + 1,
                    row + 1,
                    mods,
                    true,
                    false,
                    s.grid.mouse_sgr,
                );
                s.write_raw(&bytes);
                return;
            }
        }

        if s.selecting {
            let vrow = s.visible_virtual_row(row);
            if let Some(sel) = &mut s.selection {
                if sel.focus != (vrow, col) {
                    sel.focus = (vrow, col);
                    cx.notify();
                }
            }
        }
    }

    fn handle_mouse_up(
        &mut self,
        event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.palette.open || self.settings.open || self.sessions.is_empty() {
            return;
        }
        self.last_mouse_report = None;
        if let Some((row, col)) = self.point_to_cell(event.position) {
            let s = &mut self.sessions[self.active];
            if s.grid.mouse_mode.is_some() && !event.modifiers.shift {
                let btn = match event.button {
                    MouseButton::Left => mouse::Button::Left,
                    MouseButton::Right => mouse::Button::Right,
                    MouseButton::Middle => mouse::Button::Middle,
                    _ => return,
                };
                let mods = mouse::Modifiers {
                    shift: event.modifiers.shift,
                    alt: event.modifiers.alt,
                    ctrl: event.modifiers.control,
                };
                let bytes = mouse::encode(
                    btn,
                    col + 1,
                    row + 1,
                    mods,
                    false,
                    true,
                    s.grid.mouse_sgr,
                );
                s.write_raw(&bytes);
                return;
            }
        }

        let mut should_copy = false;
        if let Some(s) = self.sessions.get_mut(self.active) {
            if s.selecting {
                s.selecting = false;
                if let Some(sel) = s.selection {
                    if sel.anchor == sel.focus {
                        s.selection = None;
                    } else if self.theme.copy_on_select {
                        should_copy = true;
                    }
                }
                cx.notify();
            }
        }
        if should_copy {
            self.copy_selection(cx);
        }
    }

    fn handle_scroll_wheel(
        &mut self,
        event: &ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.palette.open || self.settings.open || self.sessions.is_empty() {
            return;
        }
        let dy = match event.delta {
            ScrollDelta::Lines(pt) => pt.y,
            ScrollDelta::Pixels(pt) => f32::from(pt.y) / 18.0,
        };
        if dy.abs() < 0.01 {
            return;
        }

        let cell = self.point_to_cell(event.position);
        let s = &mut self.sessions[self.active];
        if s.grid.mouse_mode.is_some() && !event.modifiers.shift {
            if let Some((row, col)) = cell {
                let btn = if dy > 0.0 {
                    mouse::Button::ScrollUp
                } else {
                    mouse::Button::ScrollDown
                };
                let mods = mouse::Modifiers {
                    shift: event.modifiers.shift,
                    alt: event.modifiers.alt,
                    ctrl: event.modifiers.control,
                };
                let bytes = mouse::encode(
                    btn,
                    col + 1,
                    row + 1,
                    mods,
                    false,
                    false,
                    s.grid.mouse_sgr,
                );
                s.write_input(&bytes);
                cx.notify();
            }
            return;
        }

        let lines = ((dy.abs() * self.theme.scroll_lines_per_notch as f32).round() as usize).max(1);
        if dy > 0.0 {
            s.scroll_offset = (s.scroll_offset + lines).min(s.grid.scrollback.len());
        } else {
            s.scroll_offset = s.scroll_offset.saturating_sub(lines);
        }
        cx.notify();
    }

    /// Renders ONLY a clean minimal tab strip when multiple tabs are open
    /// (or when `tab_bar_mode == Always`). No fake Windows min/max/close
    /// buttons, no `Na` logo pill, no `PINNED`/`⚙` clutter — Settings lives in
    /// `Ctrl+Shift+P` (and `Ctrl+,`), and Windows owns the real native titlebar
    /// & window controls.
    fn render_tab_bar(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let t = &self.theme;
        let mac_unified_bar =
            cfg!(target_os = "macos") && !self.is_dropdown && t.chrome_mode != ChromeMode::Frameless;
        let show_tabs = match t.tab_bar_mode {
            TabBarMode::Always => true,
            TabBarMode::Auto => self.sessions.len() > 1,
            TabBarMode::Hidden => false,
        };
        if !show_tabs && !mac_unified_bar {
            return None;
        }

        let bar_bg = if mac_unified_bar {
            t.background.blend(t.foreground, 0.03).to_hsla(
                match t.backdrop {
                    config::WindowBackdrop::Opaque => 1.0,
                    _ => (t.opacity * 0.72).min(0.88),
                },
            )
        } else {
            t.background.blend(Rgb(0, 0, 0), 0.16).to_hsla(t.opacity)
        };
        let fg = t.foreground.to_hsla(1.0);
        let fg_dim = t.foreground.to_hsla(0.58);
        let sep = t.foreground.to_hsla(0.08);
        let accent_hi = t.accent.to_hsla(0.88);
        let accent_press = t.accent.to_hsla(0.30);
        let hover_bg = t.foreground.to_hsla(0.08);
        let btn_hover_bg = t.foreground.to_hsla(0.12);

        let mut tabs_area = div().flex().items_center().gap(px(5.0)).overflow_hidden();

        for (i, sess) in self.sessions.iter().enumerate() {
            let selected = i == self.active;
            let title = sess.display_title();
            let single_mac_tab = mac_unified_bar && self.sessions.len() == 1 && !show_tabs;
            tabs_area = tabs_area.child(
                div()
                    .id(SharedString::from(format!("tab-pill-{i}")))
                    .px(px(10.0))
                    .py(px(3.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .bg(if selected {
                        if single_mac_tab {
                            t.foreground.to_hsla(0.06)
                        } else {
                            t.background.blend(t.foreground, 0.10).to_hsla(0.95)
                        }
                    } else {
                        gpui::transparent_black()
                    })
                    .border_1()
                    .border_color(if selected {
                        if single_mac_tab {
                            t.foreground.to_hsla(0.10)
                        } else {
                            t.accent.to_hsla(0.55)
                        }
                    } else {
                        gpui::transparent_black()
                    })
                    .hover(move |s| {
                        if selected {
                            s.border_color(accent_hi)
                        } else {
                            s.bg(hover_bg)
                        }
                    })
                    .active(|s| s.opacity(0.86))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.active = i;
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(if selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if selected { fg } else { fg_dim })
                            .child(title),
                    )
                    .when(!single_mac_tab, |el| {
                        el.child(
                            div()
                                .id(SharedString::from(format!("tab-x-{i}")))
                                .px(px(3.0))
                                .rounded(px(3.0))
                                .text_size(px(10.5))
                                .text_color(fg_dim)
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.close_tab_at(i, window, cx);
                                        cx.notify();
                                    }),
                                )
                                .child("×"),
                        )
                    }),
            );
        }

        tabs_area = tabs_area
            .child(
                div()
                    .id("new-tab-btn")
                    .px(px(7.0))
                    .py(px(2.0))
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(btn_hover_bg).text_color(fg))
                    .active(move |s| s.bg(accent_press).opacity(0.85))
                    .text_size(px(13.0))
                    .text_color(fg_dim)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.new_tab();
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.settings.close();
                            this.palette.open_page(PalettePage::Profiles);
                            cx.notify();
                        }),
                    )
                    .child("+"),
            )
            .child(
                div()
                    .id("new-tab-profile-btn")
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(btn_hover_bg).text_color(fg))
                    .active(move |s| s.bg(accent_press).opacity(0.85))
                    .text_size(px(11.0))
                    .text_color(fg_dim)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.settings.close();
                            if this.palette.open && this.palette.page == PalettePage::Profiles {
                                this.palette.close();
                            } else {
                                this.palette.open_page(PalettePage::Profiles);
                            }
                            cx.notify();
                        }),
                    )
                    .child("▾"),
            );

        let is_draggable = mac_unified_bar
            || t.chrome_mode != ChromeMode::Native
            || t.window_shape != WindowShape::Native;

        let mut bar = div()
            .id("sodium-tabbar")
            .h(if mac_unified_bar { px(36.0) } else { px(28.0) })
            .w_full()
            .pl(if mac_unified_bar || (cfg!(target_os = "macos") && !self.is_dropdown) {
                px(78.0)
            } else {
                px(8.0)
            })
            .pr(px(10.0))
            .bg(bar_bg)
            .border_b_1()
            .border_color(sep)
            .flex()
            .items_center()
            .justify_between()
            .child(tabs_area);

        if mac_unified_bar {
            let accent_badge_bg = t.accent.to_hsla(0.18);
            let accent_badge_border = t.accent.to_hsla(0.45);
            let accent_fg = t.accent.to_hsla(1.0);
            let mut right_actions = div().flex().items_center().gap(px(6.0)).flex_shrink_0();
            if t.always_on_top {
                right_actions = right_actions.child(
                    div()
                        .id("mac-pin-indicator")
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(5.0))
                        .bg(accent_badge_bg)
                        .border_1()
                        .border_color(accent_badge_border)
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(accent_fg)
                        .cursor_pointer()
                        .hover(move |s| s.border_color(accent_hi))
                        .active(|s| s.opacity(0.8))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                let mut next = this.theme.clone();
                                next.always_on_top = !next.always_on_top;
                                this.apply_theme(next, true, window, cx);
                            }),
                        )
                        .child("PINNED"),
                );
            }
            right_actions = right_actions.child(
                div()
                    .id("mac-titlebar-palette-btn")
                    .px(px(7.0))
                    .py(px(2.0))
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .text_size(px(11.0))
                    .text_color(fg_dim)
                    .hover(move |s| s.bg(btn_hover_bg).text_color(fg))
                    .active(move |s| s.bg(accent_press).opacity(0.85))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.settings.close();
                            if this.palette.open {
                                this.palette.close();
                            } else {
                                this.palette.open_page(PalettePage::Root);
                            }
                            cx.notify();
                        }),
                    )
                    .child("⌘⇧P"),
            );
            bar = bar.child(right_actions);
        }

        if is_draggable {
            let hwnd = self.hwnd;
            bar = bar.on_mouse_down(MouseButton::Left, move |ev, window, _| {
                if ev.click_count >= 2 {
                    window.zoom_window();
                } else {
                    #[cfg(windows)]
                    if let Some(h) = hwnd {
                        win32::start_native_drag(h);
                        return;
                    }
                    let _ = hwnd;
                    window.start_window_move();
                }
            });
        }

        Some(bar)
    }

    /// Paints the custom vector silhouette border for Chamfered / Notched shapes.
    fn render_vector_frame_overlay(&self, window: &Window) -> Option<gpui::Canvas<()>> {
        let t = &self.theme;
        if window.is_fullscreen() || window.is_maximized() {
            return None;
        }
        if !matches!(t.window_shape, WindowShape::Chamfered | WindowShape::Notched) {
            return None;
        }
        if t.border_style == BorderStyle::Hidden || t.border_width <= 0.1 {
            return None;
        }

        let shape = t.window_shape;
        let radius = t.corner_radius;
        let stroke_w = if t.border_style == BorderStyle::Glow {
            (t.border_width + 1.0).min(5.0)
        } else {
            t.border_width
        };
        let stroke_color = match t.border_style {
            BorderStyle::Accent => t.accent.to_hsla(0.85),
            BorderStyle::Glow => t.accent.to_hsla(1.0),
            BorderStyle::Subtle => t.foreground.to_hsla(0.22),
            BorderStyle::Hidden => gpui::transparent_black(),
        };

        Some(
            canvas(
                |_, _, _| (),
                move |b, _, window, _| {
                    let w = f32::from(b.size.width);
                    let h = f32::from(b.size.height);
                    let ox = f32::from(b.origin.x);
                    let oy = f32::from(b.origin.y);
                    let inset = stroke_w * 0.5;
                    let mut pb = PathBuilder::stroke(px(stroke_w));
                    let pts: Vec<(f32, f32)> = match shape {
                        WindowShape::Chamfered => {
                            let cut = radius.max(8.0).min(w / 4.0).min(h / 4.0);
                            vec![
                                (ox + cut, oy + inset),
                                (ox + w - cut, oy + inset),
                                (ox + w - inset, oy + cut),
                                (ox + w - inset, oy + h - cut),
                                (ox + w - cut, oy + h - inset),
                                (ox + cut, oy + h - inset),
                                (ox + inset, oy + h - cut),
                                (ox + inset, oy + cut),
                            ]
                        }
                        WindowShape::Notched => {
                            let big = radius.max(14.0).min(w / 5.0).min(h / 5.0);
                            let sm = (big / 2.0).max(6.0);
                            vec![
                                (ox + sm, oy + inset),
                                (ox + w - big, oy + inset),
                                (ox + w - inset, oy + big),
                                (ox + w - inset, oy + h - sm),
                                (ox + w - sm, oy + h - inset),
                                (ox + big, oy + h - inset),
                                (ox + inset, oy + h - big),
                                (ox + inset, oy + sm),
                            ]
                        }
                        _ => return,
                    };
                    if let Some(&(x0, y0)) = pts.first() {
                        pb.move_to(point(px(x0), px(y0)));
                        for &(x, y) in &pts[1..] {
                            pb.line_to(point(px(x), px(y)));
                        }
                        pb.close();
                        if let Ok(path) = pb.build() {
                            window.paint_path(path, stroke_color);
                        }
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
    }

    /// Sleek animated dwell pill at the top center while charging the 0.4s
    /// hover before the REAL native Windows 11 titlebar drops in.
    fn render_top_dwell_pill(&self) -> Option<gpui::Div> {
        if self.hover_caption_active || self.top_hover_progress <= 0.01 {
            return None;
        }
        let t = &self.theme;
        let p = self.top_hover_progress.clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - p).powi(3);
        let width = 20.0 + 72.0 * eased;
        Some(
            div()
                .absolute()
                .top(px(4.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .w(px(width))
                        .h(px(3.0))
                        .rounded(px(999.0))
                        .bg(t.accent.to_hsla(0.28 + 0.57 * eased)),
                ),
        )
    }

    /// Ultra-clean animated translucent resize pill along ONLY the hovered
    /// frameless edge/corner — clicking & dragging launches Windows' native OS
    /// modal resize loop (`WM_NCLBUTTONDOWN` + `HT*`) so it resizes smoothly on
    /// every single pixel without ever getting stuck!
    fn render_frameless_resize_handle(&self, cx: &mut Context<Self>) -> Option<gpui::Stateful<gpui::Div>> {
        let edge = self.active_resize_edge?;
        if self.hover_caption_active || self.drag_resize.is_some() || self.edge_hover_anim <= 0.01 {
            return None;
        }
        let p = self.edge_hover_anim.clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - p).powi(3);
        let t = &self.theme;
        let pill_bg = t.foreground.blend(t.accent, 0.55).to_hsla(0.68 * eased);
        let pill_border = t.accent.to_hsla(0.35 * eased);
        let hwnd = self.hwnd;

        let cursor = match edge {
            win32::ResizeEdge::Left | win32::ResizeEdge::Right => CursorStyle::ResizeLeftRight,
            win32::ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
            win32::ResizeEdge::TopLeft | win32::ResizeEdge::BottomRight => {
                CursorStyle::ResizeUpLeftDownRight
            }
            win32::ResizeEdge::TopRight | win32::ResizeEdge::BottomLeft => {
                CursorStyle::ResizeUpRightDownLeft
            }
        };

        // Pure 120fps global-cursor drag resize (never touches WS_THICKFRAME,
        // so zero big top bar and zero post-resize jump!).
        let start_drag = cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            if let (Some(h), Some(cur)) = (hwnd, win32::get_cursor_pos()) {
                if let Some(rect) = win32::get_window_rect(h) {
                    this.drag_resize = Some(FramelessResizeDrag {
                        edge,
                        start_cursor: cur,
                        start_rect: rect,
                    });
                    this.anim_wake_flag.store(true, Ordering::Release);
                    cx.notify();
                }
            }
        });

        let handle = match edge {
            win32::ResizeEdge::Left => div()
                .id("resize-pill-left")
                .absolute()
                .left_0()
                .top(px(22.0))
                .bottom(px(22.0))
                .w(px(12.0))
                .cursor(cursor)
                .flex()
                .items_center()
                .pl(px(2.5))
                .on_mouse_down(MouseButton::Left, start_drag)
                .child(
                    div()
                        .w(px(3.5))
                        .h(px(18.0 + 48.0 * eased))
                        .rounded(px(999.0))
                        .bg(pill_bg)
                        .border_1()
                        .border_color(pill_border),
                ),
            win32::ResizeEdge::Right => div()
                .id("resize-pill-right")
                .absolute()
                .right_0()
                .top(px(22.0))
                .bottom(px(22.0))
                .w(px(12.0))
                .cursor(cursor)
                .flex()
                .items_center()
                .justify_end()
                .pr(px(2.5))
                .on_mouse_down(MouseButton::Left, start_drag)
                .child(
                    div()
                        .w(px(3.5))
                        .h(px(18.0 + 48.0 * eased))
                        .rounded(px(999.0))
                        .bg(pill_bg)
                        .border_1()
                        .border_color(pill_border),
                ),
            win32::ResizeEdge::Bottom => div()
                .id("resize-pill-bottom")
                .absolute()
                .bottom_0()
                .left(px(22.0))
                .right(px(22.0))
                .h(px(12.0))
                .cursor(cursor)
                .flex()
                .items_end()
                .justify_center()
                .pb(px(2.5))
                .on_mouse_down(MouseButton::Left, start_drag)
                .child(
                    div()
                        .w(px(22.0 + 58.0 * eased))
                        .h(px(3.5))
                        .rounded(px(999.0))
                        .bg(pill_bg)
                        .border_1()
                        .border_color(pill_border),
                ),
            win32::ResizeEdge::TopLeft => div()
                .id("resize-pill-tl")
                .absolute()
                .top_0()
                .left_0()
                .w(px(22.0))
                .h(px(22.0))
                .cursor(cursor)
                .flex()
                .items_start()
                .justify_start()
                .p(px(5.0))
                .on_mouse_down(MouseButton::Left, start_drag)
                .child(
                    div()
                        .w(px(4.0 + 4.0 * eased))
                        .h(px(4.0 + 4.0 * eased))
                        .rounded(px(999.0))
                        .bg(pill_bg),
                ),
            win32::ResizeEdge::TopRight => div()
                .id("resize-pill-tr")
                .absolute()
                .top_0()
                .right_0()
                .w(px(22.0))
                .h(px(22.0))
                .cursor(cursor)
                .flex()
                .items_start()
                .justify_end()
                .p(px(5.0))
                .on_mouse_down(MouseButton::Left, start_drag)
                .child(
                    div()
                        .w(px(4.0 + 4.0 * eased))
                        .h(px(4.0 + 4.0 * eased))
                        .rounded(px(999.0))
                        .bg(pill_bg),
                ),
            win32::ResizeEdge::BottomLeft => div()
                .id("resize-pill-bl")
                .absolute()
                .bottom_0()
                .left_0()
                .w(px(22.0))
                .h(px(22.0))
                .cursor(cursor)
                .flex()
                .items_end()
                .justify_start()
                .p(px(5.0))
                .on_mouse_down(MouseButton::Left, start_drag)
                .child(
                    div()
                        .w(px(4.0 + 4.0 * eased))
                        .h(px(4.0 + 4.0 * eased))
                        .rounded(px(999.0))
                        .bg(pill_bg),
                ),
            win32::ResizeEdge::BottomRight => div()
                .id("resize-pill-br")
                .absolute()
                .bottom_0()
                .right_0()
                .w(px(22.0))
                .h(px(22.0))
                .cursor(cursor)
                .flex()
                .items_end()
                .justify_end()
                .p(px(5.0))
                .on_mouse_down(MouseButton::Left, start_drag)
                .child(
                    div()
                        .w(px(4.0 + 4.0 * eased))
                        .h(px(4.0 + 4.0 * eased))
                        .rounded(px(999.0))
                        .bg(pill_bg),
                ),
        };
        Some(handle)
    }

    fn render_terminal_canvas(
        &self,
        effective_padding: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Canvas<TerminalPaintData> {
        let entity = cx.entity().clone();
        let metrics_handle = self.metrics.clone();
        let trail_handle = self.cursor_trail.clone();
        let snapshot_cache = self.last_paint_snapshot.clone();

        canvas(
            move |bounds, window, cx| {
                let mut app = entity.as_mut(cx);
                let theme = app.theme.clone();
                let font_size = px(theme.font_size);
                let features = if theme.ligatures {
                    FontFeatures::default()
                } else {
                    FontFeatures::disable_ligatures()
                };
                let base_font = Font {
                    family: SharedString::from(theme.font_family.clone()),
                    features: features.clone(),
                    fallbacks: None,
                    weight: FontWeight::NORMAL,
                    style: FontStyle::Normal,
                };
                let probe_run = TextRun {
                    len: 1,
                    font: base_font.clone(),
                    color: theme.foreground.to_hsla(1.0),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let probe = window.text_system().shape_line(
                    SharedString::from("M"),
                    font_size,
                    &[probe_run],
                    None,
                );
                let scale = window.scale_factor();
                let snap = |v: f32| (v * scale).round() / scale;
                let cell_width = px(snap(f32::from(probe.width).max(6.0)));
                let cell_height = px(snap((theme.font_size * theme.line_height).max(10.0)));

                let cols = ((f32::from(bounds.size.width) / f32::from(cell_width)).floor() as usize)
                    .max(10);
                let rows = ((f32::from(bounds.size.height) / f32::from(cell_height)).floor()
                    as usize)
                    .max(4);

                *metrics_handle.borrow_mut() = TerminalLayoutMetrics {
                    origin: bounds.origin,
                    cell_width,
                    cell_height,
                    cols,
                    rows,
                };

                // Resize ALL sessions (including background tabs!) with exact
                // character & physical pixel dimensions so nvim/TUIs always fill
                // the exact live window size.
                let px_w = (cols as f32 * f32::from(cell_width) * scale)
                    .round()
                    .clamp(0.0, u16::MAX as f32) as u16;
                let px_h = (rows as f32 * f32::from(cell_height) * scale)
                    .round()
                    .clamp(0.0, u16::MAX as f32) as u16;
                for s in &mut app.sessions {
                    s.resize_grid(cols, rows, px_w, px_h);
                }

                // If active session is mid-synchronized-update (`?2026h`), reuse
                // the frozen last complete frame (zero half-redrawn TUI tearing!).
                if app
                    .sessions
                    .get(app.active)
                    .is_some_and(|s| s.is_sync_painting_paused())
                {
                    if let Some(cached) = snapshot_cache.borrow().clone() {
                        return cached;
                    }
                }

                // Snapshot visible cells + cursor + kitty placements for paint
                let mut snapshot_rows = Vec::new();
                let mut cursor_info = None;
                let mut images = Vec::new();
                let mut bell_flash_alpha = 0.0f32;
                let mut is_alt_screen = false;

                if let Some(s) = app.sessions.get(app.active) {
                    is_alt_screen = s.grid.is_alt_screen();
                    let g_rows = s.grid.rows;
                    let g_cols = s.grid.cols;
                    snapshot_rows.reserve(g_rows);
                    for r in 0..g_rows {
                        let vrow = s.visible_virtual_row(r);
                        let mut row_cells = Vec::with_capacity(g_cols);
                        for c in 0..g_cols {
                            let cell = s.visible_cell(r, c);
                            let selected = s.selection.is_some_and(|sel| sel.contains(vrow, c));
                            row_cells.push((cell, selected));
                        }
                        snapshot_rows.push(row_cells);
                    }

                    if s.cursor_should_draw(theme.cursor_blink, theme.cursor_blink_ms) {
                        cursor_info = Some((s.grid.cursor_row, s.grid.cursor_col));
                    }

                    let dims = (
                        cols,
                        rows,
                        f32::from(cell_width).to_bits(),
                        f32::from(cell_height).to_bits(),
                    );
                    let target_x = s.grid.cursor_col as f32 * f32::from(cell_width);
                    let target_y = s.grid.cursor_row as f32 * f32::from(cell_height);
                    let trail_on = theme.cursor_trail_style != CursorTrailStyle::Off;
                    let cursor_live =
                        s.grid.cursor_visible && (s.scroll_offset == 0 || s.grid.is_alt_screen());
                    let mut trail = trail_handle.borrow_mut();
                    if !trail_on {
                        trail.snap_to(s.id, dims, target_x, target_y);
                    } else if cursor_live {
                        trail.sync_target(s.id, dims, target_x, target_y, true);
                    } else {
                        trail.mark_hidden();
                    }

                    if theme.visual_bell {
                        if let Some(at) = s.last_bell_at {
                            let ms = at.elapsed().as_millis() as f32;
                            if ms < 180.0 {
                                bell_flash_alpha = (1.0 - ms / 180.0) * 0.22;
                            }
                        }
                    }

                    for p in &s.kitty.placements {
                        if let Some((img, (w, h))) = s.kitty.image_for(p.image_id) {
                            images.push((img, p.cell_col, p.cell_row, p.cols, p.rows, w, h));
                        }
                    }
                }

                let trail_snap = *trail_handle.borrow();
                let data = TerminalPaintData {
                    theme,
                    features,
                    font_size,
                    cell_width,
                    cell_height,
                    rows: snapshot_rows,
                    cursor: cursor_info,
                    cursor_trail: trail_snap,
                    images,
                    bell_flash_alpha,
                    is_alt_screen,
                    effective_padding,
                };
                *snapshot_cache.borrow_mut() = Some(data.clone());
                data
            },
            move |canvas_bounds, data, window, cx| {
                let t = &data.theme;
                let scale = window.scale_factor();
                let snap = |v: f32| (v * scale).round() / scale;
                let cw = f32::from(data.cell_width);
                let ch = f32::from(data.cell_height);
                let ox = snap(f32::from(canvas_bounds.origin.x));
                let oy = snap(f32::from(canvas_bounds.origin.y));

                // 0. Full-bleed alt-screen background fill: when Neovim / TUIs
                //    paint their own colorscheme background, extend the dominant
                //    background seamlessly across the padding & sub-cell remainder
                //    all the way to the window edges (plus any full-height sidebar
                //    color on the left/right edges) so nvim fills 100% of the screen!
                if data.is_alt_screen && !data.rows.is_empty() {
                    let mut counts: Vec<(Rgb, usize)> = Vec::with_capacity(8);
                    let mut total_cells = 0usize;
                    let mut non_default_cells = 0usize;
                    for row_cells in &data.rows {
                        for &(cell, _) in row_cells {
                            total_cells += 1;
                            if !cell.default_bg && !cell.inverse {
                                non_default_cells += 1;
                                if let Some(entry) = counts.iter_mut().find(|(c, _)| *c == cell.bg) {
                                    entry.1 += 1;
                                } else if counts.len() < 32 {
                                    counts.push((cell.bg, 1));
                                }
                            }
                        }
                    }
                    if total_cells > 0 && non_default_cells * 100 >= total_cells * 35 {
                        if let Some(&(dominant_bg, _)) = counts.iter().max_by_key(|(_, n)| *n) {
                            let pad = data.effective_padding;
                            let sx0 = snap(f32::from(canvas_bounds.origin.x) - pad);
                            let sy0 = snap(f32::from(canvas_bounds.origin.y) - pad);
                            let sx1 = snap(
                                f32::from(canvas_bounds.origin.x + canvas_bounds.size.width) + pad,
                            );
                            let sy1 = snap(
                                f32::from(canvas_bounds.origin.y + canvas_bounds.size.height) + pad,
                            );
                            window.paint_quad(fill(
                                bounds(point(px(sx0), px(sy0)), size(px(sx1 - sx0), px(sy1 - sy0))),
                                dominant_bg.to_hsla(1.0),
                            ));

                            // Also seamlessly bleed full-height sidebars (e.g., neo-tree)
                            // on the left/right edges into the horizontal padding strip.
                            let row_count = data.rows.len();
                            let col_count = data.rows[0].len();
                            let gx1 = snap(ox + col_count as f32 * cw);
                            let dominant_edge = |col_idx: usize| -> Option<Rgb> {
                                let mut edge_counts: Vec<(Rgb, usize)> = Vec::with_capacity(4);
                                for row_cells in &data.rows {
                                    if let Some(&(cell, _)) = row_cells.get(col_idx) {
                                        if !cell.default_bg && !cell.inverse && cell.bg != dominant_bg {
                                            if let Some(e) =
                                                edge_counts.iter_mut().find(|(c, _)| *c == cell.bg)
                                            {
                                                e.1 += 1;
                                            } else if edge_counts.len() < 8 {
                                                edge_counts.push((cell.bg, 1));
                                            }
                                        }
                                    }
                                }
                                edge_counts
                                    .into_iter()
                                    .max_by_key(|(_, n)| *n)
                                    .filter(|(_, n)| *n * 100 >= row_count * 40)
                                    .map(|(rgb, _)| rgb)
                            };
                            if let Some(left_sb) = dominant_edge(0) {
                                for (r, row_cells) in data.rows.iter().enumerate() {
                                    if let Some(&(cell, _)) = row_cells.first() {
                                        if !cell.default_bg && !cell.inverse && cell.bg == left_sb {
                                            let y0 = snap(oy + r as f32 * ch);
                                            let y1 = snap(oy + (r + 1) as f32 * ch);
                                            window.paint_quad(fill(
                                                bounds(
                                                    point(px(sx0), px(y0)),
                                                    size(px(ox - sx0), px(y1 - y0)),
                                                ),
                                                left_sb.to_hsla(1.0),
                                            ));
                                        }
                                    }
                                }
                            }
                            if col_count > 1 {
                                if let Some(right_sb) = dominant_edge(col_count - 1) {
                                    for (r, row_cells) in data.rows.iter().enumerate() {
                                        if let Some(&(cell, _)) = row_cells.get(col_count - 1) {
                                            if !cell.default_bg
                                                && !cell.inverse
                                                && cell.bg == right_sb
                                            {
                                                let y0 = snap(oy + r as f32 * ch);
                                                let y1 = snap(oy + (r + 1) as f32 * ch);
                                                window.paint_quad(fill(
                                                    bounds(
                                                        point(px(gx1), px(y0)),
                                                        size(px(sx1 - gx1), px(y1 - y0)),
                                                    ),
                                                    right_sb.to_hsla(1.0),
                                                ));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                // 1. Paint cell backgrounds & selection highlights (merged per row,
                //    snapped to exact physical pixel edges so zero grid seams appear!)
                for (r, row_cells) in data.rows.iter().enumerate() {
                    let y0 = snap(oy + r as f32 * ch);
                    let y1 = snap(oy + (r + 1) as f32 * ch);
                    let mut c = 0;
                    while c < row_cells.len() {
                        let (cell, selected) = row_cells[c];
                        let bg_opt = if selected {
                            Some(t.selection_bg.to_hsla(0.88))
                        } else if !cell.default_bg {
                            Some(cell.bg.to_hsla(1.0))
                        } else {
                            None
                        };
                        if let Some(bg_col) = bg_opt {
                            let start = c;
                            c += 1;
                            while c < row_cells.len() {
                                let (nc, nsel) = row_cells[c];
                                let next_bg = if nsel {
                                    Some(t.selection_bg.to_hsla(0.88))
                                } else if !nc.default_bg {
                                    Some(nc.bg.to_hsla(1.0))
                                } else {
                                    None
                                };
                                if next_bg == Some(bg_col) {
                                    c += 1;
                                } else {
                                    break;
                                }
                            }
                            let x0 = snap(ox + start as f32 * cw);
                            let x1 = snap(ox + c as f32 * cw);
                            let rect = bounds(
                                point(px(x0), px(y0)),
                                size(px(x1 - x0), px(y1 - y0)),
                            );
                            window.paint_quad(fill(rect, bg_col));
                        } else {
                            c += 1;
                        }
                    }
                }

                // 1b. Paint Unicode Block Elements, Box Drawing & solid Powerline
                //     separators directly as exact pixel-snapped GPU quads/paths!
                for (r, row_cells) in data.rows.iter().enumerate() {
                    let y0 = snap(oy + r as f32 * ch);
                    let y1 = snap(oy + (r + 1) as f32 * ch);
                    let mut c = 0;
                    while c < row_cells.len() {
                        let (cell, _) = row_cells[c];
                        if !cell.invisible && is_custom_gpu_glyph(cell.c) {
                            let fg = effective_fg(cell);
                            if cell.c == '\u{2588}' {
                                let start = c;
                                c += 1;
                                while c < row_cells.len() {
                                    let (nc, _) = row_cells[c];
                                    if !nc.invisible
                                        && nc.c == '\u{2588}'
                                        && effective_fg(nc) == fg
                                    {
                                        c += 1;
                                    } else {
                                        break;
                                    }
                                }
                                let x0 = snap(ox + start as f32 * cw);
                                let x1 = snap(ox + c as f32 * cw);
                                window.paint_quad(fill(
                                    bounds(point(px(x0), px(y0)), size(px(x1 - x0), px(y1 - y0))),
                                    fg.to_hsla(1.0),
                                ));
                                continue;
                            }
                            let x0 = snap(ox + c as f32 * cw);
                            let x1 = snap(ox + (c + 1) as f32 * cw);
                            paint_custom_gpu_glyph(window, cell.c, x0, y0, x1, y1, scale, fg);
                        }
                        c += 1;
                    }
                }

                // 1c. Paint elastic Cursor Trail UNDERNEATH the text so letters
                //     always stay 100% readable, respecting `cursor_trail_opacity`
                //     across ALL 4 cursor styles (Bar, Block, Underline, Hollow)!
                let mut cursor_head_geom: Option<(f32, f32, f32, f32, f32)> = None;
                if let Some((crow, ccol)) = data.cursor {
                    let bar_w = snap(2.0f32.max(2.0 / scale));
                    let ul_h = snap(2.0f32.max(2.0 / scale));
                    let (cur_off_x, cur_off_y, cur_w, cur_h, head_alpha) = match t.cursor_shape {
                        CursorShape::Bar => (0.0, 1.0, bar_w, (ch - 2.0).max(4.0), 0.96),
                        CursorShape::Block => (0.0, 0.0, cw, ch, 0.52),
                        CursorShape::Underline => (0.0, ch - ul_h, cw, ul_h, 0.96),
                        CursorShape::HollowBlock => (0.0, 0.0, cw, ch, 0.95),
                    };

                    let (lx, ly) = if t.cursor_trail_style != CursorTrailStyle::Off
                        && data.cursor_trail.initialized
                    {
                        (
                            ox + data.cursor_trail.lead_x + cur_off_x,
                            oy + data.cursor_trail.lead_y + cur_off_y,
                        )
                    } else {
                        (
                            snap(ox + ccol as f32 * cw + cur_off_x),
                            snap(oy + crow as f32 * ch + cur_off_y),
                        )
                    };
                    cursor_head_geom = Some((lx, ly, cur_w, cur_h, head_alpha));

                    if t.cursor_trail_style != CursorTrailStyle::Off
                        && data.cursor_trail.initialized
                    {
                        let raw_tx = ox + data.cursor_trail.tail_x + cur_off_x;
                        let raw_ty = oy + data.cursor_trail.tail_y + cur_off_y;
                        let stretch = t.cursor_trail_stretch.clamp(0.5, 3.5);
                        let min_x = ox;
                        let max_x = ox + f32::from(canvas_bounds.size.width) - cur_w;
                        let min_y = oy;
                        let max_y = oy + f32::from(canvas_bounds.size.height) - cur_h;
                        let tx = (lx + (raw_tx - lx) * stretch).clamp(min_x, max_x.max(min_x));
                        let ty = (ly + (raw_ty - ly) * stretch).clamp(min_y, max_y.max(min_y));
                        let dist = ((lx - tx).powi(2) + (ly - ty).powi(2)).sqrt();
                        let trail_alpha = t.cursor_trail_opacity.clamp(0.10, 1.0);

                        if dist > 0.6 {
                            match t.cursor_trail_style {
                                CursorTrailStyle::Sharp => {
                                    paint_rect_smear(
                                        window,
                                        tx,
                                        ty,
                                        lx,
                                        ly,
                                        cur_w,
                                        cur_h,
                                        t.cursor.to_hsla(trail_alpha),
                                    );
                                }
                                CursorTrailStyle::Tapered => {
                                    paint_tapered_smear(
                                        window,
                                        tx,
                                        ty,
                                        lx,
                                        ly,
                                        cur_w,
                                        cur_h,
                                        t.cursor.to_hsla(trail_alpha),
                                    );
                                }
                                CursorTrailStyle::Soft => {
                                    paint_rect_smear(
                                        window,
                                        tx,
                                        ty,
                                        lx,
                                        ly,
                                        cur_w,
                                        cur_h,
                                        t.cursor.to_hsla(trail_alpha * 0.45),
                                    );
                                    let mx1 = tx + (lx - tx) * 0.5;
                                    let my1 = ty + (ly - ty) * 0.5;
                                    paint_rect_smear(
                                        window,
                                        mx1,
                                        my1,
                                        lx,
                                        ly,
                                        cur_w,
                                        cur_h,
                                        t.cursor.to_hsla(trail_alpha * 0.78),
                                    );
                                }
                                CursorTrailStyle::Off => {}
                            }
                        }
                    }

                    // For filled Block cursor, paint the block UNDER text too so
                    // the character underneath stays crisp and readable!
                    if t.cursor_shape == CursorShape::Block {
                        let rect = bounds(point(px(lx), px(ly)), size(px(cur_w), px(cur_h)));
                        window.paint_quad(fill(rect, t.cursor.to_hsla(head_alpha)));
                    }
                }

                // 2. Shape & paint text per row using contiguous styled TextRuns
                //    with `force_width: Some(cell_width)` for exact grid alignment!
                let family = SharedString::from(t.font_family.clone());
                for (r, row_cells) in data.rows.iter().enumerate() {
                    let last_non_space = row_cells.iter().rposition(|(cell, _)| {
                        (!cell.invisible
                            && cell.c != ' '
                            && cell.c != '\0'
                            && !is_custom_gpu_glyph(cell.c))
                            || cell.underline
                            || cell.strikethrough
                    });
                    let Some(end_col) = last_non_space else {
                        continue;
                    };

                    let mut line_str = String::with_capacity(end_col + 1);
                    let mut runs: Vec<TextRun> = Vec::new();
                    let mut cur_style: Option<(Rgb, bool, bool, bool, bool)> = None;
                    let mut cur_len = 0usize;

                    let push_run = |runs: &mut Vec<TextRun>,
                                    style: (Rgb, bool, bool, bool, bool),
                                    len: usize| {
                        if len == 0 {
                            return;
                        }
                        let (fg_rgb, bold, italic, underline, strike) = style;
                        let fg_hsla = fg_rgb.to_hsla(1.0);
                        runs.push(TextRun {
                            len,
                            font: Font {
                                family: family.clone(),
                                features: data.features.clone(),
                                fallbacks: None,
                                weight: if bold {
                                    FontWeight::BOLD
                                } else {
                                    FontWeight::NORMAL
                                },
                                style: if italic {
                                    FontStyle::Italic
                                } else {
                                    FontStyle::Normal
                                },
                            },
                            color: fg_hsla,
                            background_color: None,
                            underline: underline.then_some(UnderlineStyle {
                                thickness: px(1.0),
                                color: Some(fg_hsla),
                                wavy: false,
                            }),
                            strikethrough: strike.then_some(StrikethroughStyle {
                                thickness: px(1.0),
                                color: Some(fg_hsla),
                            }),
                        });
                    };

                    let mut narrow_emoji_cells: Vec<(usize, char, (Rgb, bool, bool, bool, bool))> =
                        Vec::new();

                    for (col_idx, &(cell, _)) in row_cells[..=end_col].iter().enumerate() {
                        let next_is_cont = row_cells
                            .get(col_idx + 1)
                            .is_some_and(|(nc, _)| nc.c == '\0');
                        let fg_rgb = effective_fg(cell);
                        let style = (
                            fg_rgb,
                            cell.bold,
                            cell.italic,
                            cell.underline,
                            cell.strikethrough,
                        );
                        // 1-cell emoji-capable symbols (`⚙`, `⏱`, `⚠`, etc.) often
                        // fall back to a 2-cell-wide color emoji font (`Segoe UI Emoji`
                        // / `Apple Color Emoji`) and bleed over the next character (`⚙0`,
                        // `⏱46m39s`). Paint them individually constrained to 1 cell with
                        // monochrome symbol fallbacks + auto-scaling!
                        let is_narrow_emoji = !cell.invisible
                            && !next_is_cont
                            && crate::grid::is_vs16_emoji_symbol(cell.c);

                        // Emit `' '` for wide-char continuation (`'\0'`) or separately
                        // rendered narrow emoji so GPUI's `force_width` stays 100% locked
                        // to exact column boundaries!
                        let ch_out = if cell.c == '\0'
                            || cell.invisible
                            || is_custom_gpu_glyph(cell.c)
                            || is_narrow_emoji
                        {
                            if is_narrow_emoji {
                                narrow_emoji_cells.push((col_idx, cell.c, style));
                            }
                            ' '
                        } else {
                            cell.c
                        };

                        let before_len = line_str.len();
                        line_str.push(ch_out);
                        if !is_narrow_emoji
                            && next_is_cont
                            && crate::grid::is_vs16_emoji_symbol(ch_out)
                        {
                            line_str.push('\u{FE0F}');
                        }
                        let char_len = line_str.len() - before_len;

                        if cur_style == Some(style) {
                            cur_len += char_len;
                        } else {
                            if let Some(prev) = cur_style {
                                push_run(&mut runs, prev, cur_len);
                            }
                            cur_style = Some(style);
                            cur_len = char_len;
                        }
                    }
                    if let Some(prev) = cur_style {
                        push_run(&mut runs, prev, cur_len);
                    }

                    let row_y = snap(oy + r as f32 * ch);
                    if !line_str.is_empty() && !runs.is_empty() {
                        let shaped = window.text_system().shape_line(
                            SharedString::from(line_str),
                            data.font_size,
                            &runs,
                            Some(data.cell_width),
                        );
                        let origin = point(px(ox), px(row_y));
                        let _ = shaped.paint(
                            origin,
                            data.cell_height,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                    }

                    if !narrow_emoji_cells.is_empty() {
                        #[cfg(windows)]
                        let sym_fallbacks = Some(FontFallbacks::from_fonts(vec![
                            "Segoe UI Symbol".to_string(),
                            "Segoe UI Emoji".to_string(),
                        ]));
                        #[cfg(target_os = "macos")]
                        let sym_fallbacks = Some(FontFallbacks::from_fonts(vec![
                            "Apple Symbols".to_string(),
                            "Menlo".to_string(),
                        ]));
                        #[cfg(not(any(windows, target_os = "macos")))]
                        let sym_fallbacks = Some(FontFallbacks::from_fonts(vec![
                            "DejaVu Sans Mono".to_string(),
                            "Noto Sans Symbols 2".to_string(),
                        ]));

                        for (col_idx, ch_sym, style) in narrow_emoji_cells {
                            let (fg_rgb, bold, italic, underline, strike) = style;
                            let fg_hsla = fg_rgb.to_hsla(1.0);
                            let sym_text = format!("{ch_sym}\u{FE0E}");
                            let sym_run = TextRun {
                                len: sym_text.len(),
                                font: Font {
                                    family: family.clone(),
                                    features: data.features.clone(),
                                    fallbacks: sym_fallbacks.clone(),
                                    weight: if bold {
                                        FontWeight::BOLD
                                    } else {
                                        FontWeight::NORMAL
                                    },
                                    style: if italic {
                                        FontStyle::Italic
                                    } else {
                                        FontStyle::Normal
                                    },
                                },
                                color: fg_hsla,
                                background_color: None,
                                underline: underline.then_some(UnderlineStyle {
                                    thickness: px(1.0),
                                    color: Some(fg_hsla),
                                    wavy: false,
                                }),
                                strikethrough: strike.then_some(StrikethroughStyle {
                                    thickness: px(1.0),
                                    color: Some(fg_hsla),
                                }),
                            };
                            let mut shaped = window.text_system().shape_line(
                                SharedString::from(sym_text.clone()),
                                data.font_size,
                                &[sym_run.clone()],
                                None,
                            );
                            let max_w = cw * 1.06;
                            let w_px = f32::from(shaped.width);
                            if w_px > max_w && w_px > 0.1 {
                                let ratio = (cw / w_px).clamp(0.45, 0.94);
                                let scaled_fs = px(f32::from(data.font_size) * ratio);
                                shaped = window.text_system().shape_line(
                                    SharedString::from(sym_text),
                                    scaled_fs,
                                    &[sym_run],
                                    None,
                                );
                            }
                            let final_w = f32::from(shaped.width);
                            let x_pad = ((cw - final_w) * 0.5).max(0.0);
                            let sym_origin = point(px(snap(ox + col_idx as f32 * cw + x_pad)), px(row_y));
                            let _ = shaped.paint(
                                sym_origin,
                                data.cell_height,
                                TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                        }
                    }
                }

                // 3. Crisp cursor head (Bar, Underline, HollowBlock painted cleanly over text)
                if let Some((lx, ly, cur_w, cur_h, head_alpha)) = cursor_head_geom {
                    let rect = bounds(point(px(lx), px(ly)), size(px(cur_w), px(cur_h)));
                    match t.cursor_shape {
                        CursorShape::Block => {} // painted under text in step 1c
                        CursorShape::HollowBlock => {
                            window.paint_quad(quad(
                                rect,
                                Corners::all(px(1.5)),
                                gpui::transparent_black(),
                                px(1.5),
                                t.cursor.to_hsla(head_alpha),
                                GpuiBorderStyle::Solid,
                            ));
                        }
                        CursorShape::Bar | CursorShape::Underline => {
                            window.paint_quad(fill(rect, t.cursor.to_hsla(head_alpha)));
                        }
                    }
                }

                // 4. Kitty graphics placements (HiDPI scaled + clipped to canvas)
                for (img, col, row, p_cols, p_rows, src_w, src_h) in data.images {
                    let pos = point(
                        px(snap(ox + col as f32 * cw)),
                        px(snap(oy + row as f32 * ch)),
                    );
                    let sz = match (p_cols, p_rows) {
                        (Some(c), Some(r)) => size(px(c as f32 * cw), px(r as f32 * ch)),
                        _ => {
                            let c = (src_w as f32 / (cw * scale)).ceil().max(1.0);
                            let r = (src_h as f32 / (ch * scale)).ceil().max(1.0);
                            size(px(c * cw), px(r * ch))
                        }
                    };
                    let img_bounds = bounds(pos, sz);
                    let _ = window.paint_image(
                        img_bounds,
                        canvas_bounds,
                        Corners::all(px(4.0)),
                        img,
                        0,
                        false,
                    );
                }

                // 5. Visual bell flash
                if data.bell_flash_alpha > 0.005 {
                    window.paint_quad(fill(canvas_bounds, t.accent.to_hsla(data.bell_flash_alpha)));
                }
            },
        )
        .size_full()
    }
}

#[derive(Clone)]
struct TerminalPaintData {
    theme: Theme,
    features: FontFeatures,
    font_size: Pixels,
    cell_width: Pixels,
    cell_height: Pixels,
    rows: Vec<Vec<(Cell, bool)>>,
    cursor: Option<(usize, usize)>,
    cursor_trail: CursorTrailState,
    images: Vec<(Arc<gpui::RenderImage>, usize, usize, Option<u32>, Option<u32>, u32, u32)>,
    bell_flash_alpha: f32,
    is_alt_screen: bool,
    effective_padding: f32,
}

fn format_recorded_hotkey(ks: &gpui::Keystroke) -> Option<String> {
    let key = ks.key.as_str();
    // Ignore bare modifier presses
    if matches!(
        key,
        "shift" | "control" | "alt" | "platform" | "super" | "meta" | "win"
    ) {
        return None;
    }
    let m = ks.modifiers;
    let is_fn_key = key.starts_with('f') && key[1..].parse::<u8>().is_ok_and(|n| (1..=12).contains(&n));
    // Require at least one modifier unless it's a function key (F1..F12)
    if !is_fn_key && !m.alt && !m.control && !m.platform && !m.shift {
        return None;
    }
    let mut parts = Vec::new();
    if m.control {
        parts.push("Ctrl".to_string());
    }
    if m.alt {
        parts.push("Alt".to_string());
    }
    if m.shift {
        parts.push("Shift".to_string());
    }
    if m.platform {
        parts.push("Win".to_string());
    }
    let key_label = match key {
        "space" => "Space".to_string(),
        "tab" => "Tab".to_string(),
        "enter" => "Enter".to_string(),
        k if k.len() == 1 => k.to_uppercase(),
        k if is_fn_key => k.to_uppercase(),
        other => other.to_string(),
    };
    parts.push(key_label);
    Some(parts.join("+"))
}

fn effective_fg(cell: Cell) -> Rgb {
    if !cell.faint {
        return cell.fg;
    }
    cell.fg.blend(cell.bg, 0.45)
}

impl Drop for SodiumApp {
    fn drop(&mut self) {
        if let Some(h) = self.hwnd {
            win32::winkey::unregister_window(h);
        }
        if self.is_dropdown {
            if self.coordinator.dropdown_generation.load(Ordering::Acquire) == self.dropdown_gen {
                self.coordinator
                    .dropdown_exists
                    .store(false, Ordering::Release);
                self.coordinator
                    .dropdown_visible
                    .store(false, Ordering::Release);
            }
        } else {
            self.coordinator
                .main_windows
                .fetch_sub(1, Ordering::AcqRel);
        }
    }
}

impl Render for SodiumApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_window_shape(window);

        let t = &self.theme;
        let fullscreen = window.is_fullscreen() || window.is_maximized();
        // Let real Win11 Acrylic / Mica / Mica Alt blur shine through instead of
        // being hidden behind a 90% opaque dark fill!
        let bg_alpha = match t.backdrop {
            config::WindowBackdrop::Opaque => 1.0,
            config::WindowBackdrop::Transparent => t.opacity,
            config::WindowBackdrop::Blurred => (t.opacity * 0.58).min(0.72),
            config::WindowBackdrop::Mica | config::WindowBackdrop::MicaAlt => {
                (t.opacity * 0.42).min(0.58)
            }
        };
        let root_bg = t.background.to_hsla(bg_alpha);

        let effective_shape = if self.is_dropdown && t.window_shape == WindowShape::Native {
            WindowShape::Rounded
        } else {
            t.window_shape
        };
        let effective_radius = if self.is_dropdown && t.window_shape == WindowShape::Native {
            14.0
        } else {
            t.corner_radius
        };
        let is_round_shape = matches!(
            effective_shape,
            WindowShape::Rounded | WindowShape::Soft | WindowShape::Pill
        );
        // Flatten top/client corners while the real native Windows 11 titlebar
        // is revealed so there is ZERO rounded notch below the titlebar!
        let corner_r = if fullscreen || !is_round_shape || self.hover_caption_active {
            px(0.0)
        } else {
            px(effective_radius)
        };
        let border_color = match t.border_style {
            BorderStyle::Subtle => t.foreground.to_hsla(0.18),
            BorderStyle::Accent => t.accent.to_hsla(0.75),
            BorderStyle::Glow => t.accent.to_hsla(1.0),
            BorderStyle::Hidden => gpui::transparent_black(),
        };
        let apply_rect_border = !fullscreen
            && is_round_shape
            && t.border_style != BorderStyle::Hidden
            && t.border_width > 0.1;

        let scroll_offset = self
            .sessions
            .get(self.active)
            .map(|s| s.scroll_offset)
            .unwrap_or(0);

        let sp = self.scroll_pill_anim.clamp(0.0, 1.0);
        let scroll_pill = (scroll_offset > 0 || sp > 0.02).then(|| {
            let eased = 1.0 - (1.0 - sp).powi(3);
            div()
                .id("scrollback-pill")
                .absolute()
                .bottom(px(6.0 + 8.0 * eased))
                .right(px(18.0))
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(999.0))
                .cursor_pointer()
                .bg(t.accent.to_hsla(0.28 * eased))
                .border_1()
                .border_color(t.accent.to_hsla(0.75 * eased))
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.foreground.to_hsla(eased))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(s) = this.sessions.get_mut(this.active) {
                            s.scroll_offset = 0;
                        }
                        cx.notify();
                    }),
                )
                .child(format!("↑ {scroll_offset} lines · Jump to bottom"))
        });

        let effective_padding = if fullscreen {
            t.padding
        } else {
            t.padding.max(shape_safe_inset(effective_shape, effective_radius))
        };

        let tab_bar = self.render_tab_bar(cx);
        let vector_frame = (!self.hover_caption_active && self.drag_resize.is_none())
            .then(|| self.render_vector_frame_overlay(window))
            .flatten();
        let top_dwell_pill = self.render_top_dwell_pill();
        let resize_handle = self.render_frameless_resize_handle(cx);
        let term_canvas = self.render_terminal_canvas(effective_padding, cx);

        let toast_pill = self.toast.as_ref().map(|(msg, _)| {
            let tp = self.toast_anim.clamp(0.0, 1.0);
            let eased = 1.0 - (1.0 - tp).powi(3);
            div()
                .id("sodium-toast")
                .absolute()
                .bottom(px(6.0 + 8.0 * eased))
                .left(px(18.0))
                .px(px(11.0))
                .py(px(5.0))
                .rounded(px(7.0))
                .bg(t.background.blend(Rgb(0, 0, 0), 0.35).to_hsla(0.95 * eased))
                .border_1()
                .border_color(t.accent.to_hsla(0.7 * eased))
                .text_size(px(11.5))
                .text_color(t.foreground.to_hsla(eased))
                .child(msg.clone())
        });

        let palette_overlay = self
            .palette
            .is_visible()
            .then(|| ui_palette::render_command_palette(self, window, cx));
        let settings_overlay = self
            .settings
            .is_visible()
            .then(|| ui_settings::render_settings_studio(self, window, cx));

        let mut root = div()
            .id("sodium-root")
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .bg(root_bg)
            .rounded(corner_r)
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_key_down(cx.listener(Self::handle_key_down));

        if apply_rect_border && !self.hover_caption_active && self.drag_resize.is_none() {
            root = root.border(px(t.border_width)).border_color(border_color);
        }

        root.children(tab_bar)
            .child(
                div()
                    .id("terminal-surface")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p(px(effective_padding))
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::handle_mouse_down))
                    .on_mouse_down(MouseButton::Right, cx.listener(Self::handle_mouse_down))
                    .on_mouse_down(MouseButton::Middle, cx.listener(Self::handle_mouse_down))
                    .on_mouse_move(cx.listener(Self::handle_mouse_move))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::handle_mouse_up))
                    .on_mouse_up(MouseButton::Right, cx.listener(Self::handle_mouse_up))
                    .on_mouse_up(MouseButton::Middle, cx.listener(Self::handle_mouse_up))
                    .on_scroll(cx.listener(Self::handle_scroll_wheel))
                    .child(term_canvas)
                    .children(scroll_pill)
                    .children(toast_pill),
            )
            .children(vector_frame)
            .children(top_dwell_pill)
            .children(resize_handle)
            .children(palette_overlay)
            .children(settings_overlay)
    }
}

fn create_application() -> gpui::Application {
    #[cfg(target_os = "windows")]
    {
        let platform = std::rc::Rc::new(
            gpui_platform_windows::WindowsPlatform::new(false)
                .expect("failed to initialize GPUI Windows platform"),
        );
        gpui::Application::with_platform(platform)
    }
    #[cfg(not(target_os = "windows"))]
    {
        gpui_platform::application()
    }
}

fn main() {
    install_panic_hook();
    updater::cleanup_stale_backups();
    let launch_opts = parse_launch_options();

    // Handle one-shot IPC commands (`--quit`, `--toggle-dropdown`) and single-
    // instance handoff so launching `sodium` opens a window inside the single
    // running daemon instead of stacking duplicate processes & hotkey hooks!
    if launch_opts.quit {
        let _ = ipc::try_send(&ipc::IpcRequest::Quit);
        return;
    }
    if launch_opts.toggle_dropdown && ipc::try_send(&ipc::IpcRequest::ToggleDropdown) {
        return;
    }
    if !launch_opts.new_instance {
        let req = if launch_opts.background {
            ipc::IpcRequest::Ping
        } else {
            ipc::IpcRequest::Open {
                dir: launch_opts.dir.clone(),
                profile: launch_opts.profile.clone(),
                command: launch_opts.command.clone(),
            }
        };
        if ipc::try_send(&req) {
            return;
        }
    }

    let ipc_server = if launch_opts.new_instance {
        None
    } else {
        ipc::IpcServer::start()
    };

    let theme = Theme::load_or_create_default();

    win32::winkey::install(&theme.dropdown_hotkey);

    create_application()
        // Keep the GPUI app loop alive after closing the last window so our
        // background daemon & global `Alt+\`` Quick Dropdown hotkey keep working
        // even after `exit` or closing the main window!
        .with_quit_mode(gpui::QuitMode::Explicit)
        .run(move |cx| {
        // Load all 4 bundled JetBrainsMono Nerd Font Mono weights directly into
        // GPUI's DirectWrite/CoreText text system.
        let _ = cx.text_system().add_fonts(vec![
            Cow::Borrowed(NERD_FONT_REGULAR),
            Cow::Borrowed(NERD_FONT_BOLD),
            Cow::Borrowed(NERD_FONT_ITALIC),
            Cow::Borrowed(NERD_FONT_BOLD_ITALIC),
        ]);

        let coordinator = SharedCoordinator::new(theme.clone());
        if launch_opts.toggle_dropdown {
            spawn_dropdown_window(coordinator.clone(), cx);
        } else if !launch_opts.background {
            spawn_main_window(coordinator.clone(), Some(launch_opts), cx);
        }

        // App-level background daemon loop: keeps the global `Alt+`` Quick
        // Dropdown hotkey AND single-instance IPC alive even after you close
        // the main Sodium window!
        let bg_coord = coordinator;
        cx.spawn(async move |cx| {
            let _ipc_guard = ipc_server;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let toggle = win32::winkey::take_dropdown_toggle();
                let mut ipc_reqs = Vec::new();
                if let Some(srv) = &_ipc_guard {
                    while let Some(req) = srv.try_recv() {
                        ipc_reqs.push(req);
                    }
                }
                cx.update(|cx| {
                    for req in ipc_reqs {
                        match req {
                            ipc::IpcRequest::Ping => {}
                            ipc::IpcRequest::Open {
                                dir,
                                profile,
                                command,
                            } => {
                                let opts = LaunchOptions {
                                    dir,
                                    profile,
                                    command,
                                    ..Default::default()
                                };
                                spawn_main_window(bg_coord.clone(), Some(opts), cx);
                            }
                            ipc::IpcRequest::ToggleDropdown => {
                                spawn_dropdown_window(bg_coord.clone(), cx);
                            }
                            ipc::IpcRequest::ReloadConfig => {
                                let loaded = Theme::load_or_create_default();
                                win32::winkey::set_dropdown_hotkey(&loaded.dropdown_hotkey);
                                bg_coord.publish_theme(&loaded);
                            }
                            ipc::IpcRequest::Quit => {
                                cx.quit();
                                return;
                            }
                        }
                    }
                    if toggle {
                        spawn_dropdown_window(bg_coord.clone(), cx);
                    } else if bg_coord.main_windows.load(Ordering::Acquire) == 0
                        && !bg_coord.dropdown_exists.load(Ordering::Acquire)
                    {
                        let (_, current) = bg_coord.current_theme();
                        if !current.keep_in_background {
                            cx.quit();
                        }
                    }
                });
            }
        })
        .detach();
    });

    win32::winkey::uninstall();
}
