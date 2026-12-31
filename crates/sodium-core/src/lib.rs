//! Primitives shared across every sodium applet (ls, cat, pacman, ...).
//!
//! Each applet is its own binary crate; this crate holds the bits that
//! would otherwise be copy-pasted between them.

pub mod color;
pub mod term;

/// Coarse file classification used for coloring and glyphing across applets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Dir,
    Symlink,
    Executable,
    File,
}

impl Kind {
    pub fn classify(path: &std::path::Path, metadata: &std::fs::Metadata) -> Self {
        if metadata.file_type().is_symlink() {
            return Kind::Symlink;
        }
        if metadata.is_dir() {
            return Kind::Dir;
        }
        if is_executable(path, metadata) {
            return Kind::Executable;
        }
        Kind::File
    }
}

#[cfg(windows)]
fn is_executable(path: &std::path::Path, _metadata: &std::fs::Metadata) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("exe") | Some("bat") | Some("cmd") | Some("com") | Some("ps1")
    )
}

#[cfg(not(windows))]
fn is_executable(_path: &std::path::Path, metadata: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 != 0
}
