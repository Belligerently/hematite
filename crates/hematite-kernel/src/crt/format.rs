// SPDX-License-Identifier: GPL-3.0-or-later
//! printf-family formatting with Microsoft C runtime semantics.
//!
//! Arguments are read from a Windows x64 argument area: every argument
//! (including doubles and va_list entries) occupies one 8-byte slot.

use std::ffi::c_char;

/// Walks the 8-byte argument slots of a call or a `va_list`.
pub struct Args {
    ptr: *const u64,
}

impl Args {
    /// # Safety
    /// `ptr` must point at the guest's argument slots.
    pub unsafe fn new(ptr: *const u64) -> Args {
        Args { ptr }
    }

    pub fn next_slot(&mut self) -> u64 {
        unsafe {
            let v = self.ptr.read_unaligned();
            self.ptr = self.ptr.add(1);
            v
        }
    }

    pub fn next_f64(&mut self) -> f64 {
        f64::from_bits(self.next_slot())
    }

    pub fn as_ptr(&self) -> *const u64 {
        self.ptr
    }
}

/// Length modifiers we care about.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Len {
    None,
    Hh,
    H,
    L,
    Ll,
    Size, // z, I, t, j
    Long64,
}

#[derive(Default)]
struct Spec {
    left: bool,
    plus: bool,
    space: bool,
    alt: bool,
    zero: bool,
    width: Option<usize>,
    precision: Option<usize>,
}

