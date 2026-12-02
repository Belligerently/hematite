// SPDX-License-Identifier: GPL-3.0-or-later
//! scanf-family parsing with Microsoft C runtime semantics.
//!
//! Output pointers come from a Windows x64 argument area (see `format::Args`).
//! Differences from glibc worth knowing: `long` is 32-bit, `%I64d` exists,
//! and the "secure" variants (`sscanf_s`) pass a buffer size after every
//! `%s`, `%c` and `%[` destination.

use std::ffi::c_char;

use super::format::Args;

/// Parse `input` against `fmt`, storing through pointers from `args`.
/// Returns the number of assigned fields, or -1 if input ran out before the
/// first conversion.
///
/// # Safety
/// `fmt` must be NUL-terminated and `args` must match it.
pub unsafe fn scan(input: &[u8], fmt: *const c_char, args: &mut Args, secure: bool) -> i32 {
    let fmt = std::ffi::CStr::from_ptr(fmt).to_bytes();
    let mut pos = 0usize;
    let mut assigned = 0i32;
    let mut converted_any = false;
    let mut f = 0usize;

    let skip_ws = |pos: &mut usize| {
        while *pos < input.len() && input[*pos].is_ascii_whitespace() {
            *pos += 1;
        }
    };

    while f < fmt.len() {
        let c = fmt[f];
        if c.is_ascii_whitespace() {
            skip_ws(&mut pos);
            f += 1;
            continue;
        }
        if c != b'%' {
            if pos < input.len() && input[pos] == c {
                pos += 1;
                f += 1;
                continue;
            }
            break;
        }
        f += 1;
        if f < fmt.len() && fmt[f] == b'%' {
            skip_ws(&mut pos);
            if pos < input.len() && input[pos] == b'%' {
                pos += 1;
                f += 1;
                continue;
            }
            break;
        }

        let suppress = f < fmt.len() && fmt[f] == b'*';
        if suppress {
            f += 1;
        }
        let mut width: Option<usize> = None;
        while f < fmt.len() && fmt[f].is_ascii_digit() {
            width = Some(width.unwrap_or(0) * 10 + (fmt[f] - b'0') as usize);
            f += 1;
        }
        // Length modifier -> store size in bytes (0 = default).
        let mut size = 0usize;
        let mut wide = false;
        loop {
            match fmt.get(f) {
                Some(b'h') if size == 2 => size = 1,
                Some(b'h') => size = 2,
                Some(b'l') if size == 4 => size = 8,
                Some(b'l') => {
                    size = 4; // `long` is 32-bit on Windows; `%lf` is double
                    wide = true;
                }
                Some(b'L') | Some(b'q') | Some(b'z') | Some(b'j') | Some(b't') => size = 8,
                Some(b'w') => wide = true,
                Some(b'I') => {
                    if fmt.get(f + 1..f + 3) == Some(b"64") {
                        size = 8;
                        f += 2;
                    } else if fmt.get(f + 1..f + 3) == Some(b"32") {
                        size = 4;
                        f += 2;
                    } else {
                        size = 8;
                    }
                }
                _ => break,
            }
            f += 1;
        }
        let Some(&conv) = fmt.get(f) else { break };
        f += 1;

        let dest = |args: &mut Args| if suppress { 0 } else { args.next_slot() as usize };

        match conv {
            b'd' | b'i' | b'u' | b'o' | b'x' | b'X' | b'p' => {
                skip_ws(&mut pos);
                if pos >= input.len() {
                    break;
                }
                let limit = width.unwrap_or(usize::MAX);
                let base = match conv {
                    b'd' | b'u' => 10,
                    b'o' => 8,
                    b'x' | b'X' | b'p' => 16,
                    _ => 0,
                };
                let Some((value, used)) = parse_int(&input[pos..], base, limit) else {
                    break;
                };
                pos += used;
                converted_any = true;
                let d = dest(args);
                if d != 0 {
                    let size = if conv == b'p' {
                        8
                    } else if size == 0 {
                        4
                    } else {
                        size
                    };
                    store_int(d, value as u64, size);
                    assigned += 1;
                }
            }
            b'f' | b'F' | b'e' | b'E' | b'g' | b'G' | b'a' | b'A' => {
                skip_ws(&mut pos);
                if pos >= input.len() {
                    break;
                }
                let Some((value, used)) = parse_float(&input[pos..], width.unwrap_or(usize::MAX)) else {
                    break;
                };
                pos += used;
                converted_any = true;
                let d = dest(args);
                if d != 0 {
                    if wide || size == 8 {
                        (d as *mut f64).write_unaligned(value);
                    } else {
                        (d as *mut f32).write_unaligned(value as f32);
                    }
                    assigned += 1;
                }
            }
            b's' | b'S' => {
                skip_ws(&mut pos);
                if pos >= input.len() {
                    break;
                }
                let limit = width.unwrap_or(usize::MAX);
                let start = pos;
                while pos < input.len() && pos - start < limit && !input[pos].is_ascii_whitespace() {
                    pos += 1;
                }
                converted_any = true;
                let d = dest(args);
                let cap = if secure && !suppress {
                    args.next_slot() as usize
                } else {
                    usize::MAX
                };
                if d != 0 {
                    let wide = wide ^ (conv == b'S');
                    if !store_text(d, &input[start..pos], cap, wide, true) {
                        break;
                    }
                    assigned += 1;
                }
            }
            b'c' | b'C' => {
                let n = width.unwrap_or(1);
                if pos + n > input.len() {
                    break;
                }
                converted_any = true;
                let d = dest(args);
                let cap = if secure && !suppress {
                    args.next_slot() as usize
                } else {
                    usize::MAX
                };
                if d != 0 {
                    let wide = wide ^ (conv == b'C');
                    if !store_text(d, &input[pos..pos + n], cap, wide, false) {
                        break;
                    }
                    assigned += 1;
                }
                pos += n;
            }
            b'[' => {
                let (set, negate, next) = parse_scanset(fmt, f);
                f = next;
                let limit = width.unwrap_or(usize::MAX);
                let start = pos;
                while pos < input.len() && pos - start < limit && (set[input[pos] as usize] != negate) {
                    pos += 1;
                }
                if pos == start {
                    break;
                }
                converted_any = true;
                let d = dest(args);
                let cap = if secure && !suppress {
                    args.next_slot() as usize
                } else {
                    usize::MAX
                };
                if d != 0 {
                    if !store_text(d, &input[start..pos], cap, wide, true) {
                        break;
                    }
                    assigned += 1;
                }
            }
            b'n' => {
                let d = dest(args);
                if d != 0 {
                    store_int(d, pos as u64, if size == 0 { 4 } else { size });
                }
            }
            _ => break,
        }
    }

    if !converted_any && pos >= input.len() && assigned == 0 {
        -1
    } else {
        assigned
    }
}

