// SPDX-License-Identifier: GPL-3.0-or-later
//! Win32 file handles (CreateFile family).

#![allow(non_snake_case)]

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::{Arc, Mutex};

use crate::crt::stdio::{cstr, host_path, wstr};
use crate::handles::{self, Handle, Object, INVALID_HANDLE_VALUE};
use crate::kernel32::{set_error, BOOL, FALSE, TRUE};
use crate::{sys, ExportAddr};

pub struct OpenFile {
    pub file: Mutex<File>,
    /// The host descriptor, fixed for the file's life: read without
    /// waiting on `file`, which I/O holds.
    pub fd: i32,
}

const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const CREATE_NEW: u32 = 1;
const CREATE_ALWAYS: u32 = 2;
const OPEN_EXISTING: u32 = 3;
const OPEN_ALWAYS: u32 = 4;
const TRUNCATE_EXISTING: u32 = 5;
const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_FILE_EXISTS: u32 = 80;
const ERROR_INVALID_PARAMETER: u32 = 87;
const INVALID_FILE_ATTRIBUTES: u32 = u32::MAX;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;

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
        GetFileInformationByHandle,
        CreateFileA,
        CreateFileW,
        CreateFile2,
        ReadFile,
        WriteFile,
        GetFileSize,
        GetFileSizeEx,
        SetFilePointer,
        SetFilePointerEx,
        FlushFileBuffers,
        GetFileType,
        DeleteFileA,
        DeleteFileW,
        GetFileAttributesA,
        GetFileAttributesW,
        CreateFileFromAppW,
        CreateFile2FromAppW,
        DeleteFileFromAppW,
        GetFileAttributesExW,
        GetFileAttributesExA,
        GetFileAttributesExFromAppW,
        SetEndOfFile,
        CreateDirectoryA,
        CreateDirectoryW,
        CreateDirectoryFromAppW,
        RemoveDirectoryA,
        RemoveDirectoryW,
        RemoveDirectoryFromAppW,
        CopyFileW,
        CopyFileFromAppW,
        MoveFileW,
        MoveFileExW,
        MoveFileFromAppW,
        FindFirstFileA,
        FindFirstFileW,
        FindFirstFileExW,
        FindFirstFileExFromAppW,
        FindNextFileA,
        FindNextFileW,
        FindClose,
        GetTempPathA,
        GetTempPathW,
        GetLogicalDrives,
        GetDriveTypeW,
        GetDriveTypeA,
        CreateFileMappingW,
        CreateFileMappingFromApp,
        MapViewOfFile,
        MapViewOfFileEx,
        MapViewOfFileFromApp,
        UnmapViewOfFile,
    )
}

fn io_error(e: &std::io::Error) -> u32 {
    match e.kind() {
        std::io::ErrorKind::NotFound => ERROR_FILE_NOT_FOUND,
        std::io::ErrorKind::PermissionDenied => ERROR_ACCESS_DENIED,
        std::io::ErrorKind::AlreadyExists => ERROR_FILE_EXISTS,
        _ => ERROR_INVALID_PARAMETER,
    }
}

fn create(path: &str, access: u32, disposition: u32) -> Handle {
    let host = host_path(path);
    let existed = std::path::Path::new(&host).exists();
    let mut o = OpenOptions::new();
    o.read(access & GENERIC_READ != 0 || access == 0)
        .write(access & GENERIC_WRITE != 0);
    match disposition {
        CREATE_NEW => {
            o.write(true).create_new(true);
        }
        CREATE_ALWAYS => {
            o.write(true).create(true).truncate(true);
        }
        OPEN_EXISTING => {}
        OPEN_ALWAYS => {
            // Write access only when the file has to be created: a read-only
            // file opens for reading, as on Windows.
            if !existed {
                o.write(true).create(true);
            }
        }
        TRUNCATE_EXISTING => {
            o.write(true).truncate(true);
        }
        _ => {
            set_error(ERROR_INVALID_PARAMETER);
            return INVALID_HANDLE_VALUE;
        }
    }
    match o.open(&host) {
        Ok(f) => {
            // OPEN_ALWAYS and CREATE_ALWAYS say whether the file was there.
            if matches!(disposition, OPEN_ALWAYS | CREATE_ALWAYS) {
                set_error(if existed { 183 } else { 0 }); // ERROR_ALREADY_EXISTS
            }
            let fd = std::os::fd::AsRawFd::as_raw_fd(&f);
            handles::insert(Object::File(Arc::new(OpenFile {
                file: Mutex::new(f),
                fd,
            })))
        }
        Err(e) => {
            set_error(io_error(&e));
            INVALID_HANDLE_VALUE
        }
    }
}

