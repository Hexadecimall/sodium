#!/usr/bin/env bash
# Builds sodium in release mode and installs its binaries on Linux and macOS.
#
# Flags:
#   --terminal-only   Build and install sodium-terminal + sodium CLI (default on Unix)
#   --with-coreutils  Also install Sodium's experimental Unix coreutils shims
#   --launch          Launch Sodium after installing
#
# Installs system-wide (/usr/local/bin) when writable or run with sudo,
# otherwise falls back automatically to ~/.local/bin (and ~/Applications on macOS).

set -euo pipefail

# Always prefer system POSIX coreutils so a prior custom `cp`/`rm` in
# `/usr/local/bin` can never break this installer.
SYS_CP="/bin/cp"; [[ -x "$SYS_CP" ]] || SYS_CP="cp"
SYS_RM="/bin/rm"; [[ -x "$SYS_RM" ]] || SYS_RM="rm"

TERMINAL_ONLY=1
LAUNCH=0
for arg in "$@"; do
    case "$arg" in
        --terminal-only) TERMINAL_ONLY=1 ;;
        --with-coreutils) TERMINAL_ONLY=0 ;;
        --launch) LAUNCH=1 ;;
        -h|--help)
            echo "Usage: ./install.sh [--terminal-only] [--with-coreutils] [--launch]"
            exit 0
            ;;
        *)
            echo "Unknown option: $arg" >&2
            exit 1
            ;;
    esac
done

# Ensure rustc >= 1.100.0 (required by gpui 0.3 for std::mem::DropGuard).
rustc_meets_min() {
    local ver major minor
    ver="$(rustc --version 2>/dev/null | awk '{print $2}' | cut -d- -f1)"
    [[ -n "$ver" ]] || return 1
    major="$(printf '%s' "$ver" | cut -d. -f1)"
    minor="$(printf '%s' "$ver" | cut -d. -f2)"
    [[ "$major" =~ ^[0-9]+$ && "$minor" =~ ^[0-9]+$ ]] || return 1
    if (( major > 1 || (major == 1 && minor >= 100) )); then
        return 0
    fi
    return 1
}

if [[ -d "$HOME/.cargo/bin" ]]; then
    case ":$PATH:" in
        *":$HOME/.cargo/bin:"*) ;;
        *) export PATH="$HOME/.cargo/bin:$PATH" ;;
    esac
fi

if ! command -v cargo >/dev/null 2>&1 || ! command -v rustc >/dev/null 2>&1; then
    echo "error: Rust toolchain (cargo/rustc >= 1.100.0) not found. Install via https://rustup.rs" >&2
    exit 1
fi

if ! rustc_meets_min; then
    CUR_VER="$(rustc --version 2>/dev/null || echo unknown)"
    echo "Detected $CUR_VER — Sodium requires Rust 1.100.0+ (for gpui 0.3)."
    if command -v rustup >/dev/null 2>&1; then
        echo "Updating Rust toolchain via rustup..."
        if ! rustup update stable --no-self-update; then
            echo "Standard rustup update failed (e.g. deprecated components) — retrying with default profile..."
            rustup toolchain install stable --profile default --force --no-self-update || true
        fi
        if ! rustc_meets_min; then
            export RUSTUP_TOOLCHAIN="stable"
        fi
    fi
    if ! rustc_meets_min; then
        echo "error: rustc is still older than 1.100.0 ($(rustc --version 2>/dev/null))." >&2
        echo "Update Rust (e.g. 'rustup update stable' or 'brew upgrade rust') and re-run." >&2
        exit 1
    fi
fi

SCRIPT_PATH="${BASH_SOURCE[0]:-}"
REPO_ROOT=""
TEMP_CLONE=""
cleanup_temp() {
    if [[ -n "$TEMP_CLONE" && -d "$TEMP_CLONE" ]]; then
        "$SYS_RM" -rf "$TEMP_CLONE"
    fi
}
trap cleanup_temp EXIT

if [[ -n "$SCRIPT_PATH" ]]; then
    CANDIDATE="$(cd "$(dirname "$SCRIPT_PATH")" 2>/dev/null && pwd || true)"
    if [[ -n "$CANDIDATE" && -f "$CANDIDATE/Cargo.toml" ]]; then
        REPO_ROOT="$CANDIDATE"
    fi
fi

if [[ -z "$REPO_ROOT" && -f "$PWD/Cargo.toml" ]] && grep -q 'apps/sodium-terminal' "$PWD/Cargo.toml" 2>/dev/null; then
    REPO_ROOT="$PWD"
fi

