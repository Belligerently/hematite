// SPDX-License-Identifier: GPL-3.0-or-later
//! `FILE*` streams.
//!
//! Guest `FILE*` values are opaque pointers we hand out: the three standard
//! streams live in a static block laid out like msvcrt's `_iob` array (so
//! `&__iob_func()[1]` is stdout), and `fopen` returns addresses of small
//! heap blocks. Each maps to a [`Stream`] in a registry.

use std::collections::HashMap;
use std::ffi::{c_char, CStr};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::{Arc, Mutex};

use super::format::{self, Args};
use super::set_errno;
use crate::sys;

/// Size of msvcrt's FILE struct on x64; guests index `_iob` with it.
pub const FILE_SIZE: usize = 48;

/// The `_iob` array (stdin, stdout, stderr) as guest-visible memory.
pub static mut IOB: [u8; FILE_SIZE * 3] = [0; FILE_SIZE * 3];

pub fn iob_base() -> usize {
    std::ptr::addr_of!(IOB) as usize
}

enum Backing {
    Std(i32),
    File(File),
}

pub struct Stream {
    backing: Backing,
    /// Text mode (fopen without "b"): CR LF reads as LF, as with MSVC.
    text: bool,
    eof: bool,
    error: bool,
    unget: Vec<u8>,
    rbuf: Vec<u8>,
    rpos: usize,
}

impl Stream {
    fn new(backing: Backing) -> Stream {
        Stream {
            backing,
            text: false,
            eof: false,
            error: false,
            unget: Vec::new(),
            rbuf: Vec::new(),
            rpos: 0,
        }
    }

    pub fn write_all(&mut self, data: &[u8]) -> bool {
        // Discard read-ahead so the file position is where the guest expects.
        self.sync_read_position();
        let ok = match &mut self.backing {
            Backing::Std(fd) => {
                let mut off = 0;
                while off < data.len() {
                    let n = unsafe { sys::write(*fd, data[off..].as_ptr().cast(), data.len() - off) };
                    if n <= 0 {
                        break;
                    }
                    off += n as usize;
                }
                off == data.len()
            }
            Backing::File(f) => f.write_all(data).is_ok(),
        };
        if !ok {
            self.error = true;
        }
        ok
    }

    fn fill(&mut self) -> bool {
        if self.rpos < self.rbuf.len() {
            return true;
        }
        self.rbuf.resize(8192, 0);
        self.rpos = 0;
        let n = match &mut self.backing {
            Backing::Std(fd) => {
                let n = unsafe { sys::read(*fd, self.rbuf.as_mut_ptr().cast(), self.rbuf.len()) };
                n.max(0) as usize
            }
            Backing::File(f) => f.read(&mut self.rbuf).unwrap_or_else(|_| {
                self.error = true;
                0
            }),
        };
        self.rbuf.truncate(n);
        if n == 0 {
            self.eof = true;
        }
        n > 0
    }

    pub fn getc(&mut self) -> Option<u8> {
        let c = self.getc_raw()?;
        if self.text && c == b'\r' {
            match self.getc_raw() {
                Some(b'\n') => return Some(b'\n'),
                Some(other) => self.unget.push(other),
                None => {}
            }
        }
        Some(c)
    }

    fn getc_raw(&mut self) -> Option<u8> {
        if let Some(c) = self.unget.pop() {
            return Some(c);
        }
        if !self.fill() {
            return None;
        }
        let c = self.rbuf[self.rpos];
        self.rpos += 1;
        Some(c)
    }

    pub fn read(&mut self, out: &mut [u8]) -> usize {
        if self.text {
            let mut n = 0;
            while n < out.len() {
                match self.getc() {
                    Some(c) => {
                        out[n] = c;
                        n += 1;
                    }
                    None => break,
                }
            }
            return n;
        }
        let mut n = 0;
        while n < out.len() {
            if let Some(c) = self.unget.pop() {
                out[n] = c;
                n += 1;
                continue;
            }
            if !self.fill() {
                break;
            }
            let take = (self.rbuf.len() - self.rpos).min(out.len() - n);
            out[n..n + take].copy_from_slice(&self.rbuf[self.rpos..self.rpos + take]);
            self.rpos += take;
            n += take;
        }
        n
    }

    /// Move the OS file position back over unread buffered bytes.
    fn sync_read_position(&mut self) {
        let unread = (self.rbuf.len() - self.rpos) as i64 + self.unget.len() as i64;
        if unread > 0 {
            if let Backing::File(f) = &mut self.backing {
                let _ = f.seek(SeekFrom::Current(-unread));
            }
        }
        self.rbuf.clear();
        self.rpos = 0;
        self.unget.clear();
    }

    pub fn seek(&mut self, offset: i64, whence: i32) -> bool {
        self.sync_read_position();
        self.eof = false;
        let pos = match whence {
            0 => SeekFrom::Start(offset.max(0) as u64),
            1 => SeekFrom::Current(offset),
            2 => SeekFrom::End(offset),
            _ => return false,
        };
        match &mut self.backing {
            Backing::File(f) => f.seek(pos).is_ok(),
            Backing::Std(_) => false,
        }
    }

