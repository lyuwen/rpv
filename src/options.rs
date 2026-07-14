//! Command-line option parsing.
//!
//! Port of `src/main/options.c` from pv, using a hand-written getopt-style
//! parser so behaviour (short-option clustering, `--long=value`, `--`
//! terminator, `-` as a file) matches the original.

use crate::number::{getnum_check, getnum_d, getnum_i, getnum_ll, NumType};

/// Run-time options, mirroring `struct opts_s`.
#[derive(Debug, Clone)]
pub struct Opts {
    pub program_name: String,

    pub progress: bool,
    pub timer: bool,
    pub eta: bool,
    pub fineta: bool,
    pub rate: bool,
    pub average_rate: bool,
    pub bytes: bool,
    pub bufpercent: bool,
    pub lastwritten: u32,

    pub force: bool,
    pub cursor: bool,
    pub numeric: bool,
    pub wait: bool,
    pub linemode: bool,
    pub null: bool,
    pub no_op: bool,

    pub rate_limit: u64,
    pub buffer_size: u64,
    pub remote: i32,
    pub size: u64,
    pub no_splice: bool,
    pub skip_errors: u8,
    pub stop_at_size: bool,
    pub interval: f64,
    pub delay_start: f64,
    pub watch_pid: u32,
    pub watch_fd: i32,
    pub width: u32,
    pub height: u32,
    pub name: Option<String>,
    pub format: Option<String>,
    pub pidfile: Option<String>,

    pub argv: Vec<String>,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            program_name: "pv".to_string(),
            progress: false,
            timer: false,
            eta: false,
            fineta: false,
            rate: false,
            average_rate: false,
            bytes: false,
            bufpercent: false,
            lastwritten: 0,
            force: false,
            cursor: false,
            numeric: false,
            wait: false,
            linemode: false,
            null: false,
            no_op: false,
            rate_limit: 0,
            buffer_size: 0,
            remote: 0,
            size: 0,
            no_splice: false,
            skip_errors: 0,
            stop_at_size: false,
            interval: 1.0,
            delay_start: 0.0,
            watch_pid: 0,
            watch_fd: -1,
            width: 0,
            height: 0,
            name: None,
            format: None,
            pidfile: None,
            argv: Vec::new(),
        }
    }
}

/// Outcome of parsing.
pub enum ParseResult {
    /// Successfully parsed options.
    Opts(Box<Opts>),
    /// Print help and exit 0.
    Help,
    /// Print version and exit 0.
    Version,
    /// An error occurred; the message has already been printed. Carries the
    /// exit status the program should use (64 for option errors).
    Error(i32),
}

/// Does the given short option take an argument?
fn takes_arg(c: char) -> bool {
    matches!(
        c,
        'A' | 'D' | 's' | 'i' | 'w' | 'H' | 'N' | 'F' | 'L' | 'B' | 'R' | 'P' | 'd'
    )
}

fn long_to_short(name: &str) -> Option<char> {
    Some(match name {
        "help" => 'h',
        "version" => 'V',
        "progress" => 'p',
        "timer" => 't',
        "eta" => 'e',
        "fineta" => 'I',
        "rate" => 'r',
        "average-rate" => 'a',
        "bytes" => 'b',
        "buffer-percent" => 'T',
        "last-written" => 'A',
        "force" => 'f',
        "numeric" => 'n',
        "quiet" => 'q',
        "cursor" => 'c',
        "wait" => 'W',
        "delay-start" => 'D',
        "size" => 's',
        "line-mode" => 'l',
        "null" => '0',
        "interval" => 'i',
        "width" => 'w',
        "height" => 'H',
        "name" => 'N',
        "format" => 'F',
        "rate-limit" => 'L',
        "buffer-size" => 'B',
        "no-splice" => 'C',
        "skip-errors" => 'E',
        "stop-at-size" => 'S',
        "remote" => 'R',
        "pidfile" => 'P',
        "watchfd" => 'd',
        _ => return None,
    })
}

struct Lexer {
    args: Vec<String>,
    idx: usize,
    /// Position within a clustered short-option group (e.g. `-pte`).
    cluster: Option<(String, usize)>,
    /// Once we hit `--`, everything is a positional.
    no_more_opts: bool,
}

enum Token {
    /// A short option and, if it takes one, its argument.
    Opt(char, Option<String>),
    /// A positional (non-option) argument.
    Positional(String),
    /// An unknown option was encountered (carries the offending token for
    /// potential diagnostics).
    #[allow(dead_code)]
    Unknown(String),
    /// A long option requested an argument via `=value`.
    LongOpt(char, Option<String>),
    End,
}

impl Lexer {
    fn new(args: Vec<String>) -> Self {
        Lexer {
            args,
            idx: 0,
            cluster: None,
            no_more_opts: false,
        }
    }

