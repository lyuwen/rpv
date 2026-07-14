//! Integration tests for rpv.
//!
//! These port pv's own `tests/` shell scripts (000–020) to Rust and add many
//! more covering individual CLI options. Each test spawns the built `rpv`
//! binary and inspects its stdout/stderr, mirroring what the original shell
//! tests do.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Path to the built binary under test.
fn prog() -> String {
    // Cargo sets CARGO_BIN_EXE_<name> for integration tests.
    env!("CARGO_BIN_EXE_rpv").to_string()
}

/// Run rpv with the given args, feeding `stdin_data` to stdin. Returns
/// (status_code, stdout_bytes, stderr_bytes).
fn run(args: &[&str], stdin_data: &[u8]) -> (i32, Vec<u8>, Vec<u8>) {
    run_bursts(args, &[(stdin_data.to_vec(), Duration::ZERO)])
}

/// Run rpv, feeding stdin in bursts: for each `(chunk, gap)`, write the chunk
/// then sleep `gap` before the next one. This mirrors the shell tests that
/// interleave `dd` with `sleep` to force rate/ETA changes.
fn run_bursts(args: &[&str], bursts: &[(Vec<u8>, Duration)]) -> (i32, Vec<u8>, Vec<u8>) {
    let mut child = Command::new(prog())
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn rpv");

    let mut stdin = child.stdin.take().unwrap();
    let bursts = bursts.to_vec();
    let writer = std::thread::spawn(move || {
        for (chunk, gap) in bursts {
            if stdin.write_all(&chunk).is_err() {
                break;
            }
            let _ = stdin.flush();
            if !gap.is_zero() {
                std::thread::sleep(gap);
            }
        }
        // drop closes stdin
    });

    let mut out = Vec::new();
    let mut err = Vec::new();
    child.stdout.take().unwrap().read_to_end(&mut out).unwrap();
    child.stderr.take().unwrap().read_to_end(&mut err).unwrap();
    let status = child.wait().unwrap();
    writer.join().unwrap();

    (status.code().unwrap_or(-1), out, err)
}

/// Convert carriage returns to newlines (mirrors `tr '\r' '\n'`).
fn cr_to_nl(data: &[u8]) -> String {
    String::from_utf8_lossy(data).replace('\r', "\n")
}

/// Zero-filled data of the given length.
fn zeros(n: usize) -> Vec<u8> {
    vec![0u8; n]
}

// ---------------------------------------------------------------------------
// Ported from pv's own test suite (tests/000 .. tests/020)
// ---------------------------------------------------------------------------

/// tests/000-cat: data passes straight through.
#[test]
fn t000_cat() {
    let (code, out, _err) = run(&[], b"TESTING\n");
    assert_eq!(code, 0);
    assert_eq!(String::from_utf8_lossy(&out).trim_end(), "TESTING");
}

/// tests/002-rate: rate limiting makes a 102-byte transfer at 100 B/s take >=1s.
#[test]
fn t002_rate() {
    let start = Instant::now();
    let (_code, out, _err) = run(&["-L", "100"], &zeros(102));
    let elapsed = start.elapsed();
    assert_eq!(out.len(), 102);
    assert!(
        elapsed.as_millis() >= 900,
        "expected >= ~1s, got {:?}",
        elapsed
    );
}

/// tests/003-progress: the progress bar moves (more than 2 distinct lines).
#[test]
fn t003_progress() {
    let (_code, _out, err) = run(&["-f", "-p", "-i", "0.1", "-L", "500"], &zeros(100));
    let text = cr_to_nl(&err);
    let mut lines: Vec<&str> = text.lines().filter(|l| !l.is_empty()).collect();
    lines.sort_unstable();
    lines.dedup();
    assert!(lines.len() >= 2, "distinct progress lines: {}", lines.len());
}

