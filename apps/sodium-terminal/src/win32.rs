//! Windows-specific window management:
//! - Preserving `ZBID_UIACCESS` on GPUI `WindowKind::PopUp` windows while
//!   restoring taskbar presence (`WS_EX_APPWINDOW`) and resize/minimize styles.
//! - Live `Always on Top` toggling (`SetWindowPos`).
//! - Hardware-anti-aliased Win11 corners (`DWMWCP_ROUND`) + OS-level polygon
//!   shaping (`SetWindowRgn` with proper `DeleteObject` error cleanup).
//! - Real Acrylic / Mica / Mica Alt backdrops on both Native and Frameless
//!   windows (`DWMWA_SYSTEMBACKDROP_TYPE` + `SetWindowCompositionAttribute`).
//! - Foreground-aware, repeat-filtered global `WH_KEYBOARD_LL` hook for
//!   `Win+T`, `Win+W`, and a customizable Quick Dropdown hotkey (default `Alt+\``).

use crate::config::{WindowBackdrop, WindowShape};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizeEdge {
    Left,
    Right,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[cfg(windows)]
pub mod winkey {
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU8, Ordering};
    use std::sync::Mutex;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetWindowsHookExW(
            id_hook: i32,
            lpfn: unsafe extern "system" fn(i32, usize, isize) -> isize,
            hmod: isize,
            dw_thread_id: u32,
        ) -> isize;
        fn UnhookWindowsHookEx(hhk: isize) -> i32;
        fn CallNextHookEx(hhk: isize, ncode: i32, wparam: usize, lparam: isize) -> isize;
        fn GetAsyncKeyState(vkey: i32) -> i16;
        fn GetForegroundWindow() -> isize;
    }

    const WH_KEYBOARD_LL: i32 = 13;
    const WM_KEYDOWN: usize = 0x0100;
    const WM_KEYUP: usize = 0x0101;
    const WM_SYSKEYDOWN: usize = 0x0104;
    const WM_SYSKEYUP: usize = 0x0105;

    const VK_SHIFT: i32 = 0x10;
    const VK_CONTROL: i32 = 0x11;
    const VK_MENU: i32 = 0x12;
    const VK_LWIN: i32 = 0x5B;
    const VK_RWIN: i32 = 0x5C;
    const VK_T: i32 = 0x54;
    const VK_W: i32 = 0x57;
    const VK_OEM_3: i32 = 0xC0; // ` / ~ key

    const MOD_ALT: u8 = 1 << 0;
    const MOD_CTRL: u8 = 1 << 1;
    const MOD_SHIFT: u8 = 1 << 2;
    const MOD_WIN: u8 = 1 << 3;

    #[repr(C)]
    struct KbdllHookStruct {
        vk_code: u32,
        _scan_code: u32,
        _flags: u32,
        _time: u32,
        _extra: usize,
    }

    static HOOK_HANDLE: AtomicIsize = AtomicIsize::new(0);
    static SODIUM_HWNDS: Mutex<Vec<isize>> = Mutex::new(Vec::new());
    static WIN_T_TARGET: AtomicIsize = AtomicIsize::new(0);
    static WIN_W_TARGET: AtomicIsize = AtomicIsize::new(0);
    static DROPDOWN_PRESSED: AtomicBool = AtomicBool::new(false);

    // Configurable dropdown hotkey (default: Alt+`)
    static DROPDOWN_MODS: AtomicU8 = AtomicU8::new(MOD_ALT);
    static DROPDOWN_VK: AtomicI32 = AtomicI32::new(VK_OEM_3);

    // Held-key repeat guards (cleared on WM_KEYUP / WM_SYSKEYUP)
    static HELD_DROPDOWN: AtomicBool = AtomicBool::new(false);
    static HELD_WIN_T: AtomicBool = AtomicBool::new(false);
    static HELD_WIN_W: AtomicBool = AtomicBool::new(false);

    pub fn register_window(hwnd: isize) {
        if let Ok(mut list) = SODIUM_HWNDS.lock() {
            if !list.contains(&hwnd) {
                list.push(hwnd);
            }
        }
    }

    pub fn unregister_window(hwnd: isize) {
        if let Ok(mut list) = SODIUM_HWNDS.lock() {
            list.retain(|&h| h != hwnd);
        }
    }

    fn is_sodium_foreground() -> Option<isize> {
        let fg = unsafe { GetForegroundWindow() };
        if fg == 0 {
            return None;
        }
        let ok = SODIUM_HWNDS
            .try_lock()
            .map(|list| list.contains(&fg))
            .unwrap_or(false);
        ok.then_some(fg)
    }

    pub fn set_dropdown_hotkey(spec: &str) {
        if let Some((mods, vk)) = parse_hotkey_spec(spec) {
            DROPDOWN_MODS.store(mods, Ordering::Relaxed);
            DROPDOWN_VK.store(vk, Ordering::Relaxed);
            HELD_DROPDOWN.store(false, Ordering::Relaxed);
        }
    }

    fn parse_hotkey_spec(spec: &str) -> Option<(u8, i32)> {
        let mut mods = 0u8;
        let mut vk: Option<i32> = None;
        for raw in spec.split('+') {
            let tok = raw.trim().to_lowercase();
            match tok.as_str() {
                "alt" | "option" => mods |= MOD_ALT,
                "ctrl" | "control" => mods |= MOD_CTRL,
                "shift" => mods |= MOD_SHIFT,
                "win" | "super" | "meta" | "cmd" => mods |= MOD_WIN,
                "`" | "~" | "grave" | "backquote" => vk = Some(0xC0),
                "space" => vk = Some(0x20),
                "tab" => vk = Some(0x09),
                "enter" | "return" => vk = Some(0x0D),
                "esc" | "escape" => vk = Some(0x1B),
                "-" | "minus" => vk = Some(0xBD),
                "=" | "equal" | "plus" => vk = Some(0xBB),
                "[" => vk = Some(0xDB),
                "]" => vk = Some(0xDD),
                "\\" => vk = Some(0xDC),
                ";" => vk = Some(0xBA),
                "'" => vk = Some(0xDE),
                "," => vk = Some(0xBC),
                "." => vk = Some(0xBE),
                "/" => vk = Some(0xBF),
                "f1" => vk = Some(0x70),
                "f2" => vk = Some(0x71),
                "f3" => vk = Some(0x72),
                "f4" => vk = Some(0x73),
                "f5" => vk = Some(0x74),
                "f6" => vk = Some(0x75),
                "f7" => vk = Some(0x76),
                "f8" => vk = Some(0x77),
                "f9" => vk = Some(0x78),
                "f10" => vk = Some(0x79),
                "f11" => vk = Some(0x7A),
                "f12" => vk = Some(0x7B),
                s if s.len() == 1 => {
                    let b = s.as_bytes()[0].to_ascii_uppercase();
                    if b.is_ascii_alphanumeric() {
                        vk = Some(b as i32);
                    }
                }
                _ => {}
            }
        }
        Some((mods, vk?))
    }

    fn key_down(vk: i32) -> bool {
        unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
    }

    fn current_mods() -> u8 {
        let mut m = 0u8;
        if key_down(VK_MENU) {
            m |= MOD_ALT;
        }
        if key_down(VK_CONTROL) {
            m |= MOD_CTRL;
        }
        if key_down(VK_SHIFT) {
            m |= MOD_SHIFT;
        }
        if key_down(VK_LWIN) || key_down(VK_RWIN) {
            m |= MOD_WIN;
        }
        m
    }

    unsafe extern "system" fn hook_proc(code: i32, wparam: usize, lparam: isize) -> isize {
        if code == 0 {
            let info = unsafe { &*(lparam as *const KbdllHookStruct) };
            let vk = info.vk_code as i32;
            let dd_vk = DROPDOWN_VK.load(Ordering::Relaxed);
            let dd_mods = DROPDOWN_MODS.load(Ordering::Relaxed);

            if wparam == WM_KEYUP || wparam == WM_SYSKEYUP {
                if vk == dd_vk {
                    HELD_DROPDOWN.store(false, Ordering::Relaxed);
                }
                if vk == VK_T {
                    HELD_WIN_T.store(false, Ordering::Relaxed);
                }
                if vk == VK_W {
                    HELD_WIN_W.store(false, Ordering::Relaxed);
                }
            } else if wparam == WM_KEYDOWN || wparam == WM_SYSKEYDOWN {
                let mods = current_mods();

                // Global customizable Quick Dropdown toggle (works from any app,
                // repeat-filtered so holding doesn't oscillate!).
                if vk == dd_vk && mods == dd_mods {
                    if !HELD_DROPDOWN.swap(true, Ordering::Relaxed) {
                        DROPDOWN_PRESSED.store(true, Ordering::Relaxed);
                    }
                    return 1;
                }

                // Win+T / Win+W ONLY when a Sodium window is actually focused!
                if (vk == VK_T || vk == VK_W) && mods == MOD_WIN {
                    if let Some(fg_hwnd) = is_sodium_foreground() {
                        if vk == VK_T {
                            if !HELD_WIN_T.swap(true, Ordering::Relaxed) {
                                WIN_T_TARGET.store(fg_hwnd, Ordering::Relaxed);
                            }
                        } else if !HELD_WIN_W.swap(true, Ordering::Relaxed) {
                            WIN_W_TARGET.store(fg_hwnd, Ordering::Relaxed);
                        }
                        return 1;
                    }
                }
            }
        }
        let hhk = HOOK_HANDLE.load(Ordering::Relaxed);
        unsafe { CallNextHookEx(hhk, code, wparam, lparam) }
    }

    pub fn install(dropdown_hotkey: &str) {
        set_dropdown_hotkey(dropdown_hotkey);
        let handle = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, hook_proc, 0, 0) };
        HOOK_HANDLE.store(handle, Ordering::Relaxed);
    }

    pub fn uninstall() {
        let handle = HOOK_HANDLE.swap(0, Ordering::Relaxed);
        if handle != 0 {
            unsafe {
                UnhookWindowsHookEx(handle);
            }
        }
    }

    pub fn take_win_t_for(hwnd: isize) -> bool {
        WIN_T_TARGET
            .compare_exchange(hwnd, 0, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
    }

    pub fn take_win_w_for(hwnd: isize) -> bool {
        WIN_W_TARGET
            .compare_exchange(hwnd, 0, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
    }

    pub fn take_dropdown_toggle() -> bool {
        DROPDOWN_PRESSED.swap(false, Ordering::Relaxed)
    }
}

#[cfg(target_os = "macos")]
pub mod winkey {
    //! Native macOS global Quick Dropdown hotkey via Apple's Carbon HIToolbox
    //! (`RegisterEventHotKey` + `InstallEventHandler` on `GetApplicationEventTarget()`).
    //! Works system-wide across every app, Space, and full-screen window with
    //! ZERO Accessibility permissions required!

    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering};

    const K_EVENT_CLASS_KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
    const K_EVENT_HOT_KEY_PRESSED: u32 = 5;
    const HOTKEY_SIGNATURE: u32 = u32::from_be_bytes(*b"SODM");
    const HOTKEY_ID: u32 = 1;

    const CMD_KEY: u32 = 1 << 8;
    const SHIFT_KEY: u32 = 1 << 9;
    const OPTION_KEY: u32 = 1 << 11;
    const CONTROL_KEY: u32 = 1 << 12;

    #[repr(C)]
    struct EventTypeSpec {
        event_class: u32,
        event_kind: u32,
    }

    #[repr(C)]
    struct EventHotKeyID {
        signature: u32,
        id: u32,
    }

    type EventHandlerCallRef = *mut c_void;
    type EventRef = *mut c_void;
    type EventTargetRef = *mut c_void;
    type EventHandlerRef = *mut c_void;
    type EventHotKeyRef = *mut c_void;
    type EventHandlerProc =
        unsafe extern "C" fn(EventHandlerCallRef, EventRef, *mut c_void) -> i32;

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn GetApplicationEventTarget() -> EventTargetRef;
        fn InstallEventHandler(
            in_target: EventTargetRef,
            in_handler: EventHandlerProc,
            in_num_types: u32,
            in_list: *const EventTypeSpec,
            in_user_data: *mut c_void,
            out_ref: *mut EventHandlerRef,
        ) -> i32;
        fn RemoveEventHandler(in_handler_ref: EventHandlerRef) -> i32;
        fn RegisterEventHotKey(
            in_hot_key_code: u32,
            in_hot_key_modifiers: u32,
            in_hot_key_id: EventHotKeyID,
            in_target: EventTargetRef,
            in_options: u32,
            out_ref: *mut EventHotKeyRef,
        ) -> i32;
        fn UnregisterEventHotKey(in_hot_key: EventHotKeyRef) -> i32;
    }

    static DROPDOWN_PRESSED: AtomicBool = AtomicBool::new(false);
    static HANDLER_REF: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
    static HOTKEY_REF: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
    static REGISTERED_SPEC: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "C" fn hotkey_callback(
        _next_handler: EventHandlerCallRef,
        _event: EventRef,
        _user_data: *mut c_void,
    ) -> i32 {
        DROPDOWN_PRESSED.store(true, Ordering::Release);
        0
    }

    fn parse_mac_hotkey(spec: &str) -> Option<(u32, u32)> {
        let mut mods = 0u32;
        let mut vk: Option<u32> = None;
        for raw in spec.split('+') {
            let tok = raw.trim().to_ascii_lowercase();
            match tok.as_str() {
                "alt" | "option" | "opt" => mods |= OPTION_KEY,
                "ctrl" | "control" => mods |= CONTROL_KEY,
                "shift" => mods |= SHIFT_KEY,
                "win" | "super" | "meta" | "cmd" | "command" => mods |= CMD_KEY,
                "`" | "~" | "grave" | "backquote" | "tilde" => vk = Some(0x32),
                "space" => vk = Some(0x31),
                "tab" => vk = Some(0x30),
                "enter" | "return" => vk = Some(0x24),
                "esc" | "escape" => vk = Some(0x35),
                "-" | "minus" => vk = Some(0x1B),
                "=" | "equal" | "plus" => vk = Some(0x18),
                "[" => vk = Some(0x21),
                "]" => vk = Some(0x1E),
                "\\" => vk = Some(0x2A),
                ";" => vk = Some(0x29),
                "'" => vk = Some(0x27),
                "," => vk = Some(0x2B),
                "." => vk = Some(0x2F),
                "/" => vk = Some(0x2C),
                "f1" => vk = Some(0x7A),
                "f2" => vk = Some(0x78),
                "f3" => vk = Some(0x63),
                "f4" => vk = Some(0x76),
                "f5" => vk = Some(0x60),
                "f6" => vk = Some(0x61),
                "f7" => vk = Some(0x62),
                "f8" => vk = Some(0x64),
                "f9" => vk = Some(0x65),
                "f10" => vk = Some(0x6D),
                "f11" => vk = Some(0x67),
                "f12" => vk = Some(0x6F),
                "a" => vk = Some(0x00),
                "b" => vk = Some(0x0B),
                "c" => vk = Some(0x08),
                "d" => vk = Some(0x02),
                "e" => vk = Some(0x0E),
                "f" => vk = Some(0x03),
                "g" => vk = Some(0x05),
                "h" => vk = Some(0x04),
                "i" => vk = Some(0x22),
                "j" => vk = Some(0x26),
                "k" => vk = Some(0x28),
                "l" => vk = Some(0x25),
                "m" => vk = Some(0x2E),
                "n" => vk = Some(0x2D),
                "o" => vk = Some(0x1F),
                "p" => vk = Some(0x23),
                "q" => vk = Some(0x0C),
                "r" => vk = Some(0x0F),
                "s" => vk = Some(0x01),
                "t" => vk = Some(0x11),
                "u" => vk = Some(0x20),
                "v" => vk = Some(0x09),
                "w" => vk = Some(0x0D),
                "x" => vk = Some(0x07),
                "y" => vk = Some(0x10),
                "z" => vk = Some(0x06),
                "0" => vk = Some(0x1D),
                "1" => vk = Some(0x12),
                "2" => vk = Some(0x13),
                "3" => vk = Some(0x14),
                "4" => vk = Some(0x15),
                "5" => vk = Some(0x17),
                "6" => vk = Some(0x16),
                "7" => vk = Some(0x1A),
                "8" => vk = Some(0x1C),
                "9" => vk = Some(0x19),
                _ => {}
            }
        }
        Some((mods, vk?))
    }

    fn ensure_handler_installed() {
        if !HANDLER_REF.load(Ordering::Acquire).is_null() {
            return;
        }
        unsafe {
            let target = GetApplicationEventTarget();
            if target.is_null() {
                return;
            }
            let spec = EventTypeSpec {
                event_class: K_EVENT_CLASS_KEYBOARD,
                event_kind: K_EVENT_HOT_KEY_PRESSED,
            };
            let mut out: EventHandlerRef = std::ptr::null_mut();
            let status =
                InstallEventHandler(target, hotkey_callback, 1, &spec, std::ptr::null_mut(), &mut out);
            if status == 0 && !out.is_null() {
                HANDLER_REF.store(out, Ordering::Release);
            }
        }
    }

    pub fn register_window(_hwnd: isize) {}
    pub fn unregister_window(_hwnd: isize) {}

    pub fn set_dropdown_hotkey(spec: &str) {
        let (mods, vk) = parse_mac_hotkey(spec).unwrap_or((OPTION_KEY, 0x32));
        let packed = ((mods as usize) << 16) | (vk as usize);
        if REGISTERED_SPEC.load(Ordering::Acquire) == packed
            && !HOTKEY_REF.load(Ordering::Acquire).is_null()
        {
            return;
        }
        ensure_handler_installed();
        unsafe {
            let old = HOTKEY_REF.swap(std::ptr::null_mut(), Ordering::AcqRel);
            if !old.is_null() {
                let _ = UnregisterEventHotKey(old);
            }
            let target = GetApplicationEventTarget();
            if target.is_null() {
                return;
            }
            let id = EventHotKeyID {
                signature: HOTKEY_SIGNATURE,
                id: HOTKEY_ID,
            };
            let mut out: EventHotKeyRef = std::ptr::null_mut();
            let status = RegisterEventHotKey(vk, mods, id, target, 0, &mut out);
            if status == 0 && !out.is_null() {
                HOTKEY_REF.store(out, Ordering::Release);
                REGISTERED_SPEC.store(packed, Ordering::Release);
            }
        }
    }

    pub fn install(dropdown_hotkey: &str) {
        set_dropdown_hotkey(dropdown_hotkey);
    }

    pub fn uninstall() {
        unsafe {
            let hk = HOTKEY_REF.swap(std::ptr::null_mut(), Ordering::AcqRel);
            if !hk.is_null() {
                let _ = UnregisterEventHotKey(hk);
            }
            let h = HANDLER_REF.swap(std::ptr::null_mut(), Ordering::AcqRel);
            if !h.is_null() {
                let _ = RemoveEventHandler(h);
            }
            REGISTERED_SPEC.store(0, Ordering::Release);
        }
    }

    pub fn take_win_t_for(_hwnd: isize) -> bool {
        false
    }
    pub fn take_win_w_for(_hwnd: isize) -> bool {
        false
    }
    pub fn take_dropdown_toggle() -> bool {
        DROPDOWN_PRESSED.swap(false, Ordering::AcqRel)
    }
}

