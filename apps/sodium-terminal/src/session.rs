//! Independent terminal tab/session: owns one PTY, reader thread, VT parser,
//! cell `Grid`, Kitty graphics state, scroll offset, and text selection.

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};

use crate::config::Theme;
use crate::grid::{Cell, Grid, Selection};
use crate::kitty_graphics::{ApcFilter, KittyGraphics, StreamSegment};
use crate::perform::Perform;

pub const INITIAL_COLS: usize = 120;
pub const INITIAL_ROWS: usize = 36;
const MAX_PUMP_BYTES_PER_FRAME: usize = 256 * 1024;
const MAX_PUMP_MS_PER_FRAME: u128 = 5;

static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);

pub struct TerminalSession {
    pub id: u64,
    pub grid: Grid,
    parser: vte::Parser,
    output_rx: mpsc::Receiver<Vec<u8>>,
    pub dirty_flag: Arc<AtomicBool>,
    write_tx: Option<mpsc::Sender<Vec<u8>>>,
    master: Option<Box<dyn MasterPty + Send>>,
    child: Option<Box<dyn Child + Send + Sync>>,
    pub last_input: Instant,
    pub pty_closed: bool,
    apc_filter: ApcFilter,
    pub kitty: KittyGraphics,
    pub pending_clipboard: Option<String>,
    pub fallback_label: String,
    pub scroll_offset: usize,
    pub selection: Option<Selection>,
    pub selecting: bool,
    pub last_bell_count: u64,
    pub last_bell_at: Option<Instant>,
    pub sync_update_started_at: Option<Instant>,
    last_scrollback_pushed: u64,
    last_scrollback_evicted: u64,
    was_alt_screen: bool,
    child_exited_at: Option<Instant>,
}

impl TerminalSession {
    pub fn spawn(
        theme: &Theme,
        fallback_label: String,
        dirty_flag: Arc<AtomicBool>,
        wake_tx: async_channel::Sender<()>,
    ) -> Self {
        let (shell_exe, shell_args) = theme.resolved_shell();
        Self::spawn_custom(
            theme,
            &shell_exe,
            &shell_args,
            None,
            fallback_label,
            dirty_flag,
            wake_tx,
        )
    }