    fn take_next_word(&mut self) -> Option<String> {
        if self.idx < self.args.len() {
            let w = self.args[self.idx].clone();
            self.idx += 1;
            Some(w)
        } else {
            None
        }
    }

    fn next(&mut self) -> Token {
        // Continue a clustered short-option group if we're in one.
        if let Some((group, pos)) = self.cluster.clone() {
            let bytes = group.as_bytes();
            if pos < bytes.len() {
                let c = bytes[pos] as char;
                if takes_arg(c) {
                    // The rest of the cluster (if any) is the argument;
                    // otherwise consume the next word.
                    let rest = &group[pos + 1..];
                    self.cluster = None;
                    if !rest.is_empty() {
                        return Token::Opt(c, Some(rest.to_string()));
                    }
                    let arg = self.take_next_word();
                    return Token::Opt(c, arg);
                } else {
                    if pos + 1 < bytes.len() {
                        self.cluster = Some((group, pos + 1));
                    } else {
                        self.cluster = None;
                    }
                    return Token::Opt(c, None);
                }
            } else {
                self.cluster = None;
            }
        }

        let word = match self.take_next_word() {
            Some(w) => w,
            None => return Token::End,
        };

        if self.no_more_opts {
            return Token::Positional(word);
        }

        if word == "--" {
            self.no_more_opts = true;
            // Recurse to get the next token (first positional).
            return self.next();
        }

        if word == "-" {
            // A bare '-' is a positional (stdin).
            return Token::Positional(word);
        }

        if let Some(rest) = word.strip_prefix("--") {
            // Long option, possibly with =value.
            let (name, val) = match rest.split_once('=') {
                Some((n, v)) => (n.to_string(), Some(v.to_string())),
                None => (rest.to_string(), None),
            };
            match long_to_short(&name) {
                Some(c) => {
                    // If this long option takes an argument and none was given
                    // inline via '=', consume the next word as its argument.
                    if val.is_none() && takes_arg(c) {
                        let arg = self.take_next_word();
                        return Token::LongOpt(c, arg);
                    }
                    return Token::LongOpt(c, val);
                }
                None => return Token::Unknown(word),
            }
        }

        if let Some(rest) = word.strip_prefix('-') {
            // Short option or cluster.
            let bytes = rest.as_bytes();
            if bytes.is_empty() {
                return Token::Positional(word);
            }
            let c = bytes[0] as char;
            if takes_arg(c) {
                let arg_inline = &rest[1..];
                if !arg_inline.is_empty() {
                    return Token::Opt(c, Some(arg_inline.to_string()));
                }
                let arg = self.take_next_word();
                return Token::Opt(c, arg);
            } else {
                // Start (or single) of a cluster.
                if rest.len() > 1 {
                    self.cluster = Some((rest.to_string(), 1));
                }
                return Token::Opt(c, None);
            }
        }

        Token::Positional(word)
    }
}

fn err_prefix(prog: &str, c: char, msg: &str) {
    eprintln!("{}: -{}: {}", prog, c, msg);
}

