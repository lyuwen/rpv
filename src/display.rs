//! Display / formatting functions.
//!
//! Port of `src/pv/display.c` from pv. Reproduces the SI-prefix logic, the
//! fixed-width size string, and the full format-string assembly so output is
//! byte-compatible with the original where it matters (line-length stability,
//! numeric output, byte counts).

use crate::state::*;
use std::ffi::CString;

/// Calculate the percentage transferred so far (`pv__calc_percentage`).
fn calc_percentage(mut so_far: i64, total: i64) -> i64 {
    if total < 1 {
        return 0;
    }
    so_far = so_far.wrapping_mul(100);
    so_far / total
}

/// Estimate seconds until completion (`pv__calc_eta`).
fn calc_eta(so_far: i64, total: i64, elapsed: i64) -> i64 {
    if so_far < 1 {
        return 0;
    }
    let mut amount_left = total - so_far;
    amount_left *= elapsed;
    amount_left /= so_far;
    amount_left
}

fn bound_long(x: i64, min: i64, max: i64) -> i64 {
    if x < min {
        min
    } else if x > max {
        max
    } else {
        x
    }
}

/// Scale `value` into the range [1, 1000) and return the SI prefix string
/// (`pv__si_prefix`). For byte amounts an "i" is appended (KiB etc).
fn si_prefix(value: &mut f64, ratio: f64, is_bytes: bool) -> String {
    // "yzafpnum <space> kMGTPEZY" — space marks the "no prefix" middle.
    let pfx: &[u8] = if is_bytes {
        b"yzafpnum KMGTPEZY"
    } else {
        b"yzafpnum kMGTPEZY"
    };
    let middle: i32 = 8; // index of the space

    let mut prefix: [u8; 3] = [b' ', 0, 0];

    // Force an empty prefix if the value is zero to avoid "0yB".
    if *value == 0.0 {
        return " ".to_string();
    }

    let cutoff = ratio * 0.97;
    let mut i = middle;

    // Upward: divide while too big.
    while *value > cutoff {
        i += 1;
        if i as usize >= pfx.len() {
            // reached the terminating NUL
            i -= 1;
            break;
        }
        *value /= ratio;
        prefix[0] = pfx[i as usize];
    }

    // Downward: multiply while too small.
    while *value < 1.0 {
        i -= 1;
        if i < 0 {
            break;
        }
        *value *= ratio;
        prefix[0] = pfx[i as usize];
    }

    if is_bytes && prefix[0] != b' ' {
        prefix[1] = b'i';
    }

    // Convert to a string (chars up to the first NUL).
    let mut out = String::new();
    for &b in prefix.iter() {
        if b == 0 {
            break;
        }
        out.push(b as char);
    }
    out
}

/// Format `v` with 3 significant figures, keeping trailing zeros, minimum field
/// width 4 (mimics C `%#4.3Lg` for values in the [1, 100) range that reach this
/// branch).
fn format_sig3(v: f64) -> String {
    if v == 0.0 {
        return "0.00".to_string();
    }
    let exp = v.abs().log10().floor() as i32;
    let s = if exp >= -4 && exp < 3 {
        let decimals = (3 - 1 - exp).max(0) as usize;
        format!("{:.*}", decimals, v)
    } else {
        format!("{:.2e}", v)
    };
    if s.len() < 4 {
        format!("{:>4}", s)
    } else {
        s
    }
}

/// Build a fixed-width size string (`pv__sizestr`): 3-4 digits, an SI prefix,
/// and a suffix. `format` is applied around the result (e.g. "[%s]").
fn sizestr(
    format: &str,
    amount: f64,
    suffix_basic: &str,
    suffix_bytes: &str,
    is_bytes: bool,
) -> String {
    let (suffix, divider) = if is_bytes {
        (suffix_bytes, 1024.0)
    } else {
        (suffix_basic, 1000.0)
    };

    let mut display_amount = amount;
    let prefix = si_prefix(&mut display_amount, divider, is_bytes);

    if display_amount > 100000.0 {
        display_amount = 100000.0;
    }

    // Take at most 2 chars of the prefix (C uses %.2s).
    let prefix2: String = prefix.chars().take(2).collect();

    let inner = if display_amount > 99.9 {
        format!("{:>4}{}{}", display_amount as i64, prefix2, suffix)
    } else {
        format!("{}{}{}", format_sig3(display_amount), prefix2, suffix)
    };

    format.replace("%s", &inner)
}

