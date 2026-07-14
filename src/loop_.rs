//! The main transfer loop.
//!
//! Port of `pv_main_loop` from `src/pv/loop.c`.

use crate::cursor::{self, Cursor};
use crate::display;
use crate::file::next_file;
use crate::signal;
use crate::state::*;
use crate::terminal;
use crate::transfer::{transfer, Transfer};
use std::io::Write;
use std::os::unix::io::RawFd;
use std::sync::atomic::Ordering;

const STDERR_FILENO: RawFd = 2;

struct Tv {
    sec: i64,
    usec: i64,
}

fn gettimeofday() -> Tv {
    let mut tv = libc::timeval {
        tv_sec: 0,
        tv_usec: 0,
    };
    unsafe {
        libc::gettimeofday(&mut tv, std::ptr::null_mut());
    }
    Tv {
        sec: tv.tv_sec as i64,
        usec: tv.tv_usec as i64,
    }
}

fn tv_add_usec(val: &mut Tv, usec: i64) {
    val.usec += usec;
    while val.usec < 0 {
        val.sec -= 1;
        val.usec += 1_000_000;
    }
    while val.usec >= 1_000_000 {
        val.sec += 1;
        val.usec -= 1_000_000;
    }
}

/// Write the assembled display string to stderr (`pv_display` output half).
fn write_display(state: &mut PvState, cursor: &mut Cursor, display_str: &str) {
    let mut stderr = std::io::stderr();
    if state.numeric {
        let _ = stderr.write_all(display_str.as_bytes());
        let _ = stderr.flush();
    } else if state.cursor {
        // Cursor mode: move to our row and repaint it in place.
        cursor::update(state, cursor, display_str);
        state.display_visible = true;
    } else {
        let _ = stderr.write_all(display_str.as_bytes());
        let _ = stderr.write_all(b"\r");
        let _ = stderr.flush();
        state.display_visible = true;
    }
}

