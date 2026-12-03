// SPDX-License-Identifier: GPL-3.0-or-later
//! The classic `msvcrt.dll` functions MinGW-built DLLs import: POSIX-style
//! descriptors (`_open`, `_close`), paths (`_stat64`, `_mkdir`,
//! `_findfirst64`), wide characters, collation and a few odds and ends.
//! RetroArch's libretro cores are built this way.
//!
//! CRT descriptors are host descriptors, and paths go through
//! [`stdio::host_path`] (so `E:\` is the USB drive).

#![allow(non_snake_case)]

use std::collections::HashMap;
use std::ffi::{c_char, CString};
use std::sync::Mutex;

use super::{set_errno, stdio, sync_errno};
use crate::ExportAddr;

/// The libc calls and x86-64 Linux constants used here.
mod libc {
    pub use super::super::libc::{malloc, strcmp, strlen};
    use std::ffi::{c_char, c_int, c_long, c_uint};

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct timespec {
        pub tv_sec: i64,
        pub tv_nsec: c_long,
    }
    extern "C" {
        pub fn open(path: *const c_char, flags: c_int, ...) -> c_int;
        pub fn close(fd: c_int) -> c_int;
        pub fn mkdir(path: *const c_char, mode: c_uint) -> c_int;
        pub fn rmdir(path: *const c_char) -> c_int;
        pub fn unlink(path: *const c_char) -> c_int;
        pub fn rename(a: *const c_char, b: *const c_char) -> c_int;
        pub fn chdir(path: *const c_char) -> c_int;
        pub fn access(path: *const c_char, mode: c_int) -> c_int;
        pub fn utimensat(dirfd: c_int, path: *const c_char, times: *const timespec, flags: c_int) -> c_int;
        pub fn strerror(e: c_int) -> *const c_char;
    }
    pub const O_RDONLY: c_int = 0;
    pub const O_WRONLY: c_int = 1;
    pub const O_RDWR: c_int = 2;
    pub const O_CREAT: c_int = 0o100;
    pub const O_EXCL: c_int = 0o200;
    pub const O_TRUNC: c_int = 0o1000;
    pub const O_APPEND: c_int = 0o2000;
    pub const O_CLOEXEC: c_int = 0o2000000;
    pub const O_PATH: c_int = 0o10000000;
    pub const O_TMPFILE: c_int = 0o20200000;
    pub const F_OK: c_int = 0;
    pub const W_OK: c_int = 2;
    pub const R_OK: c_int = 4;
    pub const AT_FDCWD: c_int = -100;
    pub const UTIME_NOW: c_long = (1 << 30) - 1;
}

pub fn resolve(name: &str) -> Option<ExportAddr> {
    macro_rules! table {
        ($($f:ident),* $(,)?) => {
            match name {
                $(stringify!($f) => Some($f as *const () as usize),)*
                _ => None,
            }
        };
    }
    table!(
        _open,
        _wopen,
        _close,
        _stat64,
        _wstat64,
        _mkdir,
        _wmkdir,
        _rmdir,
        _wrmdir,
        _wremove,
        _wunlink,
        _wrename,
        _chdir,
        _getcwd,
        _access,
        _waccess,
        _chmod,
        _wchmod,
        _utime64,
        _wutime64,
        _filelengthi64,
        _filelength,
        _telli64,
        _findfirst64,
        _wfindfirst64,
        _findnext64,
        _wfindnext64,
        _findclose,
        _ultoa,
        _ui64toa,
        _i64toa,
        fgetpos,
        fsetpos,
        strcoll,
        strxfrm,
        wcscoll,
        wcsxfrm,
        towupper,
        towlower,
        iswctype,
        iswalpha,
        iswdigit,
        iswspace,
        iswupper,
        iswlower,
        iswalnum,
        iswpunct,
        wcsftime,
        getwc,
        fgetwc,
        putwc,
        fputwc,
        ungetwc,
        perror,
        _putenv,
        tmpfile,
        freopen,
        freopen_s,
        tanh,
        sinh,
        cosh,
        _ctime64,
        _difftime64,
        div,
        ldiv,
        system,
        _getpid,
        _lock_file,
        _unlock_file,
        getchar,
        _controlfp,
        wcstol,
        wcstoul,
        wcscat,
        _wfopen_s,
        _ftime64,
        tmpnam,
        _wfreopen,
        _wfreopen_s,
        _atoi64,
        _sopen,
        _strlwr,
        _strupr,
        raise,
        _wgetenv,
        abs,
        labs,
        mbtowc,
        wctomb,
        _getdrives,
        setbuf,
        _popen,
        _wpopen,
        _pclose,
        _hypot,
        _utime,
        _memicmp,
        frexp,
        wcsrchr,
        wcsncmp,
        _dup2,
        __doserrno,
        _locking,
        _wsystem,
        _wgetcwd,
        _wchdir,
    )
}

/// A guest path as a host C string.
fn host(path: &str) -> CString {
    CString::new(stdio::host_path(path)).unwrap_or_default()
}
unsafe fn narrow(p: *const c_char) -> CString {
    host(&stdio::cstr(p))
}
unsafe fn wide(p: *const u16) -> CString {
    host(&stdio::wstr(p))
}

/// Run a libc call that returns 0 or -1, with the guest's errno.
fn errno_of(r: i32) -> i32 {
    if r != 0 {
        sync_errno();
        -1
    } else {
        0
    }
}

// ------------------------------------------------------------------ descriptors

/// `_O_*` flags to Linux `O_*`.
fn open_flags(f: i32) -> i32 {
    let mut o = match f & 3 {
        1 => libc::O_WRONLY,
        2 => libc::O_RDWR,
        _ => libc::O_RDONLY,
    };
    if f & 0x0008 != 0 {
        o |= libc::O_APPEND;
    }
    if f & 0x0100 != 0 {
        o |= libc::O_CREAT;
    }
    if f & 0x0200 != 0 {
        o |= libc::O_TRUNC;
    }
    if f & 0x0400 != 0 {
        o |= libc::O_EXCL;
    }
    o | libc::O_CLOEXEC
}

