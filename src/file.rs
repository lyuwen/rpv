//! File opening / sizing.
//!
//! Port of `src/pv/file.c`. Uses raw libc stat/open/lseek so behaviour with
//! block devices, pipes, and stdin matches pv.

use crate::state::PvState;
use std::os::unix::io::RawFd;

const STDIN_FILENO: RawFd = 0;
const STDOUT_FILENO: RawFd = 1;

fn fstat(fd: RawFd) -> Option<libc::stat> {
    let mut sb: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd, &mut sb) } == 0 {
        Some(sb)
    } else {
        None
    }
}

fn stat_path(path: &str) -> Option<libc::stat> {
    let c = std::ffi::CString::new(path).ok()?;
    let mut sb: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::stat(c.as_ptr(), &mut sb) } == 0 {
        Some(sb)
    } else {
        None
    }
}

fn is_blk(mode: libc::mode_t) -> bool {
    (mode & libc::S_IFMT) == libc::S_IFBLK
}
fn is_reg(mode: libc::mode_t) -> bool {
    (mode & libc::S_IFMT) == libc::S_IFREG
}

fn errno_str() -> String {
    std::io::Error::last_os_error().to_string()
}

/// Report an error prefixed with the program name, adding a newline if the
/// display is currently visible (matches `pv_error`).
pub fn pv_error(state: &PvState, msg: &str) {
    if state.display_visible {
        eprintln!();
    }
    eprintln!("{}: {}", state.program_name, msg);
}

/// Calculate the total size of all input data (`pv_calc_total_size`).
/// Returns 0 if unknown.
pub fn calc_total_size(state: &mut PvState) -> u64 {
    let mut total: u64 = 0;

    if state.input_files.is_empty() {
        if let Some(sb) = fstat(STDIN_FILENO) {
            total = sb.st_size as u64;
        }
        return total;
    }

    let mut i = 0;
    while i < state.input_files.len() {
        let f = state.input_files[i].clone();
        let sb = if f == "-" {
            match fstat(STDIN_FILENO) {
                Some(s) => Some(s),
                None => return 0,
            }
        } else {
            match stat_path(&f) {
                Some(s) => {
                    // access(R_OK)
                    let c = std::ffi::CString::new(f.clone()).unwrap();
                    if unsafe { libc::access(c.as_ptr(), libc::R_OK) } != 0 {
                        None
                    } else {
                        Some(s)
                    }
                }
                None => None,
            }
        };

        let sb = match sb {
            Some(s) => s,
            None => {
                pv_error(state, &format!("{}: {}", f, errno_str()));
                state.input_files.remove(i);
                state.exit_status |= 2;
                continue;
            }
        };

        if is_blk(sb.st_mode) {
            let fd = open_ro(if f == "-" { "/dev/stdin" } else { &f });
            if fd >= 0 {
                let end = unsafe { libc::lseek(fd, 0, libc::SEEK_END) };
                if end > 0 {
                    total += end as u64;
                }
                unsafe {
                    libc::close(fd);
                }
            } else {
                pv_error(state, &format!("{}: {}", f, errno_str()));
                state.exit_status |= 2;
            }
        } else if is_reg(sb.st_mode) {
            total += sb.st_size as u64;
        } else {
            total = 0;
        }
        i += 1;
    }

    // If we couldn't work out the size but stdout is a (non-append) block
    // device, use its size and enable stop-at-size.
    if total == 0 {
        if let Some(sb) = fstat(STDOUT_FILENO) {
            let flags = unsafe { libc::fcntl(STDOUT_FILENO, libc::F_GETFL) };
            if is_blk(sb.st_mode) && (flags & libc::O_APPEND) == 0 {
                let end = unsafe { libc::lseek(STDOUT_FILENO, 0, libc::SEEK_END) };
                if end > 0 {
                    total = end as u64;
                }
                if unsafe { libc::lseek(STDOUT_FILENO, 0, libc::SEEK_SET) } != 0 {
                    pv_error(
                        state,
                        &format!("(stdout): failed to seek to start of output: {}", errno_str()),
                    );
                    state.exit_status |= 2;
                }
                if total > 0 {
                    state.stop_at_size = true;
                }
            }
        }
    }

    if !state.linemode {
        return total;
    }

    // Line mode: count newlines in each regular file.
    let mut total: u64 = 0;
    for i in 0..state.input_files.len() {
        let f = state.input_files[i].clone();
        let fd;
        if f == "-" {
            match fstat(STDIN_FILENO) {
                Some(s) if is_reg(s.st_mode) => {}
                _ => return 0,
            }
            fd = unsafe { libc::dup(STDIN_FILENO) };
        } else {
            match stat_path(&f) {
                Some(s) if is_reg(s.st_mode) => {}
                _ => return 0,
            }
            fd = open_ro(&f);
        }
        if fd < 0 {
            pv_error(state, &format!("{}: {}", f, errno_str()));
            state.exit_status |= 2;
            return 0;
        }
        let mut buf = [0u8; 1024];
        loop {
            let n = unsafe {
                libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len())
            };
            if n < 0 {
                pv_error(state, &format!("{}: {}", f, errno_str()));
                state.exit_status |= 2;
                break;
            } else if n == 0 {
                break;
            }
            for &b in &buf[..n as usize] {
                if b == b'\n' {
                    total += 1;
                }
            }
        }
        unsafe {
            libc::lseek(fd, 0, libc::SEEK_SET);
            libc::close(fd);
        }
    }

    total
}

