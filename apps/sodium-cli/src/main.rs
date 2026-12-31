//! `sodium` — fast native CLI for Sodium Terminal (Windows, Linux, macOS).
//!
//! Launches or controls the single running `sodium-terminal` daemon over
//! authenticated local IPC, manages profiles (`~/.sodium-profiles`), switches
//! themes live, and edits `~/.sodium-config`.

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

use clap::{Parser, Subcommand};

const BUILTIN_THEMES: &[(&str, &str)] = &[
    ("tokyonight-storm", "Tokyo Night Storm"),
    ("tokyonight-night", "Tokyo Night"),
    ("catppuccin-mocha", "Catppuccin Mocha"),
    ("catppuccin-frappe", "Catppuccin Frappe"),
    ("dracula", "Dracula"),
    ("gruvbox-dark", "Gruvbox Dark"),
    ("nord", "Nord"),
    ("rose-pine", "Rose Pine"),
    ("kanagawa", "Kanagawa"),
    ("one-dark", "One Dark"),
    ("solarized-dark", "Solarized Dark"),
    ("monokai-pro", "Monokai Pro"),
    ("phosphor", "Phosphor"),
    ("true-black", "True Black"),
];

#[derive(Parser)]
#[command(
    name = "sodium",
    version,
    about = "Fast native CLI for Sodium Terminal",
    after_help = "Examples:\n  sodium                              Open a new Sodium window\n  sodium -p ubuntu                    Open Ubuntu (WSL) in Sodium\n  sodium -p git-bash -d .             Open Git Bash in the current directory\n  sodium dd                           Toggle the Quick Dropdown\n  sodium profiles                     List all profiles & active default\n  sodium profiles set-default ubuntu  Set Ubuntu as your default shell\n  sodium theme catppuccin-mocha       Switch Sodium's live theme\n  sodium config set window.opacity 0.85"
)]
struct Cli {
    /// Launch a specific terminal profile (e.g. ubuntu, git-bash, pwsh, ark)
    #[arg(short = 'p', long)]
    profile: Option<String>,

    /// Starting working directory
    #[arg(short = 'd', long)]
    dir: Option<String>,

    /// Start Sodium silently in background daemon mode
    #[arg(long)]
    background: bool,

    /// Force a separate OS process instead of reusing the single daemon
    #[arg(long)]
    new_instance: bool,

    /// Command to run directly inside Sodium (after `--`)
    #[arg(last = true)]
    command: Vec<String>,

    #[command(subcommand)]
    subcommand: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Open a new Sodium window (optionally with a profile, directory, or command)
    Open {
        #[arg(short = 'p', long)]
        profile: Option<String>,
        #[arg(short = 'd', long)]
        dir: Option<String>,
        #[arg(long)]
        new_instance: bool,
        #[arg(last = true)]
        command: Vec<String>,
    },
    /// Toggle the Quick Dropdown terminal
    #[command(visible_alias = "dd")]
    Dropdown,
    /// Manage terminal profiles (Ubuntu/WSL, Git Bash, PowerShell, Ark, custom)
    #[command(visible_alias = "prof")]
    Profiles {
        #[command(subcommand)]
        action: Option<ProfileAction>,
    },
    /// List or switch Sodium's live color theme
    Theme {
        /// Theme ID/name to apply (omit to list all themes)
        name: Option<String>,
    },
    /// Inspect or edit ~/.sodium-config (auto-reloads running Sodium)
    Config {
        #[command(subcommand)]
        action: Option<ConfigAction>,
    },
    /// Live-reload ~/.sodium-config across all running Sodium windows
    Reload,
    /// Show Sodium daemon status, active theme, and default shell profile
    Status,
    /// Gracefully quit the running Sodium daemon
    Quit,
    /// Print version and binary paths
    Version,
}