/// `_open(path, flags, pmode)`; pmode (`_S_IREAD` 0x100, `_S_IWRITE` 0x80)
/// only matters with `_O_CREAT`.
unsafe fn open_path(path: CString, flags: i32, pmode: u32) -> i32 {
    let mode = if pmode & 0x80 != 0 || pmode == 0 { 0o666 } else { 0o444 };
    let fd = libc::open(path.as_ptr(), open_flags(flags), mode as std::ffi::c_uint);
    if fd < 0 {
        sync_errno();
    }
    fd
}
unsafe extern "win64" fn _open(path: *const c_char, flags: i32, pmode: u32) -> i32 {
    open_path(narrow(path), flags, pmode)
}
unsafe extern "win64" fn _wopen(path: *const u16, flags: i32, pmode: u32) -> i32 {
    open_path(wide(path), flags, pmode)
}
unsafe extern "win64" fn _close(fd: i32) -> i32 {
    // The standard streams stay open for the host's own output.
    if (0..3).contains(&fd) {
        return 0;
    }
    let _ops = super::FD_OPS.lock().unwrap_or_else(|e| e.into_inner());
    let owned = super::osf_take(fd);
    let r = errno_of(libc::close(fd));
    super::osf_close(owned);
    r
}
unsafe extern "win64" fn _filelengthi64(fd: i32) -> i64 {
    if fd < 0 {
        set_errno(9); // EBADF
        return -1;
    }
    let f = std::mem::ManuallyDrop::new(<std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(fd));
    match f.metadata() {
        Ok(m) if fd >= 0 => m.len() as i64,
        _ => {
            set_errno(9); // EBADF
            -1
        }
    }
}
unsafe extern "win64" fn _filelength(fd: i32) -> i32 {
    _filelengthi64(fd).min(i32::MAX as i64) as i32
}
unsafe extern "win64" fn _telli64(fd: i32) -> i64 {
    let r = crate::sys::lseek(fd, 0, 1);
    sync_errno();
    r
}

// ------------------------------------------------------------------ paths

unsafe fn stat_path(path: CString, out: *mut u8) -> i32 {
    // Open without following through to the contents, then reuse fstat's layout.
    let fd = libc::open(path.as_ptr(), libc::O_PATH | libc::O_CLOEXEC);
    if fd < 0 {
        sync_errno();
        return -1;
    }
    let r = super::fstat_into(fd, out, true);
    libc::close(fd);
    r
}
unsafe extern "win64" fn _stat64(path: *const c_char, out: *mut u8) -> i32 {
    stat_path(narrow(path), out)
}
unsafe extern "win64" fn _wstat64(path: *const u16, out: *mut u8) -> i32 {
    stat_path(wide(path), out)
}
unsafe extern "win64" fn _mkdir(path: *const c_char) -> i32 {
    errno_of(libc::mkdir(narrow(path).as_ptr(), 0o777))
}
unsafe extern "win64" fn _wmkdir(path: *const u16) -> i32 {
    errno_of(libc::mkdir(wide(path).as_ptr(), 0o777))
}
unsafe extern "win64" fn _rmdir(path: *const c_char) -> i32 {
    errno_of(libc::rmdir(narrow(path).as_ptr()))
}
unsafe extern "win64" fn _wrmdir(path: *const u16) -> i32 {
    errno_of(libc::rmdir(wide(path).as_ptr()))
}
unsafe extern "win64" fn _wremove(path: *const u16) -> i32 {
    errno_of(libc::unlink(wide(path).as_ptr()))
}
unsafe extern "win64" fn _wunlink(path: *const u16) -> i32 {
    _wremove(path)
}
unsafe extern "win64" fn _wrename(a: *const u16, b: *const u16) -> i32 {
    errno_of(libc::rename(wide(a).as_ptr(), wide(b).as_ptr()))
}
unsafe extern "win64" fn _chdir(path: *const c_char) -> i32 {
    errno_of(libc::chdir(narrow(path).as_ptr()))
}
/// `_getcwd(buf, size)`; a null buffer is malloc'ed (at least `size` bytes).
unsafe extern "win64" fn _getcwd(buf: *mut c_char, size: i32) -> *mut c_char {
    let cwd = match std::env::current_dir() {
        Ok(p) => p.display().to_string(),
        Err(_) => {
            set_errno(2);
            return std::ptr::null_mut();
        }
    };
    let need = cwd.len() + 1;
    let (dst, cap) = if buf.is_null() {
        let cap = need.max(size.max(0) as usize);
        (libc::malloc(cap) as *mut c_char, cap)
    } else {
        (buf, size.max(0) as usize)
    };
    if dst.is_null() || cap < need {
        set_errno(34); // ERANGE
        return std::ptr::null_mut();
    }
    std::ptr::copy_nonoverlapping(cwd.as_ptr(), dst.cast(), cwd.len());
    *dst.add(cwd.len()) = 0;
    dst
}
/// `_access(path, mode)`: 0 exists, 2 write, 4 read, 6 both.
unsafe fn access(path: CString, mode: i32) -> i32 {
    let mut m = libc::F_OK;
    if mode & 2 != 0 {
        m |= libc::W_OK;
    }
    if mode & 4 != 0 {
        m |= libc::R_OK;
    }
    errno_of(libc::access(path.as_ptr(), m))
}
unsafe extern "win64" fn _access(path: *const c_char, mode: i32) -> i32 {
    access(narrow(path), mode)
}
unsafe extern "win64" fn _waccess(path: *const u16, mode: i32) -> i32 {
    access(wide(path), mode)
}
/// `_chmod(path, _S_IWRITE | _S_IREAD)`: only write permission changes.
unsafe fn chmod(path: CString, pmode: i32) -> i32 {
    use std::os::unix::fs::PermissionsExt;
    let path = std::path::PathBuf::from(path.to_string_lossy().into_owned());
    let result = std::fs::metadata(&path).and_then(|m| {
        let mode = m.permissions().mode();
        let mode = if pmode & 0x80 != 0 { mode | 0o200 } else { mode & !0o222 };
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode & 0o7777))
    });
    match result {
        Ok(()) => 0,
        Err(e) => {
            set_errno(super::from_host_errno(e.raw_os_error().unwrap_or(2)));
            -1
        }
    }
}
unsafe extern "win64" fn _chmod(path: *const c_char, pmode: i32) -> i32 {
    chmod(narrow(path), pmode)
}
unsafe extern "win64" fn _wchmod(path: *const u16, pmode: i32) -> i32 {
    chmod(wide(path), pmode)
}
/// `_utime64(path, struct __utimbuf64 { actime, modtime }*)`; null is now.
unsafe fn utime(path: CString, times: *const i64) -> i32 {
    let ts = if times.is_null() {
        [libc::timespec {
            tv_sec: 0,
            tv_nsec: libc::UTIME_NOW,
        }; 2]
    } else {
        [
            libc::timespec {
                tv_sec: *times,
                tv_nsec: 0,
            },
            libc::timespec {
                tv_sec: *times.add(1),
                tv_nsec: 0,
            },
        ]
    };
    errno_of(libc::utimensat(libc::AT_FDCWD, path.as_ptr(), ts.as_ptr(), 0))
}
unsafe extern "win64" fn _utime64(path: *const c_char, times: *const i64) -> i32 {
    utime(narrow(path), times)
}
unsafe extern "win64" fn _wutime64(path: *const u16, times: *const i64) -> i32 {
    utime(wide(path), times)
}