unsafe extern "win64" fn CreateFileA(
    p: *const i8,
    access: u32,
    _share: u32,
    _sa: usize,
    disp: u32,
    _f: u32,
    _t: usize,
) -> Handle {
    create(&cstr(p), access, disp)
}
unsafe extern "win64" fn CreateFileW(
    p: *const u16,
    access: u32,
    _share: u32,
    _sa: usize,
    disp: u32,
    _f: u32,
    _t: usize,
) -> Handle {
    create(&wstr(p), access, disp)
}
unsafe extern "win64" fn CreateFile2(p: *const u16, access: u32, _share: u32, disp: u32, _params: usize) -> Handle {
    create(&wstr(p), access, disp)
}

fn file_of(h: Handle) -> Option<Arc<OpenFile>> {
    handles::with(h, |o| match o {
        Object::File(f) => Some(f.clone()),
        _ => None,
    })
    .flatten()
}

/// The file offset an OVERLAPPED asks for (`Offset`/`OffsetHigh` at 16/20).
unsafe fn overlapped_offset(ov: usize) -> Option<u64> {
    if ov == 0 {
        return None;
    }
    let lo = ((ov + 16) as *const u32).read_unaligned() as u64;
    let hi = ((ov + 20) as *const u32).read_unaligned() as u64;
    Some(hi << 32 | lo)
}
/// Record a completed transfer in the OVERLAPPED (`Internal`, `InternalHigh`).
unsafe fn complete_overlapped(ov: usize, n: usize) {
    if ov != 0 {
        (ov as *mut u64).write_unaligned(0);
        ((ov + 8) as *mut u64).write_unaligned(n as u64);
    }
}

unsafe extern "win64" fn ReadFile(h: Handle, buf: *mut u8, len: u32, read: *mut u32, ov: usize) -> BOOL {
    if buf.is_null() && len > 0 {
        set_error(ERROR_INVALID_PARAMETER);
        return FALSE;
    }
    let out: &mut [u8] = if len == 0 {
        &mut []
    } else {
        std::slice::from_raw_parts_mut(buf, len as usize)
    };
    let n = if let Some(fd) = handles::std_fd_of(h) {
        let n = sys::read(fd, buf.cast(), len as usize);
        if n < 0 {
            set_error(ERROR_INVALID_HANDLE);
            return FALSE;
        }
        n as usize
    } else if let Some(f) = file_of(h) {
        let file = f.file.lock().unwrap_or_else(|e| e.into_inner());
        // With an OVERLAPPED, a synchronous handle reads at its offset.
        let r = match overlapped_offset(ov) {
            Some(off) => std::os::unix::fs::FileExt::read_at(&*file, out, off),
            None => (&*file).read(out),
        };
        match r {
            Ok(n) => n,
            Err(e) => {
                set_error(io_error(&e));
                return FALSE;
            }
        }
    } else {
        set_error(ERROR_INVALID_HANDLE);
        return FALSE;
    };
    if !read.is_null() {
        *read = n as u32;
    }
    complete_overlapped(ov, n);
    TRUE
}

unsafe extern "win64" fn WriteFile(h: Handle, buf: *const u8, len: u32, written: *mut u32, ov: usize) -> BOOL {
    if buf.is_null() && len > 0 {
        set_error(ERROR_INVALID_PARAMETER);
        return FALSE;
    }
    let data: &[u8] = if len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(buf, len as usize)
    };
    let n = if let Some(fd) = handles::std_fd_of(h) {
        let n = sys::write(fd, buf.cast(), len as usize);
        if n < 0 {
            set_error(ERROR_INVALID_HANDLE);
            return FALSE;
        }
        n as usize
    } else if let Some(f) = file_of(h) {
        let file = f.file.lock().unwrap_or_else(|e| e.into_inner());
        // An offset of all ones means "append".
        let r = match overlapped_offset(ov) {
            None => (&*file).write(data),
            Some(u64::MAX) => {
                let end = file.metadata().map(|m| m.len()).unwrap_or(0);
                std::os::unix::fs::FileExt::write_at(&*file, data, end)
            }
            Some(off) => std::os::unix::fs::FileExt::write_at(&*file, data, off),
        };
        match r {
            Ok(n) => n,
            Err(e) => {
                set_error(io_error(&e));
                return FALSE;
            }
        }
    } else {
        set_error(ERROR_INVALID_HANDLE);
        return FALSE;
    };
    if !written.is_null() {
        *written = n as u32;
    }
    complete_overlapped(ov, n);
    TRUE
}