#[derive(Subcommand)]
enum ProfileAction {
    /// List all discovered and custom profiles
    List,
    /// Set a profile as the default shell (live-updates ~/.sodium-config)
    SetDefault {
        /// Profile ID or name (e.g. ubuntu, git-bash, pwsh, ark, cmd)
        name: String,
    },
    /// Create or update a custom profile in ~/.sodium-profiles/
    Add {
        /// Display name (e.g. "Debian")
        name: String,
        /// Shell executable (e.g. "wsl.exe")
        command: String,
        /// Optional arguments (e.g. -d Debian)
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Delete a custom profile from ~/.sodium-profiles/
    Remove {
        /// Custom profile name or ID
        name: String,
    },
}

#[derive(Subcommand)]
enum ConfigAction {
    /// Print the path to ~/.sodium-config
    Path,
    /// Print ~/.sodium-config contents
    Show,
    /// Set a config value (e.g. `sodium config set window.opacity 0.85`)
    Set {
        /// Section.key (e.g. window.opacity, font.size, cursor.shape)
        key: String,
        /// New value
        value: String,
    },
}

#[derive(Clone, Debug)]
struct Profile {
    id: String,
    label: String,
    command: String,
    args: Vec<String>,
    is_custom: bool,
}

fn home_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_default()
}

fn config_path() -> PathBuf {
    home_dir().join(".sodium-config")
}

fn custom_themes_dir() -> PathBuf {
    home_dir().join(".sodium-themes")
}

fn custom_profiles_dir() -> PathBuf {
    home_dir().join(".sodium-profiles")
}

fn ipc_info_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            return PathBuf::from(local).join("Sodium").join("ipc.info");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("Sodium")
                .join("ipc.info");
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR") {
            return PathBuf::from(rt).join("sodium-ipc.info");
        }
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join(".local")
                .join("state")
                .join("sodium")
                .join("ipc.info");
        }
    }
    std::env::temp_dir().join("sodium-ipc.info")
}

fn send_ipc(payload: serde_json::Value) -> bool {
    let Ok(contents) = std::fs::read_to_string(ipc_info_path()) else {
        return false;
    };
    let mut lines = contents.lines();
    let Some(port) = lines.next().and_then(|l| l.trim().parse::<u16>().ok()) else {
        return false;
    };
    let Some(token) = lines.next().map(str::trim).filter(|t| !t.is_empty()) else {
        return false;
    };
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(200)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(400)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(400)));
    let line = format!("{token}\t{}\n", payload);
    if stream.write_all(line.as_bytes()).is_err() {
        return false;
    }
    let _ = stream.flush();
    let mut resp = String::new();
    let mut reader = BufReader::new(stream);
    reader.read_line(&mut resp).is_ok() && resp.trim() == "OK"
}

fn find_terminal_exe() -> PathBuf {
    let bin_name = if cfg!(windows) {
        "sodium-terminal.exe"
    } else {
        "sodium-terminal"
    };
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join(bin_name);
            if sibling.is_file() {
                return sibling;
            }
        }
    }
    PathBuf::from(bin_name)
}

fn spawn_terminal_detached(args: &[String]) -> Result<(), String> {
    let exe = find_terminal_exe();
    let mut cmd = Command::new(&exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("failed to launch {}: {e}", exe.display()))
}

fn resolve_dir(dir: Option<String>) -> Option<String> {
    dir.map(|d| {
        let p = Path::new(&d);
        if p.is_absolute() {
            d
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(p).to_string_lossy().into_owned())
                .unwrap_or(d)
        }
    })
}