unsafe fn store_int(dest: usize, v: u64, size: usize) {
    match size {
        1 => (dest as *mut u8).write_unaligned(v as u8),
        2 => (dest as *mut u16).write_unaligned(v as u16),
        8 => (dest as *mut u64).write_unaligned(v),
        _ => (dest as *mut u32).write_unaligned(v as u32),
    }
}

/// Store text, NUL-terminated if `terminate`. Fails if it doesn't fit `cap` elements.
unsafe fn store_text(dest: usize, text: &[u8], cap: usize, wide: bool, terminate: bool) -> bool {
    let need = text.len() + usize::from(terminate);
    if need > cap {
        if cap > 0 && terminate {
            if wide {
                (dest as *mut u16).write(0);
            } else {
                (dest as *mut u8).write(0);
            }
        }
        return false;
    }
    if wide {
        let p = dest as *mut u16;
        for (i, &b) in text.iter().enumerate() {
            p.add(i).write(b as u16);
        }
        if terminate {
            p.add(text.len()).write(0);
        }
    } else {
        std::ptr::copy_nonoverlapping(text.as_ptr(), dest as *mut u8, text.len());
        if terminate {
            (dest as *mut u8).add(text.len()).write(0);
        }
    }
    true
}

/// `base` 0 auto-detects 0x / 0 prefixes (`%i`). Returns (value, bytes used).
fn parse_int(s: &[u8], mut base: u32, limit: usize) -> Option<(i64, usize)> {
    let mut i = 0;
    let at = |i: usize| if i < limit { s.get(i).copied() } else { None };
    let mut neg = false;
    if let Some(c @ (b'+' | b'-')) = at(i) {
        neg = c == b'-';
        i += 1;
    }
    if (base == 0 || base == 16) && at(i) == Some(b'0') && matches!(at(i + 1), Some(b'x' | b'X')) {
        if at(i + 2).is_some_and(|c| (c as char).is_ascii_hexdigit()) {
            base = 16;
            i += 2;
        }
    } else if base == 0 && at(i) == Some(b'0') {
        base = 8;
    }
    if base == 0 {
        base = 10;
    }
    let start = i;
    let mut v: u64 = 0;
    while let Some(c) = at(i) {
        let Some(d) = (c as char).to_digit(base) else { break };
        v = v.wrapping_mul(base as u64).wrapping_add(d as u64);
        i += 1;
    }
    if i == start {
        return None;
    }
    let v = v as i64;
    Some((if neg { v.wrapping_neg() } else { v }, i))
}