// ------------------------------------------------------------------ _findfirst

/// An open `_findfirst` search: the matching entries not returned yet.
struct Search {
    dir: std::path::PathBuf,
    names: std::vec::IntoIter<String>,
}

static SEARCHES: Mutex<Option<HashMap<isize, Search>>> = Mutex::new(None);
static NEXT_SEARCH: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(1);

/// Windows wildcard match (`*` and `?`, case-insensitive).
fn wildcard(pattern: &[char], name: &[char]) -> bool {
    match (pattern.first(), name.first()) {
        (None, None) => true,
        (Some('*'), _) => wildcard(&pattern[1..], name) || (!name.is_empty() && wildcard(pattern, &name[1..])),
        (Some('?'), Some(_)) => wildcard(&pattern[1..], &name[1..]),
        (Some(p), Some(n)) => p.to_lowercase().eq(n.to_lowercase()) && wildcard(&pattern[1..], &name[1..]),
        _ => false,
    }
}

fn matches(pattern: &str, name: &str) -> bool {
    // "*.*" matches names without a dot too, as on Windows.
    let pattern = if pattern == "*.*" { "*" } else { pattern };
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    wildcard(&p, &n)
}

/// Fill `struct __finddata64_t` (`wide`: `_wfinddata64_t`): attrib,
/// creation/access/write times, size, then the name (260 chars).
unsafe fn fill_find(dir: &std::path::Path, name: &str, out: *mut u8, wide: bool) {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(dir.join(name)).ok();
    let mut attrib = 0u32;
    let (mut atime, mut mtime, mut ctime, mut size) = (0i64, 0i64, 0i64, 0i64);
    if let Some(m) = &meta {
        if m.is_dir() {
            attrib |= 0x10; // _A_SUBDIR
        }
        if m.permissions().readonly() {
            attrib |= 0x01; // _A_RDONLY
        }
        atime = m.atime();
        mtime = m.mtime();
        ctime = m.ctime();
        size = m.size() as i64;
    }
    if name.starts_with('.') && name != "." && name != ".." {
        attrib |= 0x02; // _A_HIDDEN
    }
    let name_len = if wide { 520 } else { 260 };
    std::ptr::write_bytes(out, 0, 40 + name_len);
    out.cast::<u32>().write_unaligned(attrib);
    out.add(8).cast::<i64>().write_unaligned(ctime);
    out.add(16).cast::<i64>().write_unaligned(atime);
    out.add(24).cast::<i64>().write_unaligned(mtime);
    out.add(32).cast::<i64>().write_unaligned(size);
    if wide {
        let w: Vec<u16> = name.encode_utf16().take(259).collect();
        std::ptr::copy_nonoverlapping(w.as_ptr(), out.add(40).cast::<u16>(), w.len());
    } else {
        let b = name.as_bytes();
        let n = b.len().min(259);
        std::ptr::copy_nonoverlapping(b.as_ptr(), out.add(40), n);
    }
}

unsafe fn find_first(spec: &str, out: *mut u8, wide: bool) -> isize {
    let host_spec = stdio::host_path(spec);
    let (dir, pattern) = match host_spec.rfind('/') {
        Some(i) => (host_spec[..i.max(1)].to_string(), host_spec[i + 1..].to_string()),
        None => (".".to_string(), host_spec.clone()),
    };
    let dir = std::path::PathBuf::from(dir);
    let mut names: Vec<String> = match std::fs::read_dir(&dir) {
        Ok(rd) => rd.filter_map(|e| e.ok()?.file_name().into_string().ok()).collect(),
        Err(_) => {
            set_errno(2); // ENOENT
            return -1;
        }
    };
    names.push(".".into());
    names.push("..".into());
    names.retain(|n| matches(&pattern, n));
    names.sort();
    let mut names = names.into_iter();
    let Some(first) = names.next() else {
        set_errno(2);
        return -1;
    };
    fill_find(&dir, &first, out, wide);
    let h = NEXT_SEARCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    SEARCHES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(h, Search { dir, names });
    h
}

unsafe fn find_next(h: isize, out: *mut u8, wide: bool) -> i32 {
    let mut g = SEARCHES.lock().unwrap_or_else(|e| e.into_inner());
    let Some(s) = g.as_mut().and_then(|m| m.get_mut(&h)) else {
        set_errno(22);
        return -1;
    };
    match s.names.next() {
        Some(n) => {
            fill_find(&s.dir, &n, out, wide);
            0
        }
        None => {
            set_errno(2);
            -1
        }
    }
}

unsafe extern "win64" fn _findfirst64(spec: *const c_char, out: *mut u8) -> isize {
    find_first(&stdio::cstr(spec), out, false)
}
unsafe extern "win64" fn _wfindfirst64(spec: *const u16, out: *mut u8) -> isize {
    find_first(&stdio::wstr(spec), out, true)
}
unsafe extern "win64" fn _findnext64(h: isize, out: *mut u8) -> i32 {
    find_next(h, out, false)
}
unsafe extern "win64" fn _wfindnext64(h: isize, out: *mut u8) -> i32 {
    find_next(h, out, true)
}
extern "win64" fn _findclose(h: isize) -> i32 {
    let removed = SEARCHES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_mut()
        .and_then(|m| m.remove(&h));
    if removed.is_some() {
        0
    } else {
        set_errno(22);
        -1
    }
}