fn open_window(
    profile: Option<String>,
    dir: Option<String>,
    command: Vec<String>,
    background: bool,
    new_instance: bool,
) -> ExitCode {
    let resolved_dir = resolve_dir(dir);
    let cmd_pair = if command.is_empty() {
        None
    } else {
        Some((command[0].clone(), command[1..].to_vec()))
    };

    if !new_instance {
        let ipc_req = if background {
            serde_json::json!({ "action": "ping" })
        } else {
            let cmd_val = cmd_pair
                .as_ref()
                .map(|(e, a)| serde_json::json!({ "exe": e, "args": a }));
            serde_json::json!({
                "action": "open",
                "dir": resolved_dir,
                "profile": profile,
                "command": cmd_val,
            })
        };
        if send_ipc(ipc_req) {
            return ExitCode::SUCCESS;
        }
    }

    let mut args = Vec::new();
    if new_instance {
        args.push("--new-instance".into());
    }
    if background {
        args.push("--background".into());
    }
    if let Some(p) = profile {
        args.push("--profile".into());
        args.push(p);
    }
    if let Some(d) = resolved_dir {
        args.push("--dir".into());
        args.push(d);
    }
    if let Some((exe, rest)) = cmd_pair {
        args.push("--".into());
        args.push(exe);
        args.extend(rest);
    }

    match spawn_terminal_detached(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn slugify(name: &str) -> String {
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

fn read_ini_value(section: &str, key: &str) -> Option<String> {
    let contents = std::fs::read_to_string(config_path()).ok()?;
    let mut cur_section = "";
    for raw in contents.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            cur_section = &line[1..line.len() - 1];
            continue;
        }
        if cur_section.eq_ignore_ascii_case(section) {
            if let Some((k, v)) = line.split_once('=') {
                if k.trim().eq_ignore_ascii_case(key) {
                    return Some(v.trim().to_string());
                }
            }
        }
    }
    None
}

fn strip_ini_section(section: &str) -> std::io::Result<()> {
    let path = config_path();
    let Ok(existing) = std::fs::read_to_string(&path) else {
        return Ok(());
    };
    let mut out = Vec::new();
    let mut skipping = false;
    for line in existing.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            let name = &trimmed[1..trimmed.len() - 1];
            skipping = name.eq_ignore_ascii_case(section);
            if skipping {
                continue;
            }
        }
        if !skipping {
            out.push(line);
        }
    }
    let mut content = out.join("\n").trim_end().to_string();
    content.push('\n');
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, &content)?;
    if std::fs::rename(&tmp, &path).is_err() {
        std::fs::write(&path, &content)?;
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(())
}

fn write_ini_value(section: &str, key: &str, value: &str) -> std::io::Result<()> {
    let path = config_path();
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    let mut out = Vec::new();
    let mut in_target = false;
    let mut replaced = false;
    let mut section_found = false;

    for line in existing.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if in_target && !replaced {
                out.push(format!("{key} = {value}"));
                replaced = true;
            }
            let cur_section = &trimmed[1..trimmed.len() - 1];
            in_target = cur_section.eq_ignore_ascii_case(section);
            if in_target {
                section_found = true;
            }
            out.push(line.to_string());
            continue;
        }
        if in_target && !trimmed.is_empty() && !trimmed.starts_with('#') && !trimmed.starts_with(';')
        {
            if let Some((k, _)) = trimmed.split_once('=') {
                if k.trim().eq_ignore_ascii_case(key) {
                    out.push(format!("{key} = {value}"));
                    replaced = true;
                    continue;
                }
            }
        }
        out.push(line.to_string());
    }
    if in_target && !replaced {
        out.push(format!("{key} = {value}"));
        replaced = true;
    }
    if !section_found {
        if !out.is_empty() && !out.last().is_some_and(|l| l.is_empty()) {
            out.push(String::new());
        }
        out.push(format!("[{section}]"));
        out.push(format!("{key} = {value}"));
    } else if !replaced {
        out.push(format!("{key} = {value}"));
    }

    let mut content = out.join("\n");
    content.push('\n');
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, &content)?;
    if std::fs::rename(&tmp, &path).is_err() {
        std::fs::write(&path, &content)?;
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(())
}