if [[ -z "$REPO_ROOT" ]]; then
    TEMP_CLONE="$(mktemp -d "${TMPDIR:-/tmp}/sodium-install.XXXXXX")"
    echo "Downloading sodium source from GitHub (Hexadecimall/sodium)..."
    if command -v git >/dev/null 2>&1; then
        git clone --depth 1 https://github.com/Hexadecimall/sodium.git "$TEMP_CLONE/sodium"
        REPO_ROOT="$TEMP_CLONE/sodium"
    elif command -v curl >/dev/null 2>&1 && command -v tar >/dev/null 2>&1; then
        curl -fsSL https://github.com/Hexadecimall/sodium/archive/refs/heads/main.tar.gz | tar -xz -C "$TEMP_CLONE"
        REPO_ROOT="$TEMP_CLONE/sodium-main"
    else
        echo "error: Cargo.toml not found locally and neither git nor curl+tar is available to fetch sodium." >&2
        exit 1
    fi
fi

OS="$(uname -s)"

is_writable() {
    local dir="$1"
    mkdir -p "$dir" 2>/dev/null || return 1
    local probe="$dir/.sodium-write-test-$$"
    ( : > "$probe" ) 2>/dev/null || return 1
    "$SYS_RM" -f "$probe"
    return 0
}

if [[ "${EUID:-$(id -u)}" -eq 0 ]]; then
    SYSTEM_WIDE=1
    echo "Running as root — installing system-wide."
elif is_writable "/usr/local/bin"; then
    SYSTEM_WIDE=1
    echo "/usr/local is writable for your account — installing system-wide (no sudo needed)."
else
    SYSTEM_WIDE=0
    echo "/usr/local isn't writable without sudo — installing just for you instead."
    echo "(Re-run with 'sudo ./install.sh' if you specifically want a system-wide install.)"
fi

if [[ "$SYSTEM_WIDE" -eq 1 ]]; then
    BIN_DIR="/usr/local/bin"
else
    BIN_DIR="$HOME/.local/bin"
fi

if [[ "$SYSTEM_WIDE" -eq 1 ]] && is_writable "/usr/local/share/applications"; then
    DESKTOP_DIR="/usr/local/share/applications"
else
    DESKTOP_DIR="$HOME/.local/share/applications"
fi

if [[ "$SYSTEM_WIDE" -eq 1 ]] && is_writable "/Applications"; then
    APPS_DIR="/Applications"
else
    APPS_DIR="$HOME/Applications"
fi

mkdir -p "$BIN_DIR"
echo
echo "Installing to $BIN_DIR"

if [[ "$TERMINAL_ONLY" -eq 1 ]]; then
    echo
    echo "Building sodium-terminal + sodium CLI (release)..."
    (cd "$REPO_ROOT" && cargo build --release --manifest-path "$REPO_ROOT/Cargo.toml" -p sodium-terminal -p sodium-cli)
    WORKSPACE_BINS=("sodium-terminal" "sodium")
else
    echo
    echo "Building sodium (release, whole workspace)..."
    (cd "$REPO_ROOT" && cargo build --release --manifest-path "$REPO_ROOT/Cargo.toml" --workspace)
    WORKSPACE_BINS=("sodium-terminal" "sodium" "ls" "cat" "pwd" "echo" "cp" "mv" "rm")
fi

RELEASE_DIR="$REPO_ROOT/target/release"
if [[ ! -d "$RELEASE_DIR" ]]; then
    echo "error: $RELEASE_DIR not found — did the build succeed?" >&2
    exit 1
fi

TERMINAL_BIN="$BIN_DIR/sodium-terminal"
if [[ -x "$TERMINAL_BIN" ]]; then
    "$TERMINAL_BIN" --quit >/dev/null 2>&1 || true
    sleep 0.2
fi

echo
echo "Installing binaries to $BIN_DIR ..."
found_any=0
for name in "${WORKSPACE_BINS[@]}"; do
    src="$RELEASE_DIR/$name"
    [[ -f "$src" && -x "$src" ]] || continue
    "$SYS_CP" -f "$src" "$BIN_DIR/$name"
    chmod 755 "$BIN_DIR/$name"
    echo "  + $name"
    found_any=1
done
if [[ "$found_any" -eq 0 ]]; then
    echo "error: no expected executables found in $RELEASE_DIR" >&2
    exit 1
fi

# Ensure `sodium` CLI is present (native binary installed above, or symlink fallback).
if [[ ! -x "$BIN_DIR/sodium" && -x "$TERMINAL_BIN" ]]; then
    ln -sf "$TERMINAL_BIN" "$BIN_DIR/sodium"
    echo "  + sodium -> sodium-terminal"
fi