fn size_of(h: Handle) -> Option<u64> {
    file_of(h).and_then(|f| f.file.lock().ok()?.metadata().ok().map(|m| m.len()))
}

unsafe extern "win64" fn GetFileSize(h: Handle, high: *mut u32) -> u32 {
    match size_of(h) {
        Some(n) => {
            if !high.is_null() {
                *high = (n >> 32) as u32;
            }
            n as u32
        }
        None => {
            set_error(ERROR_INVALID_HANDLE);
            u32::MAX
        }
    }
}
unsafe extern "win64" fn GetFileSizeEx(h: Handle, out: *mut i64) -> BOOL {
    match size_of(h) {
        Some(n) => {
            *out = n as i64;
            TRUE
        }
        None => {
            set_error(ERROR_INVALID_HANDLE);
            FALSE
        }
    }
}

fn seek(h: Handle, dist: i64, method: u32) -> Option<u64> {
    let f = file_of(h)?;
    let pos = match method {
        0 => SeekFrom::Start(dist.max(0) as u64),
        1 => SeekFrom::Current(dist),
        2 => SeekFrom::End(dist),
        _ => return None,
    };
    let r = f.file.lock().ok()?.seek(pos).ok();
    r
}

unsafe extern "win64" fn SetFilePointer(h: Handle, low: i32, high: *mut i32, method: u32) -> u32 {
    let dist = if high.is_null() {
        low as i64
    } else {
        ((*high as i64) << 32) | (low as u32 as i64)
    };
    match seek(h, dist, method) {
        Some(p) => {
            if !high.is_null() {
                *high = (p >> 32) as i32;
            }
            p as u32
        }
        None => {
            set_error(ERROR_INVALID_HANDLE);
            u32::MAX
        }
    }
}
unsafe extern "win64" fn SetFilePointerEx(h: Handle, dist: i64, out: *mut i64, method: u32) -> BOOL {
    match seek(h, dist, method) {
        Some(p) => {
            if !out.is_null() {
                *out = p as i64;
            }
            TRUE
        }
        None => {
            set_error(ERROR_INVALID_HANDLE);
            FALSE
        }
    }
}

extern "win64" fn FlushFileBuffers(h: Handle) -> BOOL {
    match file_of(h) {
        Some(f) => BOOL::from(f.file.lock().map(|mut f| f.flush().is_ok()).unwrap_or(false)),
        None => TRUE,
    }
}

extern "win64" fn GetFileType(h: Handle) -> u32 {
    if handles::std_fd_of(h).is_some() {
        2 // FILE_TYPE_CHAR
    } else if file_of(h).is_some() {
        1 // FILE_TYPE_DISK
    } else {
        0
    }
}

fn delete(path: &str) -> BOOL {
    match std::fs::remove_file(host_path(path)) {
        Ok(()) => TRUE,
        Err(e) => {
            set_error(io_error(&e));
            FALSE
        }
    }
}
unsafe extern "win64" fn DeleteFileA(p: *const i8) -> BOOL {
    delete(&cstr(p))
}
unsafe extern "win64" fn DeleteFileW(p: *const u16) -> BOOL {
    delete(&wstr(p))
}

fn attributes(path: &str) -> u32 {
    match std::fs::metadata(host_path(path)) {
        Ok(m) if m.is_dir() => FILE_ATTRIBUTE_DIRECTORY,
        Ok(_) => FILE_ATTRIBUTE_NORMAL,
        Err(e) => {
            set_error(io_error(&e));
            INVALID_FILE_ATTRIBUTES
        }
    }
}
unsafe extern "win64" fn GetFileAttributesA(p: *const i8) -> u32 {
    attributes(&cstr(p))
}
unsafe extern "win64" fn GetFileAttributesW(p: *const u16) -> u32 {
    attributes(&wstr(p))
}

// ------------------------------------------------------------------ UWP "FromApp" variants
// These behave like the classic calls; the broker-mediated access checks
// they add on Windows don't apply here.

