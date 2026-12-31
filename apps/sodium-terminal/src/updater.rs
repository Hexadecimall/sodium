//! Self-contained GitHub Releases updater — pulls directly from GitHub's
//! public Releases API in pure Rust via `ureq` + `serde_json` without shelling
//! out to `git`, `gh`, `curl`, or any external CLI.

use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

const REPO_API_LATEST: &str = "https://api.github.com/repos/Hexadecimall/sodium/releases/latest";
const REPO_API_LIST: &str = "https://api.github.com/repos/Hexadecimall/sodium/releases?per_page=5";
const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_DOWNLOAD_BYTES: u64 = 256 * 1024 * 1024; // 256 MiB safety cap

#[derive(Debug, Clone)]
pub enum UpdateOutcome {
    UpToDate(String),
    Updated { tag: String },
    DownloadedToTemp { tag: String, path: PathBuf },
    NoMatchingAsset { tag: String },
    NoReleasesYet(String),
    Failed(String),
}

fn arch_matches_for(lower: &str, target_arch: &str) -> bool {
    let mentions_arm = lower.contains("arm64") || lower.contains("aarch64");
    let mentions_x64 = lower.contains("x86_64") || lower.contains("x64") || lower.contains("amd64");
    if target_arch == "aarch64" {
        mentions_arm || !mentions_x64
    } else {
        mentions_x64 || !mentions_arm
    }
}

fn asset_matches_target(name: &str, target_os: &str, target_arch: &str) -> bool {
    let lower = name.to_lowercase();
    if !lower.contains("sodium-terminal") || !arch_matches_for(&lower, target_arch) {
        return false;
    }
    // Never overwrite the executable with archives, installers, or checksums!
    for bad in [
        ".zip", ".tar", ".gz", ".xz", ".zst", ".sha256", ".sig", ".asc", ".dmg", ".msi", ".deb",
        ".rpm", ".pkg",
    ] {
        if lower.ends_with(bad) {
            return false;
        }
    }
    match target_os {
        "windows" => lower.ends_with(".exe"),
        "macos" => (lower.contains("macos") || lower.contains("darwin")) && !lower.ends_with(".exe"),
        _ => lower.contains("linux") && !lower.ends_with(".exe"),
    }
}

fn asset_matches_platform(name: &str) -> bool {
    asset_matches_target(name, std::env::consts::OS, std::env::consts::ARCH)
}

