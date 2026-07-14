//! Data transfer between file descriptors.
//!
//! Port of `src/pv/transfer.c`. splice() is not used (equivalent to always
//! passing `-C`); this is always correct, just slightly less efficient, and it
//! keeps `-A`/`-T` working.

use crate::file::pv_error;
use crate::state::*;
use std::os::unix::io::RawFd;

const STDOUT_FILENO: RawFd = 1;

fn errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}
fn errno_str() -> String {
    std::io::Error::last_os_error().to_string()
}

fn now_usec() -> i64 {
    let mut tv = libc::timeval {
        tv_sec: 0,
        tv_usec: 0,
    };
    unsafe {
        libc::gettimeofday(&mut tv, std::ptr::null_mut());
    }
    tv.tv_sec as i64 * 1_000_000 + tv.tv_usec as i64
}

/// Read repeatedly into `buf` up to its length, retrying partial reads until a
/// timeout (`pv__transfer_read_repeated`). Returns bytes read or negative.
fn read_repeated(fd: RawFd, buf: &mut [u8]) -> isize {
    let start = now_usec();
    let mut total: isize = 0;
    let mut off = 0usize;
    let mut remaining = buf.len();

    while remaining > 0 {
        let want = remaining.min(MAX_READ_AT_ONCE);
        let nread = unsafe {
            libc::read(fd, buf[off..].as_mut_ptr() as *mut libc::c_void, want)
        };
        if nread < 0 {
            return nread;
        }
        total += nread as isize;
        off += nread as usize;
        remaining -= nread as usize;

        if nread == 0 {
            return total;
        }

        if now_usec() - start > TRANSFER_READ_TIMEOUT {
            return total;
        }

        if remaining > 0 {
            // Poll (non-blocking) to see if more is immediately available.
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let r = unsafe { libc::poll(&mut pfd, 1, 0) };
            if r < 1 {
                break;
            }
        }
    }

    total
}

/// Write repeatedly from `buf` until fully written or a timeout
/// (`pv__transfer_write_repeated`).
fn write_repeated(fd: RawFd, buf: &[u8]) -> isize {
    let start = now_usec();
    let mut total: isize = 0;
    let mut off = 0usize;
    let mut remaining = buf.len();

    while remaining > 0 {
        let want = remaining.min(MAX_WRITE_AT_ONCE);
        let nwritten = unsafe {
            libc::write(fd, buf[off..].as_ptr() as *const libc::c_void, want)
        };
        if nwritten < 0 {
            let e = errno();
            if e == libc::EINTR || e == libc::EAGAIN {
                return total;
            }
            return nwritten;
        }
        total += nwritten as isize;
        off += nwritten as usize;
        remaining -= nwritten as usize;

        if nwritten == 0 {
            return total;
        }
        if now_usec() - start > TRANSFER_WRITE_TIMEOUT {
            return total;
        }
    }

    total
}

/// The transfer buffer lives alongside the loop; we pass it in here.
pub struct Transfer {
    pub buffer: Vec<u8>,
    pub last_read_skip_fd: RawFd,
    pub read_errors_in_a_row: u64,
    pub read_error_warning_shown: bool,
}

impl Transfer {
    pub fn new() -> Self {
        Transfer {
            buffer: Vec::new(),
            last_read_skip_fd: -1,
            read_errors_in_a_row: 0,
            read_error_warning_shown: false,
        }
    }
}