/// Parse the active format string into segments (`pv__format_init`).
pub fn format_init(state: &mut PvState) {
    state.str_name.clear();
    state.segments.clear();
    state.components_used = 0;

    if let Some(name) = &state.name {
        // "%9.500s:" — right-justify to width 9, cap 500, then ':'.
        let capped: String = name.chars().take(500).collect();
        state.str_name = format!("{:>9}:", capped);
    }

    let formatstr = state
        .format_string
        .clone()
        .unwrap_or_else(|| state.default_format.clone());

    let bytes = formatstr.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            i += 1;
            let mut num = 0u32;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                num = num * 10 + (bytes[i] - b'0') as u32;
                i += 1;
            }
            if i >= bytes.len() {
                // Trailing '%' -> literal '%'.
                state.segments.push(Segment::Literal("%".to_string()));
                break;
            }
            match bytes[i] {
                b'p' => {
                    state.segments.push(Segment::Progress);
                    state.components_used |= PV_DISPLAY_PROGRESS;
                }
                b't' => {
                    state.segments.push(Segment::Timer);
                    state.components_used |= PV_DISPLAY_TIMER;
                }
                b'e' => {
                    state.segments.push(Segment::Eta);
                    state.components_used |= PV_DISPLAY_ETA;
                }
                b'I' => {
                    state.segments.push(Segment::Fineta);
                    state.components_used |= PV_DISPLAY_FINETA;
                }
                b'A' => {
                    let mut n = num as usize;
                    if n > state.lastoutput_buffer.len() {
                        n = state.lastoutput_buffer.len();
                    }
                    if n < 1 {
                        n = 1;
                    }
                    state.lastoutput_length = n;
                    state.segments.push(Segment::LastOutput);
                    state.components_used |= PV_DISPLAY_OUTPUTBUF;
                }
                b'r' => {
                    state.segments.push(Segment::Rate);
                    state.components_used |= PV_DISPLAY_RATE;
                }
                b'a' => {
                    state.segments.push(Segment::AverageRate);
                    state.components_used |= PV_DISPLAY_AVERAGERATE;
                }
                b'b' => {
                    state.segments.push(Segment::Bytes);
                    state.components_used |= PV_DISPLAY_BYTES;
                }
                b'T' => {
                    state.segments.push(Segment::BufPercent);
                    state.components_used |= PV_DISPLAY_BUFPERCENT;
                }
                b'N' => {
                    state.segments.push(Segment::Name);
                    state.components_used |= PV_DISPLAY_NAME;
                }
                b'%' => {
                    state.segments.push(Segment::Literal("%".to_string()));
                }
                other => {
                    // Unknown "%z" -> literal "%z".
                    state
                        .segments
                        .push(Segment::Literal(format!("%{}", other as char)));
                }
            }
            i += 1;
        } else {
            // Literal run up to the next '%'.
            let start = i;
            while i < bytes.len() && bytes[i] != b'%' {
                i += 1;
            }
            let lit = String::from_utf8_lossy(&bytes[start..i]).into_owned();
            state.segments.push(Segment::Literal(lit));
        }
    }
}