    pub fn spawn_custom(
        theme: &Theme,
        shell_exe: &str,
        shell_args: &[String],
        cwd: Option<&str>,
        fallback_label: String,
        dirty_flag: Arc<AtomicBool>,
        wake_tx: async_channel::Sender<()>,
    ) -> Self {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: INITIAL_ROWS as u16,
                cols: INITIAL_COLS as u16,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("open pty");

        let session_id = NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed);
        let clean_cwd = cwd.map(str::trim).filter(|s| !s.is_empty());
        let build_cmd = |exe: &str, args: &[String]| {
            let mut cmd = CommandBuilder::new(exe);
            let is_wsl = exe.eq_ignore_ascii_case("wsl.exe") || exe.eq_ignore_ascii_case("wsl");
            for arg in args {
                cmd.arg(arg);
            }
            if let Some(dir) = clean_cwd {
                if is_wsl && !args.iter().any(|a| a == "--cd") {
                    cmd.arg("--cd");
                    cmd.arg(dir);
                } else {
                    cmd.cwd(dir);
                }
            }
            cmd.env("TERM", "xterm-256color");
            cmd.env("COLORTERM", "truecolor");
            cmd.env("TERM_PROGRAM", "Sodium");
            cmd.env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));
            // Advertise WT_SESSION on Windows so shell configs, prompts, and
            // scripts that gate OSC 4/10/11/12 color changes on WT_SESSION
            // (Windows Terminal) work out of the box inside Sodium too!
            if cfg!(windows) {
                cmd.env("WT_SESSION", format!("sodium-session-{session_id}"));
            }

            if theme.linux_syntax_mode {
                cmd.env("SODIUM_LINUX_SYNTAX", "1");
                if let Ok(exe_path) = std::env::current_exe() {
                    if let Some(bin_dir) = exe_path.parent() {
                        let current_path = std::env::var("PATH").unwrap_or_default();
                        let sep = if cfg!(windows) { ";" } else { ":" };
                        let bin_str = bin_dir.to_string_lossy();
                        if !current_path
                            .split(sep)
                            .any(|p| p.eq_ignore_ascii_case(&bin_str))
                        {
                            cmd.env("PATH", format!("{bin_str}{sep}{current_path}"));
                        }
                    }
                }
            } else {
                cmd.env("SODIUM_LINUX_SYNTAX", "0");
            }
            cmd
        };

        // Graceful shell fallback: Windows Store App Execution Aliases (like
        // `WindowsApps\pwsh.exe`) fail with OS error 1920 when run under SYSTEM
        // or certain restricted tokens, and custom shells may not be installed.
        let child = pair
            .slave
            .spawn_command(build_cmd(shell_exe, shell_args))
            .or_else(|_| {
                let fallback = if cfg!(windows) {
                    r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"
                } else {
                    "/bin/sh"
                };
                pair.slave.spawn_command(build_cmd(fallback, &[]))
            })
            .or_else(|_| {
                let last = if cfg!(windows) {
                    r"C:\Windows\System32\cmd.exe"
                } else {
                    "/bin/sh"
                };
                pair.slave.spawn_command(build_cmd(last, &[]))
            })
            .expect("spawn shell in pty");
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader().expect("clone pty reader");
        let mut writer = pair.master.take_writer().expect("take pty writer");

        // Dedicated non-blocking PTY writer thread so large pastes / stalled
        // child stdin never block or deadlock the GPUI UI thread!
        let (write_tx, write_rx) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            while let Ok(bytes) = write_rx.recv() {
                if writer.write_all(&bytes).is_err() {
                    break;
                }
            }
        });

        // Bounded sync_channel(128) provides natural backpressure on fast output
        // bursts (`yes`, massive logs) instead of unbounded RAM growth.
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(128);
        let thread_dirty = dirty_flag.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => {
                        thread_dirty.store(true, Ordering::Release);
                        let _ = wake_tx.try_send(());
                        break;
                    }
                    Ok(n) => {
                        if tx.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                        thread_dirty.store(true, Ordering::Release);
                        let _ = wake_tx.try_send(());
                    }
                }
            }
        });

        Self {
            id: session_id,
            grid: Grid::new(INITIAL_COLS, INITIAL_ROWS, theme.clone()),
            parser: vte::Parser::new(),
            output_rx: rx,
            dirty_flag,
            write_tx: Some(write_tx),
            master: Some(pair.master),
            child: Some(child),
            last_input: Instant::now(),
            pty_closed: false,
            apc_filter: ApcFilter::default(),
            kitty: KittyGraphics::default(),
            pending_clipboard: None,
            fallback_label,
            scroll_offset: 0,
            selection: None,
            selecting: false,
            last_bell_count: 0,
            last_bell_at: None,
            sync_update_started_at: None,
            last_scrollback_pushed: 0,
            last_scrollback_evicted: 0,
            was_alt_screen: false,
            child_exited_at: None,
        }
    }

    pub fn display_title(&self) -> String {
        if let Some(title) = &self.grid.title {
            let trimmed = title.trim();
            if !trimmed.is_empty() {
                // PowerShell/ConPTY often sends full exe paths like
                // `C:\Program Files\WindowsApps\...\pwsh.exe` — show the clean name.
                let clean = if (trimmed.contains('\\') || trimmed.contains('/'))
                    && trimmed.to_lowercase().ends_with(".exe")
                {
                    std::path::Path::new(trimmed)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or(trimmed)
                } else {
                    trimmed
                };
                if clean.chars().count() > 24 {
                    let s: String = clean.chars().take(23).collect();
                    return format!("{s}…");
                }
                return clean.to_string();
            }
        }
        self.fallback_label.clone()
    }

    pub fn visible_virtual_row(&self, screen_row: usize) -> usize {
        let history_len = self.grid.scrollback.len();
        let offset = self.scroll_offset.min(history_len);
        history_len - offset + screen_row
    }

    pub fn visible_cell(&self, row: usize, col: usize) -> Cell {
        if self.scroll_offset == 0 || self.grid.is_alt_screen() {
            return self.grid.cell(row, col);
        }
        let history_len = self.grid.scrollback.len();
        let offset = self.scroll_offset.min(history_len);
        let virtual_index = history_len - offset + row;
        if virtual_index < history_len {
            self.grid
                .scrollback
                .get(virtual_index)
                .and_then(|r| r.get(col))
                .copied()
                .unwrap_or_else(|| self.grid.blank_cell_for_scrollback())
        } else {
            self.grid.cell(virtual_index - history_len, col)
        }
    }

    pub fn clamp_scroll(&mut self) {
        if self.grid.is_alt_screen() {
            self.scroll_offset = 0;
        } else {
            self.scroll_offset = self.scroll_offset.min(self.grid.scrollback.len());
        }
    }

    /// True while the app has bracketed a synchronized frame (`?2026h`) and
    /// hasn't exceeded the 150ms safety watchdog.
    pub fn is_sync_painting_paused(&self) -> bool {
        self.grid.synchronized_update
            && self
                .sync_update_started_at
                .is_some_and(|at| at.elapsed() < Duration::from_millis(150))
    }

    pub fn shell_exited(&mut self) -> bool {
        if self.pty_closed {
            return true;
        }
        if self.child_exited_at.is_none()
            && self
                .child
                .as_mut()
                .is_some_and(|c| matches!(c.try_wait(), Ok(Some(_))))
        {
            self.child_exited_at = Some(Instant::now());
        }
        // Give the PTY reader thread 40ms to flush any trailing bytes after
        // process exit, then close even if Windows ConPTY keeps its pipe open.
        self.child_exited_at
            .is_some_and(|at| at.elapsed() >= Duration::from_millis(40))
    }

    pub fn is_exiting(&self) -> bool {
        self.child_exited_at.is_some()
    }

    /// Drains buffered PTY bytes within a per-frame budget so heavy output
    /// never freezes the UI thread. Returns `true` if any output arrived.
    pub fn pump_output(&mut self) -> bool {
        let mut responses = Vec::new();
        let mut received_any = false;
        let mut processed_bytes = 0usize;
        let started = Instant::now();

        loop {
            match self.output_rx.try_recv() {
                Ok(chunk) => {
                    received_any = true;
                    processed_bytes += chunk.len();
                    let segments = self.apc_filter.filter_segments(&chunk);
                    for seg in segments {
                        match seg {
                            StreamSegment::Bytes(bytes) => {
                                let mut performer = Perform {
                                    grid: &mut self.grid,
                                    responses: &mut responses,
                                    clipboard: &mut self.pending_clipboard,
                                };
                                self.parser.advance(&mut performer, &bytes);
                            }
                            StreamSegment::Apc(payload) => {
                                self.kitty.handle_apc(
                                    &payload,
                                    self.grid.cursor_row,
                                    self.grid.cursor_col,
                                    &mut responses,
                                );
                            }
                        }
                    }
                    if processed_bytes >= MAX_PUMP_BYTES_PER_FRAME
                        || started.elapsed().as_millis() >= MAX_PUMP_MS_PER_FRAME
                    {
                        self.dirty_flag.store(true, Ordering::Release);
                        break;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pty_closed = true;
                    received_any = true;
                    break;
                }
            }
        }

        if self.grid.synchronized_update {
            self.sync_update_started_at.get_or_insert_with(Instant::now);
        } else {
            self.sync_update_started_at = None;
        }

        let now_alt = self.grid.is_alt_screen();
        if now_alt && !self.was_alt_screen {
            self.scroll_offset = 0;
            self.selection = None;
        }
        self.was_alt_screen = now_alt;

        let pushed = self
            .grid
            .scrollback_pushed_total
            .wrapping_sub(self.last_scrollback_pushed) as usize;
        let evicted = self
            .grid
            .scrollback_evicted_total
            .wrapping_sub(self.last_scrollback_evicted) as usize;
        self.last_scrollback_pushed = self.grid.scrollback_pushed_total;
        self.last_scrollback_evicted = self.grid.scrollback_evicted_total;

        if pushed > 0 && self.scroll_offset > 0 && !now_alt {
            self.scroll_offset = self
                .scroll_offset
                .saturating_add(pushed)
                .min(self.grid.scrollback.len());
        }
        if evicted > 0 {
            if let Some(sel) = &mut self.selection {
                if sel.anchor.0 < evicted && sel.focus.0 < evicted {
                    self.selection = None;
                } else {
                    sel.anchor.0 = sel.anchor.0.saturating_sub(evicted);
                    sel.focus.0 = sel.focus.0.saturating_sub(evicted);
                }
            }
        }
        self.clamp_scroll();

        if self.grid.bell_count != self.last_bell_count {
            self.last_bell_count = self.grid.bell_count;
            self.last_bell_at = Some(Instant::now());
        }
        if !responses.is_empty() {
            self.write_raw(&responses);
        }
        received_any
    }

    pub fn write_raw(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if let Some(tx) = &self.write_tx {
            let _ = tx.send(bytes.to_vec());
        }
    }

    pub fn write_input(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.write_raw(bytes);
        self.last_input = Instant::now();
        self.scroll_offset = 0;
        self.selection = None;
    }

    pub fn paste_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let normalized = text.replace("\r\n", "\r").replace('\n', "\r");
        if self.grid.bracketed_paste {
            let safe = normalized
                .replace("\x1b[200~", "")
                .replace("\x1b[201~", "");
            let mut buf = Vec::with_capacity(safe.len() + 12);
            buf.extend_from_slice(b"\x1b[200~");
            buf.extend_from_slice(safe.as_bytes());
            buf.extend_from_slice(b"\x1b[201~");
            self.write_raw(&buf);
        } else {
            self.write_raw(normalized.as_bytes());
        }
        self.last_input = Instant::now();
        self.scroll_offset = 0;
        self.selection = None;
    }

    pub fn resize_grid(&mut self, cols: usize, rows: usize, pixel_width: u16, pixel_height: u16) {
        let cols = cols.max(10);
        let rows = rows.max(4);
        if cols != self.grid.cols || rows != self.grid.rows {
            self.grid.resize(cols, rows);
            if let Some(master) = &self.master {
                let _ = master.resize(PtySize {
                    rows: rows as u16,
                    cols: cols as u16,
                    pixel_width,
                    pixel_height,
                });
            }
            self.selection = None;
        }
    }

    pub fn clear_scrollback(&mut self) {
        self.grid.scrollback.clear();
        self.scroll_offset = 0;
        self.selection = None;
    }

    pub fn cursor_should_draw(&self, blink_enabled: bool, blink_ms: u32) -> bool {
        if !self.grid.cursor_visible || (self.scroll_offset > 0 && !self.grid.is_alt_screen()) {
            return false;
        }
        if !blink_enabled {
            return true;
        }
        let hold = std::time::Duration::from_millis(400);
        let since = self.last_input.elapsed();
        if since < hold {
            return true;
        }
        let period = blink_ms.max(150) as u128;
        let phase = (since - hold).as_millis() % (period * 2);
        phase < period
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        let write_tx = self.write_tx.take();
        let master = self.master.take();
        let child = self.child.take();
        std::thread::spawn(move || {
            drop(write_tx);
            if let Some(mut c) = child {
                let _ = c.kill();
                let _ = c.wait();
            }
            drop(master);
        });
    }
}

