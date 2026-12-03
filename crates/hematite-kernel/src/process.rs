// SPDX-License-Identifier: GPL-3.0-or-later
//! Modules, memory queries, text conversion and process information.

#![allow(non_snake_case)]

use std::collections::HashMap;
use std::ffi::c_char;
use std::sync::Mutex;

use crate::crt::stdio::{cstr, wstr};
use crate::kernel32::{set_error, BOOL, FALSE, TRUE};
use crate::{sys, ExportAddr};

const ERROR_MOD_NOT_FOUND: u32 = 126;
const ERROR_PROC_NOT_FOUND: u32 = 127;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_ENVVAR_NOT_FOUND: u32 = 203;
const ERROR_INVALID_ADDRESS: u32 = 487;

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
        GetModuleHandleA,
        GetModuleHandleW,
        GetModuleHandleExW,
        GetProcAddress,
        LoadLibraryA,
        LoadLibraryW,
        LoadLibraryExA,
        LoadLibraryExW,
        LoadPackagedLibrary,
        FreeLibrary,
        DisableThreadLibraryCalls,
        GetModuleFileNameA,
        GetModuleFileNameW,
        VirtualQuery,
        VirtualProtect,
        MultiByteToWideChar,
        WideCharToMultiByte,
        GetCPInfo,
        GetACP,
        GetOEMCP,
        IsValidCodePage,
        GetCommandLineA,
        GetCommandLineW,
        GetStartupInfoA,
        GetStartupInfoW,
        GetSystemInfo,
        GetNativeSystemInfo,
        IsDebuggerPresent,
        GetProcessAffinityMask,
        SetProcessAffinityMask,
        OpenProcess,
        FormatMessageA,
        FormatMessageW,
        LocalAlloc,
        LocalFree,
        GetSystemTimeAsFileTime,
        GetSystemTimePreciseAsFileTime,
        GetEnvironmentVariableA,
        GetEnvironmentVariableW,
        SetEnvironmentVariableA,
        SetEnvironmentVariableW,
        OutputDebugStringW,
        IsProcessorFeaturePresent,
        GetVersion,
    )
}

// ------------------------------------------------------------------ modules

/// Fake HMODULEs for system DLLs we emulate. Never dereferenced by
/// well-behaved code; they only round-trip through GetProcAddress.
const FAKE_MODULE_BASE: usize = 0x7ff0_0000_0000;

static MODULES: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn module_handle(dll: &str) -> Option<usize> {
    // Every DLL the host answers for (kernel, C runtime, ANGLE's GL ES...)
    // has a handle, so LoadLibrary + GetProcAddress reach our exports.
    if !crate::is_host_dll(dll) {
        return None;
    }
    let mut m = MODULES.lock().unwrap_or_else(|e| e.into_inner());
    // One handle per DLL, however it was named ("kernel32", a full path...).
    let file = dll.rsplit(['\\', '/']).next().unwrap_or(dll).to_ascii_lowercase();
    let key = if file.contains('.') {
        file
    } else {
        format!("{file}.dll")
    };
    let i = match m.iter().position(|n| *n == key) {
        Some(i) => i,
        None => {
            m.push(key);
            m.len() - 1
        }
    };
    Some(FAKE_MODULE_BASE + i * 0x10000)
}

fn module_name(h: usize) -> Option<String> {
    if h < FAKE_MODULE_BASE || !(h - FAKE_MODULE_BASE).is_multiple_of(0x10000) {
        return None;
    }
    MODULES.lock().ok()?.get((h - FAKE_MODULE_BASE) / 0x10000).cloned()
}

fn get_module(name: Option<String>) -> usize {
    match name {
        None => hematite_loader::image_base().unwrap_or(0),
        Some(n) => module_handle(&n)
            .or_else(|| hematite_loader::dll_handle(&n))
            .unwrap_or_else(|| {
                set_error(ERROR_MOD_NOT_FOUND);
                0
            }),
    }
}

/// LoadLibrary: host DLLs get their fake handle; anything else is a guest
/// DLL mapped (and initialized) from the title's folder.
fn load_module(name: String) -> usize {
    if let Some(h) = module_handle(&name) {
        return h;
    }
    // A path names one file (Windows doesn't search for it); a bare name is
    // searched for in the title's folders.
    let loaded = if name.contains(['\\', '/']) {
        hematite_loader::load_library_path(&crate::crt::stdio::host_path(&name))
    } else {
        hematite_loader::load_library(&name)
    };
    if let Some(h) = loaded {
        return h;
    }
    set_error(ERROR_MOD_NOT_FOUND);
    0
}

