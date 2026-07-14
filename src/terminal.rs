//! Terminal helpers: screen size and stderr-is-a-tty detection.

use std::os::unix::io::RawFd;

const STDERR_FILENO: RawFd = 2;

/// Fill in width/height from the terminal attached to stderr, if possible
/// (`pv_screensize`). Leaves values unchanged if it can't be determined.
pub fn screensize(width: &mut u32, height: &mut u32) {
    unsafe {
        if libc::isatty(STDERR_FILENO) == 1 {
            let mut ws: libc::winsize = std::mem::zeroed();
            if libc::ioctl(STDERR_FILENO, libc::TIOCGWINSZ, &mut ws) == 0 {
                if ws.ws_col > 0 {
                    *width = ws.ws_col as u32;
                }
                if ws.ws_row > 0 {
                    *height = ws.ws_row as u32;
                }
            }
        }
    }
}

/// True if stderr is a terminal.
pub fn stderr_is_tty() -> bool {
    unsafe { libc::isatty(STDERR_FILENO) == 1 }
}
