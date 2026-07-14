//! rpv — a Rust port of pv (pipe viewer).
//!
//! Entry point: parse options, set up state, and run the transfer loop.
//! Port of `src/main/main.c`.

mod cursor;
mod display;
mod file;
mod help;
mod loop_;
mod number;
mod options;
mod signal;
mod state;
mod terminal;
mod transfer;

use options::{parse, ParseResult};
use state::PvState;
use std::io::Write;
use std::os::unix::io::RawFd;

const STDERR_FILENO: RawFd = 2;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let code = run(args);
    std::process::exit(code);
}

fn run(args: Vec<String>) -> i32 {
    let opts = match parse(args) {
        ParseResult::Help => {
            help::display_help();
            return 0;
        }
        ParseResult::Version => {
            help::display_version();
            return 0;
        }
        ParseResult::Error(code) => return code,
        ParseResult::Opts(o) => o,
    };

    // Remote control (-R) is not supported in this port.
    if opts.remote > 0 {
        eprintln!("{}: IPC not supported on this system", opts.program_name);
        return 1;
    }

    let mut state = PvState::new(&opts.program_name);

    // Write a PID file if -P was given.
    if let Some(pidfile) = &opts.pidfile {
        match std::fs::File::create(pidfile) {
            Ok(mut f) => {
                let pid = unsafe { libc::getpid() };
                let _ = writeln!(f, "{}", pid);
            }
            Err(e) => {
                eprintln!("{}: {}: {}", opts.program_name, pidfile, e);
                return 1;
            }
        }
    }

    // Copy files, defaulting to stdin.
    let mut opts = opts;
    if opts.argv.is_empty() {
        opts.argv.push("-".to_string());
    }
    state.input_files = opts.argv.clone();

    if opts.watch_pid == 0 {
        // Calculate total size if none given and not in line mode.
        if opts.size == 0 && !opts.linemode {
            state.input_files = opts.argv.clone();
            opts.size = file::calc_total_size(&mut state);
            // calc_total_size may have pruned unreadable files.
            opts.argv = state.input_files.clone();
        }
        // If the size is unknown, disable ETA.
        if opts.size < 1 {
            opts.eta = false;
        }
    }

    // Nothing to display?
    if !terminal::stderr_is_tty() && !opts.force && !opts.numeric {
        opts.no_op = true;
    }

    // Auto-detect width/height.
    if opts.width == 0 || opts.height == 0 {
        let mut w = 0u32;
        let mut h = 0u32;
        terminal::screensize(&mut w, &mut h);
        if opts.width == 0 {
            opts.width = w;
        }
        if opts.height == 0 {
            opts.height = h;
        }
    }
    if opts.width < 1 {
        opts.width = 80;
    }
    if opts.height < 1 {
        opts.height = 25;
    }
    if opts.width > 999999 {
        opts.width = 999999;
    }
    if opts.height > 999999 {
        opts.height = 999999;
    }

    // Interval bounds.
    if opts.interval < 0.1 {
        opts.interval = 0.1;
    }
    if opts.interval > 600.0 {
        opts.interval = 600.0;
    }

    // calc_total_size may have enabled stop-at-size (block-device output);
    // preserve that across apply_opts.
    let derived_stop_at_size = state.stop_at_size;
    state.apply_opts(&opts);
    if derived_stop_at_size {
        state.stop_at_size = true;
    }

    // Watching file descriptors is not supported in this port.
    if opts.watch_pid != 0 {
        eprintln!(
            "{}: watching file descriptors is not supported by this build",
            opts.program_name
        );
        if let Some(pidfile) = &opts.pidfile {
            let _ = std::fs::remove_file(pidfile);
        }
        return 1;
    }

    signal::init();
    let retcode = loop_::main_loop(&mut state);
    signal::fini();

    if let Some(pidfile) = &opts.pidfile {
        let _ = std::fs::remove_file(pidfile);
    }

    let _ = STDERR_FILENO;
    retcode
}