unsafe extern "win64" fn GetModuleHandleA(name: *const c_char) -> usize {
    get_module((!name.is_null()).then(|| cstr(name).into_owned()))
}
unsafe extern "win64" fn GetModuleHandleW(name: *const u16) -> usize {
    get_module((!name.is_null()).then(|| wstr(name)))
}
unsafe extern "win64" fn GetModuleHandleExW(flags: u32, name: *const u16, out: *mut usize) -> BOOL {
    // GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS: `name` is an address inside the module.
    let h = if flags & 4 != 0 {
        hematite_loader::module_containing(name as usize).map_or(0, |m| m.base)
    } else {
        GetModuleHandleW(name)
    };
    if h == 0 {
        set_error(ERROR_MOD_NOT_FOUND);
    }
    if !out.is_null() {
        *out = h;
    }
    BOOL::from(h != 0)
}
unsafe extern "win64" fn LoadLibraryA(name: *const c_char) -> usize {
    if name.is_null() {
        return 0;
    }
    load_module(cstr(name).into_owned())
}
unsafe extern "win64" fn LoadLibraryW(name: *const u16) -> usize {
    if name.is_null() {
        return 0;
    }
    load_module(wstr(name))
}
unsafe extern "win64" fn LoadLibraryExA(name: *const c_char, _f: usize, _flags: u32) -> usize {
    LoadLibraryA(name)
}
unsafe extern "win64" fn LoadLibraryExW(name: *const u16, _f: usize, _flags: u32) -> usize {
    LoadLibraryW(name)
}
unsafe extern "win64" fn LoadPackagedLibrary(name: *const u16, _reserved: u32) -> usize {
    LoadLibraryW(name)
}
extern "win64" fn DisableThreadLibraryCalls(h: usize) -> BOOL {
    // Host modules never get thread notifications anyway.
    hematite_loader::disable_thread_calls(h);
    TRUE
}
extern "win64" fn FreeLibrary(_h: usize) -> BOOL {
    TRUE
}

unsafe extern "win64" fn GetProcAddress(h: usize, name: *const c_char) -> usize {
    // Ordinal lookups pass a small integer instead of a string.
    let sym = if (name as usize) < 0x10000 {
        hematite_pe::ImportName::Ordinal(name as u16)
    } else {
        hematite_pe::ImportName::Name {
            hint: 0,
            name: cstr(name).into_owned(),
        }
    };
    let found = match module_name(h) {
        Some(dll) => crate::resolve_import(&dll, &sym),
        None => hematite_loader::dll_export(h, &sym),
    };
    found.unwrap_or_else(|| {
        set_error(ERROR_PROC_NOT_FOUND);
        0
    })
}

fn exe_path() -> String {
    crate::crt::args()
        .first()
        .cloned()
        .unwrap_or_else(|| "title.exe".into())
}

/// The file a module handle came from (the program itself for 0 / unknown).
fn module_path(h: usize) -> String {
    if h != 0 {
        if let Some(p) = hematite_loader::dll_path(h) {
            let abs = std::fs::canonicalize(&p).unwrap_or(p);
            return format!("C:{}", abs.display()).replace('/', "\\");
        }
        if let Some(n) = module_name(h) {
            return format!("C:\\Windows\\System32\\{n}");
        }
    }
    exe_path()
}

unsafe extern "win64" fn GetModuleFileNameA(h: usize, buf: *mut u8, size: u32) -> u32 {
    let s = module_path(h);
    copy_out_narrow(s.as_bytes(), buf, size)
}
unsafe extern "win64" fn GetModuleFileNameW(h: usize, buf: *mut u16, size: u32) -> u32 {
    let s: Vec<u16> = module_path(h).encode_utf16().collect();
    copy_out_wide(&s, buf, size)
}