/// Read some data (`pv__transfer_read`). Returns Ok(true) normally, Ok(false)
/// on a transient error (caller should return 0), updating eof flags.
fn transfer_read(
    state: &mut PvState,
    xfer: &mut Transfer,
    fd: RawFd,
    eof_in: &mut bool,
    eof_out: &mut bool,
) -> bool {
    let bytes_can_read = state.buffer_size as usize - state.read_position;
    let start = state.read_position;
    let nread = read_repeated(fd, &mut xfer.buffer[start..start + bytes_can_read]);

    if nread == 0 {
        *eof_in = true;
        if state.write_position >= state.read_position {
            *eof_out = true;
        }
        return true;
    } else if nread > 0 {
        xfer.read_errors_in_a_row = 0;
        state.read_position += nread as usize;
        return true;
    }

    // nread < 0: error
    let e = errno();
    if e == libc::EINTR || e == libc::EAGAIN {
        let tv = libc::timeval {
            tv_sec: 0,
            tv_usec: 10000,
        };
        let mut tv = tv;
        unsafe {
            libc::select(
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut tv,
            );
        }
        return false;
    }

    state.exit_status |= 16;
    xfer.read_errors_in_a_row += 1;

    if state.skip_errors == 0 {
        pv_error(
            state,
            &format!("{}: read failed: {}", state.current_file, errno_str()),
        );
        *eof_in = true;
        if state.write_position >= state.read_position {
            *eof_out = true;
        }
        return true;
    }

    // Skip-errors path: attempt to seek past the bad region.
    if !xfer.read_error_warning_shown {
        pv_error(
            state,
            &format!(
                "{}: warning: read errors detected: {}",
                state.current_file,
                errno_str()
            ),
        );
        xfer.read_error_warning_shown = true;
    }

    let orig_offset = unsafe { libc::lseek(fd, 0, libc::SEEK_CUR) };
    if orig_offset < 0 {
        pv_error(
            state,
            &format!("{}: file is not seekable: {}", state.current_file, errno_str()),
        );
        *eof_in = true;
        if state.write_position >= state.read_position {
            *eof_out = true;
        }
        return true;
    }

    let mut amount_to_skip: u64 = if xfer.read_errors_in_a_row < 10 {
        if xfer.read_errors_in_a_row < 5 {
            1
        } else {
            2
        }
    } else if xfer.read_errors_in_a_row < 20 {
        1u64 << (xfer.read_errors_in_a_row - 10)
    } else {
        512
    };

    if amount_to_skip > 1 {
        let mut skip_offset = orig_offset as u64 + amount_to_skip;
        skip_offset -= skip_offset % amount_to_skip;
        if skip_offset > orig_offset as u64 {
            amount_to_skip = skip_offset - orig_offset as u64;
        }
    }
    if amount_to_skip > bytes_can_read as u64 {
        amount_to_skip = bytes_can_read as u64;
    }

    let mut skip_offset =
        unsafe { libc::lseek(fd, orig_offset + amount_to_skip as i64, libc::SEEK_SET) };
    if skip_offset < 0 {
        amount_to_skip = 1;
        skip_offset =
            unsafe { libc::lseek(fd, orig_offset + amount_to_skip as i64, libc::SEEK_SET) };
    }

    let mut amount_skipped: i64 = -1;
    if skip_offset < 0 {
        *eof_in = true;
        if errno() != libc::EINVAL {
            pv_error(
                state,
                &format!(
                    "{}: failed to seek past error: {}",
                    state.current_file,
                    errno_str()
                ),
            );
        }
    } else {
        amount_skipped = skip_offset - orig_offset;
    }

    if amount_skipped > 0 {
        let rp = state.read_position;
        for b in &mut xfer.buffer[rp..rp + amount_skipped as usize] {
            *b = 0;
        }
        state.read_position += amount_skipped as usize;
        if state.skip_errors < 2 {
            pv_error(
                state,
                &format!(
                    "{}: skipped past read error: {} - {} ({} B)",
                    state.current_file, orig_offset, skip_offset, amount_skipped
                ),
            );
        }
    } else {
        *eof_in = true;
        if state.write_position >= state.read_position {
            *eof_out = true;
        }
    }

    true
}

/// Write buffered data to stdout (`pv__transfer_write`).
fn transfer_write(
    state: &mut PvState,
    xfer: &mut Transfer,
    eof_in: &mut bool,
    eof_out: &mut bool,
    lineswritten: &mut i64,
) -> bool {
    let wp = state.write_position;
    let to_write = state.to_write;
    let nwritten = write_repeated(STDOUT_FILENO, &xfer.buffer[wp..wp + to_write]);

    if nwritten == 0 {
        *eof_out = true;
        return true;
    } else if nwritten > 0 {
        let nwritten = nwritten as usize;
        if state.linemode {
            let mut lines = 0i64;
            let slice = &xfer.buffer[wp..wp + nwritten];
            if state.null {
                for &b in slice {
                    if b == 0 {
                        lines += 1;
                    }
                }
            } else {
                for &b in slice {
                    if b == b'\n' {
                        lines += 1;
                    }
                }
            }
            *lineswritten += lines;
        }

        state.write_position += nwritten;
        state.written += nwritten as i64;

        // Track last-output bytes for %A.
        if (state.components_used & PV_DISPLAY_OUTPUTBUF) != 0 && nwritten > 0 {
            let mut new_portion = nwritten;
            if new_portion > state.lastoutput_length {
                new_portion = state.lastoutput_length;
            }
            let old_portion = state.lastoutput_length - new_portion;
            if old_portion > 0 {
                state.lastoutput_buffer.copy_within(new_portion.., 0);
            }
            let src_start = state.write_position - new_portion;
            for k in 0..new_portion {
                state.lastoutput_buffer[old_portion + k] = xfer.buffer[src_start + k];
            }
        }

        if state.write_position >= state.read_position {
            state.write_position = 0;
            state.read_position = 0;
            if *eof_in {
                *eof_out = true;
            }
        }
        return true;
    }

    // nwritten < 0
    let e = errno();
    if e == libc::EINTR || e == libc::EAGAIN {
        let mut tv = libc::timeval {
            tv_sec: 0,
            tv_usec: 10000,
        };
        unsafe {
            libc::select(
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut tv,
            );
        }
        return false;
    }
    if e == libc::EPIPE {
        *eof_in = true;
        *eof_out = true;
        return false;
    }

    pv_error(state, &format!("write failed: {}", errno_str()));
    state.exit_status |= 16;
    *eof_out = true;
    state.written = -1;
    true
}