fn parse_semver(tag: &str) -> Option<(u64, u64, u64)> {
    let clean = tag.trim().trim_start_matches(['v', 'V']);
    let core = clean.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

fn is_newer_version(remote_tag: &str, current: &str) -> bool {
    match (parse_semver(remote_tag), parse_semver(current)) {
        (Some(r), Some(c)) => r > c,
        _ => {
            remote_tag.trim().trim_start_matches(['v', 'V'])
                != current.trim().trim_start_matches(['v', 'V'])
        }
    }
}

fn has_valid_executable_magic_for(bytes: &[u8], target_os: &str) -> bool {
    if bytes.len() < 4 {
        return false;
    }
    match target_os {
        "windows" => bytes[0] == b'M' && bytes[1] == b'Z',
        "macos" => matches!(
            &bytes[0..4],
            [0xCF, 0xFA, 0xED, 0xFE]
                | [0xFE, 0xED, 0xFA, 0xCF]
                | [0xCA, 0xFE, 0xBA, 0xBE]
                | [0xBE, 0xBA, 0xFE, 0xCA]
        ),
        _ => &bytes[0..4] == b"\x7fELF",
    }
}

fn has_valid_executable_magic(bytes: &[u8]) -> bool {
    has_valid_executable_magic_for(bytes, std::env::consts::OS)
}

fn sanitize_filename_part(s: &str) -> String {
    let clean: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    clean.replace("..", "_")
}

/// Removes leftover `*.old*` backup executables from prior self-updates.
pub fn cleanup_stale_backups() {
    let Ok(cur_exe) = std::env::current_exe() else { return };
    let Some(dir) = cur_exe.parent() else { return };
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("sodium-terminal") && name.contains(".old") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn fetch_latest_release_json(
    api_agent: &ureq::Agent,
    user_agent: &str,
) -> Result<Option<serde_json::Value>, String> {
    match api_agent
        .get(REPO_API_LATEST)
        .header("User-Agent", user_agent)
        .header("Accept", "application/vnd.github+json")
        .call()
    {
        Ok(resp) => {
            let body = resp
                .into_body()
                .read_to_string()
                .map_err(|e| format!("Failed reading release JSON: {e}"))?;
            let json: serde_json::Value =
                serde_json::from_str(&body).map_err(|e| format!("Invalid release JSON: {e}"))?;
            Ok(Some(json))
        }
        Err(ureq::Error::StatusCode(404)) => {
            // Either no stable release yet (only prereleases) or no releases published.
            match api_agent
                .get(REPO_API_LIST)
                .header("User-Agent", user_agent)
                .header("Accept", "application/vnd.github+json")
                .call()
            {
                Ok(resp) => {
                    let body = resp
                        .into_body()
                        .read_to_string()
                        .map_err(|e| format!("Failed reading releases list: {e}"))?;
                    let list: serde_json::Value = serde_json::from_str(&body)
                        .map_err(|e| format!("Invalid releases list JSON: {e}"))?;
                    let first = list
                        .as_array()
                        .and_then(|arr| {
                            arr.iter()
                                .find(|r| !r.get("draft").and_then(|d| d.as_bool()).unwrap_or(false))
                                .cloned()
                        });
                    Ok(first)
                }
                Err(ureq::Error::StatusCode(404)) => Ok(None),
                Err(e) => Err(format!("GitHub request failed: {e}")),
            }
        }
        Err(e) => Err(format!("GitHub request failed: {e}")),
    }
}

/// Checks GitHub Releases for a newer version of Sodium and, if a matching
/// binary asset is published, downloads and stages it cleanly in pure Rust.
pub fn check_and_update() -> UpdateOutcome {
    let user_agent = format!("sodium-terminal/{CURRENT_VERSION}");
    let api_agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .build()
        .into();

    let json = match fetch_latest_release_json(&api_agent, &user_agent) {
        Ok(Some(v)) => v,
        Ok(None) => return UpdateOutcome::NoReleasesYet(CURRENT_VERSION.to_string()),
        Err(msg) => return UpdateOutcome::Failed(msg),
    };

    let tag = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if tag.is_empty() {
        return UpdateOutcome::NoReleasesYet(CURRENT_VERSION.to_string());
    }

    if !is_newer_version(&tag, CURRENT_VERSION) {
        return UpdateOutcome::UpToDate(tag);
    }

    let assets = json
        .get("assets")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let matching = assets.iter().find_map(|asset| {
        let name = asset.get("name")?.as_str()?;
        let url = asset.get("browser_download_url")?.as_str()?;
        let expected_size = asset.get("size").and_then(|s| s.as_u64());
        if asset_matches_platform(name) {
            Some((name.to_string(), url.to_string(), expected_size))
        } else {
            None
        }
    });

    let Some((asset_name, download_url, expected_size)) = matching else {
        return UpdateOutcome::NoMatchingAsset { tag };
    };

    if let Some(sz) = expected_size {
        if sz == 0 || sz > MAX_DOWNLOAD_BYTES {
            return UpdateOutcome::Failed(format!("Unexpected asset size ({sz} bytes)"));
        }
    }

    // Use a generous download timeout for 20-40 MB native binaries.
    let dl_agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_body(Some(Duration::from_secs(180)))
        .build()
        .into();

    let dl_resp = match dl_agent
        .get(&download_url)
        .header("User-Agent", &user_agent)
        .call()
    {
        Ok(r) => r,
        Err(e) => return UpdateOutcome::Failed(format!("Download failed: {e}")),
    };

    let mut bytes = Vec::new();
    let reader = dl_resp.into_body().into_reader();
    if let Err(e) = reader.take(MAX_DOWNLOAD_BYTES + 1).read_to_end(&mut bytes) {
        return UpdateOutcome::Failed(format!("Failed reading binary stream: {e}"));
    }
    if bytes.len() as u64 > MAX_DOWNLOAD_BYTES {
        return UpdateOutcome::Failed("Downloaded binary exceeded safety size cap".into());
    }
    if let Some(sz) = expected_size {
        if bytes.len() as u64 != sz {
            return UpdateOutcome::Failed(format!(
                "Incomplete download ({} of {sz} bytes)",
                bytes.len()
            ));
        }
    }
    if !has_valid_executable_magic(&bytes) {
        return UpdateOutcome::Failed("Downloaded asset is not a valid executable".into());
    }

    let pid = std::process::id();
    let safe_asset = sanitize_filename_part(&asset_name);
    let safe_tag = sanitize_filename_part(&tag);

    if let Ok(cur_exe) = std::env::current_exe() {
        if let Some(dir) = cur_exe.parent() {
            let staged = dir.join(format!("{safe_asset}.{pid}.new"));
            let backup = dir.join(format!("sodium-terminal.{pid}.old"));
            if std::fs::write(&staged, &bytes).is_ok() {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755));
                }
                if std::fs::rename(&cur_exe, &backup).is_ok() {
                    if std::fs::rename(&staged, &cur_exe).is_ok() {
                        return UpdateOutcome::Updated { tag };
                    }
                    let _ = std::fs::rename(&backup, &cur_exe);
                }
                let _ = std::fs::remove_file(&staged);
            }
        }
    }

    let temp_dest = std::env::temp_dir().join(format!("sodium-{safe_tag}-{safe_asset}"));
    match std::fs::write(&temp_dest, &bytes) {
        Ok(()) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&temp_dest, std::fs::Permissions::from_mode(0o755));
            }
            UpdateOutcome::DownloadedToTemp {
                tag,
                path: temp_dest,
            }
        }
        Err(e) => UpdateOutcome::Failed(format!("Could not save update: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_prevents_downgrades() {
        assert!(is_newer_version("v0.2.0", "0.1.0"));
        assert!(is_newer_version("v1.0.0-beta.1", "0.9.9"));
        assert!(!is_newer_version("v0.1.0", "0.1.0"));
        assert!(!is_newer_version("v0.0.9", "0.1.0"));
    }

    #[test]
    fn platform_asset_matching_works_across_all_os_and_arches() {
        assert!(asset_matches_target("sodium-terminal-windows-x86_64.exe", "windows", "x86_64"));
        assert!(!asset_matches_target("sodium-terminal-windows-x86_64.zip", "windows", "x86_64"));
        assert!(!asset_matches_target("sodium-terminal-windows-arm64.exe", "windows", "x86_64"));

        assert!(asset_matches_target("sodium-terminal-linux-x86_64", "linux", "x86_64"));
        assert!(!asset_matches_target("sodium-terminal-linux-x86_64.tar.gz", "linux", "x86_64"));
        assert!(!asset_matches_target("sodium-terminal-windows-x86_64.exe", "linux", "x86_64"));

        assert!(asset_matches_target("sodium-terminal-macos-arm64", "macos", "aarch64"));
        assert!(!asset_matches_target("sodium-terminal-macos-x86_64", "macos", "aarch64"));
        assert!(asset_matches_target("sodium-terminal-macos-x86_64", "macos", "x86_64"));
        assert!(!asset_matches_target("sodium-terminal-macos-arm64.dmg", "macos", "aarch64"));
    }

    #[test]
    fn magic_bytes_and_filename_sanitization() {
        assert!(has_valid_executable_magic_for(b"MZ\x90\x00", "windows"));
        assert!(!has_valid_executable_magic_for(b"PK\x03\x04", "windows"));
        assert!(has_valid_executable_magic_for(b"\x7fELF", "linux"));
        assert!(has_valid_executable_magic_for(&[0xCF, 0xFA, 0xED, 0xFE], "macos"));
        assert!(!sanitize_filename_part("../../evil.exe").contains(".."));
    }
}
