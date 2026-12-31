//! Terminal geometry, queried natively (no `terminal_size` crate needed).

#[cfg(windows)]
pub fn width() -> usize {
    use windows_sys::Win32::System::Console::{
        GetConsoleScreenBufferInfo, GetStdHandle, CONSOLE_SCREEN_BUFFER_INFO, STD_OUTPUT_HANDLE,
    };

    unsafe {
        let handle = GetStdHandle(STD_OUTPUT_HANDLE);
        let mut info: CONSOLE_SCREEN_BUFFER_INFO = std::mem::zeroed();
        if GetConsoleScreenBufferInfo(handle, &mut info) != 0 {
            let cols = info.srWindow.Right - info.srWindow.Left + 1;
            return cols.max(1) as usize;
        }
    }
    80
}

#[cfg(not(windows))]
pub fn width() -> usize {
    80
}

pub fn is_tty_stdout() -> bool {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::{
            GetConsoleMode, GetStdHandle, STD_OUTPUT_HANDLE,
        };
        let handle = GetStdHandle(STD_OUTPUT_HANDLE);
        let mut mode = 0u32;
        GetConsoleMode(handle, &mut mode) != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}