unsafe extern "win64" fn CreateFileFromAppW(
    p: *const u16,
    access: u32,
    share: u32,
    sa: usize,
    disp: u32,
    flags: u32,
    tmpl: usize,
) -> Handle {
    CreateFileW(p, access, share, sa, disp, flags, tmpl)
}
unsafe extern "win64" fn CreateFile2FromAppW(
    p: *const u16,
    access: u32,
    share: u32,
    disp: u32,
    params: usize,
) -> Handle {
    CreateFile2(p, access, share, disp, params)
}
unsafe extern "win64" fn DeleteFileFromAppW(p: *const u16) -> BOOL {
    DeleteFileW(p)
}

// ------------------------------------------------------------------ attributes, size, directories

/// FILETIME ticks for a host timestamp.
fn filetime(t: std::io::Result<std::time::SystemTime>) -> u64 {
    t.ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| 116_444_736_000_000_000 + (d.as_nanos() / 100) as u64)
        .unwrap_or(0)
}

fn attributes_of(m: &std::fs::Metadata, name: &str) -> u32 {
    let mut a = if m.is_dir() { FILE_ATTRIBUTE_DIRECTORY } else { 0 };
    if m.permissions().readonly() {
        a |= 0x1; // FILE_ATTRIBUTE_READONLY
    }
    if name.starts_with('.') && name != "." && name != ".." {
        a |= 0x2; // FILE_ATTRIBUTE_HIDDEN, like a Unix dotfile
    }
    if a == 0 {
        FILE_ATTRIBUTE_NORMAL
    } else {
        a
    }
}

/// WIN32_FILE_ATTRIBUTE_DATA: attributes, three FILETIMEs, size high/low (36 bytes).
unsafe fn attributes_ex(path: &str, out: *mut u8) -> BOOL {
    match std::fs::metadata(host_path(path)) {
        Ok(m) => {
            let name = path.rsplit(['\\', '/']).next().unwrap_or("");
            (out as *mut u32).write_unaligned(attributes_of(&m, name));
            (out.add(4) as *mut u64).write_unaligned(filetime(m.created()));
            (out.add(12) as *mut u64).write_unaligned(filetime(m.accessed()));
            (out.add(20) as *mut u64).write_unaligned(filetime(m.modified()));
            let size = if m.is_dir() { 0 } else { m.len() };
            (out.add(28) as *mut u32).write_unaligned((size >> 32) as u32);
            (out.add(32) as *mut u32).write_unaligned(size as u32);
            TRUE
        }
        Err(e) => {
            set_error(io_error(&e));
            FALSE
        }
    }
}
unsafe extern "win64" fn GetFileAttributesExW(p: *const u16, _level: u32, out: *mut u8) -> BOOL {
    attributes_ex(&wstr(p), out)
}
unsafe extern "win64" fn GetFileAttributesExA(p: *const i8, _level: u32, out: *mut u8) -> BOOL {
    attributes_ex(&cstr(p), out)
}
unsafe extern "win64" fn GetFileAttributesExFromAppW(p: *const u16, level: u32, out: *mut u8) -> BOOL {
    GetFileAttributesExW(p, level, out)
}

/// SetEndOfFile: truncate or extend the file at its current position.
extern "win64" fn SetEndOfFile(h: Handle) -> BOOL {
    let Some(f) = file_of(h) else {
        set_error(ERROR_INVALID_HANDLE);
        return FALSE;
    };
    let mut file = f.file.lock().unwrap_or_else(|e| e.into_inner());
    match file.stream_position().and_then(|pos| file.set_len(pos)) {
        Ok(()) => TRUE,
        Err(e) => {
            set_error(io_error(&e));
            FALSE
        }
    }
}

fn result(r: std::io::Result<()>) -> BOOL {
    match r {
        Ok(()) => TRUE,
        Err(e) => {
            set_error(io_error(&e));
            FALSE
        }
    }
}

/// An existing directory fails with ERROR_ALREADY_EXISTS (183), not
/// ERROR_FILE_EXISTS: callers creating a folder "if needed" check for it.
fn create_dir(path: &str) -> BOOL {
    match std::fs::create_dir(host_path(path)) {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            set_error(183);
            FALSE
        }
        r => result(r),
    }
}
unsafe extern "win64" fn CreateDirectoryA(p: *const i8, _sa: usize) -> BOOL {
    create_dir(&cstr(p))
}
unsafe extern "win64" fn CreateDirectoryW(p: *const u16, _sa: usize) -> BOOL {
    create_dir(&wstr(p))
}
unsafe extern "win64" fn CreateDirectoryFromAppW(p: *const u16, sa: usize) -> BOOL {
    CreateDirectoryW(p, sa)
}
unsafe extern "win64" fn RemoveDirectoryA(p: *const i8) -> BOOL {
    result(std::fs::remove_dir(host_path(&cstr(p))))
}
unsafe extern "win64" fn RemoveDirectoryW(p: *const u16) -> BOOL {
    result(std::fs::remove_dir(host_path(&wstr(p))))
}
unsafe extern "win64" fn RemoveDirectoryFromAppW(p: *const u16) -> BOOL {
    RemoveDirectoryW(p)
}