// ------------------------------------------------------------------ numbers

fn radix_text(mut v: u64, radix: u32) -> Option<String> {
    if !(2..=36).contains(&radix) {
        return None;
    }
    let mut digits = Vec::new();
    loop {
        digits.push(std::char::from_digit((v % radix as u64) as u32, radix)?);
        v /= radix as u64;
        if v == 0 {
            break;
        }
    }
    Some(digits.iter().rev().collect())
}

unsafe fn write_text(buf: *mut u8, t: Option<String>) -> *mut u8 {
    if let Some(t) = t {
        std::ptr::copy_nonoverlapping(t.as_ptr(), buf, t.len());
        *buf.add(t.len()) = 0;
    }
    buf
}
/// `unsigned long` is 32 bits on Windows.
unsafe extern "win64" fn _ultoa(v: u32, buf: *mut u8, radix: i32) -> *mut u8 {
    write_text(buf, radix_text(v as u64, radix as u32))
}
unsafe extern "win64" fn _ui64toa(v: u64, buf: *mut u8, radix: i32) -> *mut u8 {
    write_text(buf, radix_text(v, radix as u32))
}
unsafe extern "win64" fn _i64toa(v: i64, buf: *mut u8, radix: i32) -> *mut u8 {
    // Only base 10 shows a sign; other bases print the two's complement.
    let t = if radix == 10 && v < 0 {
        radix_text(v.unsigned_abs(), 10).map(|t| format!("-{t}"))
    } else {
        radix_text(v as u64, radix as u32)
    };
    write_text(buf, t)
}
/// `div_t`/`ldiv_t` (two 32-bit ints) come back in RAX.
extern "win64" fn div(a: i32, b: i32) -> u64 {
    if b == 0 {
        return 0;
    }
    let (q, r) = (a.wrapping_div(b), a.wrapping_rem(b));
    (q as u32 as u64) | ((r as u32 as u64) << 32)
}
extern "win64" fn ldiv(a: i32, b: i32) -> u64 {
    div(a, b)
}
extern "win64" fn tanh(x: f64) -> f64 {
    x.tanh()
}
extern "win64" fn sinh(x: f64) -> f64 {
    x.sinh()
}
extern "win64" fn cosh(x: f64) -> f64 {
    x.cosh()
}
extern "win64" fn _difftime64(a: i64, b: i64) -> f64 {
    (a - b) as f64
}
/// `_ctime64`: "Wed Jan 02 02:03:55 1980\n" in local time, in a per-thread buffer.
unsafe extern "win64" fn _ctime64(t: *const i64) -> *const c_char {
    thread_local! {
        static BUF: std::cell::RefCell<[u8; 32]> = const { std::cell::RefCell::new([0; 32]) };
    }
    let tm = super::time::_localtime64(t);
    if tm.is_null() {
        set_errno(22);
        return std::ptr::null();
    }
    let f = *tm;
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let s = format!(
        "{} {} {:02} {:02}:{:02}:{:02} {}\n\0",
        DAYS[f[6].rem_euclid(7) as usize],
        MONTHS[f[4].rem_euclid(12) as usize],
        f[3],
        f[2],
        f[1],
        f[0],
        f[5] + 1900
    );
    BUF.with(|b| {
        let mut b = b.borrow_mut();
        let n = s.len().min(32);
        b[..n].copy_from_slice(&s.as_bytes()[..n]);
        b.as_ptr().cast()
    })
}
extern "win64" fn system(cmd: *const c_char) -> i32 {
    // There's no command interpreter: system(NULL) says so, and commands fail.
    if cmd.is_null() {
        return 0;
    }
    set_errno(2);
    -1
}
extern "win64" fn getchar() -> i32 {
    stdio::with_stream(stdio::iob_base(), -1, |s| s.getc().map_or(-1, i32::from))
}
/// The x87/SSE control word isn't virtualized: report the Windows default
/// (all exceptions masked, round to nearest, 53-bit precision) and accept
/// changes without applying them.
extern "win64" fn _controlfp(_new: u32, _mask: u32) -> u32 {
    0x0009_001f
}
/// Parse a wide number with the C library's rules (ASCII digits only).
unsafe fn wide_number(s: *const u16, end: *mut *mut u16, base: i32, signed: bool) -> i64 {
    let n = wlen(s);
    let text: String = std::slice::from_raw_parts(s, n)
        .iter()
        .map(|&c| if c < 128 { c as u8 as char } else { '\u{1}' })
        .collect();
    let c = CString::new(text).unwrap_or_default();
    let mut e: *mut c_char = std::ptr::null_mut();
    let v = if signed {
        super::libc::strtol(c.as_ptr(), &mut e, base) as i64
    } else {
        super::libc::strtoull(c.as_ptr(), &mut e, base) as i64
    };
    if !end.is_null() {
        *end = s.add(e.offset_from(c.as_ptr()) as usize) as *mut u16;
    }
    v
}
/// `long` is 32 bits on Windows: results saturate there.
unsafe extern "win64" fn wcstol(s: *const u16, end: *mut *mut u16, base: i32) -> i32 {
    wide_number(s, end, base, true).clamp(i32::MIN as i64, i32::MAX as i64) as i32
}
unsafe extern "win64" fn wcstoul(s: *const u16, end: *mut *mut u16, base: i32) -> u32 {
    (wide_number(s, end, base, false) as u64).min(u32::MAX as u64) as u32
}
unsafe extern "win64" fn wcscat(dst: *mut u16, src: *const u16) -> *mut u16 {
    let (d, n) = (wlen(dst), wlen(src));
    std::ptr::copy(src, dst.add(d), n + 1);
    dst
}
unsafe extern "win64" fn _wfopen_s(out: *mut usize, path: *const u16, mode: *const u16) -> i32 {
    let f = stdio::open(&stdio::wstr(path), &stdio::wstr(mode));
    if !out.is_null() {
        *out = f;
    }
    if f == 0 {
        super::_errno_value()
    } else {
        0
    }
}
/// `struct __timeb64 { __time64_t time; unsigned short millitm; short
/// timezone; short dstflag; }`.
unsafe extern "win64" fn _ftime64(out: *mut u8) {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    out.cast::<i64>().write_unaligned(d.as_secs() as i64);
    out.add(8).cast::<u16>().write_unaligned(d.subsec_millis() as u16);
    out.add(10).cast::<i16>().write_unaligned(0);
    out.add(12).cast::<i16>().write_unaligned(0);
}
/// A fresh temporary file name, in `buf` or a static buffer. msvcrt's
/// `L_tmpnam` is 14, so names are `C:\tmp\h` plus 5 base-36 digits: 13
/// characters and the NUL (`C:\tmp` is the host's /tmp, whatever the
/// current drive).
unsafe extern "win64" fn tmpnam(buf: *mut c_char) -> *mut c_char {
    static mut STATIC: [u8; 14] = [0; 14];
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut v = ((std::process::id() as u64) << 12 | (n & 0xfff)) % 36u64.pow(5);
    let mut digits = [b'0'; 5];
    for d in digits.iter_mut().rev() {
        *d = b"0123456789abcdefghijklmnopqrstuvwxyz"[(v % 36) as usize];
        v /= 36;
    }
    let mut name = br"C:\tmp\h".to_vec();
    name.extend_from_slice(&digits);
    name.push(0);
    let dst = if buf.is_null() {
        std::ptr::addr_of_mut!(STATIC) as *mut c_char
    } else {
        buf
    };
    std::ptr::copy_nonoverlapping(name.as_ptr(), dst.cast(), name.len());
    dst
}