/// Parse command-line arguments (excluding argv[0] handling is done here — pass
/// the full args including program name).
pub fn parse(all_args: Vec<String>) -> ParseResult {
    let mut opts = Opts::default();

    let prog_full = all_args.first().cloned().unwrap_or_else(|| "pv".to_string());
    opts.program_name = match prog_full.rsplit_once('/') {
        Some((_, base)) => base.to_string(),
        None => prog_full.clone(),
    };
    let prog = opts.program_name.clone();

    let mut numopts = 0u32;

    let rest: Vec<String> = all_args.into_iter().skip(1).collect();
    let mut lexer = Lexer::new(rest);

    loop {
        let (c, arg) = match lexer.next() {
            Token::End => break,
            Token::Positional(p) => {
                opts.argv.push(p);
                continue;
            }
            Token::Unknown(_) => {
                eprintln!("Try `{} --help' for more information.", prog);
                return ParseResult::Error(64);
            }
            Token::Opt(c, arg) | Token::LongOpt(c, arg) => (c, arg),
        };

        // Validate numeric arguments where required.
        match c {
            's' | 'A' | 'w' | 'H' | 'L' | 'B' | 'R' => {
                let a = arg.as_deref().unwrap_or("");
                if getnum_check(a, NumType::Integer) {
                    err_prefix(&prog, c, "integer argument expected");
                    return ParseResult::Error(64);
                }
            }
            'i' | 'D' => {
                let a = arg.as_deref().unwrap_or("");
                if getnum_check(a, NumType::Double) {
                    err_prefix(&prog, c, "numeric argument expected");
                    return ParseResult::Error(64);
                }
            }
            'd' => {
                let a = arg.as_deref().unwrap_or("");
                let (pid, _fd) = parse_pid_fd(a);
                if pid.is_none() {
                    err_prefix(&prog, c, "process ID or pid:fd pair expected");
                    return ParseResult::Error(64);
                }
                if pid.unwrap() < 1 {
                    err_prefix(&prog, c, "invalid process ID");
                    return ParseResult::Error(64);
                }
            }
            _ => {}
        }

        match c {
            'h' => return ParseResult::Help,
            'V' => return ParseResult::Version,
            'p' => {
                opts.progress = true;
                numopts += 1;
            }
            't' => {
                opts.timer = true;
                numopts += 1;
            }
            'I' => {
                opts.fineta = true;
                numopts += 1;
            }
            'e' => {
                opts.eta = true;
                numopts += 1;
            }
            'r' => {
                opts.rate = true;
                numopts += 1;
            }
            'a' => {
                opts.average_rate = true;
                numopts += 1;
            }
            'b' => {
                opts.bytes = true;
                numopts += 1;
            }
            'T' => {
                opts.bufpercent = true;
                numopts += 1;
            }
            'A' => {
                opts.lastwritten = getnum_i(arg.as_deref().unwrap_or("")) as u32;
                numopts += 1;
            }
            'f' => opts.force = true,
            'n' => {
                opts.numeric = true;
                numopts += 1;
            }
            'q' => {
                opts.no_op = true;
                numopts += 1;
            }
            'c' => opts.cursor = true,
            'W' => opts.wait = true,
            'D' => opts.delay_start = getnum_d(arg.as_deref().unwrap_or("")),
            's' => opts.size = getnum_ll(arg.as_deref().unwrap_or("")) as u64,
            'l' => opts.linemode = true,
            '0' => {
                opts.null = true;
                opts.linemode = true;
            }
            'i' => opts.interval = getnum_d(arg.as_deref().unwrap_or("")),
            'w' => opts.width = getnum_i(arg.as_deref().unwrap_or("")) as u32,
            'H' => opts.height = getnum_i(arg.as_deref().unwrap_or("")) as u32,
            'N' => opts.name = arg,
            'L' => opts.rate_limit = getnum_ll(arg.as_deref().unwrap_or("")) as u64,
            'B' => opts.buffer_size = getnum_ll(arg.as_deref().unwrap_or("")) as u64,
            'C' => opts.no_splice = true,
            'E' => opts.skip_errors = opts.skip_errors.saturating_add(1),
            'S' => opts.stop_at_size = true,
            'R' => opts.remote = getnum_i(arg.as_deref().unwrap_or("")),
            'P' => opts.pidfile = arg,
            'F' => opts.format = arg,
            'd' => {
                let (pid, fd) = parse_pid_fd(arg.as_deref().unwrap_or(""));
                opts.watch_pid = pid.unwrap_or(0);
                opts.watch_fd = fd.unwrap_or(-1);
            }
            _ => {
                eprintln!("Try `{} --help' for more information.", prog);
                return ParseResult::Error(64);
            }
        }
    }

    // Validation when watching file descriptors.
    if opts.watch_pid != 0 {
        if opts.linemode
            || opts.null
            || opts.stop_at_size
            || opts.skip_errors > 0
            || opts.buffer_size > 0
            || opts.rate_limit > 0
        {
            eprintln!(
                "{}: cannot use line mode or transfer modifier options when watching file descriptors",
                prog
            );
            return ParseResult::Error(64);
        }
        if opts.cursor {
            eprintln!(
                "{}: cannot use cursor positioning when watching file descriptors",
                prog
            );
            return ParseResult::Error(64);
        }
        if opts.remote != 0 {
            eprintln!(
                "{}: cannot use remote control when watching file descriptors",
                prog
            );
            return ParseResult::Error(64);
        }
        if !opts.argv.is_empty() {
            eprintln!(
                "{}: cannot transfer files when watching file descriptors",
                prog
            );
            return ParseResult::Error(64);
        }
        if !std::path::Path::new("/proc/self/fdinfo").exists() {
            eprintln!(
                "{}: -d: not available on systems without /proc/self/fdinfo",
                prog
            );
            return ParseResult::Error(64);
        }
    }

    // Default options: -pterb
    if numopts == 0 {
        opts.progress = true;
        opts.timer = true;
        opts.eta = true;
        opts.rate = true;
        opts.bytes = true;
    }

    ParseResult::Opts(Box::new(opts))
}