unsafe extern "win64" fn CopyFileW(src: *const u16, dst: *const u16, fail_if_exists: BOOL) -> BOOL {
    let (src, dst) = (host_path(&wstr(src)), host_path(&wstr(dst)));
    if fail_if_exists != 0 && std::path::Path::new(&dst).exists() {
        set_error(ERROR_FILE_EXISTS);
        return FALSE;
    }
    result(std::fs::copy(src, dst).map(|_| ()))
}
unsafe extern "win64" fn CopyFileFromAppW(src: *const u16, dst: *const u16, fail_if_exists: BOOL) -> BOOL {
    CopyFileW(src, dst, fail_if_exists)
}

const MOVEFILE_REPLACE_EXISTING: u32 = 1;

unsafe fn move_file(src: *const u16, dst: *const u16, flags: u32) -> BOOL {
    let (src, dst) = (host_path(&wstr(src)), host_path(&wstr(dst)));
    if flags & MOVEFILE_REPLACE_EXISTING == 0 && std::path::Path::new(&dst).exists() {
        set_error(183); // ERROR_ALREADY_EXISTS
        return FALSE;
    }
    result(std::fs::rename(src, dst))
}
unsafe extern "win64" fn MoveFileW(src: *const u16, dst: *const u16) -> BOOL {
    move_file(src, dst, 0)
}
unsafe extern "win64" fn MoveFileExW(src: *const u16, dst: *const u16, flags: u32) -> BOOL {
    move_file(src, dst, flags)
}
unsafe extern "win64" fn MoveFileFromAppW(src: *const u16, dst: *const u16) -> BOOL {
    move_file(src, dst, 0)
}

/// Temporary files live in the host temp directory, seen as `C:\...\`.
fn temp_path() -> String {
    let dir = std::env::temp_dir();
    format!("C:{}\\", dir.display())
        .replace('/', "\\")
        .replace("\\\\", "\\")
}
unsafe extern "win64" fn GetTempPathW(len: u32, buf: *mut u16) -> u32 {
    let w: Vec<u16> = temp_path().encode_utf16().collect();
    if (len as usize) <= w.len() {
        return w.len() as u32 + 1;
    }
    std::ptr::copy_nonoverlapping(w.as_ptr(), buf, w.len());
    *buf.add(w.len()) = 0;
    w.len() as u32
}
unsafe extern "win64" fn GetTempPathA(len: u32, buf: *mut u8) -> u32 {
    let s = temp_path();
    if (len as usize) <= s.len() {
        return s.len() as u32 + 1;
    }
    std::ptr::copy_nonoverlapping(s.as_ptr(), buf, s.len());
    *buf.add(s.len()) = 0;
    s.len() as u32
}

/// `C:` (the host's root) and `E:` (the USB drive).
extern "win64" fn GetLogicalDrives() -> u32 {
    (1 << 2) | (1 << 4)
}

/// `DRIVE_REMOVABLE` (2) for the USB drive, `DRIVE_FIXED` (3) for `C:` or
/// the current drive, `DRIVE_NO_ROOT_DIR` (1) for anything else.
fn drive_type(root: &str) -> u32 {
    match root.as_bytes().first().map(|c| c.to_ascii_uppercase()) {
        None | Some(b'\\') | Some(b'/') | Some(b'C') => 3,
        Some(b'E') => 2,
        _ => 1,
    }
}

unsafe extern "win64" fn GetDriveTypeW(root: *const u16) -> u32 {
    drive_type(&if root.is_null() { String::new() } else { wstr(root) })
}

unsafe extern "win64" fn GetDriveTypeA(root: *const i8) -> u32 {
    drive_type(&if root.is_null() {
        String::new()
    } else {
        cstr(root).into_owned()
    })
}

// ------------------------------------------------------------------ FindFirstFile / FindNextFile

pub struct FindState {
    entries: Vec<FindEntry>,
    next: usize,
}

struct FindEntry {
    name: String,
    attributes: u32,
    created: u64,
    accessed: u64,
    modified: u64,
    size: u64,
}

