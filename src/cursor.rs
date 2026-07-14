//! Cursor positioning across multiple `pv` instances.
//!
//! Port of `src/pv/cursor.c`. When `-c` is used, instances coordinate via a
//! SysV shared-memory segment (keyed on the controlling tty) so that each
//! instance claims a distinct terminal row and repaints only that row using
//! absolute cursor-positioning escapes. Terminal access is serialised with a
//! POSIX write lock (falling back to a lock file if the tty can't be locked).

use crate::file::pv_error;
use crate::signal::SIG_CRS_NEEDREINIT;
use crate::state::PvState;
use std::ffi::CStr;
use std::io::Write;
use std::os::unix::io::RawFd;
use std::sync::atomic::Ordering;

const STDERR_FILENO: RawFd = 2;

/// State needed for cursor coordination (mirrors the `crs_*` fields of
/// `pvstate_s`).
pub struct Cursor {
    shmid: i32,
    pvcount: i32,
    pvmax: i32,
    y_top: *mut libc::c_int, // shared-memory Y of the topmost instance
    y_lastread: i32,
    y_offset: i32,
    needreinit: i32,
    noipc: bool,
    lock_fd: RawFd, // -2 = "try tty lock first", -1 = none, >=0 = lockfile
    lock_file: String,
    y_start: i32,
}

impl Cursor {
    pub fn new() -> Self {
        Cursor {
            shmid: -1,
            pvcount: 1,
            pvmax: 0,
            y_top: std::ptr::null_mut(),
            y_lastread: 0,
            y_offset: 0,
            needreinit: 0,
            noipc: false,
            lock_fd: -1,
            lock_file: String::new(),
            y_start: 0,
        }
    }
}

fn errno_str() -> String {
    std::io::Error::last_os_error().to_string()
}

fn errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

fn write_stderr(bytes: &[u8]) {
    let mut e = std::io::stderr();
    let _ = e.write_all(bytes);
    let _ = e.flush();
}

/// Return the tty device path for the given fd, or None.
fn ttyname_of(fd: RawFd) -> Option<String> {
    let p = unsafe { libc::ttyname(fd) };
    if p.is_null() {
        return None;
    }
    let s = unsafe { CStr::from_ptr(p) };
    s.to_str().ok().map(|s| s.to_string())
}

fn basename(path: &str) -> &str {
    match path.rsplit_once('/') {
        Some((_, b)) => b,
        None => path,
    }
}

/// Create a per-euid, per-tty lock file (`pv_crs_open_lockfile`).
fn open_lockfile(state: &mut PvState, cursor: &mut Cursor, fd: RawFd) {
    cursor.lock_fd = -1;

    let ttydev = match ttyname_of(fd) {
        Some(t) => t,
        None => {
            if !state.force {
                pv_error(
                    state,
                    &format!("failed to get terminal name: {}", errno_str()),
                );
            }
            state.cursor = false;
            return;
        }
    };

    let tmpdir = std::env::var("TMPDIR")
        .ok()
        .or_else(|| std::env::var("TMP").ok())
        .unwrap_or_else(|| "/tmp".to_string());

    let euid = unsafe { libc::geteuid() };
    cursor.lock_file = format!("{}/pv-{}-{}.lock", tmpdir, basename(&ttydev), euid);

    let c = match std::ffi::CString::new(cursor.lock_file.clone()) {
        Ok(c) => c,
        Err(_) => {
            state.cursor = false;
            return;
        }
    };
    let mut flags = libc::O_RDWR | libc::O_CREAT;
    flags |= libc::O_NOFOLLOW;
    let fd = unsafe { libc::open(c.as_ptr(), flags, 0o600) };
    if fd < 0 {
        pv_error(
            state,
            &format!(
                "{}: failed to open lock file: {}",
                cursor.lock_file,
                errno_str()
            ),
        );
        state.cursor = false;
        return;
    }
    cursor.lock_fd = fd;
}