/// Compute the display string (`pv__format`). Returns the string to write
/// (without a trailing carriage return). For numeric mode the returned string
/// already includes the trailing newline.
pub fn format(
    state: &mut PvState,
    mut elapsed_sec: f64,
    bytes_since_last: i64,
    total_bytes: i64,
) -> String {
    // --- Rate calculation (with smoothing for tiny intervals) ---
    let time_since_last = elapsed_sec - state.prev_elapsed_sec;
    let mut rate;
    if time_since_last <= 0.01 {
        rate = state.prev_rate;
        state.prev_trans += bytes_since_last as f64;
    } else {
        rate = (bytes_since_last as f64 + state.prev_trans) / time_since_last;
        state.prev_elapsed_sec = elapsed_sec;
        state.prev_trans = 0.0;
    }
    state.prev_rate = rate;

    let mut average_rate = 0.0;
    if bytes_since_last < 0 || (state.components_used & PV_DISPLAY_AVERAGERATE) != 0 {
        if elapsed_sec < 0.000001 {
            elapsed_sec = 0.000001;
        }
        average_rate =
            (total_bytes as f64 - state.initial_offset as f64) / elapsed_sec;
        if bytes_since_last < 0 {
            rate = average_rate;
        }
    }

    // --- Percentage ---
    if state.size == 0 {
        if rate > 0.0 {
            state.percentage += 2;
        }
        if state.percentage > 199 {
            state.percentage = 0;
        }
    } else if state.numeric || (state.components_used & PV_DISPLAY_PROGRESS) != 0 {
        state.percentage = calc_percentage(total_bytes, state.size as i64);
    }

    // --- Numeric mode: just a number (with optional prefixes) ---
    if state.numeric {
        let mut prefix = String::new();
        if (state.components_used & PV_DISPLAY_TIMER) != 0 {
            prefix = format!("{:.4} ", elapsed_sec);
        }
        if (state.components_used & PV_DISPLAY_BYTES) != 0 {
            return format!("{}{}\n", prefix, total_bytes);
        } else if state.percentage > 100 {
            return format!("{}{}\n", prefix, 200 - state.percentage);
        } else {
            return format!("{}{}\n", prefix, state.percentage);
        }
    }

    // --- Build each component's string ---
    state.str_transferred.clear();
    state.str_bufpercent.clear();
    state.str_timer.clear();
    state.str_rate.clear();
    state.str_average_rate.clear();
    state.str_progress.clear();
    state.str_lastoutput.clear();
    state.str_eta.clear();
    state.str_fineta.clear();

    if (state.components_used & PV_DISPLAY_BYTES) != 0 {
        state.str_transferred =
            sizestr("%s", total_bytes as f64, "", "B", !state.linemode);
    }

    if (state.components_used & PV_DISPLAY_BUFPERCENT) != 0 {
        if state.buffer_size > 0 {
            let pct = calc_percentage(
                state.read_position as i64 - state.write_position as i64,
                state.buffer_size as i64,
            );
            state.str_bufpercent = format!("{{{:3}%}}", pct);
        }
        if state.splice_used {
            state.str_bufpercent = "{----}".to_string();
        }
    }

    if (state.components_used & PV_DISPLAY_TIMER) != 0 {
        if elapsed_sec > 360_000_000.0 {
            elapsed_sec = 360_000_000.0;
        }
        let e = elapsed_sec as i64;
        state.str_timer = format!("{}:{:02}:{:02}", e / 3600, (e / 60) % 60, e % 60);
    }

    if (state.components_used & PV_DISPLAY_RATE) != 0 {
        state.str_rate = sizestr("[%s]", rate, "/s", "B/s", !state.linemode);
    }

    if (state.components_used & PV_DISPLAY_AVERAGERATE) != 0 {
        state.str_average_rate =
            sizestr("[%s]", average_rate, "/s", "B/s", !state.linemode);
    }

    if (state.components_used & PV_DISPLAY_OUTPUTBUF) != 0 {
        let mut s = String::new();
        for idx in 0..state.lastoutput_length {
            let c = state.lastoutput_buffer[idx];
            if (0x20..0x7f).contains(&c) {
                s.push(c as char);
            } else {
                s.push('.');
            }
        }
        state.str_lastoutput = s;
    }

    if (state.components_used & PV_DISPLAY_ETA) != 0 && state.size > 0 {
        let mut eta = calc_eta(
            total_bytes - state.initial_offset as i64,
            state.size as i64 - state.initial_offset as i64,
            elapsed_sec as i64,
        );
        eta = bound_long(eta, 0, 360_000_000);
        if eta > 86400 {
            state.str_eta = format!(
                "ETA {}:{:02}:{:02}:{:02}",
                eta / 86400,
                (eta / 3600) % 24,
                (eta / 60) % 60,
                eta % 60
            );
        } else {
            state.str_eta =
                format!("ETA {}:{:02}:{:02}", eta / 3600, (eta / 60) % 60, eta % 60);
        }
        if bytes_since_last < 0 {
            state.str_eta = " ".repeat(state.str_eta.len());
        }
    }

    if (state.components_used & PV_DISPLAY_FINETA) != 0 && state.size > 0 {
        let mut eta = calc_eta(
            total_bytes - state.initial_offset as i64,
            state.size as i64 - state.initial_offset as i64,
            elapsed_sec as i64,
        );
        eta = bound_long(eta, 0, 360_000_000);
        let time_format = if eta > 6 * 3600 {
            "%Y-%m-%d %H:%M:%S"
        } else {
            "%H:%M:%S"
        };
        state.str_fineta = fineta_string(eta, time_format);
    }

    // --- Static portion size (everything but the progress bar) ---
    let mut static_portion_size = 0usize;
    for seg in &state.segments {
        if matches!(seg, Segment::Progress) {
            continue;
        }
        static_portion_size += segment_str(state, seg).len();
    }

    // --- Progress bar ---
    if (state.components_used & PV_DISPLAY_PROGRESS) != 0 {
        state.str_progress = build_progress(state, static_portion_size);
    }

    // --- Assemble the output respecting width and buffer limits ---
    let width = state.width as usize;
    let mut out = String::new();
    let mut display_string_length = 0usize;
    for seg in state.segments.clone().iter() {
        let s = segment_str(state, seg);
        let seg_len = s.len();
        if seg_len == 0 {
            continue;
        }
        // Skip segment if it would make the display too wide.
        if seg_len + display_string_length > width {
            break;
        }
        out.push_str(&s);
        display_string_length += seg_len;
    }

    // --- Pad with trailing spaces if the output shrank ---
    let mut output_length = out.len();
    if output_length < state.prev_length && state.width >= state.prev_width {
        let mut spaces_to_add = state.prev_length - output_length;
        if spaces_to_add > 15 {
            spaces_to_add = 15;
        }
        output_length += spaces_to_add;
        out.push_str(&" ".repeat(spaces_to_add));
    }
    state.prev_width = state.width;
    state.prev_length = output_length;

    out
}

