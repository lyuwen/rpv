//! Functions for converting strings to numbers.
//!
//! Port of `src/pv/number.c` from pv.

/// Type of number expected by [`getnum_check`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NumType {
    Integer,
    Double,
}

#[inline]
fn is_digit(c: u8) -> bool {
    c.is_ascii_digit()
}

/// Return the numeric value of `str`, as an i64 (`pv_getnum_ll`).
///
/// Leading non-digit characters are skipped, an optional decimal part is
/// parsed, and a trailing units suffix (`k`/`m`/`g`/`t`, case-insensitive) is
/// applied as a binary shift (KiB = *1024, etc).
pub fn getnum_ll(s: &str) -> i64 {
    let bytes = s.as_bytes();
    let mut i = 0usize;
    let len = bytes.len();

    let mut n: i64 = 0;
    let mut decimal: i64 = 0;
    let mut decdivisor: i64 = 1;
    let mut shift = 0i32;

    // Skip leading non-digits.
    while i < len && !is_digit(bytes[i]) {
        i += 1;
    }

    // Integer part.
    while i < len && is_digit(bytes[i]) {
        n = n.wrapping_mul(10);
        n = n.wrapping_add((bytes[i] - b'0') as i64);
        i += 1;
    }

    // Decimal part (skipped/accumulated up to 4 places).
    if i < len && (bytes[i] == b'.' || bytes[i] == b',') {
        i += 1;
        while i < len && is_digit(bytes[i]) {
            if decdivisor < 10000 {
                decimal = decimal.wrapping_mul(10);
                decimal = decimal.wrapping_add((bytes[i] - b'0') as i64);
                decdivisor *= 10;
            }
            i += 1;
        }
    }

    // Units suffix.
    if i < len {
        while i < len && (bytes[i] == b' ' || bytes[i] == b'\t') {
            i += 1;
        }
        if i < len {
            shift = match bytes[i] {
                b'k' | b'K' => 10,
                b'm' | b'M' => 20,
                b'g' | b'G' => 30,
                b't' | b'T' => 40,
                _ => 0,
            };
        }
    }

    // Apply the shift, never more than 30 at a time (matching the C code).
    while shift > 0 {
        let shiftby = if shift > 30 { 30 } else { shift };
        n = n.wrapping_shl(shiftby as u32);
        decimal = decimal.wrapping_shl(shiftby as u32);
        shift -= shiftby;
    }

    decimal /= decdivisor;
    n = n.wrapping_add(decimal);

    n
}

/// Return the numeric value of `str`, as an f64 (`pv_getnum_d`).
pub fn getnum_d(s: &str) -> f64 {
    let bytes = s.as_bytes();
    let mut i = 0usize;
    let len = bytes.len();

    let mut n: f64 = 0.0;
    let mut step: f64 = 1.0;

    while i < len && !is_digit(bytes[i]) {
        i += 1;
    }

    while i < len && is_digit(bytes[i]) {
        n = n * 10.0;
        n += (bytes[i] - b'0') as f64;
        i += 1;
    }

    if i >= len || (bytes[i] != b'.' && bytes[i] != b',') {
        return n;
    }

    i += 1;

    while i < len && is_digit(bytes[i]) && step < 1_000_000.0 {
        step *= 10.0;
        n += (bytes[i] - b'0') as f64 / step;
        i += 1;
    }

    n
}

/// Return the numeric value of `str`, as an i32 (`pv_getnum_i`).
pub fn getnum_i(s: &str) -> i32 {
    getnum_ll(s) as i32
}

/// Return true if the given string is NOT a valid number of the given type
/// (`pv_getnum_check` returns nonzero on invalid; here we return `true` on
/// invalid to be idiomatic).
pub fn getnum_check(s: &str, ty: NumType) -> bool {
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    while i < len && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }

    if i >= len || !is_digit(bytes[i]) {
        return true;
    }

    while i < len && is_digit(bytes[i]) {
        i += 1;
    }

    if i < len && (bytes[i] == b'.' || bytes[i] == b',') {
        if ty == NumType::Integer {
            return true;
        }
        i += 1;
        while i < len && is_digit(bytes[i]) {
            i += 1;
        }
    }

    if i >= len {
        return false;
    }

    // Suffixes are not allowed for doubles, only for integers.
    if ty == NumType::Double {
        return true;
    }

    while i < len && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }

    if i >= len {
        return true;
    }

    match bytes[i] {
        b'k' | b'K' | b'm' | b'M' | b'g' | b'G' | b't' | b'T' => i += 1,
        _ => return true,
    }

    // Anything after the suffix is invalid.
    i != len
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_integers() {
        assert_eq!(getnum_ll("100"), 100);
        assert_eq!(getnum_ll("0"), 0);
        assert_eq!(getnum_ll("1234567"), 1234567);
    }

    #[test]
    fn suffixes() {
        assert_eq!(getnum_ll("1k"), 1024);
        assert_eq!(getnum_ll("1K"), 1024);
        assert_eq!(getnum_ll("1m"), 1024 * 1024);
        assert_eq!(getnum_ll("1M"), 1024 * 1024);
        assert_eq!(getnum_ll("1g"), 1024 * 1024 * 1024);
        assert_eq!(getnum_ll("1t"), 1024i64 * 1024 * 1024 * 1024);
        assert_eq!(getnum_ll("2M"), 2 * 1024 * 1024);
        assert_eq!(getnum_ll("1500k"), 1500 * 1024);
    }

    #[test]
    fn decimals_with_suffix() {
        // 1.5k = 1536
        assert_eq!(getnum_ll("1.5k"), 1536);
        // 0.5m
        assert_eq!(getnum_ll("0.5m"), 512 * 1024);
    }

    #[test]
    fn leading_junk_skipped() {
        assert_eq!(getnum_ll("abc42"), 42);
    }

    #[test]
    fn doubles() {
        assert!((getnum_d("0.1") - 0.1).abs() < 1e-9);
        assert!((getnum_d("0.5") - 0.5).abs() < 1e-9);
        assert!((getnum_d("2") - 2.0).abs() < 1e-9);
        // comma is also a decimal separator
        assert!((getnum_d("0,25") - 0.25).abs() < 1e-9);
    }

    #[test]
    fn check_integer() {
        assert!(!getnum_check("100", NumType::Integer));
        assert!(!getnum_check("100k", NumType::Integer));
        assert!(!getnum_check("  100M", NumType::Integer));
        // decimals not allowed for integers
        assert!(getnum_check("1.5", NumType::Integer));
        // bad suffix
        assert!(getnum_check("100x", NumType::Integer));
        // empty / non-numeric
        assert!(getnum_check("abc", NumType::Integer));
        assert!(getnum_check("", NumType::Integer));
    }

    #[test]
    fn check_double() {
        assert!(!getnum_check("0.1", NumType::Double));
        assert!(!getnum_check("2", NumType::Double));
        assert!(!getnum_check("0,5", NumType::Double));
        // suffix not allowed for doubles
        assert!(getnum_check("1k", NumType::Double));
        assert!(getnum_check("abc", NumType::Double));
    }
}