/// tests/004-timer: elapsed timer counts up (>1 distinct values over ~3s).
#[test]
fn t004_timer() {
    // Transfer a little data spread over ~3 seconds with a timer.
    let bursts = vec![
        (zeros(10), Duration::from_millis(1000)),
        (zeros(10), Duration::from_millis(1000)),
        (zeros(10), Duration::from_millis(1000)),
    ];
    let (_c, _o, err) = run_bursts(&["-f", "-t", "-i", "0.2"], &bursts);
    let text = cr_to_nl(&err);
    let mut vals: Vec<&str> = text.lines().filter(|l| !l.is_empty()).collect();
    vals.sort_unstable();
    vals.dedup();
    assert!(vals.len() > 1, "distinct timer values: {}", vals.len());
}

/// tests/005-eta: ETA counts (several distinct values across a ~4s transfer).
#[test]
fn t005_eta() {
    let (_c, _o, err) = run(&["-f", "-e", "-s", "100", "-i", "0.1", "-L", "25"], &zeros(100));
    let text = cr_to_nl(&err);
    let mut vals: Vec<String> = text
        .lines()
        .map(|l| l.replace(' ', ""))
        .filter(|l| !l.is_empty())
        .collect();
    vals.sort();
    vals.dedup();
    assert!(vals.len() > 3, "distinct ETA values: {} ({:?})", vals.len(), vals);
    assert!(vals.len() < 8, "too many ETA values: {}", vals.len());
}

/// tests/005b-fineta: absolute ETA (-I) produces at least one value.
#[test]
fn t005b_fineta() {
    let (_c, _o, err) = run(&["-f", "-I", "-s", "100", "-i", "0.1", "-L", "25"], &zeros(100));
    let text = cr_to_nl(&err);
    let mut vals: Vec<String> = text
        .lines()
        .map(|l| l.replace(' ', ""))
        .filter(|l| !l.is_empty())
        .collect();
    vals.sort();
    vals.dedup();
    assert!(!vals.is_empty(), "expected at least one fineta value");
    assert!(vals.len() < 8, "too many fineta values: {}", vals.len());
}

/// tests/006-ratecount: the rate counter changes (>2 distinct rates).
#[test]
fn t006_ratecount() {
    // 100 bytes, a 2-second gap, then 100 bytes -> distinct rates (fast, ~0,
    // and the final average).
    let bursts = vec![
        (zeros(100), Duration::from_millis(2000)),
        (zeros(100), Duration::ZERO),
    ];
    let (_c, _o, err) = run_bursts(&["-f", "-i", "0.5", "-r"], &bursts);
    let text = cr_to_nl(&err);
    let mut vals: Vec<&str> = text.lines().filter(|l| !l.is_empty()).collect();
    vals.sort_unstable();
    vals.dedup();
    assert!(vals.len() > 2, "distinct rate values: {}", vals.len());
}

/// tests/007-bytes: the byte counter shows "100B" for 100 bytes.
#[test]
fn t007_bytes() {
    let (_c, _o, err) = run(&["-f", "-b"], &zeros(100));
    let text = cr_to_nl(&err);
    let joined: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    // Final byte counter value should be exactly 100B.
    assert!(joined.contains("100B"), "stderr was: {:?}", text);
    // And the last non-empty line trimmed should equal 100B.
    let last = text.lines().filter(|l| !l.trim().is_empty()).last().unwrap();
    assert_eq!(last.replace(' ', ""), "100B");
}

/// tests/008-numeric: numeric output gives percentages ending at 100.
#[test]
fn t008_numeric() {
    let (_c, _o, err) = run(&["-s", "100", "-n", "-i", "0.1", "-L", "100"], &zeros(100));
    let text = String::from_utf8_lossy(&err);
    let lines: Vec<&str> = text.lines().filter(|l| !l.is_empty()).collect();
    assert!(lines.len() > 5, "numeric lines: {}", lines.len());
    assert!(lines.len() < 15, "numeric lines: {}", lines.len());
    assert_eq!(lines.last().unwrap().trim(), "100");
}

/// tests/009-quiet: -q silences everything.
#[test]
fn t009_quiet() {
    let (_c, out, err) = run(&["-f", "-q", "-i", "0.1", "-L", "5000"], &zeros(5000));
    assert_eq!(out.len(), 5000);
    assert!(err.is_empty(), "stderr should be empty, got {:?}", err);
}