/// Return the current rendered string for a segment.
fn segment_str(state: &PvState, seg: &Segment) -> String {
    match seg {
        Segment::Progress => state.str_progress.clone(),
        Segment::Timer => state.str_timer.clone(),
        Segment::Eta => state.str_eta.clone(),
        Segment::Fineta => state.str_fineta.clone(),
        Segment::Rate => state.str_rate.clone(),
        Segment::AverageRate => state.str_average_rate.clone(),
        Segment::Bytes => state.str_transferred.clone(),
        Segment::BufPercent => state.str_bufpercent.clone(),
        Segment::Name => state.str_name.clone(),
        Segment::LastOutput => state.str_lastoutput.clone(),
        Segment::Literal(s) => s.clone(),
    }
}

/// Build the progress bar string (the `%p` component).
fn build_progress(state: &mut PvState, static_portion_size: usize) -> String {
    let width = state.width as i64;
    let mut progress = String::from("[");

    if state.size > 0 {
        if state.percentage < 0 {
            state.percentage = 0;
        }
        if state.percentage > 100000 {
            state.percentage = 100000;
        }
        let pct = format!("{:2}%", state.percentage);

        let mut available_width =
            width - static_portion_size as i64 - pct.len() as i64 - 3;
        if available_width < 0 {
            available_width = 0;
        }
        // (C also caps at buffer size; our buffer is dynamic.)

        let mut i: i64 = 0;
        while i < (available_width * state.percentage) / 100 - 1 {
            if i < available_width {
                progress.push('=');
            }
            i += 1;
        }
        if i < available_width {
            progress.push('>');
            i += 1;
        }
        while i < available_width {
            progress.push(' ');
            i += 1;
        }
        progress.push_str("] ");
        progress.push_str(&pct);
    } else {
        let mut p = state.percentage;
        let mut available_width = width - static_portion_size as i64 - 5;
        if available_width < 0 {
            available_width = 0;
        }
        if p > 100 {
            p = 200 - p;
        }
        let mut i: i64 = 0;
        while i < (available_width * p) / 100 {
            if i < available_width {
                progress.push(' ');
            }
            i += 1;
        }
        progress.push_str("<=>");
        while i < available_width {
            progress.push(' ');
            i += 1;
        }
        progress.push(']');
    }

    // If the progress bar won't fit, drop it.
    if progress.len() + static_portion_size > state.width as usize {
        progress.clear();
    }

    progress
}