# --- PATH (best-effort: append to the user's shell rc if not already there) ---
if [[ "$SYSTEM_WIDE" -eq 0 ]]; then
    case ":$PATH:" in
        *":$BIN_DIR:"*) ;;
        *)
            RC_FILE="$HOME/.bashrc"
            [[ -n "${ZSH_VERSION:-}" || "${SHELL:-}" == *zsh ]] && RC_FILE="$HOME/.zshrc"
            LINE="export PATH=\"$BIN_DIR:\$PATH\""
            if ! grep -qF "$LINE" "$RC_FILE" 2>/dev/null; then
                echo "" >> "$RC_FILE"
                echo "# Added by sodium's install.sh" >> "$RC_FILE"
                echo "$LINE" >> "$RC_FILE"
                echo
                echo "Added $BIN_DIR to PATH in $RC_FILE — restart your shell (or source $RC_FILE)."
            fi
            ;;
    esac
fi

LOGO_PNG="$REPO_ROOT/assets/logo.png"

if [[ "$OS" == "Linux" && -x "$TERMINAL_BIN" ]]; then
    echo
    echo "Installing .desktop entry..."
    mkdir -p "$DESKTOP_DIR"
    ICON_LINE=""
    if [[ -f "$LOGO_PNG" ]]; then
        ICON_DIR="$(dirname "$DESKTOP_DIR")/icons/hicolor/512x512/apps"
        mkdir -p "$ICON_DIR"
        "$SYS_CP" -f "$LOGO_PNG" "$ICON_DIR/sodium-terminal.png"
        ICON_LINE="Icon=sodium-terminal"
    fi
    cat > "$DESKTOP_DIR/sodium-terminal.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Sodium
GenericName=Terminal
Comment=GPU-accelerated native terminal
Exec=$TERMINAL_BIN
TryExec=$TERMINAL_BIN
Terminal=false
Categories=System;TerminalEmulator;
StartupWMClass=sodium-terminal
Actions=new-window;dropdown;
$ICON_LINE

[Desktop Action new-window]
Name=New Window
Exec=$TERMINAL_BIN

[Desktop Action dropdown]
Name=Toggle Quick Dropdown
Exec=$TERMINAL_BIN --toggle-dropdown
EOF
    command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$DESKTOP_DIR" 2>/dev/null || true
    echo "  'Sodium' should now show up in your app launcher."
elif [[ "$OS" == "Darwin" && -x "$TERMINAL_BIN" ]]; then
    echo
    echo "Installing $APPS_DIR/Sodium.app so Spotlight can find it..."
    APP_BUNDLE="$APPS_DIR/Sodium.app"
    mkdir -p "$APP_BUNDLE/Contents/MacOS" "$APP_BUNDLE/Contents/Resources"
    "$SYS_CP" -f "$TERMINAL_BIN" "$APP_BUNDLE/Contents/MacOS/sodium-terminal"
    chmod 755 "$APP_BUNDLE/Contents/MacOS/sodium-terminal"

    if [[ -f "$LOGO_PNG" ]] && command -v sips >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
        ICONSET="$(mktemp -d)/sodium.iconset"
        mkdir -p "$ICONSET"
        for sz in 16 32 128 256 512; do
            sips -z "$sz" "$sz" "$LOGO_PNG" --out "$ICONSET/icon_${sz}x${sz}.png" >/dev/null 2>&1
            sz2=$((sz * 2))
            sips -z "$sz2" "$sz2" "$LOGO_PNG" --out "$ICONSET/icon_${sz}x${sz}@2x.png" >/dev/null 2>&1 || true
        done
        iconutil -c icns "$ICONSET" -o "$APP_BUNDLE/Contents/Resources/sodium.icns" 2>/dev/null || true
    fi

    ICON_KEY=""
    [[ -f "$APP_BUNDLE/Contents/Resources/sodium.icns" ]] && \
        ICON_KEY="    <key>CFBundleIconFile</key><string>sodium.icns</string>"

    cat > "$APP_BUNDLE/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Sodium</string>
    <key>CFBundleDisplayName</key><string>Sodium</string>
    <key>CFBundleExecutable</key><string>sodium-terminal</string>
    <key>CFBundleIdentifier</key><string>dev.sodium.terminal</string>
    <key>CFBundleVersion</key><string>0.1.0</string>
    <key>CFBundleShortVersionString</key><string>0.1.0</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>NSHighResolutionCapable</key><true/>
$ICON_KEY
</dict>
</plist>
EOF
    echo "  Spotlight-search 'Sodium' to launch it."
fi

if [[ "$LAUNCH" -eq 1 && -x "$TERMINAL_BIN" ]]; then
    echo
    echo "Launching Sodium..."
    if [[ "$OS" == "Darwin" && -d "$APPS_DIR/Sodium.app" ]]; then
        open "$APPS_DIR/Sodium.app"
    else
        nohup "$TERMINAL_BIN" >/dev/null 2>&1 &
    fi
fi

echo
echo "Done."