/// Lock the terminal, falling back to a lock file (`pv_crs_lock`).
fn lock(state: &mut PvState, cursor: &mut Cursor, fd: RawFd) {
    let mut lock_fd = fd;
    if cursor.lock_fd >= 0 {
        lock_fd = cursor.lock_fd;
    }

    let mut fl: libc::flock = unsafe { std::mem::zeroed() };
    fl.l_type = libc::F_WRLCK as libc::c_short;
    fl.l_whence = libc::SEEK_SET as libc::c_short;
    fl.l_start = 0;
    fl.l_len = 1;

    while unsafe { libc::fcntl(lock_fd, libc::F_SETLKW, &fl) } < 0 {
        if errno() != libc::EINTR {
            if cursor.lock_fd == -2 {
                open_lockfile(state, cursor, fd);
                if cursor.lock_fd >= 0 {
                    lock_fd = cursor.lock_fd;
                }
            } else {
                pv_error(state, &format!("lock attempt failed: {}", errno_str()));
                return;
            }
        }
    }
}

/// Unlock the terminal (`pv_crs_unlock`).
fn unlock(cursor: &Cursor, fd: RawFd) {
    let lock_fd = if cursor.lock_fd >= 0 {
        cursor.lock_fd
    } else {
        fd
    };
    let mut fl: libc::flock = unsafe { std::mem::zeroed() };
    fl.l_type = libc::F_UNLCK as libc::c_short;
    fl.l_whence = libc::SEEK_SET as libc::c_short;
    fl.l_start = 0;
    fl.l_len = 1;
    unsafe {
        libc::fcntl(fd_for_unlock(lock_fd), libc::F_SETLK, &fl);
    }
}

fn fd_for_unlock(fd: RawFd) -> RawFd {
    fd
}

/// Update pvcount from the shared-memory segment's attach count
/// (`pv_crs_ipccount`).
fn ipccount(cursor: &mut Cursor) {
    let mut buf: libc::shmid_ds = unsafe { std::mem::zeroed() };
    unsafe {
        libc::shmctl(cursor.shmid, libc::IPC_STAT, &mut buf);
    }
    cursor.pvcount = buf.shm_nattch as i32;
    if cursor.pvcount > cursor.pvmax {
        cursor.pvmax = cursor.pvcount;
    }
}

/// Query the current cursor Y position via the ECMA-48 CPR escape
/// (`pv_crs_get_ypos`).
fn get_ypos(terminalfd: RawFd) -> i32 {
    let mut tty: libc::termios = unsafe { std::mem::zeroed() };
    let mut old_tty: libc::termios = unsafe { std::mem::zeroed() };
    unsafe {
        libc::tcgetattr(terminalfd, &mut tty);
        libc::tcgetattr(terminalfd, &mut old_tty);
    }
    tty.c_lflag &= !(libc::ICANON | libc::ECHO);
    unsafe {
        libc::tcsetattr(terminalfd, libc::TCSANOW, &tty);
    }

    let query = b"\x1b[6n";
    unsafe {
        libc::write(
            terminalfd,
            query.as_ptr() as *const libc::c_void,
            query.len(),
        );
    }

    let mut cpr = [0u8; 32];
    let r = unsafe {
        libc::read(
            terminalfd,
            cpr.as_mut_ptr() as *mut libc::c_void,
            cpr.len() - 1,
        )
    };

    // Response looks like ESC [ rows ; cols R — we want the row number, which
    // starts at offset 2 (after ESC and '[').
    let ypos = if r > 2 {
        let s = String::from_utf8_lossy(&cpr[2..r as usize]);
        crate::number::getnum_i(&s)
    } else {
        0
    };

    unsafe {
        libc::tcsetattr(terminalfd, libc::TCSANOW, &old_tty);
    }

    ypos
}