unsafe extern "win64" fn _wfreopen(path: *const u16, mode: *const u16, fp: usize) -> usize {
    if path.is_null() {
        return fp;
    }
    if stdio::reopen(fp, &stdio::wstr(path), &stdio::wstr(mode)) {
        fp
    } else {
        0
    }
}
unsafe extern "win64" fn _wfreopen_s(out: *mut usize, path: *const u16, mode: *const u16, fp: usize) -> i32 {
    let r = _wfreopen(path, mode, fp);
    if !out.is_null() {
        *out = r;
    }
    if r == 0 {
        super::_errno_value()
    } else {
        0
    }
}
unsafe extern "win64" fn _atoi64(s: *const c_char) -> i64 {
    super::libc::strtoll(s, std::ptr::null_mut(), 10)
}
/// `_sopen(path, flags, share, pmode)`: sharing modes aren't enforced.
unsafe extern "win64" fn _sopen(path: *const c_char, flags: i32, _share: i32, pmode: u32) -> i32 {
    open_path(narrow(path), flags, pmode)
}
unsafe extern "win64" fn _strlwr(s: *mut u8) -> *mut u8 {
    let mut p = s;
    while !p.is_null() && *p != 0 {
        *p = (*p).to_ascii_lowercase();
        p = p.add(1);
    }
    s
}
unsafe extern "win64" fn _strupr(s: *mut u8) -> *mut u8 {
    let mut p = s;
    while !p.is_null() && *p != 0 {
        *p = (*p).to_ascii_uppercase();
        p = p.add(1);
    }
    s
}
/// `raise(sig)`: SIGABRT (22) ends the process as abort() does; other
/// signals have no handlers to run here.
extern "win64" fn raise(sig: i32) -> i32 {
    if sig == 22 {
        crate::crt::stdio::flush_all();
        std::process::exit(3);
    }
    0
}
/// The wide form of a variable set with `_putenv`.
unsafe extern "win64" fn _wgetenv(name: *const u16) -> *const u16 {
    thread_local! {
        static WIDE: std::cell::RefCell<HashMap<String, Vec<u16>>> = std::cell::RefCell::new(HashMap::new());
    }
    let name = stdio::wstr(name);
    let Some(value) = getenv_value(&name) else {
        return std::ptr::null();
    };
    WIDE.with(|w| {
        let mut w = w.borrow_mut();
        let v = w.entry(name).or_default();
        *v = value.encode_utf16().chain(std::iter::once(0)).collect();
        v.as_ptr()
    })
}
extern "win64" fn abs(x: i32) -> i32 {
    x.wrapping_abs()
}
extern "win64" fn labs(x: i32) -> i32 {
    x.wrapping_abs()
}
/// "C" locale: one byte is one character.
unsafe extern "win64" fn mbtowc(out: *mut u16, s: *const u8, n: usize) -> i32 {
    if s.is_null() {
        return 0; // no shift states
    }
    if n == 0 {
        return -1;
    }
    if !out.is_null() {
        *out = *s as u16;
    }
    i32::from(*s != 0)
}
unsafe extern "win64" fn wctomb(out: *mut u8, wc: u16) -> i32 {
    if out.is_null() {
        return 0;
    }
    if wc > 0xff {
        set_errno(42); // EILSEQ
        return -1;
    }
    *out = wc as u8;
    1
}
/// Drives C: and E: (the USB drive), as GetLogicalDrives says.
extern "win64" fn _getdrives() -> u32 {
    (1 << 2) | (1 << 4)
}
extern "win64" fn setbuf(_fp: usize, _buf: usize) {}
/// No command interpreter: pipes to commands can't be opened.
extern "win64" fn _popen(_cmd: usize, _mode: usize) -> usize {
    set_errno(2);
    0
}
extern "win64" fn _wpopen(_cmd: usize, _mode: usize) -> usize {
    set_errno(2);
    0
}
extern "win64" fn _pclose(_fp: usize) -> i32 {
    -1
}
extern "win64" fn _hypot(x: f64, y: f64) -> f64 {
    x.hypot(y)
}
/// On x64, msvcrt's `time_t` (and so `_utime`'s times) is 64-bit.
unsafe extern "win64" fn _utime(path: *const c_char, times: *const i64) -> i32 {
    utime(narrow(path), times)
}
unsafe extern "win64" fn _memicmp(a: *const u8, b: *const u8, n: usize) -> i32 {
    for i in 0..n {
        let (x, y) = ((*a.add(i)).to_ascii_lowercase(), (*b.add(i)).to_ascii_lowercase());
        if x != y {
            return x as i32 - y as i32;
        }
    }
    0
}
unsafe extern "win64" fn frexp(x: f64, exp: *mut i32) -> f64 {
    if x == 0.0 || !x.is_finite() {
        if !exp.is_null() {
            *exp = 0;
        }
        return x;
    }
    let bits = x.to_bits();
    let raw = ((bits >> 52) & 0x7ff) as i32;
    let (m, e) = if raw == 0 {
        // Subnormal: scale into the normal range first.
        let y = x * 2f64.powi(54);
        let r = ((y.to_bits() >> 52) & 0x7ff) as i32;
        (
            f64::from_bits((y.to_bits() & !(0x7ff << 52)) | (1022 << 52)),
            r - 1022 - 54,
        )
    } else {
        (f64::from_bits((bits & !(0x7ff << 52)) | (1022 << 52)), raw - 1022)
    };
    if !exp.is_null() {
        *exp = e;
    }
    m
}
unsafe extern "win64" fn wcsrchr(s: *const u16, c: u16) -> *const u16 {
    let n = wlen(s);
    for i in (0..=n).rev() {
        if *s.add(i) == c {
            return s.add(i);
        }
    }
    std::ptr::null()
}
unsafe extern "win64" fn wcsncmp(a: *const u16, b: *const u16, n: usize) -> i32 {
    for i in 0..n {
        let (x, y) = (*a.add(i), *b.add(i));
        if x != y {
            return x as i32 - y as i32;
        }
        if x == 0 {
            break;
        }
    }
    0
}
unsafe extern "win64" fn _dup2(from: i32, to: i32) -> i32 {
    extern "C" {
        fn dup2(a: i32, b: i32) -> i32;
    }
    if from == to {
        // A no-op on an open descriptor: nothing is closed, so `to` keeps
        // its handle.
        if dup2(from, to) < 0 {
            sync_errno();
            return -1;
        }
        return 0;
    }
    // dup2 closes `to` first, and the handle it owned closes with it.
    // Untracked before the call so the number can't be re-registered by
    // another thread in between; given back if the call fails (`to` is
    // then still open).
    let _ops = super::FD_OPS.lock().unwrap_or_else(|e| e.into_inner());
    let owned = super::osf_take(to);
    if dup2(from, to) < 0 {
        sync_errno();
        super::osf_restore(to, owned);
        -1
    } else {
        super::osf_close(owned);
        0
    }
}
/// The last operating-system error code (per thread).
extern "win64" fn __doserrno() -> *mut u32 {
    thread_local! {
        static DOSERRNO: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }
    DOSERRNO.with(|d| d.as_ptr())
}
/// Byte-range locks aren't enforced: a title's files are its own.
extern "win64" fn _locking(_fd: i32, _mode: i32, _n: i32) -> i32 {
    0
}
extern "win64" fn _wsystem(cmd: *const u16) -> i32 {
    if cmd.is_null() {
        return 0;
    }
    set_errno(2);
    -1
}
unsafe extern "win64" fn _wgetcwd(buf: *mut u16, size: i32) -> *mut u16 {
    let Ok(cwd) = std::env::current_dir() else {
        set_errno(2);
        return std::ptr::null_mut();
    };
    let w: Vec<u16> = cwd
        .display()
        .to_string()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let (dst, cap) = if buf.is_null() {
        let cap = w.len().max(size.max(0) as usize);
        (libc::malloc(cap * 2) as *mut u16, cap)
    } else {
        (buf, size.max(0) as usize)
    };
    if dst.is_null() || cap < w.len() {
        set_errno(34); // ERANGE
        return std::ptr::null_mut();
    }
    std::ptr::copy_nonoverlapping(w.as_ptr(), dst, w.len());
    dst
}
unsafe extern "win64" fn _wchdir(path: *const u16) -> i32 {
    errno_of(libc::chdir(wide(path).as_ptr()))
}