/// Case-insensitive Windows wildcard match (`*`, `?`; `*.*` matches everything).
fn wildcard(pattern: &str, name: &str) -> bool {
    if pattern == "*" || pattern == "*.*" {
        return true;
    }
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    let (mut pi, mut ni, mut star, mut mark) = (0, 0, None, 0);
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ni;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn find_entries(spec: &str) -> Result<Vec<FindEntry>, u32> {
    let host = host_path(spec);
    let (dir, pattern) = match host.rfind('/') {
        Some(i) => (
            if i == 0 { "/".to_string() } else { host[..i].to_string() },
            host[i + 1..].to_string(),
        ),
        None => (".".to_string(), host.clone()),
    };
    let entry = |name: String, m: &std::fs::Metadata| FindEntry {
        attributes: attributes_of(m, &name),
        created: filetime(m.created()),
        accessed: filetime(m.accessed()),
        modified: filetime(m.modified()),
        size: if m.is_dir() { 0 } else { m.len() },
        name,
    };
    let mut out = Vec::new();
    if !pattern.contains(['*', '?']) {
        // A plain path: FindFirstFile returns that one entry.
        let m = std::fs::metadata(&host).map_err(|e| io_error(&e))?;
        out.push(entry(pattern, &m));
        return Ok(out);
    }
    let rd = std::fs::read_dir(&dir).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            3
        } else {
            io_error(&e)
        }
    })?;
    for special in [".", ".."] {
        if wildcard(&pattern, special) {
            if let Ok(m) = std::fs::metadata(&dir) {
                out.push(entry(special.to_string(), &m));
            }
        }
    }
    let mut names: Vec<_> = rd.flatten().collect();
    names.sort_by_key(|e| e.file_name());
    for e in names {
        let name = e.file_name().to_string_lossy().into_owned();
        if wildcard(&pattern, &name) {
            if let Ok(m) = e.metadata() {
                out.push(entry(name, &m));
            }
        }
    }
    if out.is_empty() {
        return Err(ERROR_FILE_NOT_FOUND);
    }
    Ok(out)
}

/// WIN32_FIND_DATAW (592 bytes) or WIN32_FIND_DATAA (320 bytes).
unsafe fn write_find_data(e: &FindEntry, out: *mut u8, wide: bool) {
    std::ptr::write_bytes(out, 0, if wide { 592 } else { 320 });
    (out as *mut u32).write_unaligned(e.attributes);
    (out.add(4) as *mut u64).write_unaligned(e.created);
    (out.add(12) as *mut u64).write_unaligned(e.accessed);
    (out.add(20) as *mut u64).write_unaligned(e.modified);
    (out.add(28) as *mut u32).write_unaligned((e.size >> 32) as u32);
    (out.add(32) as *mut u32).write_unaligned(e.size as u32);
    if wide {
        let name: Vec<u16> = e.name.encode_utf16().take(259).collect();
        std::ptr::copy_nonoverlapping(name.as_ptr(), out.add(44) as *mut u16, name.len());
    } else {
        let name = e.name.as_bytes();
        let n = name.len().min(259);
        std::ptr::copy_nonoverlapping(name.as_ptr(), out.add(44), n);
    }
}

unsafe fn find_first(spec: &str, out: *mut u8, wide: bool) -> Handle {
    match find_entries(spec) {
        Ok(entries) => {
            write_find_data(&entries[0], out, wide);
            handles::insert(Object::Find(FindState { entries, next: 1 }))
        }
        Err(e) => {
            set_error(e);
            INVALID_HANDLE_VALUE
        }
    }
}

unsafe fn find_next(h: Handle, out: *mut u8, wide: bool) -> BOOL {
    let r = handles::with(h, |o| match o {
        Object::Find(state) => {
            let e = state.entries.get(state.next)?;
            write_find_data(e, out, wide);
            state.next += 1;
            Some(())
        }
        _ => None,
    });
    match r {
        Some(Some(())) => TRUE,
        Some(None) => {
            set_error(18); // ERROR_NO_MORE_FILES
            FALSE
        }
        None => {
            set_error(ERROR_INVALID_HANDLE);
            FALSE
        }
    }
}