fn open_ro(path: &str) -> RawFd {
    let c = match std::ffi::CString::new(path) {
        Ok(c) => c,
        Err(_) => return -1,
    };
    unsafe { libc::open(c.as_ptr(), libc::O_RDONLY) }
}

/// Close `oldfd` (if valid) and open input file number `filenum`
/// (`pv_next_file`). Returns the new fd or negative on error.
pub fn next_file(state: &mut PvState, filenum: usize, oldfd: RawFd) -> RawFd {
    if oldfd > 0 {
        if unsafe { libc::close(oldfd) } != 0 {
            pv_error(state, &format!("failed to close file: {}", errno_str()));
            state.exit_status |= 8;
            return -1;
        }
    }

    if filenum >= state.input_files.len() {
        state.exit_status |= 8;
        return -1;
    }

    let f = state.input_files[filenum].clone();
    let fd = if f == "-" {
        STDIN_FILENO
    } else {
        let fd = open_ro(&f);
        if fd < 0 {
            pv_error(
                state,
                &format!("failed to read file: {}: {}", f, errno_str()),
            );
            state.exit_status |= 2;
            return -1;
        }
        fd
    };

    let isb = match fstat(fd) {
        Some(s) => s,
        None => {
            pv_error(
                state,
                &format!("failed to stat file: {}: {}", f, errno_str()),
            );
            if fd != STDIN_FILENO {
                unsafe {
                    libc::close(fd);
                }
            }
            state.exit_status |= 2;
            return -1;
        }
    };

    let osb = match fstat(STDOUT_FILENO) {
        Some(s) => s,
        None => {
            pv_error(state, &format!("failed to stat output file: {}", errno_str()));
            if fd != STDIN_FILENO {
                unsafe {
                    libc::close(fd);
                }
            }
            state.exit_status |= 2;
            return -1;
        }
    };

    // Refuse to read the same file we're writing to.
    let mut input_is_stdout = true;
    if isb.st_dev != osb.st_dev {
        input_is_stdout = false;
    }
    if isb.st_ino != osb.st_ino {
        input_is_stdout = false;
    }
    if unsafe { libc::isatty(fd) } == 1 {
        input_is_stdout = false;
    }
    if !is_reg(isb.st_mode) && !is_blk(isb.st_mode) {
        input_is_stdout = false;
    }
    if input_is_stdout {
        pv_error(state, &format!("input file is output file: {}", f));
        if fd != STDIN_FILENO {
            unsafe {
                libc::close(fd);
            }
        }
        state.exit_status |= 4;
        return -1;
    }

    state.current_file = if f == "-" {
        "(stdin)".to_string()
    } else {
        f
    };
    fd
}