fn parse_float(s: &[u8], limit: usize) -> Option<(f64, usize)> {
    let s = &s[..s.len().min(limit)];
    let lower: Vec<u8> = s.iter().map(|c| c.to_ascii_lowercase()).collect();
    let sign_len = usize::from(matches!(s.first(), Some(b'+' | b'-')));
    for (word, value) in [
        (&b"infinity"[..], f64::INFINITY),
        (b"inf", f64::INFINITY),
        (b"nan", f64::NAN),
    ] {
        if lower[sign_len..].starts_with(word) {
            let v = if s.first() == Some(&b'-') { -value } else { value };
            return Some((v, sign_len + word.len()));
        }
    }
    let mut i = sign_len;
    let mut digits = 0;
    while i < s.len() && s[i].is_ascii_digit() {
        i += 1;
        digits += 1;
    }
    if i < s.len() && s[i] == b'.' {
        i += 1;
        while i < s.len() && s[i].is_ascii_digit() {
            i += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return None;
    }
    if i < s.len() && (s[i] == b'e' || s[i] == b'E') {
        let mut j = i + 1;
        if j < s.len() && (s[j] == b'+' || s[j] == b'-') {
            j += 1;
        }
        if j < s.len() && s[j].is_ascii_digit() {
            while j < s.len() && s[j].is_ascii_digit() {
                j += 1;
            }
            i = j;
        }
    }
    let text = std::str::from_utf8(&s[..i]).ok()?;
    text.parse::<f64>().ok().map(|v| (v, i))
}

/// Parse `[...]` starting just after the `[`. Returns (membership table, negated, index after `]`).
fn parse_scanset(fmt: &[u8], mut f: usize) -> ([bool; 256], bool, usize) {
    let mut set = [false; 256];
    let negate = fmt.get(f) == Some(&b'^');
    if negate {
        f += 1;
    }
    let mut first = true;
    while f < fmt.len() {
        let c = fmt[f];
        if c == b']' && !first {
            f += 1;
            break;
        }
        if fmt.get(f + 1) == Some(&b'-') && fmt.get(f + 2).is_some_and(|&e| e != b']') {
            let (a, b) = (c.min(fmt[f + 2]), c.max(fmt[f + 2]));
            for x in a..=b {
                set[x as usize] = true;
            }
            f += 3;
        } else {
            set[c as usize] = true;
            f += 1;
        }
        first = false;
    }
    (set, negate, f)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    fn run(input: &str, fmt: &str, slots: &[u64], secure: bool) -> i32 {
        let f = CString::new(fmt).unwrap();
        let mut a = unsafe { Args::new(slots.as_ptr()) };
        unsafe { scan(input.as_bytes(), f.as_ptr(), &mut a, secure) }
    }

    #[test]
    fn numbers() {
        let (mut a, mut b, mut c) = (0i32, 0u32, 0i64);
        let n = run(
            " -42 0x1F 123456789012",
            "%d %x %lld",
            &[
                &mut a as *mut _ as u64,
                &mut b as *mut _ as u64,
                &mut c as *mut _ as u64,
            ],
            false,
        );
        assert_eq!((n, a, b, c), (3, -42, 31, 123_456_789_012));
        let mut i = 0i32;
        assert_eq!(run("010", "%i", &[&mut i as *mut _ as u64], false), 1);
        assert_eq!(i, 8);
        let (mut f, mut d) = (0f32, 0f64);
        assert_eq!(
            run(
                "1.5 -2.25e2",
                "%f %lf",
                &[&mut f as *mut _ as u64, &mut d as *mut _ as u64],
                false
            ),
            2
        );
        assert_eq!((f, d), (1.5, -225.0));
    }

    #[test]
    fn strings_sets_and_counts() {
        let mut word = [0u8; 16];
        let mut rest = [0u8; 16];
        let mut used = 0i32;
        let n = run(
            "key=value;tail",
            "%[^=]=%[a-z]%n",
            &[
                word.as_mut_ptr() as u64,
                rest.as_mut_ptr() as u64,
                &mut used as *mut _ as u64,
            ],
            false,
        );
        assert_eq!(n, 2);
        assert_eq!(&word[..4], b"key\0");
        assert_eq!(&rest[..6], b"value\0");
        assert_eq!(used, 9);

        let mut s = [0u8; 4];
        assert_eq!(
            run("toolong", "%s", &[s.as_mut_ptr() as u64, 4], true),
            0,
            "sscanf_s respects the size"
        );
        assert_eq!(run("abc", "%s", &[s.as_mut_ptr() as u64, 4], true), 1);
        assert_eq!(&s, b"abc\0");
    }

    #[test]
    fn literals_and_eof() {
        let (mut h, mut m) = (0i32, 0i32);
        assert_eq!(
            run(
                "12:34",
                "%d:%d",
                &[&mut h as *mut _ as u64, &mut m as *mut _ as u64],
                false
            ),
            2
        );
        assert_eq!((h, m), (12, 34));
        assert_eq!(run("", "%d", &[&mut h as *mut _ as u64], false), -1);
        assert_eq!(run("x", "%d", &[&mut h as *mut _ as u64], false), 0);
        let mut skipped = 0i32;
        assert_eq!(run("5 6", "%*d %d", &[&mut skipped as *mut _ as u64], false), 1);
        assert_eq!(skipped, 6);
    }
}
