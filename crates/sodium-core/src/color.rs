//! Minimal ANSI color helpers. Deliberately dependency-free so applets stay
//! small and fast to link.

use crate::Kind;

pub const RESET: &str = "\x1b[0m";
pub const BLUE: &str = "\x1b[34;1m";
pub const CYAN: &str = "\x1b[36;1m";
pub const GREEN: &str = "\x1b[32;1m";

pub fn paint(kind: Kind, text: &str) -> String {
    let code = match kind {
        Kind::Dir => BLUE,
        Kind::Symlink => CYAN,
        Kind::Executable => GREEN,
        Kind::File => return text.to_string(),
    };
    format!("{code}{text}{RESET}")
}