unsafe extern "win64" fn FindFirstFileA(p: *const i8, out: *mut u8) -> Handle {
    find_first(&cstr(p), out, false)
}
unsafe extern "win64" fn FindFirstFileW(p: *const u16, out: *mut u8) -> Handle {
    find_first(&wstr(p), out, true)
}
unsafe extern "win64" fn FindFirstFileExW(
    p: *const u16,
    _level: u32,
    out: *mut u8,
    _search_op: u32,
    _filter: usize,
    _flags: u32,
) -> Handle {
    find_first(&wstr(p), out, true)
}
unsafe extern "win64" fn FindFirstFileExFromAppW(
    p: *const u16,
    level: u32,
    out: *mut u8,
    search_op: u32,
    filter: usize,
    flags: u32,
) -> Handle {
    FindFirstFileExW(p, level, out, search_op, filter, flags)
}
unsafe extern "win64" fn FindNextFileA(h: Handle, out: *mut u8) -> BOOL {
    find_next(h, out, false)
}
unsafe extern "win64" fn FindNextFileW(h: Handle, out: *mut u8) -> BOOL {
    find_next(h, out, true)
}
extern "win64" fn FindClose(h: Handle) -> BOOL {
    BOOL::from(handles::close(h))
}

// ------------------------------------------------------------------ file mappings

const PAGE_READWRITE: u32 = 0x04;
const PAGE_WRITECOPY: u32 = 0x08;
const PAGE_EXECUTE_READWRITE: u32 = 0x40;
const FILE_MAP_COPY: u32 = 0x1;
const FILE_MAP_WRITE: u32 = 0x2;
const FILE_MAP_EXECUTE: u32 = 0x20;

/// Mapped views: address -> length, for UnmapViewOfFile.
static VIEWS: Mutex<Option<std::collections::HashMap<usize, usize>>> = Mutex::new(None);

pub(crate) fn create_mapping(file: Handle, protect: u32, size: u64) -> Handle {
    use std::os::fd::AsRawFd;
    let writable = matches!(protect & 0xff, PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE);
    let (fd, size) = if file == INVALID_HANDLE_VALUE || file == 0 {
        // Pagefile-backed shared memory: an anonymous memfd.
        if size == 0 {
            set_error(ERROR_INVALID_PARAMETER);
            return 0;
        }
        let fd = unsafe { sys::syscall(319, c"hematite-mapping".as_ptr(), 0) } as i32; // memfd_create
        if fd < 0 || unsafe { sys::ftruncate(fd, size as i64) } != 0 {
            set_error(8);
            return 0;
        }
        (fd, size)
    } else {
        let Some(f) = file_of(file) else {
            set_error(ERROR_INVALID_HANDLE);
            return 0;
        };
        let guard = f.file.lock().unwrap_or_else(|e| e.into_inner());
        let len = guard.metadata().map(|m| m.len()).unwrap_or(0);
        let fd = unsafe { sys::dup(guard.as_raw_fd()) };
        let size = if size == 0 { len } else { size };
        if size > len && writable {
            unsafe { sys::ftruncate(fd, size as i64) }; // Windows grows the file to the mapping size
        }
        (fd, size)
    };
    handles::insert(Object::Mapping { fd, size, writable })
}

unsafe extern "win64" fn CreateFileMappingW(
    file: Handle,
    _sa: usize,
    protect: u32,
    size_high: u32,
    size_low: u32,
    _name: *const u16,
) -> Handle {
    create_mapping(file, protect, ((size_high as u64) << 32) | size_low as u64)
}
unsafe extern "win64" fn CreateFileMappingFromApp(
    file: Handle,
    _sa: usize,
    protect: u32,
    size: u64,
    _name: *const u16,
) -> Handle {
    create_mapping(file, protect, size)
}

fn map_view(h: Handle, access: u32, offset: u64, size: usize, at: usize) -> usize {
    let info = handles::with(h, |o| match o {
        Object::Mapping { fd, size, writable } => Some((*fd, *size, *writable)),
        _ => None,
    })
    .flatten();
    let Some((fd, total, writable)) = info else {
        set_error(ERROR_INVALID_HANDLE);
        return 0;
    };
    if !offset.is_multiple_of(0x10000) || offset > total {
        set_error(ERROR_INVALID_PARAMETER);
        return 0;
    }
    let len = if size == 0 { (total - offset) as usize } else { size };
    // FILE_MAP_COPY shares its bit with SECTION_QUERY, which FILE_MAP_ALL_ACCESS
    // includes: a view is copy-on-write only when it asks for COPY without WRITE.
    let copy = access & FILE_MAP_COPY != 0 && access & FILE_MAP_WRITE == 0;
    let mut prot = sys::PROT_READ;
    if access & FILE_MAP_WRITE != 0 || copy {
        if access & FILE_MAP_WRITE != 0 && !writable {
            set_error(5);
            return 0;
        }
        prot |= sys::PROT_WRITE;
    }
    if access & FILE_MAP_EXECUTE != 0 {
        prot |= sys::PROT_EXEC;
    }
    let flags = if copy {
        sys::MAP_PRIVATE
    } else {
        0x01 /* MAP_SHARED */
    };
    let p = unsafe { sys::mmap(at as *mut _, len, prot, flags, fd, offset as i64) };
    if p == sys::MAP_FAILED {
        set_error(8);
        return 0;
    }
    VIEWS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(Default::default)
        .insert(p as usize, len);
    p as usize
}