fn command_exists(cmd: &str) -> bool {
    let p = Path::new(cmd);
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

fn detect_git_bash() -> Option<String> {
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
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

fn list_wsl_distros() -> Vec<String> {
    if !cfg!(windows) {
        return Vec::new();
    }
    let Ok(out) = Command::new("wsl.exe").args(["-l", "-q"]).output() else {
        return Vec::new();
    };
    let bytes = out.stdout;
    // `wsl -l -q` outputs UTF-16LE on Windows
    let text = if bytes.len() >= 2 && bytes[1] == 0 {
        let u16s: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&u16s)
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let mut distros: Vec<String> = text
        .lines()
        .map(|l| l.trim().trim_matches('\u{feff}').to_string())
        .filter(|l| !l.is_empty() && !l.to_ascii_lowercase().starts_with("docker-desktop"))
        .collect();
    distros.sort_by(|a, b| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()));
    distros.dedup();
    distros
}

fn discover_profiles() -> Vec<Profile> {
    let mut out = Vec::new();
    if cfg!(windows) {
        for distro in list_wsl_distros() {
            let slug = slugify(&distro);
            out.push(Profile {
                id: format!("wsl-{slug}"),
                label: format!("{distro} (WSL)"),
                command: "wsl.exe".into(),
                args: vec!["-d".into(), distro],
                is_custom: false,
            });
        }
        if let Some(gb) = detect_git_bash() {
            out.push(Profile {
                id: "git-bash".into(),
                label: "Git Bash".into(),
                command: gb,
                args: vec!["--login".into(), "-i".into()],
                is_custom: false,
            });
        }
        if command_exists("pwsh.exe") {
            out.push(Profile {
                id: "pwsh".into(),
                label: "PowerShell 7".into(),
                command: "pwsh.exe".into(),
                args: Vec::new(),
                is_custom: false,
            });
        }
        out.push(Profile {
            id: "powershell".into(),
            label: "Windows PowerShell".into(),
            command: "powershell.exe".into(),
            args: Vec::new(),
            is_custom: false,
        });
        out.push(Profile {
            id: "cmd".into(),
            label: "Command Prompt".into(),
            command: "cmd.exe".into(),
            args: Vec::new(),
            is_custom: false,
        });
        if command_exists("ark.exe") {
            out.push(Profile {
                id: "ark".into(),
                label: "Ark".into(),
                command: "ark.exe".into(),
                args: Vec::new(),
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
                .find(|p| Path::new(p).is_file())
            };
            if let Some(exe) = resolved {
                out.push(Profile {
                    id: id.into(),
                    label: label.into(),
                    command: exe,
                    args: Vec::new(),
                    is_custom: false,
                });
            }
        }
    }

    // Custom profiles in ~/.sodium-profiles/*.ini
    if let Ok(entries) = std::fs::read_dir(custom_profiles_dir()) {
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
            for raw in contents.lines() {
                let l = raw.trim();
                if l.is_empty() || l.starts_with('#') || l.starts_with('[') {
                    continue;
                }
                if let Some((k, v)) = l.split_once('=') {
                    match k.trim() {
                        "label" if !v.trim().is_empty() => label = v.trim().to_string(),
                        "command" => command = v.trim().to_string(),
                        "args" => args_raw = v.trim().to_string(),
                        _ => {}
                    }
                }
            }
            if !command.is_empty() {
                out.push(Profile {
                    id: format!("custom-{stem}"),
                    label,
                    command,
                    args: args_raw.split_whitespace().map(str::to_string).collect(),
                    is_custom: true,
                });
            }
        }
    }
    out
}

fn current_default_shell() -> (String, String) {
    let prof = read_ini_value("shell", "profile").unwrap_or_else(|| "auto".into());
    let path = read_ini_value("shell", "path").unwrap_or_default();
    let args = read_ini_value("shell", "args").unwrap_or_default();
    let cmd = if !path.is_empty() {
        path
    } else {
        match prof.to_ascii_lowercase().as_str() {
            "ark" => "ark.exe".into(),
            "pwsh" => "pwsh.exe".into(),
            "powershell" => "powershell.exe".into(),
            "cmd" => "cmd.exe".into(),
            "wsl" => "wsl.exe".into(),
            "git-bash" => detect_git_bash().unwrap_or_else(|| "bash.exe".into()),
            _ => {
                if cfg!(windows) {
                    if command_exists("pwsh.exe") {
                        "pwsh.exe".into()
                    } else {
                        "powershell.exe".into()
                    }
                } else {
                    std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into())
                }
            }
        }
    };
    (cmd, args)
}