/// Copy with Windows "truncate and terminate" semantics; returns chars written (no NUL).
unsafe fn copy_out_narrow(s: &[u8], buf: *mut u8, size: u32) -> u32 {
    if size == 0 {
        set_error(ERROR_INSUFFICIENT_BUFFER);
        return 0;
    }
    let n = s.len().min(size as usize - 1);
    std::ptr::copy_nonoverlapping(s.as_ptr(), buf, n);
    *buf.add(n) = 0;
    if n < s.len() {
        // Truncated: Windows returns the buffer size, which callers test
        // to grow their buffer.
        set_error(ERROR_INSUFFICIENT_BUFFER);
        return size;
    }
    n as u32
}
unsafe fn copy_out_wide(s: &[u16], buf: *mut u16, size: u32) -> u32 {
    if size == 0 {
        set_error(ERROR_INSUFFICIENT_BUFFER);
        return 0;
    }
    let n = s.len().min(size as usize - 1);
    std::ptr::copy_nonoverlapping(s.as_ptr(), buf, n);
    *buf.add(n) = 0;
    if n < s.len() {
        // Truncated: Windows returns the buffer size, which callers test
        // to grow their buffer.
        set_error(ERROR_INSUFFICIENT_BUFFER);
        return size;
    }
    n as u32
}

// ------------------------------------------------------------------ memory queries

/// MEMORY_BASIC_INFORMATION (x64).
#[repr(C)]
struct MemoryBasicInformation {
    base: usize,
    allocation_base: usize,
    allocation_protect: u32,
    partition_id: u16,
    _pad: u16,
    region_size: usize,
    state: u32,
    protect: u32,
    kind: u32,
    _pad2: u32,
}

fn win_protect(r: bool, w: bool, x: bool) -> u32 {
    match (r, w, x) {
        (_, true, true) => 0x40,  // PAGE_EXECUTE_READWRITE
        (_, false, true) => 0x20, // PAGE_EXECUTE_READ
        (_, true, false) => 0x04, // PAGE_READWRITE
        (true, false, false) => 0x02,
        _ => 0x01, // PAGE_NOACCESS
    }
}

/// Find the /proc/self/maps region containing `addr`.
fn find_region(addr: usize) -> Option<(usize, usize, u32)> {
    let maps = std::fs::read_to_string("/proc/self/maps").ok()?;
    for line in maps.lines() {
        let mut parts = line.split_whitespace();
        let range = parts.next()?;
        let perms = parts.next()?.as_bytes();
        let (a, b) = range.split_once('-')?;
        let (a, b) = (usize::from_str_radix(a, 16).ok()?, usize::from_str_radix(b, 16).ok()?);
        if addr >= a && addr < b {
            return Some((
                a,
                b - a,
                win_protect(perms[0] == b'r', perms[1] == b'w', perms[2] == b'x'),
            ));
        }
    }
    None
}

unsafe extern "win64" fn VirtualQuery(addr: usize, out: *mut MemoryBasicInformation, len: usize) -> usize {
    if out.is_null() || len < std::mem::size_of::<MemoryBasicInformation>() {
        set_error(ERROR_INSUFFICIENT_BUFFER);
        return 0;
    }
    let page = addr & !0xfff;
    let info = match find_region(addr) {
        Some((base, size, protect)) => MemoryBasicInformation {
            base: page,
            allocation_base: base,
            allocation_protect: protect,
            partition_id: 0,
            _pad: 0,
            region_size: size - (page - base),
            state: 0x1000, // MEM_COMMIT
            protect,
            kind: 0x20000, // MEM_PRIVATE
            _pad2: 0,
        },
        None => MemoryBasicInformation {
            base: page,
            allocation_base: 0,
            allocation_protect: 0,
            partition_id: 0,
            _pad: 0,
            region_size: 0x1000,
            state: 0x10000, // MEM_FREE
            protect: 0x01,
            kind: 0,
            _pad2: 0,
        },
    };
    out.write_unaligned(info);
    std::mem::size_of::<MemoryBasicInformation>()
}

unsafe extern "win64" fn VirtualProtect(addr: usize, size: usize, protect: u32, old: *mut u32) -> BOOL {
    let prev = find_region(addr).map(|r| r.2).unwrap_or(0x04);
    let prot = match protect & 0xff {
        0x01 => sys::PROT_NONE,
        0x02 => sys::PROT_READ,
        0x04 | 0x08 => sys::PROT_READ | sys::PROT_WRITE,
        0x10 => sys::PROT_EXEC,
        0x20 => sys::PROT_READ | sys::PROT_EXEC,
        _ => sys::PROT_READ | sys::PROT_WRITE | sys::PROT_EXEC,
    };
    let start = addr & !0xfff;
    let end = (addr + size.max(1) + 0xfff) & !0xfff;
    if sys::mprotect(start as _, end - start, prot) != 0 {
        set_error(ERROR_INVALID_ADDRESS);
        return FALSE;
    }
    if !old.is_null() {
        *old = prev;
    }
    TRUE
}