/// Format `fmt` with `args`. Returns the produced bytes (no terminator).
///
/// # Safety
/// `fmt` must be a NUL-terminated string and `args` must match it.
pub unsafe fn format(fmt: *const c_char, args: &mut Args) -> Vec<u8> {
    let mut out = Vec::new();
    if fmt.is_null() {
        return out;
    }
    let mut p = fmt as *const u8;
    loop {
        let c = *p;
        if c == 0 {
            break;
        }
        p = p.add(1);
        if c != b'%' {
            out.push(c);
            continue;
        }

        let mut spec = Spec::default();
        loop {
            match *p {
                b'-' => spec.left = true,
                b'+' => spec.plus = true,
                b' ' => spec.space = true,
                b'#' => spec.alt = true,
                b'0' => spec.zero = true,
                _ => break,
            }
            p = p.add(1);
        }
        if *p == b'*' {
            let w = args.next_slot() as i32;
            if w < 0 {
                spec.left = true;
            }
            spec.width = Some(w.unsigned_abs() as usize);
            p = p.add(1);
        } else {
            let mut w = None;
            while (*p).is_ascii_digit() {
                w = Some(w.unwrap_or(0) * 10 + (*p - b'0') as usize);
                p = p.add(1);
            }
            spec.width = w;
        }
        if *p == b'.' {
            p = p.add(1);
            if *p == b'*' {
                let v = args.next_slot() as i32;
                spec.precision = (v >= 0).then_some(v as usize);
                p = p.add(1);
            } else {
                let mut v = 0;
                while (*p).is_ascii_digit() {
                    v = v * 10 + (*p - b'0') as usize;
                    p = p.add(1);
                }
                spec.precision = Some(v);
            }
        }

        let mut len = Len::None;
        loop {
            match *p {
                b'h' if len == Len::H => len = Len::Hh,
                b'h' => len = Len::H,
                b'l' if len == Len::L => len = Len::Ll,
                b'l' => len = Len::L,
                b'L' | b'q' => len = Len::Ll,
                b'z' | b't' | b'j' => len = Len::Size,
                b'w' => len = Len::L,
                b'I' => {
                    if *p.add(1) == b'6' && *p.add(2) == b'4' {
                        len = Len::Long64;
                        p = p.add(2);
                    } else if *p.add(1) == b'3' && *p.add(2) == b'2' {
                        len = Len::None;
                        p = p.add(2);
                    } else {
                        len = Len::Size;
                    }
                }
                _ => break,
            }
            p = p.add(1);
        }

        let conv = *p;
        if conv == 0 {
            break;
        }
        p = p.add(1);
        match conv {
            b'%' => out.push(b'%'),
            b'd' | b'i' => {
                let raw = args.next_slot();
                let v: i64 = match len {
                    Len::Hh => raw as i8 as i64,
                    Len::H => raw as i16 as i64,
                    // `long` is 32-bit on Windows.
                    Len::None | Len::L => raw as i32 as i64,
                    Len::Ll | Len::Size | Len::Long64 => raw as i64,
                };
                let digits = v.unsigned_abs().to_string().into_bytes();
                let sign: &[u8] = if v < 0 {
                    b"-"
                } else if spec.plus {
                    b"+"
                } else if spec.space {
                    b" "
                } else {
                    b""
                };
                emit_int(&mut out, &spec, sign, b"", digits);
            }
            b'u' | b'x' | b'X' | b'o' => {
                let raw = args.next_slot();
                let v: u64 = match len {
                    Len::Hh => raw as u8 as u64,
                    Len::H => raw as u16 as u64,
                    Len::None | Len::L => raw as u32 as u64,
                    _ => raw,
                };
                let (digits, prefix): (String, &[u8]) = match conv {
                    b'u' => (v.to_string(), b""),
                    b'x' => (format!("{v:x}"), if spec.alt && v != 0 { b"0x" } else { b"" }),
                    b'X' => (format!("{v:X}"), if spec.alt && v != 0 { b"0X" } else { b"" }),
                    _ => (format!("{v:o}"), if spec.alt && v != 0 { b"0" } else { b"" }),
                };
                emit_int(&mut out, &spec, b"", prefix, digits.into_bytes());
            }
            b'p' => {
                let v = args.next_slot();
                // MSVC prints pointers as 16 uppercase hex digits.
                let s = format!("{v:016X}").into_bytes();
                pad(&mut out, &spec, s, false);
            }
            b'c' => {
                let v = args.next_slot();
                let bytes = if len == Len::L {
                    char::from_u32(v as u16 as u32).unwrap_or('?').to_string().into_bytes()
                } else {
                    vec![v as u8]
                };
                pad(&mut out, &spec, bytes, false);
            }
            b'C' => {
                let v = args.next_slot();
                let s = char::from_u32(v as u16 as u32).unwrap_or('?').to_string().into_bytes();
                pad(&mut out, &spec, s, false);
            }
            b's' | b'S' => {
                let ptr = args.next_slot() as usize;
                // %s is narrow unless `l`/`w`; %S is the opposite (MSVC).
                // MSVC (printf and wsprintf alike): an h size is narrow and
                // an l size wide whatever the letter's case; with no size,
                // %s is narrow and %S wide.
                let wide = match len {
                    Len::L => true,
                    Len::H => false,
                    _ => conv == b'S',
                };
                let mut s = if ptr == 0 {
                    b"(null)".to_vec()
                } else if wide {
                    read_wide(ptr as *const u16, spec.precision).into_bytes()
                } else {
                    read_narrow(ptr as *const u8, spec.precision)
                };
                if let Some(pr) = spec.precision {
                    s.truncate(pr);
                }
                pad(&mut out, &spec, s, false);
            }
            b'f' | b'F' | b'e' | b'E' | b'g' | b'G' | b'a' | b'A' => {
                let v = args.next_f64();
                let s = format_float(v, conv, &spec);
                let numeric = v.is_finite();
                pad(&mut out, &spec, s, numeric);
            }
            b'n' => {
                let ptr = args.next_slot() as *mut i32;
                if !ptr.is_null() {
                    ptr.write_unaligned(out.len() as i32);
                }
            }
            other => {
                // Unknown conversion: print it literally, like MSVC does.
                out.push(b'%');
                out.push(other);
            }
        }
    }
    out
}

unsafe fn read_narrow(p: *const u8, max: Option<usize>) -> Vec<u8> {
    let mut v = Vec::new();
    let mut i = 0;
    while max.is_none_or(|m| i < m) {
        let c = *p.add(i);
        if c == 0 {
            break;
        }
        v.push(c);
        i += 1;
    }
    v
}

unsafe fn read_wide(p: *const u16, max: Option<usize>) -> String {
    let mut v = Vec::new();
    let mut i = 0;
    while max.is_none_or(|m| i < m) {
        let c = *p.add(i);
        if c == 0 {
            break;
        }
        v.push(c);
        i += 1;
    }
    String::from_utf16_lossy(&v)
}