    pub fn tell(&mut self) -> i64 {
        let unread = (self.rbuf.len() - self.rpos) as i64 + self.unget.len() as i64;
        match &mut self.backing {
            Backing::File(f) => f.stream_position().map(|p| p as i64 - unread).unwrap_or(-1),
            Backing::Std(_) => -1,
        }
    }

    /// (eof, error)
    pub fn flags(&self) -> (bool, bool) {
        (
            self.eof && self.rpos >= self.rbuf.len() && self.unget.is_empty(),
            self.error,
        )
    }

    pub fn clear_flags(&mut self) {
        self.eof = false;
        self.error = false;
    }

    pub fn unget(&mut self, c: u8) {
        self.unget.push(c);
        self.eof = false;
    }

    pub fn flush(&mut self) -> bool {
        match &mut self.backing {
            Backing::File(f) => f.flush().is_ok(),
            Backing::Std(_) => true,
        }
    }
}

type Registry = HashMap<usize, Arc<Mutex<Stream>>>;
static STREAMS: Mutex<Option<Registry>> = Mutex::new(None);

fn registry() -> std::sync::MutexGuard<'static, Option<Registry>> {
    STREAMS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The stream behind a guest `FILE*`.
pub fn stream(fp: usize) -> Option<Arc<Mutex<Stream>>> {
    let mut g = registry();
    let map = g.get_or_insert_with(|| {
        let mut m = HashMap::new();
        for fd in 0..3 {
            m.insert(
                iob_base() + fd * FILE_SIZE,
                Arc::new(Mutex::new(Stream::new(Backing::Std(fd as i32)))),
            );
        }
        m
    });
    map.get(&fp).cloned()
}

pub fn with_stream<R>(fp: usize, default: R, f: impl FnOnce(&mut Stream) -> R) -> R {
    match stream(fp) {
        Some(s) => f(&mut s.lock().unwrap_or_else(|e| e.into_inner())),
        None => {
            set_errno(9); // EBADF
            default
        }
    }
}