/// Streams lock themselves on every call already.
extern "win64" fn _lock_file(_fp: usize) {}
extern "win64" fn _unlock_file(_fp: usize) {}
extern "win64" fn _getpid() -> i32 {
    std::process::id() as i32
}

// ------------------------------------------------------------------ locale ("C")

unsafe extern "win64" fn strcoll(a: *const c_char, b: *const c_char) -> i32 {
    libc::strcmp(a, b)
}
/// In the "C" locale the transformed string is the string itself.
unsafe extern "win64" fn strxfrm(dst: *mut c_char, src: *const c_char, n: usize) -> usize {
    let len = libc::strlen(src);
    if !dst.is_null() && len < n {
        std::ptr::copy_nonoverlapping(src, dst, len + 1);
    }
    len
}
unsafe fn wlen(p: *const u16) -> usize {
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    n
}
unsafe extern "win64" fn wcscoll(a: *const u16, b: *const u16) -> i32 {
    let (a, b) = (
        std::slice::from_raw_parts(a, wlen(a)),
        std::slice::from_raw_parts(b, wlen(b)),
    );
    a.cmp(b) as i32
}
unsafe extern "win64" fn wcsxfrm(dst: *mut u16, src: *const u16, n: usize) -> usize {
    let len = wlen(src);
    if !dst.is_null() && len < n {
        std::ptr::copy_nonoverlapping(src, dst, len + 1);
    }
    len
}