fn emit_int(out: &mut Vec<u8>, spec: &Spec, sign: &[u8], prefix: &[u8], mut digits: Vec<u8>) {
    if let Some(pr) = spec.precision {
        if pr == 0 && digits == b"0" {
            digits.clear();
        }
        while digits.len() < pr {
            digits.insert(0, b'0');
        }
    }
    let mut body = Vec::with_capacity(sign.len() + prefix.len() + digits.len());
    body.extend_from_slice(sign);
    body.extend_from_slice(prefix);
    let width = spec.width.unwrap_or(0);
    let used = body.len() + digits.len();
    if spec.zero && !spec.left && spec.precision.is_none() && width > used {
        body.extend(std::iter::repeat_n(b'0', width - used));
    }
    body.extend_from_slice(&digits);
    pad(out, spec, body, false);
}

/// Apply width/justification. `zero_ok` allows zero-padding after a sign.
fn pad(out: &mut Vec<u8>, spec: &Spec, body: Vec<u8>, zero_ok: bool) {
    let width = spec.width.unwrap_or(0);
    if body.len() >= width {
        out.extend_from_slice(&body);
        return;
    }
    let fill = width - body.len();
    if spec.left {
        out.extend_from_slice(&body);
        out.extend(std::iter::repeat_n(b' ', fill));
    } else if spec.zero && zero_ok {
        let sign_len = usize::from(matches!(body.first(), Some(b'-' | b'+' | b' ')));
        out.extend_from_slice(&body[..sign_len]);
        out.extend(std::iter::repeat_n(b'0', fill));
        out.extend_from_slice(&body[sign_len..]);
    } else {
        out.extend(std::iter::repeat_n(b' ', fill));
        out.extend_from_slice(&body);
    }
}

fn format_float(v: f64, conv: u8, spec: &Spec) -> Vec<u8> {
    let upper = conv.is_ascii_uppercase();
    let sign = if v.is_sign_negative() && !(v == 0.0 && !v.is_sign_negative()) && !v.is_nan() {
        "-"
    } else if spec.plus {
        "+"
    } else if spec.space {
        " "
    } else {
        ""
    };
    let a = v.abs();
    if !a.is_finite() {
        let s = if a.is_nan() { "nan" } else { "inf" };
        let s = if upper { s.to_uppercase() } else { s.to_string() };
        return format!("{sign}{s}").into_bytes();
    }
    let prec = spec.precision.unwrap_or(6);
    let body = match conv.to_ascii_lowercase() {
        b'f' => {
            let mut s = format!("{a:.prec$}");
            if spec.alt && prec == 0 {
                s.push('.');
            }
            s
        }
        b'e' => exp_form(a, prec, spec.alt),
        b'g' => {
            let p = if prec == 0 { 1 } else { prec };
            let exp = if a == 0.0 { 0 } else { exp10_after_rounding(a, p - 1) };
            let mut s = if exp < -4 || exp >= p as i32 {
                exp_form(a, p - 1, spec.alt)
            } else {
                let decimals = (p as i32 - 1 - exp).max(0) as usize;
                format!("{a:.decimals$}")
            };
            if !spec.alt {
                s = strip_trailing_zeros(&s);
            }
            s
        }
        _ => hex_float(a, spec.precision),
    };
    let body = if upper { body.to_uppercase() } else { body };
    format!("{sign}{body}").into_bytes()
}

/// Decimal exponent of `a` once rounded to `digits` digits after the point in e-notation.
fn exp10_after_rounding(a: f64, digits: usize) -> i32 {
    let s = format!("{a:.digits$e}");
    s.split('e').nth(1).and_then(|e| e.parse().ok()).unwrap_or(0)
}