/// Initialise IPC coordination (`pv_crs_ipcinit`). Returns true on success.
fn ipcinit(state: &mut PvState, cursor: &mut Cursor, ttyfile: &str, terminalfd: RawFd) -> bool {
    let c = match std::ffi::CString::new(ttyfile) {
        Ok(c) => c,
        Err(_) => return false,
    };
    let key = unsafe { libc::ftok(c.as_ptr(), 'p' as libc::c_int) };
    if key == -1 {
        return false;
    }

    lock(state, cursor, terminalfd);
    if !state.cursor {
        return false;
    }

    cursor.shmid = unsafe {
        libc::shmget(
            key,
            std::mem::size_of::<libc::c_int>(),
            0o600 | libc::IPC_CREAT,
        )
    };
    if cursor.shmid < 0 {
        unlock(cursor, terminalfd);
        return false;
    }

    let addr = unsafe { libc::shmat(cursor.shmid, std::ptr::null(), 0) };
    if addr as isize == -1 {
        unlock(cursor, terminalfd);
        return false;
    }
    cursor.y_top = addr as *mut libc::c_int;

    ipccount(cursor);

    // If we're the first to attach, initialise the shared Y position.
    if cursor.pvcount < 2 {
        cursor.y_start = get_ypos(terminalfd);
        unsafe {
            *cursor.y_top = cursor.y_start;
        }
        cursor.y_lastread = cursor.y_start;
    }

    cursor.y_offset = cursor.pvcount - 1;
    if cursor.y_offset < 0 {
        cursor.y_offset = 0;
    }

    // Otherwise read the top Y from shared memory.
    if cursor.pvcount > 1 {
        cursor.y_start = unsafe { *cursor.y_top };
        cursor.y_lastread = cursor.y_start;
    }

    unlock(cursor, terminalfd);
    true
}

/// Initialise cursor positioning (`pv_crs_init`).
pub fn init(state: &mut PvState, cursor: &mut Cursor) {
    cursor.lock_fd = -2;
    cursor.lock_file.clear();

    if !state.cursor {
        return;
    }

    let ttyfile = match ttyname_of(STDERR_FILENO) {
        Some(t) => t,
        None => {
            state.cursor = false;
            return;
        }
    };

    let c = match std::ffi::CString::new(ttyfile.clone()) {
        Ok(c) => c,
        Err(_) => {
            state.cursor = false;
            return;
        }
    };
    let fd = unsafe { libc::open(c.as_ptr(), libc::O_RDWR) };
    if fd < 0 {
        pv_error(
            state,
            &format!("failed to open terminal: {}: {}", ttyfile, errno_str()),
        );
        state.cursor = false;
        return;
    }

    if !ipcinit(state, cursor, &ttyfile, fd) {
        cursor.noipc = true;
    }

    // Without IPC we still need our own Y coordinate.
    if cursor.noipc {
        lock(state, cursor, fd);
        cursor.y_start = get_ypos(fd);
        // Move down a line so other instances get a distinct initial ypos.
        if cursor.y_start > 0 {
            write_stderr(b"\n");
        }
        unlock(cursor, fd);
        if cursor.y_start < 1 {
            state.cursor = false;
        }
    }

    unsafe {
        libc::close(fd);
    }
}

/// Reinitialise cursor position after being foregrounded (`pv_crs_reinit`).
fn reinit(cursor: &mut Cursor) {
    lock_stderr(cursor);
    cursor.needreinit -= 1;
    if cursor.y_offset < 1 {
        cursor.needreinit = 0;
    }
    if cursor.needreinit > 0 {
        unlock(cursor, STDERR_FILENO);
        return;
    }
    cursor.y_start = get_ypos(STDERR_FILENO);
    if cursor.y_offset < 1 && !cursor.y_top.is_null() {
        unsafe {
            *cursor.y_top = cursor.y_start;
        }
    }
    cursor.y_lastread = cursor.y_start;
    unlock(cursor, STDERR_FILENO);
}