// ------------------------------------------------------------------ text conversion

const CP_UTF8: u32 = 65001;

/// Decode guest narrow text. UTF-8 for CP_UTF8, Latin-1 for everything else
/// (the C/ANSI code pages titles actually use are ASCII-compatible).
fn decode_narrow(cp: u32, bytes: &[u8]) -> Vec<u16> {
    if cp == CP_UTF8 {
        String::from_utf8_lossy(bytes).encode_utf16().collect()
    } else {
        bytes.iter().map(|&b| b as u16).collect()
    }
}

fn encode_narrow(cp: u32, wide: &[u16]) -> Vec<u8> {
    if cp == CP_UTF8 {
        String::from_utf16_lossy(wide).into_bytes()
    } else {
        wide.iter().map(|&c| if c < 0x100 { c as u8 } else { b'?' }).collect()
    }
}

unsafe extern "win64" fn MultiByteToWideChar(
    cp: u32,
    _flags: u32,
    src: *const u8,
    src_len: i32,
    dst: *mut u16,
    dst_len: i32,
) -> i32 {
    let bytes = if src_len < 0 {
        std::ffi::CStr::from_ptr(src.cast()).to_bytes_with_nul()
    } else {
        std::slice::from_raw_parts(src, src_len as usize)
    };
    let wide = decode_narrow(cp, bytes);
    if dst_len == 0 {
        return wide.len() as i32;
    }
    if wide.len() > dst_len as usize {
        set_error(ERROR_INSUFFICIENT_BUFFER);
        return 0;
    }
    std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
    wide.len() as i32
}

unsafe extern "win64" fn WideCharToMultiByte(
    cp: u32,
    _flags: u32,
    src: *const u16,
    src_len: i32,
    dst: *mut u8,
    dst_len: i32,
    _default: *const u8,
    used_default: *mut BOOL,
) -> i32 {
    let len = if src_len < 0 {
        let mut n = 0;
        while *src.add(n) != 0 {
            n += 1;
        }
        n + 1
    } else {
        src_len as usize
    };
    let bytes = encode_narrow(cp, std::slice::from_raw_parts(src, len));
    if !used_default.is_null() {
        *used_default = FALSE;
    }
    if dst_len == 0 {
        return bytes.len() as i32;
    }
    if bytes.len() > dst_len as usize {
        set_error(ERROR_INSUFFICIENT_BUFFER);
        return 0;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
    bytes.len() as i32
}

/// CPINFO { UINT MaxCharSize; BYTE DefaultChar[2]; BYTE LeadByte[12]; }
unsafe extern "win64" fn GetCPInfo(cp: u32, out: *mut u8) -> BOOL {
    std::ptr::write_bytes(out, 0, 20);
    (out as *mut u32).write_unaligned(if cp == CP_UTF8 { 4 } else { 1 });
    *out.add(4) = b'?';
    TRUE
}
extern "win64" fn GetACP() -> u32 {
    1252
}
extern "win64" fn GetOEMCP() -> u32 {
    437
}
extern "win64" fn IsValidCodePage(_cp: u32) -> BOOL {
    TRUE
}

// ------------------------------------------------------------------ process information

struct CmdLine {
    narrow: Vec<u8>,
    wide: Vec<u16>,
}

fn cmdline() -> &'static CmdLine {
    static C: std::sync::OnceLock<CmdLine> = std::sync::OnceLock::new();
    C.get_or_init(|| {
        let line = crate::crt::args()
            .iter()
            .map(|a| if a.contains(' ') { format!("\"{a}\"") } else { a.clone() })
            .collect::<Vec<_>>()
            .join(" ");
        CmdLine {
            narrow: line.bytes().chain([0]).collect(),
            wide: line.encode_utf16().chain([0]).collect(),
        }
    })
}
extern "win64" fn GetCommandLineA() -> *const u8 {
    cmdline().narrow.as_ptr()
}
extern "win64" fn GetCommandLineW() -> *const u16 {
    cmdline().wide.as_ptr()
}