fn same_exe(a: &str, b: &str) -> bool {
    let stem = |s: &str| {
        let t = s.trim().trim_matches('"');
        let name = Path::new(t).file_name().and_then(|n| n.to_str()).unwrap_or(t);
        if cfg!(windows) {
            name.to_ascii_lowercase()
        } else {
            name.to_string()
        }
    };
    stem(a) == stem(b)
}

fn list_custom_theme_ids() -> Vec<(String, String)> {
    let Ok(entries) = std::fs::read_dir(custom_themes_dir()) else {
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
        let mut label = stem.replace('-', " ");
        if let Ok(contents) = std::fs::read_to_string(&path) {
            for line in contents.lines() {
                if let Some((k, v)) = line.trim().split_once('=') {
                    if k.trim() == "label" && !v.trim().is_empty() {
                        label = v.trim().to_string();
                        break;
                    }
                }
            }
        }
        out.push((stem.to_string(), label));
    }
    out.sort_by(|a, b| a.1.to_ascii_lowercase().cmp(&b.1.to_ascii_lowercase()));
    out
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    match cli.subcommand {
        None => open_window(
            cli.profile,
            cli.dir,
            cli.command,
            cli.background,
            cli.new_instance,
        ),
        Some(Commands::Open {
            profile,
            dir,
            new_instance,
            command,
        }) => open_window(profile, dir, command, false, new_instance),
        Some(Commands::Dropdown) => {
            if send_ipc(serde_json::json!({ "action": "toggle_dropdown" })) {
                ExitCode::SUCCESS
            } else {
                match spawn_terminal_detached(&["--toggle-dropdown".into()]) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(e) => {
                        eprintln!("error: {e}");
                        ExitCode::FAILURE
                    }
                }
            }
        }
        Some(Commands::Reload) => {
            if send_ipc(serde_json::json!({ "action": "reload_config" })) {
                println!("Reloaded Sodium config live.");
                ExitCode::SUCCESS
            } else {
                eprintln!("Sodium is not currently running.");
                ExitCode::FAILURE
            }
        }
        Some(Commands::Quit) => {
            if send_ipc(serde_json::json!({ "action": "quit" })) {
                println!("Stopped Sodium.");
            } else {
                println!("Sodium is not running.");
            }
            ExitCode::SUCCESS
        }
        Some(Commands::Version) => {
            println!("sodium {}", env!("CARGO_PKG_VERSION"));
            println!("terminal: {}", find_terminal_exe().display());
            println!("config:   {}", config_path().display());
            ExitCode::SUCCESS
        }
        Some(Commands::Status) => {
            let running = send_ipc(serde_json::json!({ "action": "ping" }));
            let theme = read_ini_value("theme", "name").unwrap_or_else(|| "tokyonight-storm".into());
            let (cmd, args) = current_default_shell();
            let full_cmd = if args.is_empty() { cmd } else { format!("{cmd} {args}") };
            println!("Sodium v{}", env!("CARGO_PKG_VERSION"));
            println!("  daemon:  {}", if running { "running" } else { "stopped" });
            println!("  theme:   {theme}");
            println!("  default: {full_cmd}");
            println!("  config:  {}", config_path().display());
            ExitCode::SUCCESS
        }
        Some(Commands::Profiles { action }) => match action.unwrap_or(ProfileAction::List) {
            ProfileAction::List => {
                let profiles = discover_profiles();
                let (def_cmd, def_args) = current_default_shell();
                let def_args_vec: Vec<String> =
                    def_args.split_whitespace().map(str::to_string).collect();
                let exact_match = profiles
                    .iter()
                    .find(|p| same_exe(&def_cmd, &p.command) && p.args == def_args_vec)
                    .map(|p| p.id.clone());
                let active_id = exact_match.or_else(|| {
                    profiles
                        .iter()
                        .find(|p| same_exe(&def_cmd, &p.command))
                        .map(|p| p.id.clone())
                });
                let full_def = if def_args.is_empty() {
                    def_cmd.clone()
                } else {
                    format!("{def_cmd} {def_args}")
                };
                println!("Active default: {full_def}\n");
                for p in &profiles {
                    let star = if active_id.as_deref() == Some(p.id.as_str()) {
                        "★"
                    } else {
                        " "
                    };
                    let tag = if p.is_custom { " [custom]" } else { "" };
                    let cmd_str = if p.args.is_empty() {
                        p.command.clone()
                    } else {
                        format!("{} {}", p.command, p.args.join(" "))
                    };
                    println!(" {star} {:<16} {:<22}{}  ({})", p.id, p.label, tag, cmd_str);
                }
                ExitCode::SUCCESS
            }
            ProfileAction::SetDefault { name } => {
                let q = name.trim().to_ascii_lowercase();
                let profiles = discover_profiles();
                let found = profiles
                    .iter()
                    .find(|p| p.id.eq_ignore_ascii_case(&q) || p.label.eq_ignore_ascii_case(&q))
                    .or_else(|| {
                        profiles.iter().find(|p| {
                            p.id.to_ascii_lowercase().contains(&q)
                                || p.label.to_ascii_lowercase().contains(&q)
                        })
                    });
                let Some(prof) = found else {
                    eprintln!("Profile '{name}' not found. Run `sodium profiles` to list available profiles.");
                    return ExitCode::FAILURE;
                };
                if let Err(e) = write_ini_value("shell", "profile", "custom")
                    .and_then(|_| write_ini_value("shell", "path", &prof.command))
                    .and_then(|_| write_ini_value("shell", "args", &prof.args.join(" ")))
                {
                    eprintln!("Failed to update config: {e}");
                    return ExitCode::FAILURE;
                }
                let _ = send_ipc(serde_json::json!({ "action": "reload_config" }));
                println!("★ Default shell set to {} ({})", prof.label, prof.command);
                ExitCode::SUCCESS
            }
            ProfileAction::Add {
                name,
                command,
                args,
            } => {
                let slug = slugify(&name);
                if slug.is_empty() || command.trim().is_empty() {
                    eprintln!("Profile name and command are required.");
                    return ExitCode::FAILURE;
                }
                let dir = custom_profiles_dir();
                if let Err(e) = std::fs::create_dir_all(&dir) {
                    eprintln!("Failed creating {}: {e}", dir.display());
                    return ExitCode::FAILURE;
                }
                let path = dir.join(format!("{slug}.ini"));
                let body = format!(
                    "# Sodium terminal profile\n[profile]\nlabel = {}\ncommand = {}\nargs = {}\n",
                    name.trim(),
                    command.trim(),
                    args.join(" ")
                );
                if let Err(e) = std::fs::write(&path, body) {
                    eprintln!("Failed writing {}: {e}", path.display());
                    return ExitCode::FAILURE;
                }
                println!("Saved custom profile '{}' -> {}", name.trim(), path.display());
                ExitCode::SUCCESS
            }
            ProfileAction::Remove { name } => {
                let clean = name.trim().strip_prefix("custom-").unwrap_or(name.trim());
                let slug = slugify(clean);
                let path = custom_profiles_dir().join(format!("{slug}.ini"));
                if path.exists() {
                    if let Err(e) = std::fs::remove_file(&path) {
                        eprintln!("Failed deleting {}: {e}", path.display());
                        return ExitCode::FAILURE;
                    }
                    println!("Removed custom profile '{slug}'.");
                    ExitCode::SUCCESS
                } else {
                    eprintln!("Custom profile '{name}' not found.");
                    ExitCode::FAILURE
                }
            }
        },
        Some(Commands::Theme { name }) => {
            let active = read_ini_value("theme", "name").unwrap_or_else(|| "tokyonight-storm".into());
            let customs = list_custom_theme_ids();
            let Some(query) = name else {
                for (id, label) in BUILTIN_THEMES {
                    let star = if active.eq_ignore_ascii_case(id) { "★" } else { " " };
                    println!(" {star} {:<20} {label}", id);
                }
                for (id, label) in &customs {
                    let star = if active.eq_ignore_ascii_case(id) { "★" } else { " " };
                    println!(" {star} {:<20} {label} [custom]", id);
                }
                return ExitCode::SUCCESS;
            };
            let q = query.trim().to_ascii_lowercase();
            let matched = BUILTIN_THEMES
                .iter()
                .find(|(id, lbl)| id.eq_ignore_ascii_case(&q) || lbl.eq_ignore_ascii_case(&q))
                .map(|(id, _)| id.to_string())
                .or_else(|| {
                    customs
                        .iter()
                        .find(|(id, lbl)| id.eq_ignore_ascii_case(&q) || lbl.eq_ignore_ascii_case(&q))
                        .map(|(id, _)| id.clone())
                })
                .or_else(|| {
                    BUILTIN_THEMES
                        .iter()
                        .find(|(id, lbl)| {
                            id.contains(&q) || lbl.to_ascii_lowercase().contains(&q)
                        })
                        .map(|(id, _)| id.to_string())
                })
                .or_else(|| {
                    customs
                        .iter()
                        .find(|(id, lbl)| {
                            id.to_ascii_lowercase().contains(&q)
                                || lbl.to_ascii_lowercase().contains(&q)
                        })
                        .map(|(id, _)| id.clone())
                });
            let Some(theme_id) = matched else {
                eprintln!("Theme '{query}' not found. Run `sodium theme` to list themes.");
                return ExitCode::FAILURE;
            };
            if let Err(e) = write_ini_value("theme", "name", &theme_id)
                .and_then(|_| strip_ini_section("colors"))
            {
                eprintln!("Failed saving theme: {e}");
                return ExitCode::FAILURE;
            }
            let live = send_ipc(serde_json::json!({ "action": "reload_config" }));
            println!(
                "★ Theme set to {theme_id}{}",
                if live { " (applied live)" } else { "" }
            );
            ExitCode::SUCCESS
        }
        Some(Commands::Config { action }) => match action.unwrap_or(ConfigAction::Show) {
            ConfigAction::Path => {
                println!("{}", config_path().display());
                ExitCode::SUCCESS
            }
            ConfigAction::Show => match std::fs::read_to_string(config_path()) {
                Ok(s) => {
                    print!("{s}");
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("Could not read {}: {e}", config_path().display());
                    ExitCode::FAILURE
                }
            },
            ConfigAction::Set { key, value } => {
                let Some((section, field)) = key.split_once('.') else {
                    eprintln!("Expected `section.key` (e.g. `window.opacity` or `font.size`).");
                    return ExitCode::FAILURE;
                };
                if let Err(e) = write_ini_value(section.trim(), field.trim(), value.trim()) {
                    eprintln!("Failed updating config: {e}");
                    return ExitCode::FAILURE;
                }
                let live = send_ipc(serde_json::json!({ "action": "reload_config" }));
                println!(
                    "Set {section}.{field} = {value}{}",
                    if live { " (applied live)" } else { "" }
                );
                ExitCode::SUCCESS
            }
        },
    }
}
