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
            o.write(true).create(true);
        }
        TRUNCATE_EXISTING => {
            o.write(true).truncate(true);
        }
        _ => {
            set_error(ERROR_INVALID_PARAMETER);
            return INVALID_HANDLE_VALUE;
        }
    }
    match o.open(host_path(path)) {
        Ok(f) => handles::insert(Object::File(Arc::new(OpenFile { file: Mutex::new(f) }))),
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

unsafe extern "win64" fn ReadFile(h: Handle, buf: *mut u8, len: u32, read: *mut u32, _ov: usize) -> BOOL {
    let out = std::slice::from_raw_parts_mut(buf, len as usize);
    let n = if let Some(fd) = handles::std_fd_of(h) {
        let n = sys::read(fd, buf.cast(), len as usize);
        if n < 0 {
            set_error(ERROR_INVALID_HANDLE);
            return FALSE;
        }
        n as usize
    } else if let Some(f) = file_of(h) {
        match f.file.lock().unwrap_or_else(|e| e.into_inner()).read(out) {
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
    TRUE
}

unsafe extern "win64" fn WriteFile(h: Handle, buf: *const u8, len: u32, written: *mut u32, _ov: usize) -> BOOL {
    let data = std::slice::from_raw_parts(buf, len as usize);
    let n = if let Some(fd) = handles::std_fd_of(h) {
        let n = sys::write(fd, buf.cast(), len as usize);
        if n < 0 {
            set_error(ERROR_INVALID_HANDLE);
            return FALSE;
        }
        n as usize
    } else if let Some(f) = file_of(h) {
        match f.file.lock().unwrap_or_else(|e| e.into_inner()).write(data) {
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