/// Format an absolute ETA time using libc `localtime`/`strftime`
/// (matches pv's `%I` output).
fn fineta_string(eta: i64, time_format: &str) -> String {
    let now = unsafe { libc::time(std::ptr::null_mut()) };
    let then = now + eta as libc::time_t;
    let tm_ptr = unsafe { libc::localtime(&then) };
    if tm_ptr.is_null() {
        // Show blanks where the ETA would be (length "ETA " + 8 for %H:%M:%S).
        return " ".repeat(4 + 8);
    }
    let tm = unsafe { *tm_ptr };
    let cfmt = match CString::new(time_format) {
        Ok(c) => c,
        Err(_) => return String::new(),
    };
    let mut buf = vec![0u8; 128];
    let n = unsafe {
        libc::strftime(
            buf.as_mut_ptr() as *mut libc::c_char,
            buf.len(),
            cfmt.as_ptr(),
            &tm,
        )
    };
    let timestr = String::from_utf8_lossy(&buf[..n]).into_owned();
    format!("ETA {}", timestr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizestr_bytes_100() {
        // 100 bytes -> " 100B" then format "%s"; trimmed should be "100B".
        let s = sizestr("%s", 100.0, "", "B", true);
        assert_eq!(s.replace(' ', ""), "100B");
    }

    #[test]
    fn sizestr_kib() {
        // 1024 bytes -> ~1.00KiB
        let s = sizestr("%s", 1024.0, "", "B", true);
        assert_eq!(s.replace(' ', ""), "1.00KiB");
    }

    #[test]
    fn sizestr_mib_boundary_widths_constant() {
        // Around the 1MiB boundary the number+prefix+suffix width should be
        // stable (the bug tests 013/014 rely on this).
        let a = sizestr("%s", 999.0 * 1024.0, "", "B", true); // ~999KiB
        let b = sizestr("%s", 1024.0 * 1024.0, "", "B", true); // 1.00MiB
        assert_eq!(a.len(), b.len());
    }

    #[test]
    fn sizestr_zero() {
        let s = sizestr("%s", 0.0, "", "B", true);
        // "0.00 B" -> trimmed "0.00B"
        assert_eq!(s.replace(' ', ""), "0.00B");
    }

    #[test]
    fn calc_percentage_basic() {
        assert_eq!(calc_percentage(50, 100), 50);
        assert_eq!(calc_percentage(100, 100), 100);
        assert_eq!(calc_percentage(0, 0), 0);
    }

    #[test]
    fn calc_eta_basic() {
        // 50/100 done in 10s -> 10s remaining
        assert_eq!(calc_eta(50, 100, 10), 10);
    }

    #[test]
    fn format_init_default() {
        let mut st = PvState::new("pv");
        st.set_format(true, true, true, false, true, false, true, false, 0, None);
        format_init(&mut st);
        assert!(st.components_used & PV_DISPLAY_PROGRESS != 0);
        assert!(st.components_used & PV_DISPLAY_BYTES != 0);
        assert!(st.components_used & PV_DISPLAY_TIMER != 0);
        assert!(st.components_used & PV_DISPLAY_ETA != 0);
        assert!(st.components_used & PV_DISPLAY_RATE != 0);
    }

    #[test]
    fn format_init_custom_last_output() {
        let mut st = PvState::new("pv");
        st.format_string = Some("%16A".to_string());
        format_init(&mut st);
        assert_eq!(st.lastoutput_length, 16);
        assert!(st.components_used & PV_DISPLAY_OUTPUTBUF != 0);
    }

    #[test]
    fn format_init_literal_and_percent() {
        let mut st = PvState::new("pv");
        st.format_string = Some("x%%y".to_string());
        format_init(&mut st);
        // segments: "x", "%", "y"
        assert_eq!(st.segments.len(), 3);
        assert_eq!(st.segments[0], Segment::Literal("x".to_string()));
        assert_eq!(st.segments[1], Segment::Literal("%".to_string()));
        assert_eq!(st.segments[2], Segment::Literal("y".to_string()));
    }

    #[test]
    fn numeric_percentage() {
        let mut st = PvState::new("pv");
        st.numeric = true;
        st.size = 100;
        st.set_format(false, false, false, false, false, false, false, false, 0, None);
        format_init(&mut st);
        let out = format(&mut st, 1.0, 50, 50);
        assert_eq!(out, "50\n");
    }

    #[test]
    fn numeric_bytes() {
        let mut st = PvState::new("pv");
        st.numeric = true;
        st.size = 500;
        st.set_format(false, false, false, false, false, false, true, false, 0, None);
        format_init(&mut st);
        let out = format(&mut st, 1.0, 500, 500);
        assert_eq!(out, "500\n");
    }

    #[test]
    fn numeric_timer_prefix() {
        let mut st = PvState::new("pv");
        st.numeric = true;
        st.size = 100;
        st.set_format(false, true, false, false, false, false, false, false, 0, None);
        format_init(&mut st);
        let out = format(&mut st, 1.5, 50, 50);
        // "1.5000 50\n"
        assert!(out.ends_with(" 50\n"));
        assert!(out.starts_with("1.5000 "));
    }
}