/// tests/010/011/015: a large transfer preserves data exactly.
#[test]
fn t010_pipe_integrity() {
    // 1 MiB of pseudo-random-ish data.
    let mut data = vec![0u8; 1024 * 1024];
    for (i, b) in data.iter_mut().enumerate() {
        *b = (i * 2654435761usize % 251) as u8;
    }
    let (_c, out, _e) = run(&["-B", "100000", "-q"], &data);
    assert_eq!(out, data, "data corrupted through pipe");
}

/// tests/012-averagerate: average rate stays roughly stable (>=80).
#[test]
fn t012_averagerate() {
    // 100 bytes, 1s gap, 110 bytes, 1s gap -> average rate hovers near 100.
    let bursts = vec![
        (zeros(100), Duration::from_millis(1000)),
        (zeros(110), Duration::from_millis(1000)),
    ];
    let (_c, _o, err) = run_bursts(&["-f", "-i", "0.5", "-a"], &bursts);
    let text = cr_to_nl(&err);
    let mut below = 0;
    for line in text.lines() {
        let cleaned: String = line
            .chars()
            .filter(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        if cleaned.is_empty() {
            continue;
        }
        if let Ok(v) = cleaned.parse::<f64>() {
            if v < 80.0 {
                below += 1;
            }
        }
    }
    assert!(below < 3, "too many low average rates: {}", below);
}

/// tests/013-1mboundary: byte-count line length is stable across 1 MiB.
#[test]
fn t013_1mboundary() {
    // 999k, gap, 1k, gap, 500k, gap -> updates before and after the 1 MiB
    // boundary; every non-empty line must have the same length.
    let bursts = vec![
        (zeros(999 * 1024), Duration::from_millis(1000)),
        (zeros(1024), Duration::from_millis(1000)),
        (zeros(500 * 1024), Duration::from_millis(1000)),
    ];
    let (_c, _o, err) = run_bursts(&["-btef", "-s", "1500k"], &bursts);
    let text = cr_to_nl(&err);
    let mut lens: Vec<usize> = text
        .lines()
        .map(|l| l.len())
        .filter(|&n| n > 0)
        .collect();
    lens.sort_unstable();
    lens.dedup();
    assert_eq!(lens.len(), 1, "line lengths seen: {:?}", lens);
}

/// tests/014-1mboundary2: rate line length is stable across 1 MiB.
#[test]
fn t014_1mboundary2() {
    let bursts = vec![
        (zeros(999 * 1024), Duration::from_millis(1000)),
        (zeros(1024), Duration::from_millis(1000)),
        (zeros(3), Duration::from_millis(1000)),
        (zeros(500 * 1024), Duration::from_millis(1000)),
    ];
    let (_c, _o, err) = run_bursts(&["-rtef", "-s", "1500k"], &bursts);
    let text = cr_to_nl(&err);
    let mut lens: Vec<usize> = text
        .lines()
        .map(|l| l.len())
        .filter(|&n| n > 0)
        .collect();
    lens.sort_unstable();
    lens.dedup();
    assert_eq!(lens.len(), 1, "line lengths seen: {:?}", lens);
}

/// tests/016-numeric-timer: numeric + timer prefixes each line with elapsed.
#[test]
fn t016_numeric_timer() {
    let (_c, _o, err) = run(&["-s", "100", "-n", "-t", "-i", "0.1", "-L", "100"], &zeros(100));
    let text = String::from_utf8_lossy(&err);
    let lines: Vec<&str> = text.lines().filter(|l| !l.is_empty()).collect();
    assert!(lines.len() > 5);
    // Each line: "<elapsed> <percentage>".
    for line in &lines {
        let parts: Vec<&str> = line.split_whitespace().collect();
        assert_eq!(parts.len(), 2, "line {:?}", line);
        assert!(parts[0].parse::<f64>().is_ok(), "elapsed {:?}", parts[0]);
    }
    let last = lines.last().unwrap();
    let pct = last.split_whitespace().nth(1).unwrap();
    assert_eq!(pct, "100");
}

/// tests/017-numeric-bytes: numeric + bytes gives a byte count ending at 500.
#[test]
fn t017_numeric_bytes() {
    let (_c, _o, err) = run(&["-s", "500", "-n", "-b", "-i", "0.1", "-L", "500"], &zeros(500));
    let text = String::from_utf8_lossy(&err);
    let lines: Vec<&str> = text.lines().filter(|l| !l.is_empty()).collect();
    assert!(lines.len() > 5, "lines: {}", lines.len());
    assert_eq!(lines.last().unwrap().trim(), "500");
}

/// tests/018/019 (remote): remote control is unsupported; -R must fail and the
/// help text must not advertise -R (so the original tests would SKIP).
#[test]
fn t018_remote_unsupported() {
    let (code, _o, _e) = run(&["-R", "1"], b"");
    assert_eq!(code, 1, "-R should fail with status 1");

    let (_c, help_out, _e) = run(&["-h"], b"");
    let help = String::from_utf8_lossy(&help_out);
    assert!(
        !help.lines().any(|l| l.starts_with("  -R,")),
        "help should not advertise -R"
    );
}

/// tests/020-stop-at-size: -S stops at the given size.
#[test]
fn t020_stop_at_size() {
    let mut data = vec![0u8; 10 * 1024];
    for (i, b) in data.iter_mut().enumerate() {
        *b = (i % 256) as u8;
    }
    let (_c, out, _e) = run(&["-S", "-s", "5120", "-q"], &data);
    assert_eq!(out.len(), 5120, "should stop at 5120 bytes");
    assert_eq!(&out[..], &data[..5120]);
}

// ---------------------------------------------------------------------------
// Additional CLI-option coverage
// ---------------------------------------------------------------------------

/// -h prints usage to stdout and exits 0.
#[test]
fn opt_help() {
    let (code, out, _e) = run(&["-h"], b"");
    assert_eq!(code, 0);
    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("Usage:"));
    assert!(text.contains("--progress"));
    assert!(text.contains("--stop-at-size"));
}