#[cfg(all(not(windows), not(target_os = "macos")))]
pub mod winkey {
    pub fn register_window(_hwnd: isize) {}
    pub fn unregister_window(_hwnd: isize) {}
    pub fn set_dropdown_hotkey(_spec: &str) {}
    pub fn install(_dropdown_hotkey: &str) {}
    pub fn uninstall() {}
    pub fn take_win_t_for(_hwnd: isize) -> bool {
        false
    }
    pub fn take_win_w_for(_hwnd: isize) -> bool {
        false
    }
    pub fn take_dropdown_toggle() -> bool {
        false
    }
}

#[cfg(windows)]
mod platform {
    use super::{WindowBackdrop, WindowShape};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    struct MonitorInfo {
        cb_size: u32,
        rc_monitor: Rect,
        rc_work: Rect,
        dw_flags: u32,
    }

    #[repr(C)]
    struct AccentPolicy {
        accent_state: u32,
        accent_flags: u32,
        gradient_color: u32,
        animation_id: u32,
    }

    #[repr(C)]
    struct WindowCompositionAttribData {
        attrib: u32,
        pv_data: *mut std::ffi::c_void,
        cb_data: usize,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
        fn SetWindowLongPtrW(hwnd: isize, index: i32, new_long: isize) -> isize;
        fn SetWindowPos(
            hwnd: isize,
            hwnd_insert_after: isize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
        fn SetWindowRgn(hwnd: isize, hrgn: isize, redraw: i32) -> i32;
        fn LoadIconW(hinstance: isize, icon_name: usize) -> isize;
        fn SendMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
        fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
        fn ReleaseCapture() -> i32;
        fn GetWindowRect(hwnd: isize, rect: *mut Rect) -> i32;
        fn GetCursorPos(pt: *mut Point) -> i32;
        fn GetAsyncKeyState(vkey: i32) -> i16;
        fn GetSystemMetrics(index: i32) -> i32;
        fn ShowWindow(hwnd: isize, cmd_show: i32) -> i32;
        fn IsWindow(hwnd: isize) -> i32;
        fn IsWindowVisible(hwnd: isize) -> i32;
        fn IsIconic(hwnd: isize) -> i32;
        fn SetForegroundWindow(hwnd: isize) -> i32;
        fn AllowSetForegroundWindow(process_id: u32) -> i32;
        fn GetForegroundWindow() -> isize;
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
        fn AttachThreadInput(id_attach: u32, id_attach_to: u32, attach: i32) -> i32;
        fn WindowFromPoint(pt: Point) -> isize;
        fn GetAncestor(hwnd: isize, flags: u32) -> isize;
        fn MonitorFromPoint(pt: Point, flags: u32) -> isize;
        fn MonitorFromWindow(hwnd: isize, flags: u32) -> isize;
        fn GetMonitorInfoW(hmonitor: isize, info: *mut MonitorInfo) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(module_name: *const u16) -> isize;
        fn GetCurrentThreadId() -> u32;
        fn GetProcAddress(hmodule: isize, proc_name: *const u8) -> *const std::ffi::c_void;
    }

    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn CreateRoundRectRgn(x1: i32, y1: i32, x2: i32, y2: i32, w: i32, h: i32) -> isize;
        fn CreatePolygonRgn(pts: *const Point, count: i32, mode: i32) -> isize;
        fn DeleteObject(ho: isize) -> i32;
    }

    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: isize,
            attribute: u32,
            pv_attribute: *const std::ffi::c_void,
            cb_attribute: u32,
        ) -> i32;
        fn DwmExtendFrameIntoClientArea(hwnd: isize, margins: *const Margins) -> i32;
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegOpenKeyExW(
            hkey: isize,
            sub_key: *const u16,
            options: u32,
            sam_desired: u32,
            result: *mut isize,
        ) -> i32;
        fn RegCreateKeyExW(
            hkey: isize,
            sub_key: *const u16,
            reserved: u32,
            class: *const u16,
            options: u32,
            sam_desired: u32,
            security_attributes: *const std::ffi::c_void,
            result: *mut isize,
            disposition: *mut u32,
        ) -> i32;
        fn RegEnumKeyExW(
            hkey: isize,
            index: u32,
            name: *mut u16,
            name_len: *mut u32,
            reserved: *mut u32,
            class: *mut u16,
            class_len: *mut u32,
            last_write_time: *mut std::ffi::c_void,
        ) -> i32;
        fn RegQueryValueExW(
            hkey: isize,
            value_name: *const u16,
            reserved: *mut u32,
            reg_type: *mut u32,
            data: *mut u8,
            data_len: *mut u32,
        ) -> i32;
        fn RegSetValueExW(
            hkey: isize,
            value_name: *const u16,
            reserved: u32,
            reg_type: u32,
            data: *const u8,
            cb_data: u32,
        ) -> i32;
        fn RegDeleteValueW(hkey: isize, value_name: *const u16) -> i32;
        fn RegDeleteTreeW(hkey: isize, sub_key: *const u16) -> i32;
        fn RegCloseKey(hkey: isize) -> i32;
    }

    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
    const KEY_READ: u32 = 0x20019;
    const KEY_WRITE: u32 = 0x20006;
    const REG_SZ: u32 = 1;
    const ERROR_SUCCESS: i32 = 0;

    fn wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn reg_read_sz(hkey: isize, value_name: &str) -> Option<String> {
        let name_w = wide_null(value_name);
        let mut reg_type = 0u32;
        let mut len = 0u32;
        unsafe {
            if RegQueryValueExW(
                hkey,
                name_w.as_ptr(),
                std::ptr::null_mut(),
                &mut reg_type,
                std::ptr::null_mut(),
                &mut len,
            ) != ERROR_SUCCESS
                || len < 2
            {
                return None;
            }
            let mut buf = vec![0u8; len as usize];
            if RegQueryValueExW(
                hkey,
                name_w.as_ptr(),
                std::ptr::null_mut(),
                &mut reg_type,
                buf.as_mut_ptr(),
                &mut len,
            ) != ERROR_SUCCESS
            {
                return None;
            }
            let u16s: Vec<u16> = buf
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            let end = u16s.iter().position(|&c| c == 0).unwrap_or(u16s.len());
            let text = String::from_utf16_lossy(&u16s[..end]).trim().to_string();
            if text.is_empty() { None } else { Some(text) }
        }
    }

    fn reg_write_sz(subkey: &str, value_name: Option<&str>, value: &str) -> Result<(), String> {
        let sub_w = wide_null(subkey);
        let val_w = wide_null(value);
        let name_w = value_name.map(wide_null);
        let mut hkey = 0isize;
        let mut disp = 0u32;
        unsafe {
            let rc = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                sub_w.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_WRITE,
                std::ptr::null(),
                &mut hkey,
                &mut disp,
            );
            if rc != ERROR_SUCCESS {
                return Err(format!("RegCreateKeyExW failed ({rc})"));
            }
            let bytes = std::slice::from_raw_parts(
                val_w.as_ptr() as *const u8,
                val_w.len() * std::mem::size_of::<u16>(),
            );
            let set_rc = RegSetValueExW(
                hkey,
                name_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
                0,
                REG_SZ,
                bytes.as_ptr(),
                bytes.len() as u32,
            );
            RegCloseKey(hkey);
            if set_rc != ERROR_SUCCESS {
                return Err(format!("RegSetValueExW failed ({set_rc})"));
            }
        }
        Ok(())
    }

    #[repr(C)]
    struct Margins {
        left: i32,
        right: i32,
        top: i32,
        bottom: i32,
    }

    const GWL_STYLE: i32 = -16;
    const GWL_EXSTYLE: i32 = -20;

    const WS_CAPTION: isize = 0x00C0_0000;
    const WS_SYSMENU: isize = 0x0008_0000;
    const WS_THICKFRAME: isize = 0x0004_0000;
    const WS_MINIMIZEBOX: isize = 0x0002_0000;
    const WS_MAXIMIZEBOX: isize = 0x0001_0000;

    const WS_EX_TOPMOST: isize = 0x0000_0008;
    const WS_EX_TOOLWINDOW: isize = 0x0000_0080;
    const WS_EX_APPWINDOW: isize = 0x0004_0000;

    const HWND_TOP: isize = 0;
    const HWND_TOPMOST: isize = -1;
    const HWND_NOTOPMOST: isize = -2;

    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_FRAMECHANGED: u32 = 0x0020;
    const ASFW_ANY: u32 = 0xFFFF_FFFF;

    const WM_SETICON: u32 = 0x0080;
    const WM_NCLBUTTONDOWN: u32 = 0x00A1;
    const HTCAPTION: usize = 2;
    const VK_LBUTTON: i32 = 0x01;
    const VK_RBUTTON: i32 = 0x02;
    const SM_SWAPBUTTON: i32 = 23;
    const GA_ROOT: u32 = 2;
    const ICON_SMALL: usize = 0;
    const ICON_BIG: usize = 1;

    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
    const DWMWA_BORDER_COLOR: u32 = 34;
    const DWMWA_CAPTION_COLOR: u32 = 35;
    const DWMWA_TEXT_COLOR: u32 = 36;
    const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
    const DWMSBT_NONE: u32 = 1;
    const DWMSBT_MAINWINDOW: u32 = 2; // Mica
    const DWMSBT_TRANSIENTWINDOW: u32 = 3; // Win11 Acrylic
    const DWMSBT_TABBEDWINDOW: u32 = 4; // Mica Alt
    const DWMWCP_DEFAULT: u32 = 0;
    const DWMWCP_DONOTROUND: u32 = 1;
    const DWMWCP_ROUND: u32 = 2;
    const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;

    const WCA_ACCENT_POLICY: u32 = 19;
    const ACCENT_DISABLED: u32 = 0;
    const ACCENT_ENABLE_TRANSPARENTGRADIENT: u32 = 2;
    const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;

    const WINDING: i32 = 2;

    fn rgb_to_colorref(c: crate::grid::Rgb) -> u32 {
        (c.0 as u32) | ((c.1 as u32) << 8) | ((c.2 as u32) << 16)
    }

    fn set_accent_policy(hwnd: isize, state: u32, gradient_abgr: u32) {
        type SetWcaFn = unsafe extern "system" fn(isize, *mut WindowCompositionAttribData) -> i32;
        unsafe {
            let user32_name: Vec<u16> = "user32.dll\0".encode_utf16().collect();
            let hmod = GetModuleHandleW(user32_name.as_ptr());
            if hmod == 0 {
                return;
            }
            let proc = GetProcAddress(hmod, b"SetWindowCompositionAttribute\0".as_ptr());
            if proc.is_null() {
                return;
            }
            let func: SetWcaFn = std::mem::transmute(proc);
            // Match GPUI's DirectComposition rules on Windows 11:
            // - ACCENT_ENABLE_ACRYLICBLURBEHIND (4) uses accent_flags = 0 and alpha >= 1.
            // - ACCENT_ENABLE_TRANSPARENTGRADIENT (2) uses accent_flags = 2.
            let abgr = if state == ACCENT_ENABLE_ACRYLICBLURBEHIND && (gradient_abgr >> 24) == 0 {
                gradient_abgr | (1 << 24)
            } else {
                gradient_abgr
            };
            let mut policy = AccentPolicy {
                accent_state: state,
                accent_flags: if state == ACCENT_ENABLE_TRANSPARENTGRADIENT { 2 } else { 0 },
                gradient_color: abgr,
                animation_id: 0,
            };
            let mut data = WindowCompositionAttribData {
                attrib: WCA_ACCENT_POLICY,
                pv_data: &mut policy as *mut _ as *mut _,
                cb_data: std::mem::size_of::<AccentPolicy>(),
            };
            func(hwnd, &mut data);
        }
    }

    pub fn extract_hwnd(window: &gpui::Window) -> Option<isize> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        match handle.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
            _ => None,
        }
    }

    pub fn init_window(
        hwnd: isize,
        always_on_top: bool,
        native_frame: bool,
        show_in_taskbar: bool,
    ) {
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let new_ex = if show_in_taskbar {
                (ex & !WS_EX_TOOLWINDOW) | WS_EX_APPWINDOW
            } else {
                (ex & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW
            };
            if new_ex != ex {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_ex);
            }

            let dark: u32 = 1;
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark as *const _ as *const _,
                std::mem::size_of::<u32>() as u32,
            );

            set_native_frame(hwnd, native_frame);

            let hinst = GetModuleHandleW(std::ptr::null());
            let icon = LoadIconW(hinst, 1);
            if icon != 0 {
                SendMessageW(hwnd, WM_SETICON, ICON_SMALL, icon);
                SendMessageW(hwnd, WM_SETICON, ICON_BIG, icon);
            }

            set_always_on_top(hwnd, always_on_top);
        }
    }

    pub fn set_native_frame(hwnd: isize, native_frame: bool) {
        set_frame_flags(hwnd, native_frame, native_frame);
    }

    /// Dynamically toggles real native Windows 11 chrome (`WS_CAPTION` titlebar
    /// and/or `WS_THICKFRAME`) without recreating the HWND (preserving `ZBID_UIACCESS`).
    pub fn set_frame_flags(hwnd: isize, show_caption: bool, show_thickframe: bool) {
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
            let mut new_style =
                (style & !(WS_CAPTION | WS_THICKFRAME)) | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;
            if show_caption {
                new_style |= WS_CAPTION;
            }
            if show_thickframe {
                new_style |= WS_THICKFRAME;
            }
            if new_style != style {
                SetWindowLongPtrW(hwnd, GWL_STYLE, new_style);
            }

            if show_caption || show_thickframe {
                let corner_pref = DWMWCP_DEFAULT;
                DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    &corner_pref as *const _ as *const _,
                    std::mem::size_of::<u32>() as u32,
                );
                SetWindowRgn(hwnd, 0, 1);
            }

            SetWindowPos(
                hwnd,
                0,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_NOZORDER,
            );
        }
    }

    pub fn set_always_on_top(hwnd: isize, always_on_top: bool) {
        let insert_after = if always_on_top {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        unsafe {
            SetWindowPos(
                hwnd,
                insert_after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }

    /// Applies smooth hardware-anti-aliased Win11 corners (`DWMWCP_ROUND`) for
    /// `Rounded` windows (fixing the 1-bit `SetWindowRgn` corner bite AND letting
    /// Acrylic/Mica/MicaAlt DWM blur render properly!), pure GPU SDF transparency
    /// on `Transparent` rounded shapes, and GDI polygon regions only for custom
    /// geometric silhouettes (`Chamfered`, `Notched`, or opaque `Soft`/`Pill`).
    pub fn apply_window_shape(
        hwnd: isize,
        shape: WindowShape,
        backdrop: WindowBackdrop,
        corner_radius: f32,
        width_px: i32,
        height_px: i32,
        is_fullscreen: bool,
    ) {
        if width_px <= 4 || height_px <= 4 {
            return;
        }
        unsafe {
            let set_corner_pref = |pref: u32| {
                DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    &pref as *const _ as *const _,
                    std::mem::size_of::<u32>() as u32,
                );
            };

            if is_fullscreen || shape == WindowShape::Native {
                SetWindowRgn(hwnd, 0, 1);
                set_corner_pref(if is_fullscreen {
                    DWMWCP_DONOTROUND
                } else {
                    DWMWCP_DEFAULT
                });
                return;
            }

            if shape == WindowShape::Sharp && corner_radius <= 0.5 {
                SetWindowRgn(hwnd, 0, 1);
                set_corner_pref(DWMWCP_DONOTROUND);
                return;
            }

            // `Rounded` uses Windows 11's native hardware-anti-aliased DWM corners
            // (zero jagged 1-bit clip, real Win11 drop shadow, works with Acrylic/Mica!).
            if shape == WindowShape::Rounded {
                SetWindowRgn(hwnd, 0, 1);
                set_corner_pref(DWMWCP_ROUND);
                return;
            }

            // On Transparent / Acrylic / Mica / MicaAlt windows, GPUI's GPU SDF
            // `.rounded(corner_r)` draws silky anti-aliased corners without
            // needing a jagged 1-bit GDI region (which also kills DWM blur!).
            let uses_alpha_surface = backdrop != WindowBackdrop::Opaque;
            if uses_alpha_surface && matches!(shape, WindowShape::Soft | WindowShape::Pill) {
                SetWindowRgn(hwnd, 0, 1);
                set_corner_pref(DWMWCP_ROUND);
                return;
            }

            set_corner_pref(DWMWCP_DONOTROUND);
            let hrgn = match shape {
                WindowShape::Native | WindowShape::Sharp | WindowShape::Rounded => 0,
                WindowShape::Soft | WindowShape::Pill => {
                    let r = (corner_radius.round() as i32)
                        .max(0)
                        .min(width_px / 2)
                        .min(height_px / 2);
                    if r <= 0 {
                        0
                    } else {
                        CreateRoundRectRgn(0, 0, width_px + 1, height_px + 1, r * 2, r * 2)
                    }
                }
                WindowShape::Chamfered => {
                    let cut = (corner_radius.round() as i32)
                        .max(8)
                        .min(width_px / 4)
                        .min(height_px / 4);
                    let pts = [
                        Point { x: cut, y: 0 },
                        Point { x: width_px - cut, y: 0 },
                        Point { x: width_px, y: cut },
                        Point { x: width_px, y: height_px - cut },
                        Point { x: width_px - cut, y: height_px },
                        Point { x: cut, y: height_px },
                        Point { x: 0, y: height_px - cut },
                        Point { x: 0, y: cut },
                    ];
                    CreatePolygonRgn(pts.as_ptr(), pts.len() as i32, WINDING)
                }
                WindowShape::Notched => {
                    let big = (corner_radius.round() as i32)
                        .max(14)
                        .min(width_px / 5)
                        .min(height_px / 5);
                    let sm = (big / 2).max(6);
                    let pts = [
                        Point { x: sm, y: 0 },
                        Point { x: width_px - big, y: 0 },
                        Point { x: width_px, y: big },
                        Point { x: width_px, y: height_px - sm },
                        Point { x: width_px - sm, y: height_px },
                        Point { x: big, y: height_px },
                        Point { x: 0, y: height_px - big },
                        Point { x: 0, y: sm },
                    ];
                    CreatePolygonRgn(pts.as_ptr(), pts.len() as i32, WINDING)
                }
            };

            if hrgn != 0 {
                // Windows only takes ownership of `hrgn` when SetWindowRgn succeeds.
                if SetWindowRgn(hwnd, hrgn, 1) == 0 {
                    DeleteObject(hrgn);
                }
            } else {
                SetWindowRgn(hwnd, 0, 1);
            }
        }
    }

    /// Begins a native Windows drag-move (including Windows Snap support) on a
    /// frameless window by handing off to `WM_NCLBUTTONDOWN` / `HTCAPTION`.
    pub fn start_native_drag(hwnd: isize) {
        unsafe {
            let mut pt = Point { x: 0, y: 0 };
            let _ = GetCursorPos(&mut pt);
            let lparam = ((pt.y as i16 as u16 as usize) << 16) | (pt.x as i16 as u16 as usize);
            ReleaseCapture();
            PostMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION, lparam as isize);
        }
    }

    pub fn get_window_rect(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
        let mut r = Rect { left: 0, top: 0, right: 0, bottom: 0 };
        let ok = unsafe { GetWindowRect(hwnd, &mut r) };
        if ok != 0 {
            Some((r.left, r.top, r.right, r.bottom))
        } else {
            None
        }
    }

    pub fn get_cursor_pos() -> Option<(i32, i32)> {
        let mut pt = Point { x: 0, y: 0 };
        let ok = unsafe { GetCursorPos(&mut pt) };
        if ok != 0 { Some((pt.x, pt.y)) } else { None }
    }

    /// Checks whether the cursor is directly over `hwnd` (not occluded by
    /// another window in front of Sodium!).
    pub fn is_cursor_over_hwnd(hwnd: isize) -> bool {
        let mut pt = Point { x: 0, y: 0 };
        unsafe {
            if GetCursorPos(&mut pt) == 0 {
                return false;
            }
            let hit = WindowFromPoint(pt);
            if hit == 0 {
                return false;
            }
            hit == hwnd || GetAncestor(hit, GA_ROOT) == hwnd
        }
    }

    pub fn is_left_mouse_down() -> bool {
        unsafe {
            let vk = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
                VK_RBUTTON
            } else {
                VK_LBUTTON
            };
            (GetAsyncKeyState(vk) as u16 & 0x8000) != 0
        }
    }

    /// Applies real Windows 11 Acrylic / Mica / Mica Alt backdrops on BOTH
    /// Native and Frameless GPUI (DirectComposition) windows:
    /// - `Opaque`: disables accent & DWM backdrop.
    /// - `Transparent`: enables `ACCENT_ENABLE_TRANSPARENTGRADIENT` (clean alpha).
    /// - `Acrylic` (`Blurred`): native `DWMSBT_TRANSIENTWINDOW` on framed windows
    ///   and `ACCENT_ENABLE_ACRYLICBLURBEHIND` (`accent_flags = 0`) on frameless
    ///   windows (real live frosted Gaussian blur on both!).
    /// - `Mica` / `MicaAlt`: real Win11 `DWMSBT_MAINWINDOW` / `DWMSBT_TABBEDWINDOW`
    ///   on framed windows, and soft frosted `ACCENT_ENABLE_ACRYLICBLURBEHIND`
    ///   on frameless windows (since Win11 DWM ignores `DWMSBT_MAINWINDOW` when
    ///   `WS_CAPTION` is stripped).
    pub fn apply_backdrop(
        hwnd: isize,
        backdrop: WindowBackdrop,
        native_frame: bool,
        tint: crate::grid::Rgb,
        opacity: f32,
    ) {
        let _ = opacity;
        unsafe {
            match backdrop {
                WindowBackdrop::Opaque => {
                    set_accent_policy(hwnd, ACCENT_DISABLED, 0);
                    let sb = DWMSBT_NONE;
                    let margins = Margins { left: 0, right: 0, top: 0, bottom: 0 };
                    DwmExtendFrameIntoClientArea(hwnd, &margins);
                    DwmSetWindowAttribute(
                        hwnd,
                        DWMWA_SYSTEMBACKDROP_TYPE,
                        &sb as *const _ as *const _,
                        std::mem::size_of::<u32>() as u32,
                    );
                }
                WindowBackdrop::Transparent => {
                    let sb = DWMSBT_NONE;
                    let margins = Margins { left: 0, right: 0, top: 0, bottom: 0 };
                    DwmExtendFrameIntoClientArea(hwnd, &margins);
                    DwmSetWindowAttribute(
                        hwnd,
                        DWMWA_SYSTEMBACKDROP_TYPE,
                        &sb as *const _ as *const _,
                        std::mem::size_of::<u32>() as u32,
                    );
                    set_accent_policy(hwnd, ACCENT_ENABLE_TRANSPARENTGRADIENT, 0);
                }
                WindowBackdrop::Blurred => {
                    let margins = Margins { left: -1, right: -1, top: -1, bottom: -1 };
                    DwmExtendFrameIntoClientArea(hwnd, &margins);
                    if native_frame {
                        set_accent_policy(hwnd, ACCENT_DISABLED, 0);
                        let sb = DWMSBT_TRANSIENTWINDOW;
                        DwmSetWindowAttribute(
                            hwnd,
                            DWMWA_SYSTEMBACKDROP_TYPE,
                            &sb as *const _ as *const _,
                            std::mem::size_of::<u32>() as u32,
                        );
                    } else {
                        let sb = DWMSBT_NONE;
                        DwmSetWindowAttribute(
                            hwnd,
                            DWMWA_SYSTEMBACKDROP_TYPE,
                            &sb as *const _ as *const _,
                            std::mem::size_of::<u32>() as u32,
                        );
                        // alpha = 1 lets pure Windows Acrylic Gaussian blur run underneath
                        // while GPUI's `root_bg` applies the exact theme color & opacity.
                        let abgr = (1u32 << 24)
                            | ((tint.2 as u32) << 16)
                            | ((tint.1 as u32) << 8)
                            | (tint.0 as u32);
                        set_accent_policy(hwnd, ACCENT_ENABLE_ACRYLICBLURBEHIND, abgr);
                    }
                }
                WindowBackdrop::Mica | WindowBackdrop::MicaAlt => {
                    let margins = Margins { left: -1, right: -1, top: -1, bottom: -1 };
                    DwmExtendFrameIntoClientArea(hwnd, &margins);
                    if native_frame {
                        set_accent_policy(hwnd, ACCENT_DISABLED, 0);
                        let sb = if backdrop == WindowBackdrop::Mica {
                            DWMSBT_MAINWINDOW
                        } else {
                            DWMSBT_TABBEDWINDOW
                        };
                        DwmSetWindowAttribute(
                            hwnd,
                            DWMWA_SYSTEMBACKDROP_TYPE,
                            &sb as *const _ as *const _,
                            std::mem::size_of::<u32>() as u32,
                        );
                    } else {
                        // Frameless windows lack `WS_CAPTION`, so DWM skips
                        // `DWMSBT_MAINWINDOW`/`DWMSBT_TABBEDWINDOW` — use frosted
                        // Acrylic tint so Frameless Mica / Mica Alt still blur cleanly.
                        let sb = DWMSBT_NONE;
                        DwmSetWindowAttribute(
                            hwnd,
                            DWMWA_SYSTEMBACKDROP_TYPE,
                            &sb as *const _ as *const _,
                            std::mem::size_of::<u32>() as u32,
                        );
                        let frost_alpha = if backdrop == WindowBackdrop::Mica {
                            0x52u32
                        } else {
                            0x88u32
                        };
                        let abgr = (frost_alpha << 24)
                            | ((tint.2 as u32) << 16)
                            | ((tint.1 as u32) << 8)
                            | (tint.0 as u32);
                        set_accent_policy(hwnd, ACCENT_ENABLE_ACRYLICBLURBEHIND, abgr);
                    }
                }
            }
        }
    }

    /// Syncs the native Windows 11 titlebar background, title text, and DWM
    /// border color directly with the active Sodium theme (always matching
    /// `theme.background` so the titlebar never turns mismatched pitch-black!).
    pub fn sync_dwm_colors(hwnd: isize, theme: &crate::config::Theme, native_frame: bool) {
        let caption_col = rgb_to_colorref(theme.background);
        let text_col = rgb_to_colorref(theme.foreground);
        let border_col = if !native_frame {
            DWMWA_COLOR_NONE
        } else {
            match theme.border_style {
                crate::config::BorderStyle::Hidden => DWMWA_COLOR_NONE,
                crate::config::BorderStyle::Subtle => {
                    rgb_to_colorref(theme.background.blend(theme.foreground, 0.18))
                }
                crate::config::BorderStyle::Accent | crate::config::BorderStyle::Glow => {
                    rgb_to_colorref(theme.accent)
                }
            }
        };
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_CAPTION_COLOR,
                &caption_col as *const _ as *const _,
                std::mem::size_of::<u32>() as u32,
            );
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_TEXT_COLOR,
                &text_col as *const _ as *const _,
                std::mem::size_of::<u32>() as u32,
            );
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                &border_col as *const _ as *const _,
                std::mem::size_of::<u32>() as u32,
            );
        }
    }

    pub fn set_window_rect(hwnd: isize, x: i32, y: i32, w: i32, h: i32) {
        unsafe {
            SetWindowPos(
                hwnd,
                0,
                x,
                y,
                w.max(360),
                h.max(220),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    pub fn get_foreground_window() -> Option<isize> {
        let fg = unsafe { GetForegroundWindow() };
        if fg != 0 { Some(fg) } else { None }
    }

    /// Reliably shows and focuses `hwnd` WITHOUT disturbing the Z-order of the
    /// previously foreground window (e.g. a window spawned from the CLI):
    /// - Calls `AllowSetForegroundWindow(ASFW_ANY)` so GUI apps launched from
    ///   Sodium's CLI can always come to the front cleanly.
    /// - Tries direct `SetWindowPos(..., SWP_SHOWWINDOW)` + `SetForegroundWindow`
    ///   first (succeeds natively under `uiAccess="true"` without `AttachThreadInput`).
    /// - Falls back to `AttachThreadInput` only if Windows foreground lock rejects it,
    ///   and pins `prev` at `HWND_TOP` of the normal band (`SWP_NOACTIVATE`) when
    ///   showing a topmost dropdown so `prev` NEVER drops behind every other window!
    pub fn show_and_focus(hwnd: isize, is_topmost: bool) {
        const SW_SHOW: i32 = 5;
        unsafe {
            let prev = GetForegroundWindow();
            AllowSetForegroundWindow(ASFW_ANY);

            // MUST call `ShowWindow(SW_SHOW)` (not just `SetWindowPos(SWP_SHOWWINDOW)`)
            // so Windows sends `WM_SHOWWINDOW`, waking GPUI's `DrawCoordinator` to
            // paint immediately instead of staying stuck on a blank hidden surface!
            ShowWindow(hwnd, SW_SHOW);

            let insert_after = if is_topmost { HWND_TOPMOST } else { HWND_TOP };
            SetWindowPos(
                hwnd,
                insert_after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            SetForegroundWindow(hwnd);

            if GetForegroundWindow() != hwnd {
                let cur_tid = GetCurrentThreadId();
                let fg_tid = if prev != 0 {
                    GetWindowThreadProcessId(prev, std::ptr::null_mut())
                } else {
                    0
                };
                let attached = fg_tid != 0
                    && fg_tid != cur_tid
                    && AttachThreadInput(cur_tid, fg_tid, 1) != 0;
                SetForegroundWindow(hwnd);
                if attached {
                    AttachThreadInput(cur_tid, fg_tid, 0);
                }
            }

            // Guarantee the previously-active non-topmost window stays right
            // below the topmost dropdown instead of getting buried behind all
            // other windows on the desktop!
            if is_topmost
                && prev != 0
                && prev != hwnd
                && IsWindow(prev) != 0
                && IsWindowVisible(prev) != 0
                && IsIconic(prev) == 0
                && (GetWindowLongPtrW(prev, GWL_EXSTYLE) & WS_EX_TOPMOST) == 0
            {
                SetWindowPos(
                    prev,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }

    pub fn hide_window_and_restore(hwnd: isize, prev: Option<isize>) {
        const SW_HIDE: i32 = 0;
        unsafe {
            let was_fg = GetForegroundWindow() == hwnd;
            ShowWindow(hwnd, SW_HIDE);
            if was_fg {
                if let Some(p) = prev {
                    if p != 0
                        && p != hwnd
                        && IsWindow(p) != 0
                        && IsWindowVisible(p) != 0
                        && IsIconic(p) == 0
                    {
                        SetForegroundWindow(p);
                    }
                }
            }
        }
    }

    pub fn is_window_visible(hwnd: isize) -> bool {
        unsafe { IsWindowVisible(hwnd) != 0 }
    }

    pub fn is_foreground_window(hwnd: isize) -> bool {
        unsafe { GetForegroundWindow() == hwnd }
    }

    fn work_area_from_monitor(hmon: isize) -> Option<(i32, i32, i32, i32)> {
        if hmon == 0 {
            return None;
        }
        let mut info = MonitorInfo {
            cb_size: std::mem::size_of::<MonitorInfo>() as u32,
            rc_monitor: Rect { left: 0, top: 0, right: 0, bottom: 0 },
            rc_work: Rect { left: 0, top: 0, right: 0, bottom: 0 },
            dw_flags: 0,
        };
        if unsafe { GetMonitorInfoW(hmon, &mut info) } != 0 {
            let r = info.rc_work;
            Some((r.left, r.top, r.right, r.bottom))
        } else {
            None
        }
    }

    pub fn monitor_work_area_at_cursor() -> Option<(i32, i32, i32, i32)> {
        const MONITOR_DEFAULTTONEAREST: u32 = 2;
        let mut pt = Point { x: 0, y: 0 };
        unsafe {
            let _ = GetCursorPos(&mut pt);
            work_area_from_monitor(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST))
        }
    }

    pub fn monitor_work_area_for_hwnd(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
        const MONITOR_DEFAULTTONEAREST: u32 = 2;
        unsafe { work_area_from_monitor(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)) }
    }

    /// Reads installed WSL distributions straight from the Windows Registry
    /// (`HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss`) — zero subprocess
    /// spawn, zero console flash, <0.2ms instant discovery!
    pub fn list_wsl_distros() -> Vec<String> {
        let base = wide_null(r"Software\Microsoft\Windows\CurrentVersion\Lxss");
        let mut root = 0isize;
        let mut out = Vec::new();
        unsafe {
            if RegOpenKeyExW(HKEY_CURRENT_USER, base.as_ptr(), 0, KEY_READ, &mut root)
                != ERROR_SUCCESS
            {
                return out;
            }
            let mut idx = 0u32;
            loop {
                let mut name_buf = [0u16; 256];
                let mut name_len = name_buf.len() as u32;
                let rc = RegEnumKeyExW(
                    root,
                    idx,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                );
                if rc != ERROR_SUCCESS {
                    break;
                }
                idx += 1;
                let mut sub = 0isize;
                if RegOpenKeyExW(root, name_buf.as_ptr(), 0, KEY_READ, &mut sub) == ERROR_SUCCESS {
                    if let Some(distro) = reg_read_sz(sub, "DistributionName") {
                        let lower = distro.to_ascii_lowercase();
                        if !lower.starts_with("docker-desktop") && !out.iter().any(|d| d == &distro)
                        {
                            out.push(distro);
                        }
                    }
                    RegCloseKey(sub);
                }
            }
            RegCloseKey(root);
        }
        out.sort_by(|a, b| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()));
        out
    }

    const EXPLORER_BG_KEY: &str = r"Software\Classes\Directory\Background\shell\Sodium";
    const EXPLORER_DIR_KEY: &str = r"Software\Classes\Directory\shell\Sodium";
    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

    pub fn is_explorer_menu_installed() -> bool {
        let sub = wide_null(EXPLORER_BG_KEY);
        let mut hkey = 0isize;
        unsafe {
            if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_READ, &mut hkey)
                == ERROR_SUCCESS
            {
                RegCloseKey(hkey);
                true
            } else {
                false
            }
        }
    }

    pub fn set_explorer_menu(
        enable: bool,
        exe_path: &str,
        icon_path: Option<&str>,
    ) -> Result<(), String> {
        if enable {
            let cmd = format!("\"{exe_path}\" --dir \"%V\"");
            let icon = icon_path.unwrap_or(exe_path);
            for base in [EXPLORER_BG_KEY, EXPLORER_DIR_KEY] {
                reg_write_sz(base, None, "Open in Sodium")?;
                reg_write_sz(base, Some("Icon"), icon)?;
                reg_write_sz(&format!(r"{base}\command"), None, &cmd)?;
            }
        } else {
            unsafe {
                for base in [EXPLORER_BG_KEY, EXPLORER_DIR_KEY] {
                    let sub_w = wide_null(base);
                    let _ = RegDeleteTreeW(HKEY_CURRENT_USER, sub_w.as_ptr());
                }
            }
        }
        Ok(())
    }

    pub fn is_run_at_startup_enabled() -> bool {
        let sub = wide_null(RUN_KEY);
        let mut hkey = 0isize;
        unsafe {
            if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_READ, &mut hkey)
                != ERROR_SUCCESS
            {
                return false;
            }
            let present = reg_read_sz(hkey, "Sodium").is_some();
            RegCloseKey(hkey);
            present
        }
    }

    pub fn set_run_at_startup(enable: bool, exe_path: &str) -> Result<(), String> {
        if enable {
            reg_write_sz(RUN_KEY, Some("Sodium"), &format!("\"{exe_path}\" --background"))
        } else {
            let sub = wide_null(RUN_KEY);
            let name = wide_null("Sodium");
            let mut hkey = 0isize;
            unsafe {
                if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_WRITE, &mut hkey)
                    == ERROR_SUCCESS
                {
                    let _ = RegDeleteValueW(hkey, name.as_ptr());
                    RegCloseKey(hkey);
                }
            }
            Ok(())
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    //! Native macOS AppKit windowing (`NSWindow` level + collectionBehavior):
    //! - Keeps pinned windows (`always_on_top`) at `NSStatusWindowLevel` (25) and
    //!   Quick Dropdowns at `NSPopUpMenuWindowLevel` (101) with
    //!   `NSWindowCollectionBehaviorCanJoinAllSpaces | FullScreenAuxiliary`,
    //!   floating cleanly above normal apps, every Space, AND native full-screen apps!
    //! - Supports instant `orderFrontRegardless` / `orderOut` and smooth screen-edge
    //!   dropdown positioning via `NSScreen.visibleFrame`.

    use super::{WindowBackdrop, WindowShape};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::{c_char, c_void};

    type Id = *mut c_void;
    type Sel = *mut c_void;

    const NS_NORMAL_WINDOW_LEVEL: isize = 0;
    const NS_STATUS_WINDOW_LEVEL: isize = 25;
    const NS_POPUP_MENU_WINDOW_LEVEL: isize = 101;

    const NS_COLLECTION_CAN_JOIN_ALL_SPACES: usize = 1 << 0;
    const NS_COLLECTION_STATIONARY: usize = 1 << 4;
    const NS_COLLECTION_IGNORES_CYCLE: usize = 1 << 6;
    const NS_COLLECTION_FULL_SCREEN_AUXILIARY: usize = 1 << 8;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct NSPoint {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct NSSize {
        w: f64,
        h: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct NSRect {
        origin: NSPoint,
        size: NSSize,
    }

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> Id;
        fn sel_registerName(name: *const c_char) -> Sel;
        fn objc_msgSend();
        #[cfg(target_arch = "x86_64")]
        fn objc_msgSend_stret();
    }

    unsafe fn sel(name: &[u8]) -> Sel {
        unsafe { sel_registerName(name.as_ptr() as *const c_char) }
    }

    unsafe fn cls(name: &[u8]) -> Id {
        unsafe { objc_getClass(name.as_ptr() as *const c_char) }
    }

    unsafe fn msg_id(obj: Id, s: Sel) -> Id {
        if obj.is_null() {
            return std::ptr::null_mut();
        }
        let f: unsafe extern "C" fn(Id, Sel) -> Id =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s) }
    }

    unsafe fn msg_void(obj: Id, s: Sel) {
        if obj.is_null() {
            return;
        }
        let f: unsafe extern "C" fn(Id, Sel) =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s) };
    }

    unsafe fn msg_void_id(obj: Id, s: Sel, arg: Id) {
        if obj.is_null() {
            return;
        }
        let f: unsafe extern "C" fn(Id, Sel, Id) =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s, arg) };
    }

    unsafe fn msg_void_isize(obj: Id, s: Sel, arg: isize) {
        if obj.is_null() {
            return;
        }
        let f: unsafe extern "C" fn(Id, Sel, isize) =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s, arg) };
    }

    unsafe fn msg_void_usize(obj: Id, s: Sel, arg: usize) {
        if obj.is_null() {
            return;
        }
        let f: unsafe extern "C" fn(Id, Sel, usize) =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s, arg) };
    }

    unsafe fn msg_void_bool(obj: Id, s: Sel, arg: i8) {
        if obj.is_null() {
            return;
        }
        let f: unsafe extern "C" fn(Id, Sel, i8) =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s, arg) };
    }

    unsafe fn msg_bool(obj: Id, s: Sel) -> bool {
        if obj.is_null() {
            return false;
        }
        let f: unsafe extern "C" fn(Id, Sel) -> i8 =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s) != 0 }
    }

    unsafe fn msg_usize(obj: Id, s: Sel) -> usize {
        if obj.is_null() {
            return 0;
        }
        let f: unsafe extern "C" fn(Id, Sel) -> usize =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s) }
    }

    unsafe fn msg_isize(obj: Id, s: Sel) -> isize {
        if obj.is_null() {
            return 0;
        }
        let f: unsafe extern "C" fn(Id, Sel) -> isize =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s) }
    }

    unsafe fn msg_i32(obj: Id, s: Sel) -> i32 {
        if obj.is_null() {
            return 0;
        }
        let f: unsafe extern "C" fn(Id, Sel) -> i32 =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s) }
    }

    unsafe fn msg_id_usize(obj: Id, s: Sel, idx: usize) -> Id {
        if obj.is_null() {
            return std::ptr::null_mut();
        }
        let f: unsafe extern "C" fn(Id, Sel, usize) -> Id =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s, idx) }
    }

    unsafe fn msg_id_i32(obj: Id, s: Sel, arg: i32) -> Id {
        if obj.is_null() {
            return std::ptr::null_mut();
        }
        let f: unsafe extern "C" fn(Id, Sel, i32) -> Id =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s, arg) }
    }

    unsafe fn msg_id_id(obj: Id, s: Sel, arg: Id) -> Id {
        if obj.is_null() {
            return std::ptr::null_mut();
        }
        let f: unsafe extern "C" fn(Id, Sel, Id) -> Id =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s, arg) }
    }

    unsafe fn msg_void_f64(obj: Id, s: Sel, arg: f64) {
        if obj.is_null() {
            return;
        }
        let f: unsafe extern "C" fn(Id, Sel, f64) =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s, arg) };
    }

    unsafe fn msg_point(obj: Id, s: Sel) -> NSPoint {
        if obj.is_null() {
            return NSPoint::default();
        }
        let f: unsafe extern "C" fn(Id, Sel) -> NSPoint =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s) }
    }

    unsafe fn nsstring(utf8_nul: &[u8]) -> Id {
        let f: unsafe extern "C" fn(Id, Sel, *const c_char) -> Id =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(cls(b"NSString\0"), sel(b"stringWithUTF8String:\0"), utf8_nul.as_ptr() as *const c_char) }
    }

    unsafe fn msg_rect(obj: Id, s: Sel) -> NSRect {
        if obj.is_null() {
            return NSRect::default();
        }
        #[cfg(target_arch = "aarch64")]
        {
            let f: unsafe extern "C" fn(Id, Sel) -> NSRect =
                unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
            unsafe { f(obj, s) }
        }
        #[cfg(target_arch = "x86_64")]
        {
            let mut out = NSRect::default();
            let f: unsafe extern "C" fn(*mut NSRect, Id, Sel) =
                unsafe { std::mem::transmute(objc_msgSend_stret as *const c_void) };
            unsafe { f(&mut out, obj, s) };
            out
        }
    }

    unsafe fn primary_screen_height() -> f64 {
        let screens = unsafe { msg_id(cls(b"NSScreen\0"), sel(b"screens\0")) };
        let count = unsafe { msg_usize(screens, sel(b"count\0")) };
        if count == 0 {
            return 900.0;
        }
        let primary = unsafe { msg_id_usize(screens, sel(b"objectAtIndex:\0"), 0) };
        let frame = unsafe { msg_rect(primary, sel(b"frame\0")) };
        if frame.size.h > 100.0 { frame.size.h } else { 900.0 }
    }

    unsafe fn screen_to_work_area(screen: Id) -> Option<(i32, i32, i32, i32)> {
        if screen.is_null() {
            return None;
        }
        let primary_h = unsafe { primary_screen_height() };
        let vf = unsafe { msg_rect(screen, sel(b"visibleFrame\0")) };
        if vf.size.w < 100.0 || vf.size.h < 100.0 {
            return None;
        }
        let left = vf.origin.x.round() as i32;
        let top = (primary_h - (vf.origin.y + vf.size.h)).round() as i32;
        let right = (vf.origin.x + vf.size.w).round() as i32;
        let bottom = (primary_h - vf.origin.y).round() as i32;
        Some((left, top, right, bottom))
    }

    pub fn extract_hwnd(window: &gpui::Window) -> Option<isize> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        match handle.as_raw() {
            RawWindowHandle::AppKit(h) => {
                let ns_view = h.ns_view.as_ptr() as Id;
                let ns_win = unsafe { msg_id(ns_view, sel(b"window\0")) };
                if ns_win.is_null() {
                    None
                } else {
                    Some(ns_win as isize)
                }
            }
            _ => None,
        }
    }

    pub fn init_window(
        hwnd: isize,
        always_on_top: bool,
        native_frame: bool,
        show_in_taskbar: bool,
    ) {
        let win = hwnd as Id;
        unsafe {
            // Never hide pinned windows when another app activates
            msg_void_bool(win, sel(b"setHidesOnDeactivate:\0"), 0);
            // Enable native macOS window drop shadow
            msg_void_bool(win, sel(b"setHasShadow:\0"), 1);
            if !show_in_taskbar {
                // Dropdown window: float above menu bar & every Space & full-screen app!
                msg_void_isize(win, sel(b"setLevel:\0"), NS_POPUP_MENU_WINDOW_LEVEL);
                msg_void_usize(
                    win,
                    sel(b"setCollectionBehavior:\0"),
                    NS_COLLECTION_CAN_JOIN_ALL_SPACES
                        | NS_COLLECTION_FULL_SCREEN_AUXILIARY
                        | NS_COLLECTION_STATIONARY
                        | NS_COLLECTION_IGNORES_CYCLE,
                );
                set_frame_flags(hwnd, false, false);
            } else {
                set_always_on_top(hwnd, always_on_top);
                set_native_frame(hwnd, native_frame);
            }
        }
    }

    pub fn set_native_frame(hwnd: isize, native_frame: bool) {
        set_frame_flags(hwnd, native_frame, native_frame);
    }

    /// Shows or hides macOS's native traffic light buttons (Close/Minimize/Zoom)
    /// cleanly in Frameless mode — hidden at rest, revealed smoothly after the
    /// 0.4s top-edge hover dwell!
    pub fn set_frame_flags(hwnd: isize, show_caption: bool, _show_thickframe: bool) {
        let win = hwnd as Id;
        if win.is_null() {
            return;
        }
        let hidden: i8 = if show_caption { 0 } else { 1 };
        unsafe {
            for btn_kind in 0usize..=2usize {
                let btn = msg_id_usize(win, sel(b"standardWindowButton:\0"), btn_kind);
                if !btn.is_null() {
                    msg_void_bool(btn, sel(b"setHidden:\0"), hidden);
                }
            }
        }
    }

    pub fn set_always_on_top(hwnd: isize, always_on_top: bool) {
        let win = hwnd as Id;
        unsafe {
            if always_on_top {
                msg_void_isize(win, sel(b"setLevel:\0"), NS_STATUS_WINDOW_LEVEL);
                msg_void_usize(
                    win,
                    sel(b"setCollectionBehavior:\0"),
                    NS_COLLECTION_CAN_JOIN_ALL_SPACES | NS_COLLECTION_FULL_SCREEN_AUXILIARY,
                );
            } else {
                msg_void_isize(win, sel(b"setLevel:\0"), NS_NORMAL_WINDOW_LEVEL);
                msg_void_usize(win, sel(b"setCollectionBehavior:\0"), 0);
            }
        }
    }

    pub fn apply_window_shape(
        hwnd: isize,
        shape: WindowShape,
        backdrop: WindowBackdrop,
        corner_radius: f32,
        _width_px: i32,
        _height_px: i32,
        is_fullscreen: bool,
    ) {
        let win = hwnd as Id;
        if win.is_null() {
            return;
        }
        let needs_transparent_backing =
            !is_fullscreen && (backdrop != WindowBackdrop::Opaque || shape != WindowShape::Native);
        let layer_radius = if is_fullscreen {
            0.0
        } else {
            match shape {
                WindowShape::Native => 10.0,
                WindowShape::Sharp => 0.0,
                WindowShape::Rounded | WindowShape::Soft | WindowShape::Pill => {
                    corner_radius.max(0.0) as f64
                }
                WindowShape::Chamfered | WindowShape::Notched => 0.0,
            }
        };
        unsafe {
            if needs_transparent_backing {
                msg_void_bool(win, sel(b"setOpaque:\0"), 0);
                let clear = msg_id(cls(b"NSColor\0"), sel(b"clearColor\0"));
                msg_void_id(win, sel(b"setBackgroundColor:\0"), clear);
            } else {
                msg_void_bool(win, sel(b"setOpaque:\0"), 1);
            }
            let content = msg_id(win, sel(b"contentView\0"));
            if !content.is_null() {
                msg_void_bool(content, sel(b"setWantsLayer:\0"), 1);
                let layer = msg_id(content, sel(b"layer\0"));
                if !layer.is_null() {
                    msg_void_f64(layer, sel(b"setCornerRadius:\0"), layer_radius);
                    msg_void_bool(layer, sel(b"setMasksToBounds:\0"), if layer_radius > 0.0 { 1 } else { 0 });
                }
            }
            msg_void(win, sel(b"invalidateShadow\0"));
        }
    }

    pub fn get_window_rect(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
        let win = hwnd as Id;
        if win.is_null() {
            return None;
        }
        unsafe {
            let primary_h = primary_screen_height();
            let f = msg_rect(win, sel(b"frame\0"));
            let left = f.origin.x.round() as i32;
            let top = (primary_h - (f.origin.y + f.size.h)).round() as i32;
            let right = (f.origin.x + f.size.w).round() as i32;
            let bottom = (primary_h - f.origin.y).round() as i32;
            Some((left, top, right, bottom))
        }
    }

    pub fn get_cursor_pos() -> Option<(i32, i32)> {
        unsafe {
            let primary_h = primary_screen_height();
            let pt = msg_point(cls(b"NSEvent\0"), sel(b"mouseLocation\0"));
            Some((pt.x.round() as i32, (primary_h - pt.y).round() as i32))
        }
    }

    pub fn is_cursor_over_hwnd(hwnd: isize) -> bool {
        let win = hwnd as Id;
        if win.is_null() {
            return false;
        }
        unsafe {
            let pt = msg_point(cls(b"NSEvent\0"), sel(b"mouseLocation\0"));
            let win_num = msg_isize(win, sel(b"windowNumber\0"));
            let f: unsafe extern "C" fn(Id, Sel, NSPoint, isize) -> isize =
                std::mem::transmute(objc_msgSend as *const c_void);
            let top_num = f(
                cls(b"NSWindow\0"),
                sel(b"windowNumberAtPoint:belowWindowWithWindowNumber:\0"),
                pt,
                0,
            );
            top_num == win_num
        }
    }

    pub fn is_left_mouse_down() -> bool {
        unsafe { (msg_usize(cls(b"NSEvent\0"), sel(b"pressedMouseButtons\0")) & 1) != 0 }
    }

    pub fn set_window_rect(hwnd: isize, x: i32, y: i32, w: i32, h: i32) {
        let win = hwnd as Id;
        if win.is_null() {
            return;
        }
        unsafe {
            let primary_h = primary_screen_height();
            let ww = w.max(360) as f64;
            let hh = h.max(220) as f64;
            let rect = NSRect {
                origin: NSPoint {
                    x: x as f64,
                    y: primary_h - (y as f64 + hh),
                },
                size: NSSize { w: ww, h: hh },
            };
            let f: unsafe extern "C" fn(Id, Sel, NSRect, i8) =
                std::mem::transmute(objc_msgSend as *const c_void);
            f(win, sel(b"setFrame:display:\0"), rect, 1);
        }
    }

    pub fn apply_backdrop(
        hwnd: isize,
        backdrop: WindowBackdrop,
        _native_frame: bool,
        _tint: crate::grid::Rgb,
        _opacity: f32,
    ) {
        let win = hwnd as Id;
        if win.is_null() {
            return;
        }
        unsafe {
            // Force VibrantDark appearance on macOS so `NSVisualEffectView`
            // vibrancy blur always matches Sodium's dark themes richly!
            let name = nsstring(b"NSAppearanceNameVibrantDark\0");
            let appearance = msg_id_id(cls(b"NSAppearance\0"), sel(b"appearanceNamed:\0"), name);
            if !appearance.is_null() {
                msg_void_id(win, sel(b"setAppearance:\0"), appearance);
            }
            if backdrop == WindowBackdrop::Opaque {
                msg_void_bool(win, sel(b"setOpaque:\0"), 1);
            } else {
                msg_void_bool(win, sel(b"setOpaque:\0"), 0);
                let clear = msg_id(cls(b"NSColor\0"), sel(b"clearColor\0"));
                msg_void_id(win, sel(b"setBackgroundColor:\0"), clear);
            }
            msg_void(win, sel(b"invalidateShadow\0"));
        }
    }

    pub fn sync_dwm_colors(_hwnd: isize, _theme: &crate::config::Theme, _native_frame: bool) {}

    pub fn get_foreground_window() -> Option<isize> {
        unsafe {
            let ws = msg_id(cls(b"NSWorkspace\0"), sel(b"sharedWorkspace\0"));
            let app = msg_id(ws, sel(b"frontmostApplication\0"));
            if app.is_null() {
                return None;
            }
            let pid = msg_i32(app, sel(b"processIdentifier\0"));
            if pid > 0 && pid as u32 != std::process::id() {
                Some(pid as isize)
            } else {
                None
            }
        }
    }

    pub fn show_and_focus(hwnd: isize, is_topmost: bool) {
        let win = hwnd as Id;
        if win.is_null() {
            return;
        }
        unsafe {
            if is_topmost {
                msg_void_isize(win, sel(b"setLevel:\0"), NS_POPUP_MENU_WINDOW_LEVEL);
            }
            let app = msg_id(cls(b"NSApplication\0"), sel(b"sharedApplication\0"));
            msg_void_bool(app, sel(b"activateIgnoringOtherApps:\0"), 1);
            msg_void(win, sel(b"orderFrontRegardless\0"));
            msg_void_id(win, sel(b"makeKeyAndOrderFront:\0"), std::ptr::null_mut());
        }
    }

    pub fn hide_window_and_restore(hwnd: isize, prev: Option<isize>) {
        let win = hwnd as Id;
        if !win.is_null() {
            unsafe {
                msg_void_id(win, sel(b"orderOut:\0"), std::ptr::null_mut());
            }
        }
        if let Some(pid) = prev.filter(|&p| p > 0) {
            unsafe {
                let app = msg_id_i32(
                    cls(b"NSRunningApplication\0"),
                    sel(b"runningApplicationWithProcessIdentifier:\0"),
                    pid as i32,
                );
                if !app.is_null() {
                    // NSApplicationActivateIgnoringOtherApps = 1 << 1
                    msg_void_usize(app, sel(b"activateWithOptions:\0"), 1 << 1);
                }
            }
        }
    }

    pub fn is_window_visible(hwnd: isize) -> bool {
        unsafe { msg_bool(hwnd as Id, sel(b"isVisible\0")) }
    }

    pub fn is_foreground_window(hwnd: isize) -> bool {
        unsafe { msg_bool(hwnd as Id, sel(b"isKeyWindow\0")) }
    }

    pub fn monitor_work_area_at_cursor() -> Option<(i32, i32, i32, i32)> {
        unsafe {
            let pt = msg_point(cls(b"NSEvent\0"), sel(b"mouseLocation\0"));
            let screens = msg_id(cls(b"NSScreen\0"), sel(b"screens\0"));
            let count = msg_usize(screens, sel(b"count\0"));
            for i in 0..count {
                let screen = msg_id_usize(screens, sel(b"objectAtIndex:\0"), i);
                let f = msg_rect(screen, sel(b"frame\0"));
                if pt.x >= f.origin.x
                    && pt.x < f.origin.x + f.size.w
                    && pt.y >= f.origin.y
                    && pt.y < f.origin.y + f.size.h
                {
                    return screen_to_work_area(screen);
                }
            }
            let screen = msg_id(cls(b"NSScreen\0"), sel(b"mainScreen\0"));
            screen_to_work_area(screen)
        }
    }

    pub fn monitor_work_area_for_hwnd(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
        unsafe {
            let screen = msg_id(hwnd as Id, sel(b"screen\0"));
            if !screen.is_null() {
                screen_to_work_area(screen)
            } else {
                monitor_work_area_at_cursor()
            }
        }
    }

    pub fn list_wsl_distros() -> Vec<String> {
        Vec::new()
    }
    pub fn is_explorer_menu_installed() -> bool {
        false
    }
    pub fn set_explorer_menu(
        _enable: bool,
        _exe_path: &str,
        _icon_path: Option<&str>,
    ) -> Result<(), String> {
        Ok(())
    }

    fn launch_agent_path() -> Option<std::path::PathBuf> {
        let home = std::env::var_os("HOME")?;
        Some(
            std::path::PathBuf::from(home)
                .join("Library")
                .join("LaunchAgents")
                .join("dev.sodium.terminal.plist"),
        )
    }

    pub fn is_run_at_startup_enabled() -> bool {
        launch_agent_path().is_some_and(|p| p.is_file())
    }

    pub fn set_run_at_startup(enable: bool, exe_path: &str) -> Result<(), String> {
        let path = launch_agent_path().ok_or_else(|| "HOME not set".to_string())?;
        if enable {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let plist = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>dev.sodium.terminal</string>
    <key>ProgramArguments</key>
    <array>
        <string>{exe_path}</string>
        <string>--background</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
</dict>
</plist>
"#
            );
            std::fs::write(&path, plist).map_err(|e| e.to_string())?;
        } else if path.exists() {
            std::fs::remove_file(&path).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

#[cfg(all(not(windows), not(target_os = "macos")))]
mod platform {
    //! Linux windowing helpers:
    //! - On Wayland, `main.rs` uses GPUI's native `zwlr_layer_shell_v1`
    //!   (`WindowKind::LayerShell` with `Layer::Overlay`) so the Quick Dropdown
    //!   floats above every window, panel, and full-screen app natively!
    //! - On X11, dynamically loads `libX11.so.6` via `dlopen` (zero link-time
    //!   dependency on pure-Wayland systems) and sends EWMH `_NET_WM_STATE_ABOVE`
    //!   + `_NET_WM_STATE_STICKY` so pinned windows float above everything on
    //!   every X11 window manager.

    use super::{WindowBackdrop, WindowShape};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::{c_char, c_int, c_long, c_ulong, c_void};

    const RTLD_LAZY: c_int = 1;
    const CLIENT_MESSAGE: c_int = 33;
    const SUBSTRUCTURE_REDIRECT_MASK: c_long = 1 << 20;
    const SUBSTRUCTURE_NOTIFY_MASK: c_long = 1 << 19;

    #[repr(C)]
    struct XClientMessageEvent {
        type_: c_int,
        serial: c_ulong,
        send_event: c_int,
        display: *mut c_void,
        window: c_ulong,
        message_type: c_ulong,
        format: c_int,
        data: [c_long; 5],
        _pad: [c_long; 16],
    }

    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn dlclose(handle: *mut c_void) -> c_int;
    }

    fn send_x11_wm_state(xid: c_ulong, add: bool, atom1: &[u8], atom2: Option<&[u8]>) {
        if xid == 0 {
            return;
        }
        unsafe {
            let lib = dlopen(b"libX11.so.6\0".as_ptr() as *const c_char, RTLD_LAZY);
            if lib.is_null() {
                return;
            }
            type OpenFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
            type CloseFn = unsafe extern "C" fn(*mut c_void) -> c_int;
            type RootFn = unsafe extern "C" fn(*mut c_void) -> c_ulong;
            type InternFn = unsafe extern "C" fn(*mut c_void, *const c_char, c_int) -> c_ulong;
            type SendFn = unsafe extern "C" fn(
                *mut c_void,
                c_ulong,
                c_int,
                c_long,
                *mut XClientMessageEvent,
            ) -> c_int;
            type FlushFn = unsafe extern "C" fn(*mut c_void) -> c_int;

            let p_open = dlsym(lib, b"XOpenDisplay\0".as_ptr() as *const c_char);
            let p_close = dlsym(lib, b"XCloseDisplay\0".as_ptr() as *const c_char);
            let p_root = dlsym(lib, b"XDefaultRootWindow\0".as_ptr() as *const c_char);
            let p_intern = dlsym(lib, b"XInternAtom\0".as_ptr() as *const c_char);
            let p_send = dlsym(lib, b"XSendEvent\0".as_ptr() as *const c_char);
            let p_flush = dlsym(lib, b"XFlush\0".as_ptr() as *const c_char);

            if !p_open.is_null()
                && !p_close.is_null()
                && !p_root.is_null()
                && !p_intern.is_null()
                && !p_send.is_null()
                && !p_flush.is_null()
            {
                let x_open: OpenFn = std::mem::transmute(p_open);
                let x_close: CloseFn = std::mem::transmute(p_close);
                let x_root: RootFn = std::mem::transmute(p_root);
                let x_intern: InternFn = std::mem::transmute(p_intern);
                let x_send: SendFn = std::mem::transmute(p_send);
                let x_flush: FlushFn = std::mem::transmute(p_flush);

                let dpy = x_open(std::ptr::null());
                if !dpy.is_null() {
                    let root = x_root(dpy);
                    let wm_state = x_intern(dpy, b"_NET_WM_STATE\0".as_ptr() as *const c_char, 0);
                    let a1 = x_intern(dpy, atom1.as_ptr() as *const c_char, 0);
                    let a2 = atom2
                        .map(|n| x_intern(dpy, n.as_ptr() as *const c_char, 0))
                        .unwrap_or(0);
                    let mut ev = XClientMessageEvent {
                        type_: CLIENT_MESSAGE,
                        serial: 0,
                        send_event: 1,
                        display: dpy,
                        window: xid,
                        message_type: wm_state,
                        format: 32,
                        data: [if add { 1 } else { 0 }, a1 as c_long, a2 as c_long, 1, 0],
                        _pad: [0; 16],
                    };
                    x_send(
                        dpy,
                        root,
                        0,
                        SUBSTRUCTURE_REDIRECT_MASK | SUBSTRUCTURE_NOTIFY_MASK,
                        &mut ev,
                    );
                    x_flush(dpy);
                    x_close(dpy);
                }
            }
            dlclose(lib);
        }
    }

    pub fn extract_hwnd(window: &gpui::Window) -> Option<isize> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        match handle.as_raw() {
            RawWindowHandle::Xlib(h) => Some(h.window as isize),
            RawWindowHandle::Xcb(h) => Some(h.window.get() as isize),
            _ => None,
        }
    }

    pub fn init_window(
        hwnd: isize,
        always_on_top: bool,
        _native_frame: bool,
        show_in_taskbar: bool,
    ) {
        if always_on_top {
            set_always_on_top(hwnd, true);
        }
        if !show_in_taskbar {
            send_x11_wm_state(
                hwnd as c_ulong,
                true,
                b"_NET_WM_STATE_SKIP_TASKBAR\0",
                Some(b"_NET_WM_STATE_SKIP_PAGER\0"),
            );
        }
    }

    pub fn set_native_frame(_hwnd: isize, _native_frame: bool) {}
    pub fn set_frame_flags(_hwnd: isize, _show_caption: bool, _show_thickframe: bool) {}

    pub fn set_always_on_top(hwnd: isize, always_on_top: bool) {
        send_x11_wm_state(
            hwnd as c_ulong,
            always_on_top,
            b"_NET_WM_STATE_ABOVE\0",
            Some(b"_NET_WM_STATE_STICKY\0"),
        );
    }

    pub fn apply_window_shape(
        _hwnd: isize,
        _shape: WindowShape,
        _backdrop: WindowBackdrop,
        _corner_radius: f32,
        _width_px: i32,
        _height_px: i32,
        _is_fullscreen: bool,
    ) {
    }
    pub fn get_window_rect(_hwnd: isize) -> Option<(i32, i32, i32, i32)> {
        None
    }
    pub fn get_cursor_pos() -> Option<(i32, i32)> {
        None
    }
    pub fn is_cursor_over_hwnd(_hwnd: isize) -> bool {
        true
    }
    pub fn is_left_mouse_down() -> bool {
        false
    }
    pub fn set_window_rect(_hwnd: isize, _x: i32, _y: i32, _w: i32, _h: i32) {}
    pub fn apply_backdrop(
        _hwnd: isize,
        _backdrop: WindowBackdrop,
        _native_frame: bool,
        _tint: crate::grid::Rgb,
        _opacity: f32,
    ) {
    }
    pub fn sync_dwm_colors(_hwnd: isize, _theme: &crate::config::Theme, _native_frame: bool) {}
    pub fn get_foreground_window() -> Option<isize> {
        None
    }
    pub fn show_and_focus(_hwnd: isize, _is_topmost: bool) {}
    pub fn hide_window_and_restore(_hwnd: isize, _prev: Option<isize>) {}
    pub fn is_window_visible(_hwnd: isize) -> bool {
        true
    }
    pub fn is_foreground_window(_hwnd: isize) -> bool {
        true
    }
    pub fn monitor_work_area_at_cursor() -> Option<(i32, i32, i32, i32)> {
        None
    }
    pub fn monitor_work_area_for_hwnd(_hwnd: isize) -> Option<(i32, i32, i32, i32)> {
        None
    }
    pub fn list_wsl_distros() -> Vec<String> {
        Vec::new()
    }
    pub fn is_explorer_menu_installed() -> bool {
        false
    }
    pub fn set_explorer_menu(
        _enable: bool,
        _exe_path: &str,
        _icon_path: Option<&str>,
    ) -> Result<(), String> {
        Ok(())
    }
    pub fn is_run_at_startup_enabled() -> bool {
        false
    }
    pub fn set_run_at_startup(_enable: bool, _exe_path: &str) -> Result<(), String> {
        Ok(())
    }
}

pub use platform::{
    apply_backdrop, apply_window_shape, extract_hwnd, get_cursor_pos, get_foreground_window,
    get_window_rect, hide_window_and_restore, init_window, is_cursor_over_hwnd,
    is_explorer_menu_installed, is_foreground_window, is_left_mouse_down, is_run_at_startup_enabled,
    is_window_visible, list_wsl_distros, monitor_work_area_at_cursor, monitor_work_area_for_hwnd,
    set_always_on_top, set_explorer_menu, set_frame_flags, set_native_frame, set_run_at_startup,
    set_window_rect, show_and_focus, sync_dwm_colors,
};
#[cfg(windows)]
pub use platform::start_native_drag;