/// Run the main pipe-and-display loop. Returns the exit status.
pub fn main_loop(state: &mut PvState) -> i32 {
    let mut xfer = Transfer::new();
    let mut cursor = Cursor::new();

    let mut eof_in = false;
    let mut eof_out = false;
    let mut total_written: i64 = 0;
    let mut since_last: i64 = 0;
    state.initial_offset = 0;

    // Initialise cursor positioning (may disable state.cursor on failure).
    cursor::init(state, &mut cursor);

    let start_time = gettimeofday();
    #[allow(unused_assignments)]
    let mut cur_time = gettimeofday();
    // start_time is re-anchored when -W fires; keep a mutable copy.
    let mut start_time = start_time;

    let mut next_update = Tv {
        sec: start_time.sec,
        usec: start_time.usec,
    };
    if state.delay_start > 0.0 && state.delay_start > state.interval {
        tv_add_usec(&mut next_update, (1_000_000.0 * state.delay_start) as i64);
    } else {
        tv_add_usec(&mut next_update, (1_000_000.0 * state.interval) as i64);
    }

    let mut next_ratecheck = Tv {
        sec: start_time.sec,
        usec: start_time.usec,
    };

    let mut target: f64 = 0.0;
    let mut final_update = false;
    let mut n = 0usize;

    let mut fd = next_file(state, n, -1);
    if fd < 0 {
        if state.cursor {
            cursor::fini(state, &mut cursor);
        }
        return state.exit_status;
    }

    // Set target buffer size from the first file's block size if not given.
    if state.target_buffer_size == 0 {
        let mut sb: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(fd, &mut sb) } == 0 {
            let mut sz = sb.st_blksize as u64 * 32;
            if sz > BUFFER_SIZE_MAX {
                sz = BUFFER_SIZE_MAX;
            }
            state.target_buffer_size = sz;
        }
    }
    if state.target_buffer_size == 0 {
        state.target_buffer_size = BUFFER_SIZE;
    }

    let mut wait = state.wait;

    while !(eof_in && eof_out) || !final_update {
        let mut cansend: u64 = 0;

        if signal::SIG_ABORT.load(Ordering::SeqCst) {
            break;
        }

        if state.rate_limit > 0 {
            cur_time = gettimeofday();
            if cur_time.sec > next_ratecheck.sec
                || (cur_time.sec == next_ratecheck.sec && cur_time.usec >= next_ratecheck.usec)
            {
                target += state.rate_limit as f64 / (1_000_000 / RATE_GRANULARITY) as f64;
                tv_add_usec(&mut next_ratecheck, RATE_GRANULARITY);
            }
            cansend = if target < 0.0 { 0 } else { target as u64 };
        }

        // stop-at-size clamping.
        if state.size > 0 && state.stop_at_size {
            if (state.size as i64) < total_written + cansend as i64
                || (cansend == 0 && state.rate_limit == 0)
            {
                let remaining = state.size as i64 - total_written;
                cansend = if remaining <= 0 { 0 } else { remaining as u64 };
                if remaining <= 0 {
                    eof_in = true;
                    eof_out = true;
                }
            }
        }

        let mut lineswritten: i64 = 0;
        let written: i64;
        if state.size > 0 && state.stop_at_size && cansend == 0 && eof_in && eof_out {
            written = 0;
        } else {
            written = transfer(
                state,
                &mut xfer,
                fd,
                &mut eof_in,
                &mut eof_out,
                cansend,
                &mut lineswritten,
            );
        }

        if written < 0 {
            if state.cursor {
                cursor::fini(state, &mut cursor);
            }
            return state.exit_status;
        }

        if state.linemode {
            since_last += lineswritten;
            total_written += lineswritten;
            if state.rate_limit > 0 {
                target -= lineswritten as f64;
            }
        } else {
            since_last += written;
            total_written += written;
            if state.rate_limit > 0 {
                target -= written as f64;
            }
        }

        if eof_in && eof_out && n < state.input_files.len() - 1 {
            n += 1;
            fd = next_file(state, n, fd);
            if fd < 0 {
                if state.cursor {
                    cursor::fini(state, &mut cursor);
                }
                return state.exit_status;
            }
            eof_in = false;
            eof_out = false;
        }

        cur_time = gettimeofday();

        if eof_in && eof_out {
            final_update = true;
            if state.display_visible || state.delay_start == 0.0 {
                next_update.sec = cur_time.sec - 1;
            }
        }

        if state.no_op {
            continue;
        }

        // -W: wait for the first byte/line.
        if wait {
            if state.linemode {
                if lineswritten < 1 {
                    continue;
                }
            } else if written < 1 {
                continue;
            }
            wait = false;
            signal::nopause();
            // Reset the timer to start now.
            let st = gettimeofday();
            start_time = Tv {
                sec: st.sec,
                usec: st.usec,
            };
            signal::SIG_TOFFSET_USEC.store(0, Ordering::SeqCst);
            signal::allowpause();
            next_update.sec = st.sec;
            next_update.usec = st.usec;
            tv_add_usec(&mut next_update, (1_000_000.0 * state.interval) as i64);
        }

        if cur_time.sec < next_update.sec
            || (cur_time.sec == next_update.sec && cur_time.usec < next_update.usec)
        {
            continue;
        }

        tv_add_usec(&mut next_update, (1_000_000.0 * state.interval) as i64);
        if next_update.sec < cur_time.sec {
            next_update.sec = cur_time.sec;
            next_update.usec = cur_time.usec;
        } else if next_update.sec == cur_time.sec && next_update.usec < cur_time.usec {
            next_update.usec = cur_time.usec;
        }

        let toffset_usec = signal::SIG_TOFFSET_USEC.load(Ordering::SeqCst);
        let mut init = Tv {
            sec: start_time.sec + toffset_usec / 1_000_000,
            usec: start_time.usec + toffset_usec % 1_000_000,
        };
        if init.usec >= 1_000_000 {
            init.sec += 1;
            init.usec -= 1_000_000;
        }
        if init.usec < 0 {
            init.sec -= 1;
            init.usec += 1_000_000;
        }

        let elapsed = (cur_time.sec - init.sec) as f64
            + (cur_time.usec - init.usec) as f64 / 1_000_000.0;

        if final_update {
            since_last = -1;
        }

        if signal::SIG_NEWSIZE.swap(false, Ordering::SeqCst) {
            let (mut w, mut h) = (state.width, state.height);
            terminal::screensize(&mut w, &mut h);
            state.width = w;
            state.height = h;
        }

        if state.reparse_display {
            display::format_init(state);
            state.reparse_display = false;
        }

        let disp = display::format(state, elapsed, since_last, total_written);
        write_display(state, &mut cursor, &disp);

        since_last = 0;
    }

    if state.cursor {
        cursor::fini(state, &mut cursor);
    } else if !state.numeric && !state.no_op && state.display_visible {
        let _ = std::io::stderr().write_all(b"\n");
        let _ = std::io::stderr().flush();
    }

    if signal::SIG_ABORT.load(Ordering::SeqCst) {
        state.exit_status |= 32;
    }

    if fd >= 0 && fd != 0 {
        unsafe {
            libc::close(fd);
        }
    }

    let _ = STDERR_FILENO;
    state.exit_status
}