fn wchar(c: u32) -> Option<char> {
    char::from_u32(c)
}
extern "win64" fn towupper(c: u32) -> u32 {
    match wchar(c & 0xffff) {
        Some(ch) => {
            let mut up = ch.to_uppercase();
            match (up.next(), up.next()) {
                (Some(u), None) if (u as u32) <= 0xffff => u as u32,
                _ => c,
            }
        }
        None => c,
    }
}
extern "win64" fn towlower(c: u32) -> u32 {
    match wchar(c & 0xffff) {
        Some(ch) => {
            let mut low = ch.to_lowercase();
            match (low.next(), low.next()) {
                (Some(l), None) if (l as u32) <= 0xffff => l as u32,
                _ => c,
            }
        }
        None => c,
    }
}
/// The `_isctype` class bits of a wide character.
fn wclass(c: u32) -> u16 {
    if c < 256 {
        return crate::iostream::classify(c as i32);
    }
    let Some(ch) = wchar(c) else { return 0 };
    let mut m = 0u16;
    if ch.is_alphabetic() {
        m |= 0x100;
        if ch.is_uppercase() {
            m |= 0x01;
        }
        if ch.is_lowercase() {
            m |= 0x02;
        }
    }
    if ch.is_numeric() && ch.is_ascii_digit() {
        m |= 0x04;
    }
    if ch.is_whitespace() {
        m |= 0x08;
    }
    if ch.is_control() {
        m |= 0x20;
    }
    if !ch.is_alphanumeric() && !ch.is_whitespace() && !ch.is_control() {
        m |= 0x10;
    }
    m
}
extern "win64" fn iswctype(c: u16, mask: u16) -> i32 {
    (wclass(c as u32) & mask) as i32
}
extern "win64" fn iswalpha(c: u16) -> i32 {
    (wclass(c as u32) & 0x103) as i32
}
extern "win64" fn iswdigit(c: u16) -> i32 {
    (wclass(c as u32) & 0x04) as i32
}
extern "win64" fn iswspace(c: u16) -> i32 {
    (wclass(c as u32) & 0x08) as i32
}
extern "win64" fn iswupper(c: u16) -> i32 {
    (wclass(c as u32) & 0x01) as i32
}
extern "win64" fn iswlower(c: u16) -> i32 {
    (wclass(c as u32) & 0x02) as i32
}
extern "win64" fn iswalnum(c: u16) -> i32 {
    (wclass(c as u32) & 0x107) as i32
}
extern "win64" fn iswpunct(c: u16) -> i32 {
    (wclass(c as u32) & 0x10) as i32
}

/// `wcsftime`: strftime on the UTF-8 form of the format, widened back.
unsafe extern "win64" fn wcsftime(buf: *mut u16, max: usize, fmt: *const u16, tm: *const super::time::Tm) -> usize {
    if buf.is_null() || max == 0 {
        return 0;
    }
    let fmt = CString::new(stdio::wstr(fmt)).unwrap_or_default();
    let mut narrow = vec![0u8; max * 4 + 1];
    let n = super::time::crt_strftime(narrow.as_mut_ptr().cast(), narrow.len(), fmt.as_ptr(), tm);
    let w: Vec<u16> = String::from_utf8_lossy(&narrow[..n]).encode_utf16().collect();
    if w.len() >= max {
        return 0;
    }
    std::ptr::copy_nonoverlapping(w.as_ptr(), buf, w.len());
    *buf.add(w.len()) = 0;
    w.len()
}

// ------------------------------------------------------------------ streams

const WEOF: u32 = 0xffff;

/// Wide reads from a narrow stream take one byte per character ("C" locale).
extern "win64" fn getwc(fp: usize) -> u32 {
    stdio::with_stream(fp, WEOF, |s| s.getc().map_or(WEOF, u32::from))
}
extern "win64" fn fgetwc(fp: usize) -> u32 {
    getwc(fp)
}
/// Wide writes go out as UTF-8.
extern "win64" fn putwc(c: u32, fp: usize) -> u32 {
    let ch = char::from_u32(c & 0xffff).unwrap_or('\u{fffd}');
    let mut b = [0u8; 4];
    let bytes = ch.encode_utf8(&mut b).as_bytes().to_vec();
    stdio::with_stream(fp, WEOF, |s| if s.write_all(&bytes) { c & 0xffff } else { WEOF })
}
extern "win64" fn fputwc(c: u32, fp: usize) -> u32 {
    putwc(c, fp)
}
extern "win64" fn ungetwc(c: u32, fp: usize) -> u32 {
    if c == WEOF || c > 0xff {
        return WEOF;
    }
    stdio::with_stream(fp, WEOF, |s| {
        s.unget(c as u8);
        c
    })
}
/// `fpos_t` is a 64-bit offset.
extern "win64" fn fgetpos(fp: usize, pos: *mut i64) -> i32 {
    let t = stdio::with_stream(fp, -1, |s| s.tell());
    if t < 0 || pos.is_null() {
        return -1;
    }
    unsafe { *pos = t };
    0
}
extern "win64" fn fsetpos(fp: usize, pos: *const i64) -> i32 {
    if pos.is_null() {
        set_errno(22);
        return -1;
    }
    let off = unsafe { *pos };
    stdio::with_stream(fp, -1, |s| {
        if s.seek(off, 0) {
            s.clear_flags();
            0
        } else {
            -1
        }
    })
}
unsafe extern "win64" fn perror(msg: *const c_char) {
    let errno = super::_errno_value();
    let text = std::ffi::CStr::from_ptr(libc::strerror(errno))
        .to_string_lossy()
        .into_owned();
    let line = match stdio::cstr(msg) {
        m if m.is_empty() => format!("{text}\n"),
        m => format!("{m}: {text}\n"),
    };
    stdio::with_stream(stdio::iob_base() + 2 * stdio::FILE_SIZE, (), |s| {
        s.write_all(line.as_bytes());
    });
}
/// An anonymous temporary file, deleted when closed.
extern "win64" fn tmpfile() -> usize {
    let dir = std::env::temp_dir();
    let path = CString::new(dir.display().to_string()).unwrap_or_default();
    let fd = unsafe { libc::open(path.as_ptr(), libc::O_TMPFILE | libc::O_RDWR | libc::O_CLOEXEC, 0o600) };
    if fd < 0 {
        sync_errno();
        return 0;
    }
    unsafe { stdio::from_file(<std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(fd)) }
}
unsafe extern "win64" fn freopen(path: *const c_char, mode: *const c_char, fp: usize) -> usize {
    if path.is_null() {
        // Only changing the mode: nothing to do on the host.
        return fp;
    }
    if stdio::reopen(fp, &stdio::cstr(path), &stdio::cstr(mode)) {
        fp
    } else {
        0
    }
}
unsafe extern "win64" fn freopen_s(out: *mut usize, path: *const c_char, mode: *const c_char, fp: usize) -> i32 {
    let r = freopen(path, mode, fp);
    if !out.is_null() {
        *out = r;
    }
    if r == 0 {
        super::_errno_value()
    } else {
        0
    }
}