/// STARTUPINFO is 104 bytes on x64; zero it apart from cb.
unsafe extern "win64" fn GetStartupInfoA(out: *mut u8) {
    std::ptr::write_bytes(out, 0, 104);
    (out as *mut u32).write_unaligned(104);
}
unsafe extern "win64" fn GetStartupInfoW(out: *mut u8) {
    GetStartupInfoA(out)
}

/// SYSTEM_INFO (48 bytes on x64). The Xbox One has 8 Jaguar cores; titles see 6-7.
unsafe extern "win64" fn GetSystemInfo(out: *mut u8) {
    std::ptr::write_bytes(out, 0, 48);
    let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(8) as u32;
    (out as *mut u16).write_unaligned(9); // PROCESSOR_ARCHITECTURE_AMD64
    (out.add(4) as *mut u32).write_unaligned(0x1000); // page size
    (out.add(8) as *mut usize).write_unaligned(0x10000); // min app address
    (out.add(16) as *mut usize).write_unaligned(0x7fff_fffe_ffff); // max app address
    (out.add(24) as *mut usize).write_unaligned((1usize << cpus.min(63)) - 1); // active processor mask
    (out.add(32) as *mut u32).write_unaligned(cpus);
    (out.add(36) as *mut u32).write_unaligned(8664); // PROCESSOR_AMD_X8664
    (out.add(40) as *mut u32).write_unaligned(0x10000); // allocation granularity
    (out.add(44) as *mut u16).write_unaligned(6); // processor level
}
unsafe extern "win64" fn GetNativeSystemInfo(out: *mut u8) {
    GetSystemInfo(out)
}

extern "win64" fn IsDebuggerPresent() -> BOOL {
    FALSE
}
extern "win64" fn IsProcessorFeaturePresent(feature: u32) -> BOOL {
    // SSE/SSE2/SSE3 and friends: everything the Jaguar has, the host has too.
    BOOL::from(matches!(feature, 6 | 7 | 10 | 13 | 17 | 36 | 37 | 38 | 39))
}
extern "win64" fn GetVersion() -> u32 {
    // Windows 10 (10.0), build number in the high word.
    (19041 << 16) | 10
}

unsafe extern "win64" fn GetSystemTimeAsFileTime(out: *mut u64) {
    // 100ns intervals since 1601-01-01.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    *out = 116_444_736_000_000_000 + now.as_nanos() as u64 / 100;
}
unsafe extern "win64" fn GetSystemTimePreciseAsFileTime(out: *mut u64) {
    GetSystemTimeAsFileTime(out)
}

static ENV: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

/// The Win32 process environment (Get/SetEnvironmentVariable).
pub(crate) fn env_get(name: &str) -> Option<String> {
    ENV.lock().ok()?.as_ref()?.get(&name.to_ascii_uppercase()).cloned()
}
pub(crate) fn env_set(name: &str, value: Option<String>) {
    let mut g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(HashMap::new);
    match value {
        Some(v) => m.insert(name.to_ascii_uppercase(), v),
        None => m.remove(&name.to_ascii_uppercase()),
    };
}

unsafe extern "win64" fn GetEnvironmentVariableA(name: *const c_char, buf: *mut u8, size: u32) -> u32 {
    match env_get(&cstr(name)) {
        None => {
            set_error(ERROR_ENVVAR_NOT_FOUND);
            0
        }
        Some(v) if v.len() < size as usize => copy_out_narrow(v.as_bytes(), buf, size),
        Some(v) => v.len() as u32 + 1,
    }
}
unsafe extern "win64" fn GetEnvironmentVariableW(name: *const u16, buf: *mut u16, size: u32) -> u32 {
    match env_get(&wstr(name)) {
        None => {
            set_error(ERROR_ENVVAR_NOT_FOUND);
            0
        }
        Some(v) => {
            let w: Vec<u16> = v.encode_utf16().collect();
            if w.len() < size as usize {
                copy_out_wide(&w, buf, size)
            } else {
                w.len() as u32 + 1
            }
        }
    }
}
unsafe extern "win64" fn SetEnvironmentVariableA(name: *const c_char, value: *const c_char) -> BOOL {
    env_set(&cstr(name), (!value.is_null()).then(|| cstr(value).into_owned()));
    TRUE
}
unsafe extern "win64" fn SetEnvironmentVariableW(name: *const u16, value: *const u16) -> BOOL {
    env_set(&wstr(name), (!value.is_null()).then(|| wstr(value)));
    TRUE
}