/// C-style e-notation: at least two exponent digits with an explicit sign.
fn exp_form(a: f64, prec: usize, alt: bool) -> String {
    let s = format!("{a:.prec$e}");
    let (mant, exp) = s.split_once('e').unwrap_or((&s, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let mut mant = mant.to_string();
    if alt && prec == 0 {
        mant.push('.');
    }
    format!("{mant}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.unsigned_abs())
}

fn strip_trailing_zeros(s: &str) -> String {
    let (mant, exp) = match s.find('e') {
        Some(i) => (&s[..i], &s[i..]),
        None => (s, ""),
    };
    let mant = if mant.contains('.') {
        mant.trim_end_matches('0').trim_end_matches('.')
    } else {
        mant
    };
    format!("{mant}{exp}")
}

fn hex_float(a: f64, precision: Option<usize>) -> String {
    if a == 0.0 {
        return "0x0.0p+0".into();
    }
    let bits = a.to_bits();
    let exp = ((bits >> 52) & 0x7ff) as i32;
    let frac = bits & ((1 << 52) - 1);
    let (lead, e) = if exp == 0 { (0, -1022) } else { (1, exp - 1023) };
    let mut hex = format!("{frac:013x}");
    match precision {
        Some(p) => hex.truncate(p),
        None => hex = hex.trim_end_matches('0').to_string(),
    }
    let dot = if hex.is_empty() { "" } else { "." };
    format!(
        "0x{lead}{dot}{hex}p{}{}",
        if e < 0 { '-' } else { '+' },
        e.unsigned_abs()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    fn fmt(f: &str, args: &[u64]) -> String {
        let c = CString::new(f).unwrap();
        let mut a = unsafe { Args::new(args.as_ptr()) };
        String::from_utf8(unsafe { format(c.as_ptr(), &mut a) }).unwrap()
    }

    #[test]
    fn string_sizes() {
        // An h size is narrow and an l size wide, for %s and %S alike.
        let narrow = CString::new("ab").unwrap();
        let wide: Vec<u16> = "cd\0".encode_utf16().collect();
        let (n, w) = (narrow.as_ptr() as u64, wide.as_ptr() as u64);
        assert_eq!(fmt("%s|%S", &[n, w]), "ab|cd");
        assert_eq!(fmt("%hS|%lS", &[n, w]), "ab|cd");
        assert_eq!(fmt("%hs|%ls", &[n, w]), "ab|cd");
    }

    #[test]
    fn integers() {
        assert_eq!(
            fmt("%d|%5d|%-5d|%05d", &[42, 42, 42, (-42i64) as u64]),
            "42|   42|42   |-0042"
        );
        assert_eq!(fmt("%x %X %#x %o", &[255, 255, 255, 8]), "ff FF 0xff 10");
        assert_eq!(
            fmt("%u %lld %I64d", &[u32::MAX as u64, (-5i64) as u64, 1 << 40]),
            "4294967295 -5 1099511627776"
        );
        assert_eq!(fmt("%.3d|%+d|% d", &[7, 7, 7]), "007|+7| 7");
        assert_eq!(fmt("%*d|%-*d|", &[4, 1, 4, 1]), "   1|1   |");
    }

    #[test]
    fn strings_and_chars() {
        let s = CString::new("hello").unwrap();
        let p = s.as_ptr() as u64;
        assert_eq!(
            fmt("[%s][%8s][%-8s][%.2s][%c]", &[p, p, p, p, b'Z' as u64]),
            "[hello][   hello][hello   ][he][Z]"
        );
        assert_eq!(fmt("%s", &[0]), "(null)");
        let w: Vec<u16> = "wide\0".encode_utf16().collect();
        assert_eq!(fmt("%ls %S", &[w.as_ptr() as u64, w.as_ptr() as u64]), "wide wide");
        assert_eq!(fmt("100%%", &[]), "100%");
    }

    #[test]
    fn floats() {
        let f = |v: f64| v.to_bits();
        assert_eq!(
            fmt("%f %.2f %5.1f %08.3f", &[f(1.23456), f(1.23456), f(2.25), f(-1.5)]),
            "1.234560 1.23   2.2 -001.500"
        );
        assert_eq!(fmt("%e %.2E", &[f(12345.678), f(0.000123)]), "1.234568e+04 1.23E-04");
        assert_eq!(
            fmt("%g %g %g %g", &[f(0.0001), f(123456.0), f(1234567.0), f(100.0)]),
            "0.0001 123456 1.23457e+06 100"
        );
        assert_eq!(fmt("%f %f", &[f(f64::INFINITY), f(-f64::INFINITY)]), "inf -inf");
    }

    #[test]
    fn pointers() {
        assert_eq!(fmt("%p", &[0xdead_beef]), "00000000DEADBEEF");
    }
}