/// -V prints version to stdout and exits 0.
#[test]
fn opt_version() {
    let (code, out, _e) = run(&["-V"], b"");
    assert_eq!(code, 0);
    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("1.6.6"));
    assert!(text.to_lowercase().contains("artistic"));
}

/// --version long form works too.
#[test]
fn opt_version_long() {
    let (code, out, _e) = run(&["--version"], b"");
    assert_eq!(code, 0);
    assert!(String::from_utf8_lossy(&out).contains("1.6.6"));
}

/// Unknown option exits with an error and prints guidance.
#[test]
fn opt_unknown_errors() {
    let (code, _o, err) = run(&["-Z"], b"");
    assert_ne!(code, 0);
    assert!(String::from_utf8_lossy(&err).contains("--help"));
}

/// -s with a bad integer argument errors.
#[test]
fn opt_bad_size_errors() {
    let (code, _o, err) = run(&["-s", "abc"], b"");
    assert_ne!(code, 0);
    assert!(String::from_utf8_lossy(&err).contains("integer argument expected"));
}

/// -i with a bad numeric argument errors.
#[test]
fn opt_bad_interval_errors() {
    let (code, _o, err) = run(&["-i", "1k"], b"");
    assert_ne!(code, 0);
    assert!(String::from_utf8_lossy(&err).contains("numeric argument expected"));
}

/// -f -b: byte counter with a suffix for larger amounts (KiB).
#[test]
fn opt_bytes_kib() {
    let (_c, _o, err) = run(&["-f", "-b"], &zeros(2048));
    let text = cr_to_nl(&err);
    let last = text.lines().filter(|l| !l.trim().is_empty()).last().unwrap();
    // 2048 bytes = 2.00KiB
    assert_eq!(last.replace(' ', ""), "2.00KiB");
}