unsafe extern "win64" fn OutputDebugStringW(s: *const u16) {
    if !s.is_null() {
        eprint!("[guest debug] {}", wstr(s));
    }
}

// ------------------------------------------------------------------ misc process functions

fn cpu_mask() -> usize {
    let n = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(8)
        .min(63);
    (1usize << n) - 1
}

unsafe extern "win64" fn GetProcessAffinityMask(_proc: usize, mask: *mut usize, system: *mut usize) -> BOOL {
    if !mask.is_null() {
        *mask = cpu_mask();
    }
    if !system.is_null() {
        *system = cpu_mask();
    }
    TRUE
}

/// Affinity is a hint we don't enforce.
extern "win64" fn SetProcessAffinityMask(_proc: usize, _mask: usize) -> BOOL {
    TRUE
}

/// Only the current process can be opened.
extern "win64" fn OpenProcess(_access: u32, _inherit: BOOL, pid: u32) -> usize {
    if pid == unsafe { sys::getpid() } as u32 {
        crate::handles::CURRENT_PROCESS
    } else {
        set_error(87);
        0
    }
}

const FORMAT_MESSAGE_ALLOCATE_BUFFER: u32 = 0x100;

fn system_message(id: u32) -> String {
    let text = match id {
        0 => "The operation completed successfully.".to_string(),
        2 => "The system cannot find the file specified.".to_string(),
        5 => "Access is denied.".to_string(),
        6 => "The handle is invalid.".to_string(),
        8 => "Not enough memory resources are available to process this command.".to_string(),
        87 => "The parameter is incorrect.".to_string(),
        _ => format!("Error {id}."),
    };
    text + "\r\n"
}

/// FormatMessage: system message ids only (FORMAT_MESSAGE_FROM_SYSTEM style).
unsafe extern "win64" fn FormatMessageA(
    flags: u32,
    _source: usize,
    id: u32,
    _lang: u32,
    buf: *mut u8,
    size: u32,
    _args: usize,
) -> u32 {
    let mut bytes = system_message(id).into_bytes();
    bytes.push(0);
    if flags & FORMAT_MESSAGE_ALLOCATE_BUFFER != 0 {
        let p = LocalAlloc(0, bytes.len()) as *mut u8;
        if p.is_null() {
            return 0;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        *(buf as *mut *mut u8) = p;
    } else {
        if (size as usize) < bytes.len() {
            set_error(ERROR_INSUFFICIENT_BUFFER);
            return 0;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf, bytes.len());
    }
    bytes.len() as u32 - 1
}

unsafe extern "win64" fn FormatMessageW(
    flags: u32,
    _source: usize,
    id: u32,
    _lang: u32,
    buf: *mut u16,
    size: u32,
    _args: usize,
) -> u32 {
    let wide: Vec<u16> = system_message(id).encode_utf16().chain([0]).collect();
    if flags & FORMAT_MESSAGE_ALLOCATE_BUFFER != 0 {
        let p = LocalAlloc(0, wide.len() * 2) as *mut u16;
        if p.is_null() {
            return 0;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
        *(buf as *mut *mut u16) = p;
    } else {
        if (size as usize) < wide.len() {
            set_error(ERROR_INSUFFICIENT_BUFFER);
            return 0;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), buf, wide.len());
    }
    wide.len() as u32 - 1
}

extern "C" {
    fn calloc(n: usize, s: usize) -> *mut std::ffi::c_void;
    fn malloc(n: usize) -> *mut std::ffi::c_void;
    fn free(p: *mut std::ffi::c_void);
}

/// LocalAlloc (fixed memory only; LMEM_ZEROINIT = 0x40).
extern "win64" fn LocalAlloc(flags: u32, size: usize) -> usize {
    unsafe {
        if flags & 0x40 != 0 {
            calloc(1, size.max(1)) as usize
        } else {
            malloc(size.max(1)) as usize
        }
    }
}

extern "win64" fn LocalFree(p: usize) -> usize {
    unsafe { free(p as *mut std::ffi::c_void) };
    0
}
