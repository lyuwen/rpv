//! Internal PV state and configuration.
//!
//! Port of `struct pvstate_s` from `src/include/pv-internal.h` plus the
//! setters in `src/pv/state.c`.

use crate::options::Opts;

// Display component bitmask (matches pv-internal.h).
pub const PV_DISPLAY_PROGRESS: u32 = 1;
pub const PV_DISPLAY_TIMER: u32 = 2;
pub const PV_DISPLAY_ETA: u32 = 4;
pub const PV_DISPLAY_RATE: u32 = 8;
pub const PV_DISPLAY_AVERAGERATE: u32 = 16;
pub const PV_DISPLAY_BYTES: u32 = 32;
pub const PV_DISPLAY_NAME: u32 = 64;
pub const PV_DISPLAY_BUFPERCENT: u32 = 128;
pub const PV_DISPLAY_OUTPUTBUF: u32 = 256;
pub const PV_DISPLAY_FINETA: u32 = 512;

pub const RATE_GRANULARITY: i64 = 100_000; // usec between -L rate chunks
#[allow(dead_code)]
pub const REMOTE_INTERVAL: i64 = 100_000; // usec between checks for -R
pub const BUFFER_SIZE: u64 = 409_600; // default transfer buffer size
pub const BUFFER_SIZE_MAX: u64 = 524_288; // max auto transfer buffer size
pub const MAX_READ_AT_ONCE: usize = 524_288;
pub const MAX_WRITE_AT_ONCE: usize = 524_288;
pub const TRANSFER_READ_TIMEOUT: i64 = 90_000; // usec
pub const TRANSFER_WRITE_TIMEOUT: i64 = 900_000; // usec

/// One segment of a parsed format string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Segment {
    Progress,
    Timer,
    Eta,
    Fineta,
    Rate,
    AverageRate,
    Bytes,
    BufPercent,
    Name,
    LastOutput,
    Literal(String),
}

/// The full PV state: configuration plus mutable display/transfer state.
pub struct PvState {
    // ---- Input files ----
    pub input_files: Vec<String>,

    // ---- Program control ----
    pub force: bool,
    pub cursor: bool,
    pub numeric: bool,
    pub wait: bool,
    pub linemode: bool,
    pub null: bool,
    pub no_op: bool,
    pub skip_errors: u8,
    pub stop_at_size: bool,
    pub no_splice: bool,
    pub rate_limit: u64,
    pub target_buffer_size: u64,
    pub size: u64,
    pub interval: f64,
    pub delay_start: f64,
    pub watch_pid: u32,
    pub watch_fd: i32,
    pub width: u32,
    pub height: u32,
    pub name: Option<String>,
    pub default_format: String,
    pub format_string: Option<String>,

    // ---- Program status ----
    pub program_name: String,
    pub current_file: String,
    pub exit_status: i32,

    // ---- Display state ----
    pub percentage: i64,
    pub prev_elapsed_sec: f64,
    pub prev_rate: f64,
    pub prev_trans: f64,
    pub initial_offset: u64,
    pub lastoutput_length: usize,
    pub lastoutput_buffer: Vec<u8>,
    pub prev_width: u32,
    pub prev_length: usize,
    pub components_used: u32,
    pub segments: Vec<Segment>,
    pub reparse_display: bool,
    pub display_visible: bool,

    // ---- Transient display strings ----
    pub str_name: String,
    pub str_transferred: String,
    pub str_bufpercent: String,
    pub str_timer: String,
    pub str_rate: String,
    pub str_average_rate: String,
    pub str_progress: String,
    pub str_lastoutput: String,
    pub str_eta: String,
    pub str_fineta: String,

    // ---- Transfer state ----
    pub read_position: usize,
    pub write_position: usize,
    pub buffer_size: u64,
    pub to_write: usize,
    pub written: i64,
    pub splice_used: bool,
}