/// Parse a `PID` or `PID:FD` string. Returns (pid, fd). Matches C's
/// `sscanf(optarg, "%u:%d", ...)` semantics: pid must parse or we return
/// (None, None).
fn parse_pid_fd(s: &str) -> (Option<u32>, Option<i32>) {
    // %u parses leading unsigned decimal.
    let s = s.trim_start();
    let pid_end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    if pid_end == 0 {
        return (None, None);
    }
    let pid: u32 = match s[..pid_end].parse() {
        Ok(v) => v,
        Err(_) => return (None, None),
    };
    let rest = &s[pid_end..];
    if let Some(fdpart) = rest.strip_prefix(':') {
        let fd_end = fdpart
            .find(|c: char| !c.is_ascii_digit() && c != '-')
            .unwrap_or(fdpart.len());
        if let Ok(fd) = fdpart[..fd_end].parse::<i32>() {
            return (Some(pid), Some(fd));
        }
    }
    (Some(pid), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_ok(args: &[&str]) -> Opts {
        let mut v = vec!["pv".to_string()];
        v.extend(args.iter().map(|s| s.to_string()));
        match parse(v) {
            ParseResult::Opts(o) => *o,
            _ => panic!("expected Opts"),
        }
    }

    #[test]
    fn defaults_applied() {
        let o = parse_ok(&[]);
        assert!(o.progress && o.timer && o.eta && o.rate && o.bytes);
        assert!(!o.average_rate);
    }

    #[test]
    fn explicit_disables_defaults() {
        let o = parse_ok(&["-b"]);
        assert!(o.bytes);
        assert!(!o.progress);
        assert!(!o.timer);
    }

    #[test]
    fn clustered_short_opts() {
        let o = parse_ok(&["-pterb"]);
        assert!(o.progress && o.timer && o.eta && o.rate && o.bytes);
    }

    #[test]
    fn short_opt_with_inline_arg() {
        let o = parse_ok(&["-L100"]);
        assert_eq!(o.rate_limit, 100);
    }

    #[test]
    fn short_opt_with_separate_arg() {
        let o = parse_ok(&["-L", "100"]);
        assert_eq!(o.rate_limit, 100);
    }

    #[test]
    fn long_opts() {
        let o = parse_ok(&["--rate-limit", "2M"]);
        assert_eq!(o.rate_limit, 2 * 1024 * 1024);
    }

    #[test]
    fn long_opt_with_equals() {
        let o = parse_ok(&["--size=1500k"]);
        assert_eq!(o.size, 1500 * 1024);
    }

    #[test]
    fn size_and_stop_at_size() {
        let o = parse_ok(&["-S", "-s", "5120"]);
        assert!(o.stop_at_size);
        assert_eq!(o.size, 5120);
    }

    #[test]
    fn null_implies_linemode() {
        let o = parse_ok(&["-0"]);
        assert!(o.null);
        assert!(o.linemode);
    }

    #[test]
    fn interval_double() {
        let o = parse_ok(&["-i", "0.1"]);
        assert!((o.interval - 0.1).abs() < 1e-9);
    }

    #[test]
    fn files_collected() {
        let o = parse_ok(&["-b", "file1", "file2"]);
        assert_eq!(o.argv, vec!["file1", "file2"]);
    }

    #[test]
    fn dash_is_a_file() {
        let o = parse_ok(&["-b", "-"]);
        assert_eq!(o.argv, vec!["-"]);
    }

    #[test]
    fn double_dash_terminator() {
        let o = parse_ok(&["-b", "--", "-x"]);
        assert_eq!(o.argv, vec!["-x"]);
    }

    #[test]
    fn skip_errors_counts() {
        let o = parse_ok(&["-EE"]);
        assert_eq!(o.skip_errors, 2);
    }

    #[test]
    fn help_and_version() {
        let mut v = vec!["pv".to_string(), "-h".to_string()];
        assert!(matches!(parse(v.clone()), ParseResult::Help));
        v = vec!["pv".to_string(), "-V".to_string()];
        assert!(matches!(parse(v), ParseResult::Version));
    }

    #[test]
    fn bad_integer_arg_errors() {
        let v = vec!["pv".to_string(), "-s".to_string(), "abc".to_string()];
        assert!(matches!(parse(v), ParseResult::Error(64)));
    }

    #[test]
    fn bad_double_arg_errors() {
        let v = vec!["pv".to_string(), "-i".to_string(), "1k".to_string()];
        assert!(matches!(parse(v), ParseResult::Error(64)));
    }

    #[test]
    fn unknown_option_errors() {
        let v = vec!["pv".to_string(), "-Z".to_string()];
        assert!(matches!(parse(v), ParseResult::Error(64)));
    }

    #[test]
    fn watchfd_pid_only() {
        let o = parse_ok(&["-d", "1234"]);
        assert_eq!(o.watch_pid, 1234);
        assert_eq!(o.watch_fd, -1);
    }

    #[test]
    fn watchfd_pid_fd() {
        let o = parse_ok(&["-d", "1234:3"]);
        assert_eq!(o.watch_pid, 1234);
        assert_eq!(o.watch_fd, 3);
    }
}