/// Transfer some data from `fd` to stdout (`pv_transfer`). Returns bytes
/// written, or negative on fatal error. `lineswritten` is set in line mode.
pub fn transfer(
    state: &mut PvState,
    xfer: &mut Transfer,
    fd: RawFd,
    eof_in: &mut bool,
    eof_out: &mut bool,
    allowed: u64,
    lineswritten: &mut i64,
) -> i64 {
    if fd != xfer.last_read_skip_fd {
        xfer.last_read_skip_fd = fd;
        xfer.read_errors_in_a_row = 0;
        xfer.read_error_warning_shown = false;
    }

    if xfer.buffer.is_empty() {
        state.buffer_size = state.target_buffer_size;
        xfer.buffer = vec![0u8; state.buffer_size as usize + 32];
    }

    if state.buffer_size < state.target_buffer_size {
        xfer.buffer
            .resize(state.target_buffer_size as usize + 32, 0);
        state.buffer_size = state.target_buffer_size;
    }

    if state.linemode {
        *lineswritten = 0;
    }

    if *eof_in && *eof_out {
        return 0;
    }

    let mut readfds: libc::fd_set = unsafe { std::mem::zeroed() };
    let mut writefds: libc::fd_set = unsafe { std::mem::zeroed() };
    unsafe {
        libc::FD_ZERO(&mut readfds);
        libc::FD_ZERO(&mut writefds);
    }
    let mut max_fd = 0;

    if !*eof_in && (state.read_position as u64) < state.buffer_size {
        unsafe {
            libc::FD_SET(fd, &mut readfds);
        }
        if fd > max_fd {
            max_fd = fd;
        }
    }

    state.to_write = state.read_position - state.write_position;
    if state.rate_limit > 0 || allowed > 0 {
        if state.to_write as u64 > allowed {
            state.to_write = allowed as usize;
        }
    }

    if !*eof_out && state.to_write > 0 {
        unsafe {
            libc::FD_SET(STDOUT_FILENO, &mut writefds);
        }
        if STDOUT_FILENO > max_fd {
            max_fd = STDOUT_FILENO;
        }
    }

    let mut tv = libc::timeval {
        tv_sec: 0,
        tv_usec: 90000,
    };
    let n = unsafe {
        libc::select(
            max_fd + 1,
            &mut readfds,
            &mut writefds,
            std::ptr::null_mut(),
            &mut tv,
        )
    };

    if n < 0 {
        if errno() == libc::EINTR {
            return 0;
        }
        pv_error(
            state,
            &format!(
                "{}: select call failed: {}: {}",
                state.current_file,
                n,
                errno_str()
            ),
        );
        state.exit_status |= 16;
        return -1;
    }

    state.written = 0;

    if unsafe { libc::FD_ISSET(fd, &readfds) } {
        if !transfer_read(state, xfer, fd, eof_in, eof_out) {
            return 0;
        }
    }

    // Line mode: only write up to and including the last newline.
    if state.to_write > 0 && state.linemode && !state.null {
        let wp = state.write_position;
        let slice = &xfer.buffer[wp..wp + state.to_write];
        if let Some(pos) = slice.iter().rposition(|&b| b == b'\n') {
            state.to_write = pos + 1;
        }
    }

    if unsafe { libc::FD_ISSET(STDOUT_FILENO, &writefds) }
        && state.read_position > state.write_position
        && state.to_write > 0
    {
        if !transfer_write(state, xfer, eof_in, eof_out, lineswritten) {
            return 0;
        }
    }

    // MAXIMISE_BUFFER_FILL: rotate written bytes out of the buffer.
    if state.write_position > 0 {
        if state.write_position < state.read_position {
            xfer.buffer
                .copy_within(state.write_position..state.read_position, 0);
            state.read_position -= state.write_position;
            state.write_position = 0;
        } else {
            state.write_position = 0;
            state.read_position = 0;
        }
    }

    state.written
}