fn lock_stderr(cursor: &mut Cursor) {
    // Locking stderr never needs to open a lock file for the first time here,
    // but pv still routes through the same helper; we call a minimal version.
    let lock_fd = if cursor.lock_fd >= 0 {
        cursor.lock_fd
    } else {
        STDERR_FILENO
    };
    let mut fl: libc::flock = unsafe { std::mem::zeroed() };
    fl.l_type = libc::F_WRLCK as libc::c_short;
    fl.l_whence = libc::SEEK_SET as libc::c_short;
    fl.l_start = 0;
    fl.l_len = 1;
    loop {
        let rc = unsafe { libc::fcntl(lock_fd, libc::F_SETLKW, &fl) };
        if rc >= 0 || errno() != libc::EINTR {
            break;
        }
    }
}

/// Output a single-line update, moving the cursor to our row (`pv_crs_update`).
pub fn update(state: &mut PvState, cursor: &mut Cursor, s: &str) {
    // Drain any pending reinit request set by the SIGCONT handler.
    let pending = SIG_CRS_NEEDREINIT.swap(0, Ordering::SeqCst);
    if pending > 0 {
        cursor.needreinit += pending;
        if cursor.needreinit > 3 {
            cursor.needreinit = 3;
        }
    }

    if !cursor.noipc {
        if cursor.needreinit > 0 {
            reinit(cursor);
        }

        ipccount(cursor);
        if !cursor.y_top.is_null() {
            let top = unsafe { *cursor.y_top };
            if cursor.y_lastread != top {
                cursor.y_start = top;
                cursor.y_lastread = top;
            }
        }

        if cursor.needreinit > 0 {
            return;
        }
    }

    let mut y = cursor.y_start;

    // Scroll handling when multiple instances approach the screen bottom.
    if !cursor.noipc
        && (cursor.y_start + cursor.pvmax) > state.height as i32
        && !cursor.y_top.is_null()
    {
        let mut offs = (cursor.y_start + cursor.pvmax) - state.height as i32;
        cursor.y_start -= offs;
        if cursor.y_start < 1 {
            cursor.y_start = 1;
        }
        if cursor.y_offset == 0 {
            lock_stderr(cursor);
            let pos = format!("\x1b[{};1H", state.height);
            write_stderr(pos.as_bytes());
            while offs > 0 {
                write_stderr(b"\n");
                offs -= 1;
            }
            unlock(cursor, STDERR_FILENO);
        }
    }

    if !cursor.noipc {
        y = cursor.y_start + cursor.y_offset;
    }

    if y < 1 || y > 999999 {
        y = 1;
    }
    let pos = format!("\x1b[{};1H", y);

    lock_stderr(cursor);
    write_stderr(pos.as_bytes());
    write_stderr(s.as_bytes());
    unlock(cursor, STDERR_FILENO);
}

/// Reposition the cursor to a final resting position and clean up IPC
/// (`pv_crs_fini`).
pub fn fini(state: &mut PvState, cursor: &mut Cursor) {
    let mut y = cursor.y_start;

    if cursor.pvmax > 0 && !cursor.noipc {
        y += cursor.pvmax - 1;
    }

    if y > state.height as i32 {
        y = state.height as i32;
    }
    if y < 1 || y > 999999 {
        y = 1;
    }

    let pos = format!("\x1b[{};1H\n", y);

    lock_stderr(cursor);
    write_stderr(pos.as_bytes());

    if !cursor.noipc {
        ipccount(cursor);
        if !cursor.y_top.is_null() {
            unsafe {
                libc::shmdt(cursor.y_top as *const libc::c_void);
            }
        }
        // If we're the last instance, remove the shared segment.
        if cursor.pvcount < 2 {
            unsafe {
                libc::shmctl(cursor.shmid, libc::IPC_RMID, std::ptr::null_mut());
            }
        }
    }

    unlock(cursor, STDERR_FILENO);

    if cursor.lock_fd >= 0 {
        unsafe {
            libc::close(cursor.lock_fd);
        }
        if let Ok(c) = std::ffi::CString::new(cursor.lock_file.clone()) {
            unsafe {
                libc::unlink(c.as_ptr());
            }
        }
    }
}