extern "win64" fn MapViewOfFile(h: Handle, access: u32, off_high: u32, off_low: u32, size: usize) -> usize {
    map_view(h, access, ((off_high as u64) << 32) | off_low as u64, size, 0)
}
extern "win64" fn MapViewOfFileEx(
    h: Handle,
    access: u32,
    off_high: u32,
    off_low: u32,
    size: usize,
    base: usize,
) -> usize {
    map_view(h, access, ((off_high as u64) << 32) | off_low as u64, size, base)
}
extern "win64" fn MapViewOfFileFromApp(h: Handle, access: u32, offset: u64, size: usize) -> usize {
    map_view(h, access, offset, size, 0)
}
extern "win64" fn UnmapViewOfFile(addr: usize) -> BOOL {
    let len = VIEWS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_mut()
        .and_then(|m| m.remove(&addr));
    match len {
        Some(len) => {
            unsafe { sys::munmap(addr as *mut _, len) };
            TRUE
        }
        None => {
            set_error(487); // ERROR_INVALID_ADDRESS
            FALSE
        }
    }
}

/// The host file descriptor behind a file HANDLE (for `_open_osfhandle`).
pub(crate) fn raw_fd(h: Handle) -> Option<i32> {
    file_of(h).map(|f| f.fd)
}

/// `GetFileInformationByHandle(h, BY_HANDLE_FILE_INFORMATION*)` (52 bytes:
/// attributes, three FILETIMEs, volume serial, size high/low, link count,
/// file index high/low).
unsafe extern "win64" fn GetFileInformationByHandle(h: Handle, out: *mut u8) -> BOOL {
    use std::os::unix::fs::MetadataExt;
    let meta = if let Some(fd) = handles::std_fd_of(h) {
        let f = std::mem::ManuallyDrop::new(<File as std::os::fd::FromRawFd>::from_raw_fd(fd));
        f.metadata().ok()
    } else {
        file_of(h).and_then(|f| f.file.lock().ok()?.metadata().ok())
    };
    let (Some(m), false) = (meta, out.is_null()) else {
        set_error(ERROR_INVALID_HANDLE);
        return FALSE;
    };
    let w = |off: usize, v: u32| (out.add(off) as *mut u32).write_unaligned(v);
    let t = |off: usize, v: u64| (out.add(off) as *mut u64).write_unaligned(v);
    w(0, attributes_of(&m, ""));
    t(4, filetime(m.created()));
    t(12, filetime(m.accessed()));
    t(20, filetime(m.modified()));
    w(28, m.dev() as u32);
    w(32, (m.len() >> 32) as u32);
    w(36, m.len() as u32);
    w(40, m.nlink() as u32);
    w(44, (m.ino() >> 32) as u32);
    w(48, m.ino() as u32);
    TRUE
}

#[cfg(test)]
mod tests {
    use super::wildcard;

    #[test]
    fn wildcards() {
        assert!(wildcard("*", "anything"));
        assert!(wildcard("*.*", "noext"));
        assert!(wildcard("*.PNG", "logo.png"));
        assert!(wildcard("save?.dat", "save1.dat"));
        assert!(!wildcard("save?.dat", "save12.dat"));
        assert!(wildcard("a*b*c", "aXXbYYc"));
        assert!(!wildcard("*.txt", "notes.md"));
    }

    #[test]
    fn usb_drive_is_e() {
        let root = crate::storage::usb_drive();
        assert_eq!(
            crate::crt::stdio::host_path("E:\\roms\\nes\\game.nes"),
            root.join("roms/nes/game.nes").display().to_string()
        );
        assert_eq!(crate::crt::stdio::host_path("C:\\home"), "/home");
        assert_eq!(crate::storage::guest_path(&root.join("roms")), "E:\\roms");
        assert_eq!(super::drive_type("E:\\"), 2);
        assert_eq!(super::drive_type("C:\\"), 3);
        assert_eq!(super::drive_type("F:\\"), 1);
    }
}