// ------------------------------------------------------------------ environment

/// The guest's environment, as `_putenv` and `getenv` see it.
static ENV: Mutex<Option<HashMap<String, CString>>> = Mutex::new(None);

/// `_putenv("NAME=value")`; `"NAME="` removes it.
unsafe extern "win64" fn _putenv(s: *const c_char) -> i32 {
    let s = stdio::cstr(s).into_owned();
    let Some((name, value)) = s.split_once('=') else {
        set_errno(22);
        return -1;
    };
    // As with MSVC's CRT, _putenv also sets the process environment
    // (SetEnvironmentVariable's).
    crate::process::env_set(name, (!value.is_empty()).then(|| value.to_string()));
    let mut g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let map = g.get_or_insert_with(HashMap::new);
    if value.is_empty() {
        map.remove(&name.to_ascii_uppercase());
    } else {
        map.insert(name.to_ascii_uppercase(), CString::new(value).unwrap_or_default());
    }
    0
}

/// A copy of a variable's value, made while the environment is locked (so
/// a concurrent `_putenv` can't free it mid-copy).
pub fn getenv_value(name: &str) -> Option<String> {
    let g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    g.as_ref()?
        .get(&name.to_ascii_uppercase())
        .map(|v| v.to_string_lossy().into_owned())
}

/// A variable set with `_putenv` (names are case-insensitive). The pointer
/// stays valid until the variable is set again.
pub fn getenv(name: &str) -> Option<*const c_char> {
    let g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    g.as_ref()?.get(&name.to_ascii_uppercase()).map(|v| v.as_ptr())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tmpnam_fits_l_tmpnam() {
        let mut buf = [0x55u8; 16];
        unsafe { tmpnam(buf.as_mut_ptr().cast()) };
        let len = buf.iter().position(|&b| b == 0).unwrap();
        assert!(len < 14, "{len}");
        assert_eq!(&buf[14..], &[0x55, 0x55]);
        assert!(buf.starts_with(br"C:\tmp\h"));
    }

    #[test]
    fn wildcards() {
        assert!(matches("*.*", "README"));
        assert!(matches("*.sav", "Zelda.SAV"));
        assert!(matches("game?.srm", "game1.srm"));
        assert!(!matches("game?.srm", "game12.srm"));
        assert!(!matches("*.sav", "zelda.srm"));
    }

    #[test]
    fn radix() {
        assert_eq!(radix_text(255, 16).unwrap(), "ff");
        assert_eq!(radix_text(0, 10).unwrap(), "0");
        assert!(radix_text(1, 1).is_none());
        assert_eq!(div(-7, 2), ((-3i32) as u32 as u64) | ((-1i32 as u32 as u64) << 32));
    }

    #[test]
    fn osf_descriptor_owns_its_handle() {
        type CreateFileW = unsafe extern "win64" fn(*const u16, u32, u32, usize, u32, u32, usize) -> usize;
        type OpenOsf = extern "win64" fn(usize, i32) -> i32;
        type GetOsf = extern "win64" fn(i32) -> isize;
        let path = std::env::temp_dir().join(format!("hematite-osf-{}", std::process::id()));
        std::fs::write(&path, b"x").unwrap();
        let w: Vec<u16> = path
            .display()
            .to_string()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let create: CreateFileW = std::mem::transmute(crate::kernel32::resolve("CreateFileW").unwrap());
            let open: OpenOsf = std::mem::transmute(crate::crt::resolve("_open_osfhandle").unwrap());
            let get: GetOsf = std::mem::transmute(crate::crt::resolve("_get_osfhandle").unwrap());
            let h = create(w.as_ptr(), 0x8000_0000, 1, 0, 3, 0, 0); // GENERIC_READ, OPEN_EXISTING
            assert!(crate::files::raw_fd(h).is_some());
            let fd = open(h, 0);
            assert!(fd > 2);
            assert_eq!(get(fd) as usize, h); // the handle stays usable
                                             // dup2 onto itself and a failed dup2 leave it owned.
            assert_eq!(_dup2(fd, fd), 0);
            assert_eq!(_dup2(-1, fd), -1);
            assert_eq!(get(fd) as usize, h);
            assert!(crate::files::raw_fd(h).is_some());
            assert_eq!(_close(fd), 0);
            assert!(crate::files::raw_fd(h).is_none()); // and closes with the descriptor
        }
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn find_and_stat() {
        let dir = std::env::temp_dir().join(format!("hematite-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.sav"), b"12345").unwrap();
        std::fs::write(dir.join("b.txt"), b"x").unwrap();
        let spec = CString::new(format!("{}/*.sav", dir.display())).unwrap();
        let mut data = [0u8; 304];
        unsafe {
            let h = _findfirst64(spec.as_ptr(), data.as_mut_ptr());
            assert!(h > 0);
            assert_eq!(
                std::ffi::CStr::from_ptr(data[40..].as_ptr().cast()).to_str().unwrap(),
                "a.sav"
            );
            assert_eq!(i64::from_le_bytes(data[32..40].try_into().unwrap()), 5);
            assert_eq!(_findnext64(h, data.as_mut_ptr()), -1);
            assert_eq!(_findclose(h), 0);

            let mut st = [0u8; 56];
            let p = CString::new(format!("{}/a.sav", dir.display())).unwrap();
            assert_eq!(_stat64(p.as_ptr(), st.as_mut_ptr()), 0);
            assert_eq!(i64::from_le_bytes(st[24..32].try_into().unwrap()), 5);
            let sub = CString::new(format!("{}/sub", dir.display())).unwrap();
            assert_eq!(_stat64(sub.as_ptr(), st.as_mut_ptr()), 0);
            assert_eq!(u16::from_le_bytes(st[6..8].try_into().unwrap()) & 0xf000, 0x4000);

            let fd = _open(p.as_ptr(), 0, 0);
            assert!(fd > 2);
            assert_eq!(_filelengthi64(fd), 5);
            assert_eq!(_close(fd), 0);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