/// If the system clipboard holds an image, saves it to a PNG in `%TEMP%/sodium-paste`
/// (pruning stale files and quoting paths with spaces) and returns its path.
pub fn paste_clipboard_image_as_file() -> Option<String> {
    let mut clipboard = arboard::Clipboard::new().ok()?;
    let image = clipboard.get_image().ok()?;
    let rgba = image::RgbaImage::from_raw(
        image.width as u32,
        image.height as u32,
        image.bytes.into_owned(),
    )?;
    let dir = std::env::temp_dir().join("sodium-paste");
    std::fs::create_dir_all(&dir).ok()?;
    if let Ok(entries) = std::fs::read_dir(&dir) {
        if let Some(cutoff) = std::time::SystemTime::now().checked_sub(Duration::from_secs(24 * 3600)) {
            for entry in entries.flatten() {
                if let Ok(meta) = entry.metadata() {
                    if let Ok(modified) = meta.modified() {
                        if modified < cutoff {
                            let _ = std::fs::remove_file(entry.path());
                        }
                    }
                }
            }
        }
    }
    let filename = format!(
        "paste-{}.png",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    );
    let path = dir.join(filename);
    rgba.save(&path).ok()?;
    let s = path.to_string_lossy().into_owned();
    if s.contains(' ') {
        Some(format!("\"{s}\""))
    } else {
        Some(s)
    }
}
