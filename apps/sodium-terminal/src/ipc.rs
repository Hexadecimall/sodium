//! Cross-platform single-instance IPC daemon (Windows, Linux, macOS).
//!
//! Ensures launching `sodium` / `sodium-terminal` from the CLI, Start Menu,
//! Spotlight, app launcher, or Explorer "Open in Sodium" opens a new window
//! inside the **single** running Sodium process instead of stacking duplicate
//! processes and duplicate global hotkey hooks.

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IpcRequest {
    Ping,
    Open {
        dir: Option<String>,
        profile: Option<String>,
        command: Option<(String, Vec<String>)>,
    },
    ToggleDropdown,
    ReloadConfig,
    Quit,
}

impl IpcRequest {
    fn to_json(&self) -> String {
        let val = match self {
            Self::Ping => serde_json::json!({ "action": "ping" }),
            Self::ToggleDropdown => serde_json::json!({ "action": "toggle_dropdown" }),
            Self::ReloadConfig => serde_json::json!({ "action": "reload_config" }),
            Self::Quit => serde_json::json!({ "action": "quit" }),
            Self::Open {
                dir,
                profile,
                command,
            } => {
                let cmd_val = command
                    .as_ref()
                    .map(|(c, args)| serde_json::json!({ "exe": c, "args": args }));
                serde_json::json!({
                    "action": "open",
                    "dir": dir,
                    "profile": profile,
                    "command": cmd_val,
                })
            }
        };
        val.to_string()
    }

    fn from_json(s: &str) -> Option<Self> {
        let v: serde_json::Value = serde_json::from_str(s).ok()?;
        match v.get("action")?.as_str()? {
            "ping" => Some(Self::Ping),
            "toggle_dropdown" => Some(Self::ToggleDropdown),
            "reload_config" => Some(Self::ReloadConfig),
            "quit" => Some(Self::Quit),
            "open" => {
                let dir = v
                    .get("dir")
                    .and_then(|x| x.as_str())
                    .map(str::to_string);
                let profile = v
                    .get("profile")
                    .and_then(|x| x.as_str())
                    .map(str::to_string);
                let command = v.get("command").and_then(|c| {
                    let exe = c.get("exe")?.as_str()?.to_string();
                    let args = c
                        .get("args")
                        .and_then(|a| a.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|x| x.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    Some((exe, args))
                });
                Some(Self::Open {
                    dir,
                    profile,
                    command,
                })
            }
            _ => None,
        }
    }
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

fn generate_token() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id() as u128;
    let mut state: u64 = (nanos as u64) ^ ((nanos >> 64) as u64) ^ (pid as u64).rotate_left(17);
    let stack_addr = (&state as *const u64) as usize as u64;
    state ^= stack_addr.rotate_left(29);
    let mut out = String::with_capacity(32);
    for i in 0..4u64 {
        // SplitMix64 avalanche
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15 ^ i);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        out.push_str(&format!("{z:016x}"));
    }
    out
}

fn send_to_addr(addr: SocketAddr, token: &str, req: &IpcRequest) -> bool {
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(180)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(300)));
    let line = format!("{token}\t{}\n", req.to_json());
    if stream.write_all(line.as_bytes()).is_err() {
        return false;
    }
    let _ = stream.flush();
    let mut resp = String::new();
    let mut reader = BufReader::new(stream);
    if reader.read_line(&mut resp).is_err() {
        return false;
    }
    resp.trim() == "OK"
}

/// Attempts to deliver `req` to an already-running Sodium instance.
/// Returns `true` if a live instance accepted it.
pub fn try_send(req: &IpcRequest) -> bool {
    let path = ipc_info_path();
    let Ok(contents) = std::fs::read_to_string(&path) else {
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
    send_to_addr(addr, token, req)
}

pub struct IpcServer {
    rx: mpsc::Receiver<IpcRequest>,
    info_path: PathBuf,
    expected_contents: String,
    #[cfg(test)]
    addr: SocketAddr,
    #[cfg(test)]
    token: String,
}

impl IpcServer {
    pub fn start() -> Option<Self> {
        Self::start_with_path(ipc_info_path())
    }

    fn start_with_path(info_path: PathBuf) -> Option<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).ok()?;
        let addr = listener.local_addr().ok()?;
        let token = generate_token();
        let contents = format!("{}\n{}\n", addr.port(), token);

        if let Some(parent) = info_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let tmp = info_path.with_extension("tmp");
        let _ = std::fs::write(&tmp, &contents);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        if std::fs::rename(&tmp, &info_path).is_err() {
            let _ = std::fs::write(&info_path, &contents);
            let _ = std::fs::remove_file(&tmp);
        }

        let (tx, rx) = mpsc::channel::<IpcRequest>();
        let thread_token = token.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(400)));
                let _ = stream.set_write_timeout(Some(Duration::from_millis(400)));
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                if reader.read_line(&mut line).is_ok() {
                    if let Some((tok, json_part)) = line.trim_end_matches(['\r', '\n']).split_once('\t') {
                        if tok == thread_token {
                            if let Some(req) = IpcRequest::from_json(json_part) {
                                let is_ping = matches!(req, IpcRequest::Ping);
                                let ok = is_ping || tx.send(req).is_ok();
                                if ok {
                                    let _ = reader.into_inner().write_all(b"OK\n");
                                    continue;
                                }
                            }
                        }
                    }
                }
                let _ = reader.into_inner().write_all(b"ERR\n");
            }
        });

        Some(Self {
            rx,
            info_path,
            expected_contents: contents,
            #[cfg(test)]
            addr,
            #[cfg(test)]
            token,
        })
    }

    pub fn try_recv(&self) -> Option<IpcRequest> {
        self.rx.try_recv().ok()
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        if let Ok(cur) = std::fs::read_to_string(&self.info_path) {
            if cur == self.expected_contents {
                let _ = std::fs::remove_file(&self.info_path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_ipc_requests_and_reject_bad_token() {
        let tmp_path = std::env::temp_dir().join(format!(
            "sodium-ipc-test-{}.info",
            std::process::id()
        ));
        let server = IpcServer::start_with_path(tmp_path.clone()).expect("start ipc server");

        assert!(!send_to_addr(server.addr, "wrong-token", &IpcRequest::Ping));
        assert!(send_to_addr(server.addr, &server.token, &IpcRequest::Ping));
        assert!(server.try_recv().is_none());

        let open_req = IpcRequest::Open {
            dir: Some("/tmp".into()),
            profile: Some("ubuntu".into()),
            command: Some(("nvim".into(), vec!["README.md".into()])),
        };
        assert!(send_to_addr(server.addr, &server.token, &open_req));
        assert_eq!(server.rx.recv_timeout(Duration::from_secs(1)).unwrap(), open_req);

        assert!(send_to_addr(server.addr, &server.token, &IpcRequest::ToggleDropdown));
        assert_eq!(
            server.rx.recv_timeout(Duration::from_secs(1)).unwrap(),
            IpcRequest::ToggleDropdown
        );

        assert!(send_to_addr(server.addr, &server.token, &IpcRequest::Quit));
        assert_eq!(
            server.rx.recv_timeout(Duration::from_secs(1)).unwrap(),
            IpcRequest::Quit
        );

        drop(server);
        assert!(!tmp_path.exists());
    }
}