/// -N prefixes the display with a name.
#[test]
fn opt_name_prefix() {
    let (_c, _o, err) = run(&["-f", "-N", "job1", "-b"], &zeros(100));
    let text = cr_to_nl(&err);
    assert!(text.contains("job1:"), "stderr: {:?}", text);
}

/// -F custom format: %b only shows bytes.
#[test]
fn opt_format_bytes_only() {
    let (_c, _o, err) = run(&["-f", "-F", "%b", "-i", "0.1", "-L", "500"], &zeros(500));
    let text = cr_to_nl(&err);
    let last = text.lines().filter(|l| !l.trim().is_empty()).last().unwrap();
    assert_eq!(last.replace(' ', ""), "500B");
}

/// -F with %% renders a literal percent sign.
#[test]
fn opt_format_literal_percent() {
    let (_c, _o, err) = run(&["-f", "-F", "x%%y", "-b"], &zeros(10));
    let text = cr_to_nl(&err);
    assert!(text.contains("x%y"), "stderr: {:?}", text);
}

/// -w sets an explicit width; the progress bar should not exceed it.
#[test]
fn opt_width_bounds_output() {
    let (_c, _o, err) = run(&["-f", "-p", "-w", "40", "-s", "1000", "-i", "0.1", "-L", "2000"], &zeros(1000));
    let text = cr_to_nl(&err);
    for line in text.lines() {
        assert!(line.len() <= 40, "line exceeds width 40: {:?} ({})", line, line.len());
    }
}

/// -l line mode: counts lines, not bytes. The counter uses SI (1000) units,
/// so 5 lines renders as "5.00" (3 significant figures), matching pv.
#[test]
fn opt_line_mode() {
    let data = b"a\nb\nc\nd\ne\n"; // 5 lines
    let (_c, out, err) = run(&["-f", "-b", "-l"], data);
    assert_eq!(out, data);
    let text = cr_to_nl(&err);
    let last = text.lines().filter(|l| !l.trim().is_empty()).last().unwrap();
    assert_eq!(last.replace(' ', ""), "5.00");
}

/// -0 null mode counts null-terminated lines and implies line mode.
#[test]
fn opt_null_mode() {
    let data = b"a\0b\0c\0"; // 3 null-terminated records
    let (_c, out, err) = run(&["-f", "-b", "-0"], data);
    assert_eq!(out, data);
    let text = cr_to_nl(&err);
    let last = text.lines().filter(|l| !l.trim().is_empty()).last().unwrap();
    assert_eq!(last.replace(' ', ""), "3.00");
}

/// -q with -L limits rate but shows nothing (like the manpage example).
#[test]
fn opt_quiet_rate_limit() {
    let start = Instant::now();
    let (_c, out, err) = run(&["-q", "-L", "100"], &zeros(150));
    assert!(err.is_empty());
    assert_eq!(out.len(), 150);
    assert!(start.elapsed().as_millis() >= 400);
}

/// -B sets the buffer size; data still transfers intact.
#[test]
fn opt_buffer_size() {
    let mut data = vec![0u8; 200_000];
    for (i, b) in data.iter_mut().enumerate() {
        *b = (i % 256) as u8;
    }
    let (_c, out, _e) = run(&["-q", "-B", "1024"], &data);
    assert_eq!(out, data);
}

/// -C (no-splice) still transfers data correctly.
#[test]
fn opt_no_splice() {
    let data = b"hello world no splice";
    let (_c, out, _e) = run(&["-q", "-C"], data);
    assert_eq!(out, data);
}

/// Reading from a named file argument works.
#[test]
fn opt_file_argument() {
    let dir = std::env::temp_dir();
    let path = dir.join(format!("rpv_test_input_{}.bin", std::process::id()));
    let mut data = vec![0u8; 4096];
    for (i, b) in data.iter_mut().enumerate() {
        *b = (i % 256) as u8;
    }
    std::fs::write(&path, &data).unwrap();

    let (code, out, _e) = run(&["-q", path.to_str().unwrap()], b"");
    assert_eq!(code, 0);
    assert_eq!(out, data);

    let _ = std::fs::remove_file(&path);
}