impl PvState {
    pub fn new(program_name: &str) -> Self {
        PvState {
            input_files: Vec::new(),
            force: false,
            cursor: false,
            numeric: false,
            wait: false,
            linemode: false,
            null: false,
            no_op: false,
            skip_errors: 0,
            stop_at_size: false,
            no_splice: false,
            rate_limit: 0,
            target_buffer_size: 0,
            size: 0,
            interval: 1.0,
            delay_start: 0.0,
            watch_pid: 0,
            watch_fd: -1,
            width: 80,
            height: 25,
            name: None,
            default_format: String::new(),
            format_string: None,
            program_name: program_name.to_string(),
            current_file: "none".to_string(),
            exit_status: 0,
            percentage: 0,
            prev_elapsed_sec: 0.0,
            prev_rate: 0.0,
            prev_trans: 0.0,
            initial_offset: 0,
            lastoutput_length: 0,
            lastoutput_buffer: vec![0u8; 256],
            prev_width: 0,
            prev_length: 0,
            components_used: 0,
            segments: Vec::new(),
            reparse_display: true,
            display_visible: false,
            str_name: String::new(),
            str_transferred: String::new(),
            str_bufpercent: String::new(),
            str_timer: String::new(),
            str_rate: String::new(),
            str_average_rate: String::new(),
            str_progress: String::new(),
            str_lastoutput: String::new(),
            str_eta: String::new(),
            str_fineta: String::new(),
            read_position: 0,
            write_position: 0,
            buffer_size: 0,
            to_write: 0,
            written: 0,
            splice_used: false,
        }
    }

    /// Apply parsed options to the state (mirrors the block in `main.c`).
    pub fn apply_opts(&mut self, opts: &Opts) {
        self.interval = opts.interval;
        self.width = opts.width;
        self.height = opts.height;
        self.no_op = opts.no_op;
        self.force = opts.force;
        self.cursor = opts.cursor;
        self.numeric = opts.numeric;
        self.wait = opts.wait;
        self.delay_start = opts.delay_start;
        self.linemode = opts.linemode;
        self.null = opts.null;
        self.skip_errors = opts.skip_errors;
        self.stop_at_size = opts.stop_at_size;
        self.rate_limit = opts.rate_limit;
        self.target_buffer_size = opts.buffer_size;
        self.no_splice = opts.no_splice;
        self.size = opts.size;
        self.name = opts.name.clone();
        self.format_string = opts.format.clone();
        self.watch_pid = opts.watch_pid;
        self.watch_fd = opts.watch_fd;

        self.set_format(
            opts.progress,
            opts.timer,
            opts.eta,
            opts.fineta,
            opts.rate,
            opts.average_rate,
            opts.bytes,
            opts.bufpercent,
            opts.lastwritten,
            opts.name.clone(),
        );
    }

    /// Build the default format string from old-style flags
    /// (`pv_state_set_format`).
    #[allow(clippy::too_many_arguments)]
    pub fn set_format(
        &mut self,
        progress: bool,
        timer: bool,
        eta: bool,
        fineta: bool,
        rate: bool,
        average_rate: bool,
        bytes: bool,
        bufpercent: bool,
        lastwritten: u32,
        name: Option<String>,
    ) {
        let mut fmt = String::new();
        let add = |cond: bool, s: &str, fmt: &mut String| {
            if cond {
                if !fmt.is_empty() {
                    fmt.push(' ');
                }
                fmt.push_str(s);
            }
        };
        add(name.is_some(), "%N", &mut fmt);
        add(bytes, "%b", &mut fmt);
        add(bufpercent, "%T", &mut fmt);
        add(timer, "%t", &mut fmt);
        add(rate, "%r", &mut fmt);
        add(average_rate, "%a", &mut fmt);
        add(progress, "%p", &mut fmt);
        add(eta, "%e", &mut fmt);
        add(fineta, "%I", &mut fmt);
        if lastwritten > 0 {
            let s = format!("%{}A", lastwritten);
            add(true, &s, &mut fmt);
        }
        self.default_format = fmt;
        self.name = name;
        self.reparse_display = true;
    }
}
