//! Signal handling.
//!
//! Port of `src/pv/signal.c`. Uses global atomics for the signal flags since
//! signal handlers cannot safely touch complex state. The main loop reads these
//! flags each iteration.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicI32, Ordering};

pub static SIG_ABORT: AtomicBool = AtomicBool::new(false);
pub static SIG_NEWSIZE: AtomicBool = AtomicBool::new(false);

/// Total time (usec) spent stopped via SIGTSTP, applied as a timer offset.
pub static SIG_TOFFSET_USEC: AtomicI64 = AtomicI64::new(0);
/// Time (usec since epoch) of the last SIGTSTP, 0 if not stopped.
static SIG_TSTP_TIME_USEC: AtomicI64 = AtomicI64::new(0);

/// Cursor mode: set when we return from being backgrounded and need to
/// re-establish our cursor row (mirrors pv's `crs_needreinit`).
pub static SIG_CRS_NEEDREINIT: AtomicI32 = AtomicI32::new(0);

/// Bump the cursor-reinit counter (mirrors `pv_crs_needreinit`): add 2, cap 3.
pub fn crs_needreinit() {
    let mut cur = SIG_CRS_NEEDREINIT.load(Ordering::SeqCst);
    cur += 2;
    if cur > 3 {
        cur = 3;
    }
    SIG_CRS_NEEDREINIT.store(cur, Ordering::SeqCst);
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

extern "C" fn handle_term(_sig: libc::c_int) {
    SIG_ABORT.store(true, Ordering::SeqCst);
}

extern "C" fn handle_winch(_sig: libc::c_int) {
    SIG_NEWSIZE.store(true, Ordering::SeqCst);
}

extern "C" fn handle_tstp(_sig: libc::c_int) {
    SIG_TSTP_TIME_USEC.store(now_usec(), Ordering::SeqCst);
    unsafe {
        libc::raise(libc::SIGSTOP);
    }
}

extern "C" fn handle_cont(_sig: libc::c_int) {
    SIG_NEWSIZE.store(true, Ordering::SeqCst);
    let tstp = SIG_TSTP_TIME_USEC.swap(0, Ordering::SeqCst);
    if tstp != 0 {
        let delta = now_usec() - tstp;
        SIG_TOFFSET_USEC.fetch_add(delta, Ordering::SeqCst);
    }
    // Cursor mode needs to re-establish its row after being foregrounded.
    crs_needreinit();
}

unsafe fn install(sig: libc::c_int, handler: libc::sighandler_t) {
    let mut sa: libc::sigaction = std::mem::zeroed();
    sa.sa_sigaction = handler;
    libc::sigemptyset(&mut sa.sa_mask);
    sa.sa_flags = 0;
    libc::sigaction(sig, &sa, std::ptr::null_mut());
}

/// Install signal handlers (`pv_sig_init`).
pub fn init() {
    SIG_ABORT.store(false, Ordering::SeqCst);
    SIG_NEWSIZE.store(false, Ordering::SeqCst);
    SIG_TOFFSET_USEC.store(0, Ordering::SeqCst);
    SIG_TSTP_TIME_USEC.store(0, Ordering::SeqCst);

    unsafe {
        install(libc::SIGPIPE, libc::SIG_IGN);
        install(libc::SIGTSTP, handle_tstp as *const () as usize);
        install(libc::SIGCONT, handle_cont as *const () as usize);
        install(libc::SIGWINCH, handle_winch as *const () as usize);
        install(libc::SIGINT, handle_term as *const () as usize);
        install(libc::SIGHUP, handle_term as *const () as usize);
        install(libc::SIGTERM, handle_term as *const () as usize);
    }
}

/// Restore default handlers (`pv_sig_fini`). Best-effort.
pub fn fini() {
    unsafe {
        install(libc::SIGPIPE, libc::SIG_DFL);
        install(libc::SIGTSTP, libc::SIG_DFL);
        install(libc::SIGCONT, libc::SIG_DFL);
        install(libc::SIGWINCH, libc::SIG_DFL);
        install(libc::SIGINT, libc::SIG_DFL);
        install(libc::SIGHUP, libc::SIG_DFL);
        install(libc::SIGTERM, libc::SIG_DFL);
    }
}

/// Temporarily stop reacting to SIGTSTP/SIGCONT (`pv_sig_nopause`).
pub fn nopause() {
    unsafe {
        install(libc::SIGTSTP, libc::SIG_IGN);
        install(libc::SIGCONT, libc::SIG_DFL);
    }
}

/// Resume reacting to SIGTSTP/SIGCONT (`pv_sig_allowpause`).
pub fn allowpause() {
    unsafe {
        install(libc::SIGTSTP, handle_tstp as *const () as usize);
        install(libc::SIGCONT, handle_cont as *const () as usize);
    }
}