/// Windows paths -> host paths: backslashes become slashes; `C:` is the
/// host's root, and `E:` is the USB drive folder. A path rooted without a
/// drive (`\saves`) is on the current directory's drive, as on Windows.
pub fn host_path(raw: &str) -> String {
    let rooted = (raw.starts_with('\\') || raw.starts_with('/')) && !raw.starts_with("\\\\") && !raw.starts_with("//");
    if rooted {
        let usb = crate::storage::usb_drive();
        if std::env::current_dir().is_ok_and(|d| d.starts_with(&usb)) {
            return host_path(&format!("E:{raw}"));
        }
    }
    // Extended-length (`\\?\C:\...`) and device (`\\.\`) prefixes.
    let raw = raw
        .strip_prefix(r"\\?\")
        .or_else(|| raw.strip_prefix(r"\\.\"))
        .unwrap_or(raw);
    let mut s = raw.replace('\\', "/");
    if s.len() >= 2 && s.as_bytes()[1] == b':' {
        let drive = s.as_bytes()[0].to_ascii_uppercase();
        s = s[2..].to_string();
        if drive == b'E' {
            let root = crate::storage::usb_drive();
            let rest = s.trim_start_matches('/');
            return if rest.is_empty() {
                format!("{}/", root.display())
            } else {
                root.join(rest).display().to_string()
            };
        }
    }
    s
}

/// fopen/_wfopen core.
pub fn open(path: &str, mode: &str) -> usize {
    let mut o = OpenOptions::new();
    let plus = mode.contains('+');
    match mode.chars().next() {
        Some('r') => {
            o.read(true).write(plus);
        }
        Some('w') => {
            o.write(true).create(true).truncate(true).read(plus);
        }
        Some('a') => {
            o.append(true).create(true).read(plus);
        }
        _ => {
            set_errno(22); // EINVAL
            return 0;
        }
    }
    match o.open(host_path(path)) {
        Ok(f) => {
            let fp = from_file(f);
            if !mode.contains('b') {
                if let Some(s) = stream(fp) {
                    s.lock().unwrap_or_else(|e| e.into_inner()).text = true;
                }
            }
            fp
        }
        Err(e) => {
            set_errno(super::from_host_errno(e.raw_os_error().unwrap_or(2)));
            0
        }
    }
}

/// Wrap an open host file in a new guest `FILE*`.
pub fn from_file(f: File) -> usize {
    let block = Box::leak(vec![0u8; FILE_SIZE].into_boxed_slice()).as_mut_ptr() as usize;
    stream(0); // make sure the registry exists
    registry()
        .as_mut()
        .unwrap()
        .insert(block, Arc::new(Mutex::new(Stream::new(Backing::File(f)))));
    block
}

/// The host descriptor behind a guest `FILE*` (its CRT descriptor too:
/// CRT descriptors are host descriptors).
pub fn fd_of(fp: usize) -> Option<i32> {
    use std::os::fd::AsRawFd;
    let s = stream(fp)?;
    let g = s.lock().unwrap_or_else(|e| e.into_inner());
    Some(match &g.backing {
        Backing::Std(fd) => *fd,
        Backing::File(f) => f.as_raw_fd(),
    })
}

/// `freopen`: point an existing `FILE*` at another file. The standard
/// streams can be redirected too.
pub fn reopen(fp: usize, path: &str, mode: &str) -> bool {
    let new = open(path, mode);
    if new == 0 {
        return false;
    }
    let mut g = registry();
    let Some(map) = g.as_mut() else { return false };
    let Some(stream) = map.remove(&new) else { return false };
    if let Some(old) = map.insert(fp, stream) {
        drop(g);
        // The old stream closes like fclose: flushed, and the Win32 handle
        // its descriptor owned (an _fdopen of _open_osfhandle) closed too.
        let fd = {
            use std::os::fd::AsRawFd;
            match &old.lock().unwrap_or_else(|e| e.into_inner()).backing {
                Backing::File(f) => Some(f.as_raw_fd()),
                Backing::Std(_) => None,
            }
        };
        let owned = fd.and_then(|fd| {
            let _ops = super::FD_OPS.lock().unwrap_or_else(|e| e.into_inner());
            super::osf_take(fd)
        });
        old.lock().unwrap_or_else(|e| e.into_inner()).flush();
        drop(old);
        super::osf_close(owned);
    }
    true
}

pub fn close(fp: usize) -> bool {
    if fp >= iob_base() && fp < iob_base() + FILE_SIZE * 3 {
        return true; // never close the standard streams
    }
    let s = registry().as_mut().and_then(|m| m.remove(&fp));
    match s {
        Some(s) => {
            let fd = {
                use std::os::fd::AsRawFd;
                match &s.lock().unwrap_or_else(|e| e.into_inner()).backing {
                    Backing::File(f) => Some(f.as_raw_fd()),
                    Backing::Std(_) => None,
                }
            };
            // Untrack before the descriptor closes, so its number can't be
            // reused and re-registered in between. Only the untracking takes
            // the descriptor lock: the descriptor stays open (its number
            // taken) until the stream is dropped, and flushing it may wait on
            // another thread's I/O.
            let owned = fd.and_then(|fd| {
                let _ops = super::FD_OPS.lock().unwrap_or_else(|e| e.into_inner());
                super::osf_take(fd)
            });
            let ok = s.lock().unwrap_or_else(|e| e.into_inner()).flush();
            drop(s); // closes the descriptor (the last reference)
            super::osf_close(owned);
            ok
        }
        None => false,
    }
}

pub fn flush_all() {
    let streams: Vec<_> = registry()
        .as_ref()
        .map(|m| m.values().cloned().collect())
        .unwrap_or_default();
    for s in streams {
        s.lock().unwrap_or_else(|e| e.into_inner()).flush();
    }
    let _ = std::io::stdout().flush();
}

pub fn stdout_fp() -> usize {
    iob_base() + FILE_SIZE
}

/// Formatted output to a stream; returns the byte count or -1.
///
/// # Safety
/// `fmt` and `args` come from the guest and must match.
pub unsafe fn vfprintf(fp: usize, fmt: *const c_char, args: &mut Args) -> i32 {
    let bytes = format::format(fmt, args);
    let n = bytes.len() as i32;
    if with_stream(fp, false, |s| s.write_all(&bytes)) {
        n
    } else {
        -1
    }
}

/// vsnprintf semantics shared by the sprintf family.
/// `standard`: C99 behaviour (return the full length; always terminate when
/// there's room). Otherwise MSVC `_vsnprintf` behaviour (-1 on truncation, no
/// terminator when exactly full).
///
/// # Safety
/// `buf` must have room for `size` bytes; `fmt`/`args` must match.
pub unsafe fn vsnprintf(buf: *mut u8, size: usize, fmt: *const c_char, args: &mut Args, standard: bool) -> i32 {
    let bytes = format::format(fmt, args);
    if buf.is_null() || size == 0 {
        return if standard || buf.is_null() {
            bytes.len() as i32
        } else {
            -1
        };
    }
    if bytes.len() < size {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf, bytes.len());
        *buf.add(bytes.len()) = 0;
        return bytes.len() as i32;
    }
    if standard {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf, size - 1);
        *buf.add(size - 1) = 0;
        bytes.len() as i32
    } else if bytes.len() == size {
        // MSVC's _snprintf: an exact fit is not truncation (no terminator).
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf, size);
        size as i32
    } else {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf, size);
        -1
    }
}

pub unsafe fn cstr<'a>(p: *const c_char) -> std::borrow::Cow<'a, str> {
    if p.is_null() {
        "".into()
    } else {
        CStr::from_ptr(p).to_string_lossy()
    }
}

pub unsafe fn wstr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}