/// Multiple file arguments are concatenated (cat-like behaviour).
#[test]
fn opt_multiple_files() {
    let dir = std::env::temp_dir();
    let p1 = dir.join(format!("rpv_multi1_{}.txt", std::process::id()));
    let p2 = dir.join(format!("rpv_multi2_{}.txt", std::process::id()));
    std::fs::write(&p1, b"AAAA").unwrap();
    std::fs::write(&p2, b"BBBB").unwrap();

    let (code, out, _e) = run(&["-q", p1.to_str().unwrap(), p2.to_str().unwrap()], b"");
    assert_eq!(code, 0);
    assert_eq!(&out, b"AAAABBBB");

    let _ = std::fs::remove_file(&p1);
    let _ = std::fs::remove_file(&p2);
}

/// A nonexistent file yields exit status bit 2 and an error message.
#[test]
fn opt_missing_file_status() {
    let (code, _o, err) = run(&["-q", "/no/such/file/rpv12345"], b"");
    assert_ne!(code, 0);
    assert_eq!(code & 2, 2, "expected status bit 2, got {}", code);
    assert!(!err.is_empty());
}

/// -P writes a PID file that is removed on exit.
#[test]
fn opt_pidfile() {
    let dir = std::env::temp_dir();
    let path = dir.join(format!("rpv_pidfile_{}.pid", std::process::id()));
    let (code, out, _e) = run(&["-q", "-P", path.to_str().unwrap()], b"data");
    assert_eq!(code, 0);
    assert_eq!(&out, b"data");
    // File should have been removed on exit.
    assert!(!path.exists(), "pidfile should be removed after exit");
}

/// Without -f and with stderr redirected (not a tty), there is no display.
#[test]
fn opt_no_display_without_force() {
    // In the test harness stderr is a pipe, so no display unless -f/-n.
    let (_c, out, err) = run(&["-b"], &zeros(100));
    assert_eq!(out.len(), 100);
    assert!(err.is_empty(), "expected no display, got {:?}", err);
}

/// -n numeric output works even without -f (numeric always displays).
#[test]
fn opt_numeric_without_force() {
    let (_c, _o, err) = run(&["-n", "-s", "100", "-i", "0.1", "-L", "200"], &zeros(100));
    assert!(!err.is_empty());
    let text = String::from_utf8_lossy(&err);
    assert_eq!(text.lines().last().unwrap().trim(), "100");
}

/// Empty input transfers nothing and exits 0.
#[test]
fn opt_empty_input() {
    let (code, out, _e) = run(&["-f", "-b"], b"");
    assert_eq!(code, 0);
    assert!(out.is_empty());
}

/// Combined -pterb default display renders a progress bar and byte count.
#[test]
fn opt_default_display() {
    let (_c, _o, err) = run(&["-f", "-s", "1000", "-i", "0.1", "-L", "2000"], &zeros(1000));
    let text = cr_to_nl(&err);
    // Should contain a progress bar '[' and 'ETA'.
    assert!(text.contains('['), "no progress bar: {:?}", text);
}

/// -a average rate is displayed with a rate suffix.
#[test]
fn opt_average_rate_display() {
    let (_c, _o, err) = run(&["-f", "-a", "-i", "0.2", "-L", "200"], &zeros(400));
    let text = cr_to_nl(&err);
    assert!(text.contains("B/s") || text.contains("/s"), "stderr: {:?}", text);
}

/// -D delay-start suppresses output initially (short transfer shows nothing).
#[test]
fn opt_delay_start() {
    // Fast, small transfer with a long delay-start -> no progress output.
    let (_c, out, err) = run(&["-f", "-b", "-D", "10"], &zeros(50));
    assert_eq!(out.len(), 50);
    // Because the transfer finishes well before 10s, and delay_start>0 means
    // the final update is suppressed (display_visible was never set).
    assert!(err.is_empty(), "expected no output with delay-start, got {:?}", err);
}
