// SPDX-License-Identifier: GPL-3.0-or-later
//! System functions that MinGW-built DLLs (RetroArch's libretro cores, in
//! particular) import and Xbox titles mostly don't: waitable timers, time
//! zone and CPU times, disk and volume queries, `GlobalAlloc`, console
//! stubs, plus `CryptGenRandom` and `gethostbyname`.

#![allow(non_snake_case)]

use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;

use crate::crt::stdio::{host_path, wstr};
use crate::handles::{self, Handle, Object};
use crate::kernel32::{set_error, BOOL, FALSE, TRUE};
use crate::{sys, ExportAddr};

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_PRIVILEGE_NOT_HELD: u32 = 1314;

/// 100 ns ticks between 1601-01-01 and 1970-01-01.
const EPOCH_DIFF: i64 = 116_444_736_000_000_000;

macro_rules! table {
    ($name:expr; $($f:ident),* $(,)?) => {
        match $name {
            $(stringify!($f) => Some($f as *const () as usize),)*
            _ => None,
        }
    };
}

pub fn resolve(name: &str) -> Option<ExportAddr> {
    if name == "__C_specific_handler" {
        // MinGW links it from KERNEL32 rather than the C runtime.
        return Some(crate::seh::c_specific_handler as *const () as usize);
    }
    table!(name;
        IsDBCSLeadByte,
        IsDBCSLeadByteEx,
        GetHandleInformation,
        SetHandleInformation,
        DeviceIoControl,
        CreateFileMappingA,
        FlushViewOfFile,
        GetThreadTimes,
        GetProcessTimes,
        GetSystemTimeAdjustment,
        SetSystemTime,
        GetTimeZoneInformation,
        CreateWaitableTimerA,
        CreateWaitableTimerW,
        CreateWaitableTimerExW,
        SetWaitableTimer,
        CancelWaitableTimer,
        GetFullPathNameA,
        GetFullPathNameW,
        GetConsoleMode,
        SetConsoleMode,
        PeekConsoleInputA,
        FlushConsoleInputBuffer,
        PeekNamedPipe,
        SetErrorMode,
        GlobalAlloc,
        GlobalFree,
        GlobalLock,
        GlobalUnlock,
        GlobalSize,
        AreFileApisANSI,
        VirtualLock,
        VirtualUnlock,
        VerSetConditionMask,
        LockFile,
        UnlockFile,
        LockFileEx,
        UnlockFileEx,
        HeapCreate,
        HeapDestroy,
        HeapValidate,
        SetStdHandle,
        GetLargePageMinimum,
        GetLogicalDriveStringsW,
        GetDiskFreeSpaceExW,
        GetDiskFreeSpaceExA,
        GetVolumeInformationW,
        GetComputerNameA,
        GetComputerNameW,
        GetFileTime,
        SetFileTime,
        RtlAddFunctionTable,
        RtlDeleteFunctionTable,
        FlushInstructionCache,
        SetThreadAffinityMask,
        AllocConsole,
        GetCurrentDirectoryA,
        GetCurrentDirectoryW,
        SetCurrentDirectoryA,
        SetCurrentDirectoryW,
        SignalObjectAndWait,
        VirtualAllocEx,
        VirtualFreeEx,
        SetPriorityClass,
        lstrlenA,
        lstrlenW,
        lstrcpyA,
        lstrcpynA,
        GlobalHandle,
        PeekConsoleInputW,
        ConnectNamedPipe,
        CreateNamedPipeA,
        CreateNamedPipeW,
        DisconnectNamedPipe,
        FindFirstVolumeW,
        FindNextVolumeW,
        FindVolumeClose,
        GetLogicalDriveStringsA,
        SystemTimeToTzSpecificLocalTime,
        HeapCompact,
        GetConsoleScreenBufferInfo,
        SetConsoleTitleA,
        SetConsoleCursorPosition,
        FillConsoleOutputCharacterA,
        FillConsoleOutputAttribute,
        ExpandEnvironmentStringsA,
        ExpandEnvironmentStringsW,
        VerifyVersionInfoW,
        RaiseFailFastException,
        GetDiskFreeSpaceA,
        GetDiskFreeSpaceW,
        GetVolumeInformationA,
    )
}

/// ADVAPI32: the random-number half of CryptoAPI, and registry stubs.
pub fn resolve_advapi(name: &str) -> Option<ExportAddr> {
    table!(name;
        CryptAcquireContextA,
        CryptAcquireContextW,
        CryptGenRandom,
        CryptReleaseContext,
        RegCloseKey,
        RegOpenKeyExA,
        RegOpenKeyExW,
        RegQueryValueExA,
        RegQueryValueExW,
    )
}

/// WINMM: the multimedia timer basics; there are no MIDI devices.
pub fn resolve_winmm(name: &str) -> Option<ExportAddr> {
    table!(name;
        timeGetTime,
        timeBeginPeriod,
        timeEndPeriod,
        midiOutGetNumDevs,
        midiOutOpen,
        midiOutClose,
        midiOutShortMsg,
        midiOutLongMsg,
        midiOutPrepareHeader,
        midiOutUnprepareHeader,
        midiOutGetDevCapsA,
        midiOutGetErrorTextA,
    )
}

/// Milliseconds since boot (wraps after 49.7 days, as on Windows).
extern "win64" fn timeGetTime() -> u32 {
    (sys::monotonic_ns() / 1_000_000) as u32
}
extern "win64" fn timeBeginPeriod(_ms: u32) -> u32 {
    0 // TIMERR_NOERROR
}
extern "win64" fn timeEndPeriod(_ms: u32) -> u32 {
    0
}
extern "win64" fn midiOutGetNumDevs() -> u32 {
    0
}
const MMSYSERR_BADDEVICEID: u32 = 2;
extern "win64" fn midiOutOpen(out: *mut usize, _dev: u32, _cb: usize, _inst: usize, _flags: u32) -> u32 {
    if !out.is_null() {
        unsafe { *out = 0 };
    }
    MMSYSERR_BADDEVICEID
}
extern "win64" fn midiOutClose(_h: usize) -> u32 {
    MMSYSERR_BADDEVICEID
}
extern "win64" fn midiOutShortMsg(_h: usize, _msg: u32) -> u32 {
    MMSYSERR_BADDEVICEID
}
extern "win64" fn midiOutLongMsg(_h: usize, _hdr: usize, _n: u32) -> u32 {
    MMSYSERR_BADDEVICEID
}
extern "win64" fn midiOutPrepareHeader(_h: usize, _hdr: usize, _n: u32) -> u32 {
    MMSYSERR_BADDEVICEID
}
extern "win64" fn midiOutUnprepareHeader(_h: usize, _hdr: usize, _n: u32) -> u32 {
    MMSYSERR_BADDEVICEID
}
extern "win64" fn midiOutGetDevCapsA(_dev: usize, _caps: usize, _n: u32) -> u32 {
    MMSYSERR_BADDEVICEID
}
unsafe extern "win64" fn midiOutGetErrorTextA(_err: u32, buf: *mut u8, n: u32) -> u32 {
    let msg = b"No MIDI devices.\0";
    if !buf.is_null() && n > 0 {
        let k = (n as usize).min(msg.len());
        std::ptr::copy_nonoverlapping(msg.as_ptr(), buf, k);
        *buf.add(k - 1) = 0;
    }
    0
}

/// WS2_32/WSOCK32: the old blocking name lookups.
pub fn resolve_net(name: &str) -> Option<ExportAddr> {
    table!(name; gethostbyname, gethostbyaddr, getprotobyname, inet_pton)
}

/// USER32 functions that work without a desktop.
pub fn resolve_user32(name: &str) -> Option<ExportAddr> {
    if name == "wsprintfA" {
        return Some(crate::crt::wsprintf_a());
    }
    table!(name; GetKeyboardLayout, GetKeyboardLayoutNameA)
}

/// SHELL32: known folders and command lines.
pub fn resolve_shell32(name: &str) -> Option<ExportAddr> {
    table!(name; SHGetFolderPathA, SHGetSpecialFolderPathA, ShellExecuteA, CommandLineToArgvW)
}

/// SHLWAPI path helpers.
pub fn resolve_shlwapi(name: &str) -> Option<ExportAddr> {
    table!(name; PathIsRelativeA, PathIsRelativeW)
}

// ------------------------------------------------------------------ character sets and handles

/// Only single-byte code pages (UTF-8 and Latin-1) are supported, which have
/// no DBCS lead bytes.
extern "win64" fn IsDBCSLeadByte(_b: u8) -> BOOL {
    FALSE
}
extern "win64" fn IsDBCSLeadByteEx(_cp: u32, _b: u8) -> BOOL {
    FALSE
}
extern "win64" fn GetHandleInformation(_h: Handle, flags: *mut u32) -> BOOL {
    if !flags.is_null() {
        unsafe { *flags = 0 };
    }
    TRUE
}
extern "win64" fn SetHandleInformation(_h: Handle, _mask: u32, _flags: u32) -> BOOL {
    TRUE
}
extern "win64" fn DeviceIoControl(
    _h: Handle,
    _code: u32,
    _in: usize,
    _in_len: u32,
    _out: usize,
    _out_len: u32,
    returned: *mut u32,
    _ov: usize,
) -> BOOL {
    if !returned.is_null() {
        unsafe { *returned = 0 };
    }
    set_error(ERROR_NOT_SUPPORTED);
    FALSE
}
unsafe extern "win64" fn CreateFileMappingA(
    file: Handle,
    _sa: usize,
    protect: u32,
    size_high: u32,
    size_low: u32,
    _name: *const c_char,
) -> Handle {
    crate::files::create_mapping(file, protect, ((size_high as u64) << 32) | size_low as u64)
}
/// Shared mappings reach the file through the page cache anyway.
extern "win64" fn FlushViewOfFile(_addr: usize, _n: usize) -> BOOL {
    TRUE
}
extern "win64" fn AreFileApisANSI() -> BOOL {
    TRUE
}
extern "win64" fn VirtualLock(_addr: usize, _n: usize) -> BOOL {
    TRUE
}
extern "win64" fn VirtualUnlock(_addr: usize, _n: usize) -> BOOL {
    TRUE
}
/// File locks aren't enforced: a title's files are its own.
extern "win64" fn LockFile(_h: Handle, _a: u32, _b: u32, _c: u32, _d: u32) -> BOOL {
    TRUE
}
extern "win64" fn UnlockFile(_h: Handle, _a: u32, _b: u32, _c: u32, _d: u32) -> BOOL {
    TRUE
}
extern "win64" fn LockFileEx(_h: Handle, _flags: u32, _r: u32, _lo: u32, _hi: u32, _ov: usize) -> BOOL {
    TRUE
}
extern "win64" fn UnlockFileEx(_h: Handle, _r: u32, _lo: u32, _hi: u32, _ov: usize) -> BOOL {
    TRUE
}
/// Private heaps share the process heap (HeapAlloc ignores the handle).
extern "win64" fn HeapCreate(_opts: u32, _initial: usize, _max: usize) -> Handle {
    crate::kernel32::PROCESS_HEAP
}
extern "win64" fn HeapDestroy(_h: Handle) -> BOOL {
    TRUE
}
extern "win64" fn HeapValidate(_h: Handle, _flags: u32, _p: usize) -> BOOL {
    TRUE
}
extern "win64" fn SetStdHandle(_which: u32, _h: Handle) -> BOOL {
    TRUE
}
extern "win64" fn GetLargePageMinimum() -> usize {
    0
}
/// JIT code's unwind tables: there's nothing to register them with, so
/// exceptions can't unwind through generated code (as before).
extern "win64" fn RtlAddFunctionTable(_table: usize, _count: u32, _base: u64) -> BOOL {
    TRUE
}
extern "win64" fn RtlDeleteFunctionTable(_table: usize) -> BOOL {
    TRUE
}
/// x86 keeps instruction caches coherent.
extern "win64" fn FlushInstructionCache(_process: Handle, _addr: usize, _n: usize) -> BOOL {
    TRUE
}
/// Affinity isn't applied; the previous mask is "the first CPU".
extern "win64" fn SetThreadAffinityMask(_thread: Handle, _mask: usize) -> usize {
    1
}

/// `GetDiskFreeSpace`: 4 KiB clusters of one 4 KiB sector each, capped at
/// what fits in 32 bits.
unsafe fn disk_clusters(path: String, spc: *mut u32, bps: *mut u32, free: *mut u32, total: *mut u32) -> BOOL {
    let (mut avail, mut all, mut _free) = (0u64, 0u64, 0u64);
    if disk_free(path, &mut avail, &mut all, &mut _free) == FALSE {
        return FALSE;
    }
    for (p, v) in [
        (spc, 1u64),
        (bps, 4096),
        (free, (avail / 4096).min(u32::MAX as u64)),
        (total, (all / 4096).min(u32::MAX as u64)),
    ] {
        if !p.is_null() {
            *p = v as u32;
        }
    }
    TRUE
}
unsafe extern "win64" fn GetDiskFreeSpaceA(
    root: *const c_char,
    spc: *mut u32,
    bps: *mut u32,
    free: *mut u32,
    total: *mut u32,
) -> BOOL {
    disk_clusters(crate::crt::stdio::cstr(root).into_owned(), spc, bps, free, total)
}
unsafe extern "win64" fn GetDiskFreeSpaceW(
    root: *const u16,
    spc: *mut u32,
    bps: *mut u32,
    free: *mut u32,
    total: *mut u32,
) -> BOOL {
    disk_clusters(wstr(root), spc, bps, free, total)
}

/// `VerSetConditionMask`: three condition bits per version field.
extern "win64" fn VerSetConditionMask(mask: u64, type_mask: u32, condition: u8) -> u64 {
    let mut mask = mask;
    for i in 0..8 {
        if type_mask & (1 << i) != 0 {
            mask |= ((condition & 7) as u64) << (i * 3);
        }
    }
    mask
}

// ------------------------------------------------------------------ console

extern "win64" fn GetConsoleMode(_h: Handle, _mode: *mut u32) -> BOOL {
    set_error(ERROR_INVALID_HANDLE); // not a console window
    FALSE
}
extern "win64" fn SetConsoleMode(_h: Handle, _mode: u32) -> BOOL {
    set_error(ERROR_INVALID_HANDLE);
    FALSE
}
extern "win64" fn PeekConsoleInputA(_h: Handle, _buf: usize, _n: u32, read: *mut u32) -> BOOL {
    if !read.is_null() {
        unsafe { *read = 0 };
    }
    set_error(ERROR_INVALID_HANDLE);
    FALSE
}
extern "win64" fn FlushConsoleInputBuffer(_h: Handle) -> BOOL {
    set_error(ERROR_INVALID_HANDLE);
    FALSE
}
extern "win64" fn PeekNamedPipe(_h: Handle, _buf: usize, _n: u32, _read: usize, avail: *mut u32, _left: usize) -> BOOL {
    if !avail.is_null() {
        unsafe { *avail = 0 };
    }
    set_error(ERROR_INVALID_HANDLE);
    FALSE
}
static ERROR_MODE: AtomicU32 = AtomicU32::new(0);
extern "win64" fn SetErrorMode(mode: u32) -> u32 {
    ERROR_MODE.swap(mode, Ordering::Relaxed)
}

// ------------------------------------------------------------------ GlobalAlloc

/// Global memory is fixed: handles are pointers (GMEM_MOVEABLE included).
extern "win64" fn GlobalAlloc(flags: u32, size: usize) -> usize {
    unsafe {
        if flags & 0x40 != 0 {
            sys::calloc(1, size.max(1)) as usize
        } else {
            sys::malloc(size.max(1)) as usize
        }
    }
}
extern "win64" fn GlobalFree(h: usize) -> usize {
    unsafe { sys::free(h as *mut c_void) };
    0
}
extern "win64" fn GlobalLock(h: usize) -> usize {
    h
}
extern "win64" fn GlobalUnlock(_h: usize) -> BOOL {
    TRUE
}
extern "win64" fn GlobalSize(h: usize) -> usize {
    if h == 0 {
        0
    } else {
        unsafe { sys::malloc_usable_size(h as *mut c_void) }
    }
}

// ------------------------------------------------------------------ times

#[repr(C)]
struct Timespec {
    sec: i64,
    nsec: i64,
}
extern "C" {
    fn clock_gettime(clk: i32, ts: *mut Timespec) -> i32;
}
const CLOCK_REALTIME: i32 = 0;
const CLOCK_PROCESS_CPUTIME_ID: i32 = 2;
const CLOCK_THREAD_CPUTIME_ID: i32 = 3;

fn clock_ticks(clk: i32) -> i64 {
    let mut ts = Timespec { sec: 0, nsec: 0 };
    unsafe { clock_gettime(clk, &mut ts) };
    ts.sec * 10_000_000 + ts.nsec / 100
}
fn now_filetime() -> i64 {
    clock_ticks(CLOCK_REALTIME) + EPOCH_DIFF
}
/// When the process started, as a FILETIME (first asked, close enough).
fn start_filetime() -> i64 {
    static START: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *START.get_or_init(now_filetime)
}
unsafe fn put(p: *mut i64, v: i64) {
    if !p.is_null() {
        p.write_unaligned(v);
    }
}
/// User time is the CPU time; kernel time isn't split out.
unsafe extern "win64" fn GetProcessTimes(
    _h: Handle,
    created: *mut i64,
    exited: *mut i64,
    kernel: *mut i64,
    user: *mut i64,
) -> BOOL {
    put(created, start_filetime());
    put(exited, 0);
    put(kernel, 0);
    put(user, clock_ticks(CLOCK_PROCESS_CPUTIME_ID));
    TRUE
}
/// Only the calling thread's CPU time is known; other threads report 0.
unsafe extern "win64" fn GetThreadTimes(
    h: Handle,
    created: *mut i64,
    exited: *mut i64,
    kernel: *mut i64,
    user: *mut i64,
) -> BOOL {
    put(created, start_filetime());
    put(exited, 0);
    put(kernel, 0);
    let current = h == handles::CURRENT_THREAD;
    put(
        user,
        if current {
            clock_ticks(CLOCK_THREAD_CPUTIME_ID)
        } else {
            0
        },
    );
    TRUE
}
unsafe extern "win64" fn GetSystemTimeAdjustment(adj: *mut u32, inc: *mut u32, disabled: *mut BOOL) -> BOOL {
    for p in [adj, inc] {
        if !p.is_null() {
            *p = 156_250; // 15.625 ms, the usual Windows tick
        }
    }
    if !disabled.is_null() {
        *disabled = TRUE;
    }
    TRUE
}
extern "win64" fn SetSystemTime(_st: usize) -> BOOL {
    set_error(ERROR_PRIVILEGE_NOT_HELD);
    FALSE
}

#[repr(C)]
struct HostTm {
    f: [i32; 9],
    gmtoff: i64,
    zone: *const c_char,
}
extern "C" {
    fn localtime_r(t: *const i64, out: *mut HostTm) -> *mut HostTm;
}

/// `TIME_ZONE_INFORMATION` from the host's current offset (no DST rules):
/// Bias at 0, names at 4 and 88 (32 chars), biases at 84 and 168.
unsafe extern "win64" fn GetTimeZoneInformation(out: *mut u8) -> u32 {
    if out.is_null() {
        set_error(ERROR_INVALID_PARAMETER);
        return u32::MAX;
    }
    let now = clock_ticks(CLOCK_REALTIME) / 10_000_000;
    let mut tm = HostTm {
        f: [0; 9],
        gmtoff: 0,
        zone: std::ptr::null(),
    };
    localtime_r(&now, &mut tm);
    std::ptr::write_bytes(out, 0, 172);
    out.cast::<i32>().write_unaligned((-tm.gmtoff / 60) as i32);
    let zone = if tm.zone.is_null() {
        "UTC".to_string()
    } else {
        std::ffi::CStr::from_ptr(tm.zone).to_string_lossy().into_owned()
    };
    for off in [4usize, 88] {
        for (i, c) in zone.encode_utf16().take(31).enumerate() {
            out.add(off + i * 2).cast::<u16>().write_unaligned(c);
        }
    }
    0 // TIME_ZONE_ID_UNKNOWN: no daylight-saving transitions reported
}

// ------------------------------------------------------------------ waitable timers

/// Each timer is an event; a host thread signals it when it's due. Setting
/// or cancelling bumps the timer's generation, which retires older threads.
static TIMERS: Mutex<Option<HashMap<Handle, std::sync::Arc<AtomicU64>>>> = Mutex::new(None);

fn new_timer(manual: bool) -> Handle {
    let h = crate::sync::new_event(manual, false);
    TIMERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(h, std::sync::Arc::new(AtomicU64::new(0)));
    h
}
extern "win64" fn CreateWaitableTimerA(_sa: usize, manual: BOOL, _name: usize) -> Handle {
    new_timer(manual != 0)
}
extern "win64" fn CreateWaitableTimerW(_sa: usize, manual: BOOL, _name: usize) -> Handle {
    new_timer(manual != 0)
}
/// CREATE_WAITABLE_TIMER_MANUAL_RESET = 1.
extern "win64" fn CreateWaitableTimerExW(_sa: usize, _name: usize, flags: u32, _access: u32) -> Handle {
    new_timer(flags & 1 != 0)
}

fn signal(h: Handle, on: bool) -> bool {
    handles::with(h, |o| match o {
        Object::Event { signaled, .. } => {
            *signaled = on;
            true
        }
        _ => false,
    }) == Some(true)
}

/// `SetWaitableTimer(h, due, period_ms, ...)`: a negative due time is
/// relative (100 ns units), a positive one an absolute FILETIME. Completion
/// routines (APCs) aren't supported.
unsafe extern "win64" fn SetWaitableTimer(
    h: Handle,
    due: *const i64,
    period: i32,
    _routine: usize,
    _arg: usize,
    _resume: BOOL,
) -> BOOL {
    let gen = TIMERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|m| m.get(&h).cloned());
    let (Some(gen), false) = (gen, due.is_null()) else {
        set_error(ERROR_INVALID_HANDLE);
        return FALSE;
    };
    let due = due.read_unaligned();
    let delay_ticks = if due < 0 { -due } else { (due - now_filetime()).max(0) };
    let mine = gen.fetch_add(1, Ordering::SeqCst) + 1;
    signal(h, false);
    std::thread::spawn(move || {
        let mut wait = std::time::Duration::from_nanos(delay_ticks as u64 * 100);
        loop {
            std::thread::sleep(wait);
            if gen.load(Ordering::SeqCst) != mine || !signal(h, true) {
                return;
            }
            if period <= 0 {
                return;
            }
            wait = std::time::Duration::from_millis(period as u64);
        }
    });
    TRUE
}
extern "win64" fn CancelWaitableTimer(h: Handle) -> BOOL {
    match TIMERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|m| m.get(&h))
    {
        Some(g) => {
            g.fetch_add(1, Ordering::SeqCst);
            TRUE
        }
        None => {
            set_error(ERROR_INVALID_HANDLE);
            FALSE
        }
    }
}

// ------------------------------------------------------------------ paths, disks and volumes

/// The absolute Windows form of `path`: relative paths are joined to the
/// current directory (as `C:\...`), and `.`/`..` are folded.
fn full_path(path: &str) -> String {
    let p = path.replace('/', "\\");
    let abs = if p.len() >= 2 && p.as_bytes()[1] == b':' {
        p
    } else if p.starts_with('\\') {
        format!("C:{p}")
    } else {
        let cwd = std::env::current_dir()
            .map(|d| d.display().to_string())
            .unwrap_or_default();
        format!("C:{}\\{}", cwd.replace('/', "\\"), p)
    };
    let (drive, rest) = abs.split_at(2);
    let mut parts: Vec<&str> = Vec::new();
    for c in rest.split('\\') {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            c => parts.push(c),
        }
    }
    let trailing = rest.ends_with('\\') && !parts.is_empty();
    let mut out = format!("{drive}\\{}", parts.join("\\"));
    if trailing {
        out.push('\\');
    }
    out
}

/// Copy `s` plus a NUL into `buf` (`cap` units). Returns the length without
/// the NUL, or the size needed with it when `buf` is too small; `file_part`
/// gets the last component.
unsafe fn copy_out<T: Copy>(
    s: &[T],
    sep: T,
    eq: impl Fn(T, T) -> bool,
    zero: T,
    buf: *mut T,
    cap: u32,
    file_part: *mut *mut T,
) -> u32 {
    if buf.is_null() || (cap as usize) <= s.len() {
        return s.len() as u32 + 1;
    }
    std::ptr::copy_nonoverlapping(s.as_ptr(), buf, s.len());
    *buf.add(s.len()) = zero;
    if !file_part.is_null() {
        *file_part = match s.iter().rposition(|&c| eq(c, sep)) {
            Some(i) if i + 1 < s.len() => buf.add(i + 1),
            _ => std::ptr::null_mut(),
        };
    }
    s.len() as u32
}
unsafe extern "win64" fn GetFullPathNameW(path: *const u16, cap: u32, buf: *mut u16, file_part: *mut *mut u16) -> u32 {
    if path.is_null() {
        set_error(ERROR_INVALID_PARAMETER);
        return 0;
    }
    let w: Vec<u16> = full_path(&wstr(path)).encode_utf16().collect();
    copy_out(&w, b'\\' as u16, |a, b| a == b, 0, buf, cap, file_part)
}
unsafe extern "win64" fn GetFullPathNameA(path: *const c_char, cap: u32, buf: *mut u8, file_part: *mut *mut u8) -> u32 {
    if path.is_null() {
        set_error(ERROR_INVALID_PARAMETER);
        return 0;
    }
    let s = full_path(&crate::crt::stdio::cstr(path));
    copy_out(s.as_bytes(), b'\\', |a, b| a == b, 0, buf, cap, file_part)
}

/// "C:\" and "E:\" (the USB drive), as GetLogicalDrives reports.
unsafe extern "win64" fn GetLogicalDriveStringsW(cap: u32, buf: *mut u16) -> u32 {
    let s: Vec<u16> = "C:\\\0E:\\\0\0".encode_utf16().collect();
    let len = s.len() as u32 - 1; // without the final NUL
    if buf.is_null() || cap < s.len() as u32 {
        return s.len() as u32;
    }
    std::ptr::copy_nonoverlapping(s.as_ptr(), buf, s.len());
    len
}

#[repr(C)]
struct Statvfs {
    bsize: u64,
    frsize: u64,
    blocks: u64,
    bfree: u64,
    bavail: u64,
    files: u64,
    ffree: u64,
    favail: u64,
    fsid: u64,
    flag: u64,
    namemax: u64,
    spare: [i32; 6],
}
extern "C" {
    fn statvfs(path: *const c_char, out: *mut Statvfs) -> i32;
}

unsafe fn disk_free(path: String, avail: *mut u64, total: *mut u64, free: *mut u64) -> BOOL {
    let host = if path.is_empty() {
        ".".to_string()
    } else {
        host_path(&path)
    };
    let c = std::ffi::CString::new(host).unwrap_or_default();
    let mut st: Statvfs = std::mem::zeroed();
    if statvfs(c.as_ptr(), &mut st) != 0 {
        set_error(3); // ERROR_PATH_NOT_FOUND
        return FALSE;
    }
    let unit = st.frsize.max(1);
    for (p, v) in [
        (avail, st.bavail * unit),
        (total, st.blocks * unit),
        (free, st.bfree * unit),
    ] {
        if !p.is_null() {
            p.write_unaligned(v);
        }
    }
    TRUE
}
unsafe extern "win64" fn GetDiskFreeSpaceExW(
    path: *const u16,
    avail: *mut u64,
    total: *mut u64,
    free: *mut u64,
) -> BOOL {
    disk_free(wstr(path), avail, total, free)
}
unsafe extern "win64" fn GetDiskFreeSpaceExA(
    path: *const c_char,
    avail: *mut u64,
    total: *mut u64,
    free: *mut u64,
) -> BOOL {
    disk_free(crate::crt::stdio::cstr(path).into_owned(), avail, total, free)
}

unsafe fn put_wide(buf: *mut u16, cap: u32, s: &str) {
    if buf.is_null() || cap == 0 {
        return;
    }
    let w: Vec<u16> = s.encode_utf16().take(cap as usize - 1).collect();
    std::ptr::copy_nonoverlapping(w.as_ptr(), buf, w.len());
    *buf.add(w.len()) = 0;
}
/// `C:` is an NTFS system volume; `E:` a FAT32 USB stick.
unsafe extern "win64" fn GetVolumeInformationW(
    root: *const u16,
    name: *mut u16,
    name_cap: u32,
    serial: *mut u32,
    max_component: *mut u32,
    flags: *mut u32,
    fs_name: *mut u16,
    fs_cap: u32,
) -> BOOL {
    let usb = wstr(root).to_ascii_uppercase().starts_with('E');
    put_wide(name, name_cap, if usb { "USB" } else { "Hematite" });
    put_wide(fs_name, fs_cap, if usb { "FAT32" } else { "NTFS" });
    if !serial.is_null() {
        *serial = if usb { 0x4845_0002 } else { 0x4845_0001 };
    }
    if !max_component.is_null() {
        *max_component = 255;
    }
    if !flags.is_null() {
        *flags = 0x3; // FILE_CASE_SENSITIVE_SEARCH | FILE_CASE_PRESERVED_NAMES
    }
    TRUE
}

unsafe fn put_narrow(buf: *mut u8, cap: u32, s: &str) {
    if buf.is_null() || cap == 0 {
        return;
    }
    let n = s.len().min(cap as usize - 1);
    std::ptr::copy_nonoverlapping(s.as_ptr(), buf, n);
    *buf.add(n) = 0;
}
unsafe extern "win64" fn GetVolumeInformationA(
    root: *const c_char,
    name: *mut u8,
    name_cap: u32,
    serial: *mut u32,
    max_component: *mut u32,
    flags: *mut u32,
    fs_name: *mut u8,
    fs_cap: u32,
) -> BOOL {
    let mut wname = [0u16; 64];
    let mut wfs = [0u16; 16];
    let root: Vec<u16> = crate::crt::stdio::cstr(root)
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    GetVolumeInformationW(
        root.as_ptr(),
        wname.as_mut_ptr(),
        64,
        serial,
        max_component,
        flags,
        wfs.as_mut_ptr(),
        16,
    );
    put_narrow(name, name_cap, &wstr(wname.as_ptr()));
    put_narrow(fs_name, fs_cap, &wstr(wfs.as_ptr()));
    TRUE
}

/// A fixed name: the host's isn't the title's business.
const COMPUTER_NAME: &str = "HEMATITE";
unsafe extern "win64" fn GetComputerNameA(buf: *mut u8, size: *mut u32) -> BOOL {
    if size.is_null() {
        set_error(ERROR_INVALID_PARAMETER);
        return FALSE;
    }
    let n = COMPUTER_NAME.len() as u32;
    if buf.is_null() || *size <= n {
        *size = n + 1;
        set_error(111); // ERROR_BUFFER_OVERFLOW
        return FALSE;
    }
    std::ptr::copy_nonoverlapping(COMPUTER_NAME.as_ptr(), buf, n as usize);
    *buf.add(n as usize) = 0;
    *size = n;
    TRUE
}
unsafe extern "win64" fn GetComputerNameW(buf: *mut u16, size: *mut u32) -> BOOL {
    if size.is_null() {
        set_error(ERROR_INVALID_PARAMETER);
        return FALSE;
    }
    let n = COMPUTER_NAME.len() as u32;
    if buf.is_null() || *size <= n {
        *size = n + 1;
        set_error(111);
        return FALSE;
    }
    put_wide(buf, n + 1, COMPUTER_NAME);
    *size = n;
    TRUE
}

/// Creation, access and write times of an open file.
unsafe extern "win64" fn GetFileTime(h: Handle, created: *mut i64, accessed: *mut i64, written: *mut i64) -> BOOL {
    use std::os::unix::fs::MetadataExt;
    let Some(fd) = crate::files::raw_fd(h) else {
        set_error(ERROR_INVALID_HANDLE);
        return FALSE;
    };
    let f = std::mem::ManuallyDrop::new(<std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(fd));
    let Ok(m) = f.metadata() else {
        set_error(ERROR_INVALID_HANDLE);
        return FALSE;
    };
    let ft = |s: i64, ns: i64| s * 10_000_000 + ns / 100 + EPOCH_DIFF;
    put(created, ft(m.ctime(), m.ctime_nsec()));
    put(accessed, ft(m.atime(), m.atime_nsec()));
    put(written, ft(m.mtime(), m.mtime_nsec()));
    TRUE
}
/// Accepted without changing the host file's times.
extern "win64" fn SetFileTime(_h: Handle, _c: usize, _a: usize, _w: usize) -> BOOL {
    TRUE
}

// ------------------------------------------------------------------ ADVAPI32

unsafe extern "win64" fn CryptAcquireContextA(prov: *mut usize, _c: usize, _p: usize, _t: u32, _f: u32) -> BOOL {
    if !prov.is_null() {
        *prov = 1;
    }
    TRUE
}
unsafe extern "win64" fn CryptAcquireContextW(prov: *mut usize, _c: usize, _p: usize, _t: u32, _f: u32) -> BOOL {
    CryptAcquireContextA(prov, 0, 0, 0, 0)
}
unsafe extern "win64" fn CryptGenRandom(_prov: usize, len: u32, buf: *mut u8) -> BOOL {
    extern "C" {
        fn getrandom(buf: *mut u8, len: usize, flags: u32) -> isize;
    }
    let mut done = 0usize;
    while done < len as usize {
        let n = getrandom(buf.add(done), len as usize - done, 0);
        if n <= 0 {
            return FALSE;
        }
        done += n as usize;
    }
    TRUE
}
extern "win64" fn CryptReleaseContext(_prov: usize, _flags: u32) -> BOOL {
    TRUE
}
/// There's no registry: every key is missing.
extern "win64" fn RegCloseKey(_key: usize) -> i32 {
    0
}
extern "win64" fn RegOpenKeyExA(_key: usize, _sub: usize, _opts: u32, _sam: u32, out: *mut usize) -> i32 {
    if !out.is_null() {
        unsafe { *out = 0 };
    }
    2 // ERROR_FILE_NOT_FOUND
}
extern "win64" fn RegOpenKeyExW(key: usize, sub: usize, opts: u32, sam: u32, out: *mut usize) -> i32 {
    RegOpenKeyExA(key, sub, opts, sam, out)
}
extern "win64" fn RegQueryValueExA(_key: usize, _name: usize, _r: usize, _t: usize, _d: usize, _n: usize) -> i32 {
    2
}
extern "win64" fn RegQueryValueExW(_key: usize, _name: usize, _r: usize, _t: usize, _d: usize, _n: usize) -> i32 {
    2
}

// ------------------------------------------------------------------ gethostbyname

/// Windows `hostent`: name, aliases, type (i16), length (i16), addresses.
#[repr(C)]
struct HostEnt {
    name: *const c_char,
    aliases: *const *const c_char,
    addrtype: i16,
    length: i16,
    addr_list: *const *const u8,
}

/// The storage behind the per-thread `hostent`, kept until the next call.
struct HostEntData {
    ent: HostEnt,
    _name: std::ffi::CString,
    _aliases: Vec<*const c_char>,
    _addrs: Vec<[u8; 4]>,
    _list: Vec<*const u8>,
}

thread_local! {
    static HOSTENT: std::cell::RefCell<Option<Box<HostEntData>>> = const { std::cell::RefCell::new(None) };
}

/// `gethostbyname`: IPv4 addresses from the host's resolver.
unsafe extern "win64" fn gethostbyname(name: *const c_char) -> *const HostEnt {
    use std::net::ToSocketAddrs;
    let host = crate::crt::stdio::cstr(name).into_owned();
    let addrs: Vec<[u8; 4]> = match (host.as_str(), 0u16).to_socket_addrs() {
        Ok(it) => it
            .filter_map(|a| match a.ip() {
                std::net::IpAddr::V4(v4) => Some(v4.octets()),
                _ => None,
            })
            .collect(),
        Err(_) => Vec::new(),
    };
    if addrs.is_empty() {
        crate::net::set_wsa_error(11001); // WSAHOST_NOT_FOUND
        return std::ptr::null();
    }
    let cname = std::ffi::CString::new(host).unwrap_or_default();
    let mut data = Box::new(HostEntData {
        ent: HostEnt {
            name: std::ptr::null(),
            aliases: std::ptr::null(),
            addrtype: 2, // AF_INET
            length: 4,
            addr_list: std::ptr::null(),
        },
        _name: cname,
        _aliases: vec![std::ptr::null()],
        _addrs: addrs,
        _list: Vec::new(),
    });
    let list: Vec<*const u8> = data
        ._addrs
        .iter()
        .map(|a| a.as_ptr())
        .chain(std::iter::once(std::ptr::null()))
        .collect();
    data._list = list;
    data.ent.name = data._name.as_ptr();
    data.ent.aliases = data._aliases.as_ptr();
    data.ent.addr_list = data._list.as_ptr();
    let p: *const HostEnt = &data.ent;
    HOSTENT.with(|h| *h.borrow_mut() = Some(data));
    p
}

// ------------------------------------------------------------------ more kernel32 for cores

extern "win64" fn AllocConsole() -> BOOL {
    TRUE // output already goes to the host's terminal
}

/// The current directory as a Windows path (`C:\...`, or `E:\...` on the USB drive).
fn current_dir_guest() -> String {
    std::env::current_dir()
        .map(|d| crate::storage::guest_path(&d))
        .unwrap_or_else(|_| "C:\\".into())
}
/// Copy-out rule of GetCurrentDirectory: the length without the NUL, or the
/// size needed with it when the buffer is too small.
unsafe extern "win64" fn GetCurrentDirectoryA(cap: u32, buf: *mut u8) -> u32 {
    let s = current_dir_guest();
    if buf.is_null() || (cap as usize) <= s.len() {
        return s.len() as u32 + 1;
    }
    std::ptr::copy_nonoverlapping(s.as_ptr(), buf, s.len());
    *buf.add(s.len()) = 0;
    s.len() as u32
}
unsafe extern "win64" fn GetCurrentDirectoryW(cap: u32, buf: *mut u16) -> u32 {
    let w: Vec<u16> = current_dir_guest().encode_utf16().collect();
    if buf.is_null() || (cap as usize) <= w.len() {
        return w.len() as u32 + 1;
    }
    std::ptr::copy_nonoverlapping(w.as_ptr(), buf, w.len());
    *buf.add(w.len()) = 0;
    w.len() as u32
}
fn set_current_dir(path: &str) -> BOOL {
    match std::env::set_current_dir(host_path(path)) {
        Ok(()) => TRUE,
        Err(_) => {
            set_error(3); // ERROR_PATH_NOT_FOUND
            FALSE
        }
    }
}
unsafe extern "win64" fn SetCurrentDirectoryA(path: *const c_char) -> BOOL {
    set_current_dir(&crate::crt::stdio::cstr(path))
}
unsafe extern "win64" fn SetCurrentDirectoryW(path: *const u16) -> BOOL {
    set_current_dir(&wstr(path))
}

/// Signal one object (event, mutex or semaphore), then wait on another.
unsafe extern "win64" fn SignalObjectAndWait(signal: Handle, wait: Handle, ms: u32, alertable: BOOL) -> u32 {
    let kernel = |n: &str| crate::kernel32::resolve(n).unwrap_or(0);
    // Check the handle to wait on first, so a bad one fails before the
    // signal is committed (and a retry wouldn't signal twice).
    if handles::with(wait, |_| ()).is_none() {
        set_error(ERROR_INVALID_HANDLE);
        return u32::MAX; // WAIT_FAILED
    }
    let tid = handles::current_tid();
    let ok = handles::with(signal, |o| match o {
        Object::Event { signaled, .. } => {
            *signaled = true;
            true
        }
        Object::Mutex { owner, count, .. } if *owner == tid && *count > 0 => {
            *count -= 1;
            if *count == 0 {
                *owner = 0;
            }
            true
        }
        Object::Semaphore { count, max } if *count < *max => {
            *count += 1;
            true
        }
        _ => false,
    });
    if ok != Some(true) {
        set_error(ERROR_INVALID_HANDLE);
        return u32::MAX; // WAIT_FAILED
    }
    let f: unsafe extern "win64" fn(Handle, u32, BOOL) -> u32 = std::mem::transmute(kernel("WaitForSingleObjectEx"));
    f(wait, ms, alertable)
}
/// Only the current process has memory to manage.
unsafe extern "win64" fn VirtualAllocEx(process: Handle, addr: usize, size: usize, kind: u32, protect: u32) -> usize {
    if process != handles::CURRENT_PROCESS {
        set_error(5); // ERROR_ACCESS_DENIED
        return 0;
    }
    let f: unsafe extern "win64" fn(usize, usize, u32, u32) -> usize =
        std::mem::transmute(crate::kernel32::resolve("VirtualAlloc").unwrap_or(0));
    f(addr, size, kind, protect)
}
unsafe extern "win64" fn VirtualFreeEx(process: Handle, addr: usize, size: usize, kind: u32) -> BOOL {
    if process != handles::CURRENT_PROCESS {
        set_error(5);
        return FALSE;
    }
    let f: unsafe extern "win64" fn(usize, usize, u32) -> BOOL =
        std::mem::transmute(crate::kernel32::resolve("VirtualFree").unwrap_or(0));
    f(addr, size, kind)
}
extern "win64" fn SetPriorityClass(_process: Handle, _class: u32) -> BOOL {
    TRUE
}
unsafe extern "win64" fn lstrlenA(s: *const c_char) -> i32 {
    if s.is_null() {
        0
    } else {
        std::ffi::CStr::from_ptr(s).to_bytes().len() as i32
    }
}
unsafe extern "win64" fn lstrlenW(s: *const u16) -> i32 {
    if s.is_null() {
        return 0;
    }
    let mut n = 0;
    while *s.add(n) != 0 {
        n += 1;
    }
    n as i32
}
unsafe extern "win64" fn lstrcpyA(dst: *mut u8, src: *const c_char) -> *mut u8 {
    if dst.is_null() || src.is_null() {
        return std::ptr::null_mut();
    }
    let b = std::ffi::CStr::from_ptr(src).to_bytes_with_nul();
    std::ptr::copy(b.as_ptr(), dst, b.len());
    dst
}
/// Copies at most `n - 1` characters and always terminates.
unsafe extern "win64" fn lstrcpynA(dst: *mut u8, src: *const c_char, n: i32) -> *mut u8 {
    if dst.is_null() || src.is_null() || n <= 0 {
        return dst;
    }
    let b = std::ffi::CStr::from_ptr(src).to_bytes();
    let k = b.len().min(n as usize - 1);
    std::ptr::copy(b.as_ptr(), dst, k);
    *dst.add(k) = 0;
    dst
}
/// Global memory is fixed: a pointer is its own handle.
extern "win64" fn GlobalHandle(p: usize) -> usize {
    p
}
extern "win64" fn PeekConsoleInputW(h: Handle, buf: usize, n: u32, read: *mut u32) -> BOOL {
    PeekConsoleInputA(h, buf, n, read)
}
/// Named pipes aren't supported.
extern "win64" fn ConnectNamedPipe(_h: Handle, _ov: usize) -> BOOL {
    set_error(ERROR_NOT_SUPPORTED);
    FALSE
}
extern "win64" fn CreateNamedPipeA(
    _n: usize,
    _m: u32,
    _p: u32,
    _i: u32,
    _o: u32,
    _in: u32,
    _t: u32,
    _sa: usize,
) -> Handle {
    set_error(ERROR_NOT_SUPPORTED);
    handles::INVALID_HANDLE_VALUE
}
extern "win64" fn CreateNamedPipeW(
    _n: usize,
    _m: u32,
    _p: u32,
    _i: u32,
    _o: u32,
    _in: u32,
    _t: u32,
    _sa: usize,
) -> Handle {
    set_error(ERROR_NOT_SUPPORTED);
    handles::INVALID_HANDLE_VALUE
}
extern "win64" fn DisconnectNamedPipe(_h: Handle) -> BOOL {
    set_error(ERROR_NOT_SUPPORTED);
    FALSE
}
/// Volume GUID paths aren't listed (drives are C: and E:).
extern "win64" fn FindFirstVolumeW(_buf: usize, _n: u32) -> Handle {
    set_error(18); // ERROR_NO_MORE_FILES
    handles::INVALID_HANDLE_VALUE
}
extern "win64" fn FindNextVolumeW(_h: Handle, _buf: usize, _n: u32) -> BOOL {
    set_error(18);
    FALSE
}
extern "win64" fn FindVolumeClose(_h: Handle) -> BOOL {
    TRUE
}
unsafe extern "win64" fn GetLogicalDriveStringsA(cap: u32, buf: *mut u8) -> u32 {
    let s = b"C:\\\0E:\\\0\0";
    if buf.is_null() || (cap as usize) < s.len() {
        return s.len() as u32;
    }
    std::ptr::copy_nonoverlapping(s.as_ptr(), buf, s.len());
    s.len() as u32 - 1
}
/// UTC SYSTEMTIME to local time, with the host's zone rules (a null zone)
/// or the given zone's fixed bias.
unsafe extern "win64" fn SystemTimeToTzSpecificLocalTime(
    tz: *const u8,
    utc: *const [u16; 8],
    out: *mut [u16; 8],
) -> BOOL {
    extern "C" {
        fn timegm(tm: *mut HostTm) -> i64;
        fn gmtime_r(t: *const i64, out: *mut HostTm) -> *mut HostTm;
    }
    if utc.is_null() || out.is_null() {
        set_error(ERROR_INVALID_PARAMETER);
        return FALSE;
    }
    let u = *utc;
    let mut tm = HostTm {
        f: [
            u[6] as i32,
            u[5] as i32,
            u[4] as i32,
            u[3] as i32,
            u[1] as i32 - 1,
            u[0] as i32 - 1900,
            0,
            0,
            0,
        ],
        gmtoff: 0,
        zone: std::ptr::null(),
    };
    let t = timegm(&mut tm);
    let mut local = HostTm {
        f: [0; 9],
        gmtoff: 0,
        zone: std::ptr::null(),
    };
    let ok = if tz.is_null() {
        !localtime_r(&t, &mut local).is_null()
    } else {
        let shifted = t - tz_bias_at(tz, t, u[0] as i64) * 60;
        !gmtime_r(&shifted, &mut local).is_null()
    };
    if !ok {
        set_error(ERROR_INVALID_PARAMETER);
        return FALSE;
    }
    let f = local.f;
    *out = [
        (f[5] + 1900) as u16,
        (f[4] + 1) as u16,
        f[6] as u16,
        f[3] as u16,
        f[2] as u16,
        f[1] as u16,
        f[0] as u16,
        u[7],
    ];
    TRUE
}
/// Days since 1970-01-01 for a proleptic Gregorian date.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// When a TIME_ZONE_INFORMATION transition (a SYSTEMTIME at `at`) happens
/// in `year`, as seconds since 1970 in the zone's clock before the switch.
/// Year 0 means "the n-th (5 = last) weekday of the month".
unsafe fn transition(tz: *const u8, at: usize, year: i64) -> Option<i64> {
    let f = |k: usize| tz.add(at + k * 2).cast::<u16>().read_unaligned() as i64;
    let (y, month, dow, day) = (f(0), f(1), f(2), f(3));
    if month == 0 {
        return None;
    }
    let date = if y != 0 {
        days_from_civil(y, month, day)
    } else {
        let first = days_from_civil(year, month, 1);
        let first_dow = (first + 4).rem_euclid(7); // 1970-01-01 was a Thursday
        let mut d = first + (dow - first_dow).rem_euclid(7) + 7 * (day.clamp(1, 5) - 1);
        let next_month = if month == 12 {
            days_from_civil(year + 1, 1, 1)
        } else {
            days_from_civil(year, month + 1, 1)
        };
        while d >= next_month {
            d -= 7; // "fifth" means the last one
        }
        d
    };
    Some(date * 86_400 + f(4) * 3600 + f(5) * 60 + f(6))
}

/// The bias (minutes, UTC = local + bias) a TIME_ZONE_INFORMATION gives at
/// UTC time `t`: Bias plus DaylightBias inside daylight time, else plus
/// StandardBias. Zones without transitions use the standard bias.
unsafe fn tz_bias_at(tz: *const u8, t: i64, year: i64) -> i64 {
    let i32_at = |o: usize| tz.add(o).cast::<i32>().read_unaligned() as i64;
    let (bias, std_bias, dst_bias) = (i32_at(0), i32_at(84), i32_at(168));
    let (Some(start), Some(end)) = (transition(tz, 152, year), transition(tz, 68, year)) else {
        return bias + std_bias;
    };
    // Daylight time starts by the standard clock and ends by the daylight one.
    let start = start + (bias + std_bias) * 60;
    let end = end + (bias + dst_bias) * 60;
    let daylight = if start < end {
        t >= start && t < end
    } else {
        t >= start || t < end // southern hemisphere: it spans the new year
    };
    bias + if daylight { dst_bias } else { std_bias }
}

extern "win64" fn HeapCompact(_heap: Handle, _flags: u32) -> usize {
    0x10_0000 // the largest free block: an answer, not a promise
}
extern "win64" fn GetConsoleScreenBufferInfo(_h: Handle, _info: usize) -> BOOL {
    set_error(ERROR_INVALID_HANDLE); // not a console window
    FALSE
}
extern "win64" fn SetConsoleTitleA(_t: usize) -> BOOL {
    TRUE
}
extern "win64" fn SetConsoleCursorPosition(_h: Handle, _pos: u32) -> BOOL {
    set_error(ERROR_INVALID_HANDLE);
    FALSE
}
extern "win64" fn FillConsoleOutputCharacterA(_h: Handle, _c: u8, _n: u32, _at: u32, written: *mut u32) -> BOOL {
    if !written.is_null() {
        unsafe { *written = 0 };
    }
    set_error(ERROR_INVALID_HANDLE);
    FALSE
}
extern "win64" fn FillConsoleOutputAttribute(_h: Handle, _a: u16, _n: u32, _at: u32, written: *mut u32) -> BOOL {
    if !written.is_null() {
        unsafe { *written = 0 };
    }
    set_error(ERROR_INVALID_HANDLE);
    FALSE
}
/// %VARIABLES% expand from the process environment (SetEnvironmentVariable,
/// and `_putenv`, which also sets it); unknown ones stay as written.
fn expand_env(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('%') {
            Some(j) => {
                let name = &after[..j];
                match crate::process::env_get(name) {
                    Some(v) => out.push_str(&v),
                    None => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[j + 1..];
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}
/// Returns the size needed including the NUL (in characters).
unsafe extern "win64" fn ExpandEnvironmentStringsA(src: *const c_char, dst: *mut u8, cap: u32) -> u32 {
    let s = expand_env(&crate::crt::stdio::cstr(src));
    let need = s.len() as u32 + 1;
    if !dst.is_null() && cap >= need {
        std::ptr::copy_nonoverlapping(s.as_ptr(), dst, s.len());
        *dst.add(s.len()) = 0;
    }
    need
}
unsafe extern "win64" fn ExpandEnvironmentStringsW(src: *const u16, dst: *mut u16, cap: u32) -> u32 {
    let w: Vec<u16> = expand_env(&wstr(src)).encode_utf16().collect();
    let need = w.len() as u32 + 1;
    if !dst.is_null() && cap >= need {
        std::ptr::copy_nonoverlapping(w.as_ptr(), dst, w.len());
        *dst.add(w.len()) = 0;
    }
    need
}
/// The version GetVersionEx reports: Windows 10 (10.0.19041), NT platform,
/// no service pack, a workstation.
const OS_VERSION: [u64; 4] = [10, 0, 19041, 2];

/// Does `have` meet `want` under VER_* condition `c` (1 equal, 2 greater,
/// 3 greater or equal, 4 less, 5 less or equal)?
fn ver_cmp(have: std::cmp::Ordering, c: u8) -> bool {
    use std::cmp::Ordering::*;
    match c {
        1 => have == Equal,
        2 => have == Greater,
        3 => have != Less,
        4 => have == Less,
        5 => have != Greater,
        _ => false,
    }
}

/// `VerifyVersionInfoW(OSVERSIONINFOEXW*, type mask, condition mask)`:
/// compares against the reported version. Major, minor and service-pack
/// numbers are compared as one version, with the most significant field's
/// condition, as Windows does.
unsafe extern "win64" fn VerifyVersionInfoW(info: *const u8, type_mask: u32, conditions: u64) -> BOOL {
    if info.is_null() || type_mask == 0 {
        set_error(ERROR_INVALID_PARAMETER);
        return FALSE;
    }
    let u32_at = |o: usize| info.add(o).cast::<u32>().read_unaligned() as u64;
    let u16_at = |o: usize| info.add(o).cast::<u16>().read_unaligned() as u64;
    let cond = |bit: u32| ((conditions >> (bit.trailing_zeros() * 3)) & 7) as u8;
    let mut ok = true;
    // VER_MAJORVERSION 2, VER_MINORVERSION 1, VER_SERVICEPACKMAJOR 0x20,
    // VER_SERVICEPACKMINOR 0x10: one combined comparison.
    let fields: [(u32, u64, u64); 4] = [
        (2, u32_at(4), OS_VERSION[0]),
        (1, u32_at(8), OS_VERSION[1]),
        (0x20, u16_at(276), 0),
        (0x10, u16_at(278), 0),
    ];
    if let Some(&(lead, ..)) = fields.iter().find(|f| type_mask & f.0 != 0) {
        let mut order = std::cmp::Ordering::Equal;
        for &(bit, want, have) in &fields {
            if type_mask & bit != 0 && order == std::cmp::Ordering::Equal {
                order = have.cmp(&want);
            }
        }
        ok &= ver_cmp(order, cond(lead));
    }
    if type_mask & 4 != 0 {
        ok &= ver_cmp(OS_VERSION[2].cmp(&u32_at(12)), cond(4)); // VER_BUILDNUMBER
    }
    if type_mask & 8 != 0 {
        ok &= ver_cmp(OS_VERSION[3].cmp(&u32_at(16)), cond(8)); // VER_PLATFORMID
    }
    if type_mask & 0x80 != 0 {
        let product = *info.add(282) as u64; // VER_NT_WORKSTATION is 1
        ok &= ver_cmp(1u64.cmp(&product), cond(0x80));
    }
    if type_mask & 0x40 != 0 {
        // VER_SUITENAME: no suites are installed, so only "or" of nothing
        // or an empty mask passes.
        ok &= u16_at(280) == 0;
    }
    if !ok {
        set_error(1150); // ERROR_OLD_WIN_VERSION
    }
    BOOL::from(ok)
}
extern "win64" fn RaiseFailFastException(_rec: usize, _ctx: usize, _flags: u32) -> ! {
    crate::crt::stdio::flush_all();
    eprintln!("hematite: the title called RaiseFailFastException");
    std::process::exit(0xC000_0409u32 as i32) // STATUS_STACK_BUFFER_OVERRUN, as Windows reports it
}

// ------------------------------------------------------------------ WS2_32 extras

/// No reverse lookups: every address is unknown.
extern "win64" fn gethostbyaddr(_addr: usize, _len: i32, _ty: i32) -> usize {
    crate::net::set_wsa_error(11004); // WSANO_DATA
    0
}

/// Windows `protoent`: name, aliases, protocol number (i16).
#[repr(C)]
struct ProtoEnt {
    name: *const c_char,
    aliases: *const *const c_char,
    proto: i16,
}
unsafe impl Sync for ProtoEnt {}
struct Aliases([*const c_char; 1]);
unsafe impl Sync for Aliases {}
static NO_ALIASES: Aliases = Aliases([std::ptr::null()]);
static TCP: ProtoEnt = ProtoEnt {
    name: c"tcp".as_ptr(),
    aliases: NO_ALIASES.0.as_ptr(),
    proto: 6,
};
static UDP: ProtoEnt = ProtoEnt {
    name: c"udp".as_ptr(),
    aliases: NO_ALIASES.0.as_ptr(),
    proto: 17,
};
static ICMP: ProtoEnt = ProtoEnt {
    name: c"icmp".as_ptr(),
    aliases: NO_ALIASES.0.as_ptr(),
    proto: 1,
};
unsafe extern "win64" fn getprotobyname(name: *const c_char) -> *const ProtoEnt {
    match crate::crt::stdio::cstr(name).to_ascii_lowercase().as_str() {
        "tcp" => &TCP,
        "udp" => &UDP,
        "icmp" => &ICMP,
        _ => {
            crate::net::set_wsa_error(11004);
            std::ptr::null()
        }
    }
}
/// `inet_pton(family, text, out)`: 1 on success, 0 for bad text, -1 for an
/// unknown family (AF_INET 2, AF_INET6 23).
unsafe extern "win64" fn inet_pton(family: i32, src: *const c_char, dst: *mut u8) -> i32 {
    let s = crate::crt::stdio::cstr(src);
    match family {
        2 => match s.parse::<std::net::Ipv4Addr>() {
            Ok(a) => {
                std::ptr::copy_nonoverlapping(a.octets().as_ptr(), dst, 4);
                1
            }
            Err(_) => 0,
        },
        23 => match s.parse::<std::net::Ipv6Addr>() {
            Ok(a) => {
                std::ptr::copy_nonoverlapping(a.octets().as_ptr(), dst, 16);
                1
            }
            Err(_) => 0,
        },
        _ => {
            crate::net::set_wsa_error(10047); // WSAEAFNOSUPPORT
            -1
        }
    }
}

// ------------------------------------------------------------------ USER32, SHELL32, SHLWAPI

/// US English.
extern "win64" fn GetKeyboardLayout(_thread: u32) -> usize {
    0x0409_0409
}
unsafe extern "win64" fn GetKeyboardLayoutNameA(out: *mut u8) -> BOOL {
    if out.is_null() {
        return FALSE;
    }
    std::ptr::copy_nonoverlapping(c"00000409".as_ptr().cast::<u8>(), out, 9);
    TRUE
}

/// `SHGetFolderPath(hwnd, csidl, token, flags, path)`: per-user folders
/// (AppData, Documents, ...) are the title's LocalState, as on an Xbox.
unsafe extern "win64" fn SHGetFolderPathA(_hwnd: usize, csidl: i32, _token: usize, _flags: u32, out: *mut u8) -> i32 {
    if out.is_null() {
        return 0x8007_0057u32 as i32; // E_INVALIDARG
    }
    let _ = csidl; // every per-user folder is LocalState
    let dir = crate::storage::app_folder("LocalState");
    if !dir.is_dir() {
        return 0x8007_0003u32 as i32; // HRESULT_FROM_WIN32(ERROR_PATH_NOT_FOUND)
    }
    put_narrow(out, 260, &crate::storage::guest_path(&dir));
    0
}
unsafe extern "win64" fn SHGetSpecialFolderPathA(_hwnd: usize, out: *mut u8, csidl: i32, _create: BOOL) -> BOOL {
    BOOL::from(SHGetFolderPathA(0, csidl, 0, 0, out) == 0)
}
/// Nothing can be opened on the host's desktop from a title: "file not
/// found" (values above 32 mean success).
extern "win64" fn ShellExecuteA(
    _hwnd: usize,
    _op: usize,
    _file: usize,
    _params: usize,
    _dir: usize,
    _show: i32,
) -> usize {
    2
}
/// Split a command line the way the Windows shell does; the array and its
/// strings are one LocalAlloc block.
unsafe extern "win64" fn CommandLineToArgvW(line: *const u16, argc: *mut i32) -> *mut *mut u16 {
    let text: Vec<u16> = if line.is_null() {
        Vec::new()
    } else {
        wstr(line).encode_utf16().collect()
    };
    let mut args: Vec<Vec<u16>> = Vec::new();
    let (q, bs, sp, tab) = (b'"' as u16, b'\\' as u16, b' ' as u16, b'\t' as u16);
    // The program name: an empty line means this program's path; otherwise
    // it runs to the first space (or between quotes, with no escapes), so
    // a leading space gives an empty first argument.
    let mut i = 0;
    if text.is_empty() {
        let exe = crate::crt::args().first().cloned().unwrap_or_default();
        args.push(exe.encode_utf16().collect());
    } else if text[0] == q {
        i = 1;
        while i < text.len() && text[i] != q {
            i += 1;
        }
        args.push(text[1..i].to_vec());
        i += 1; // past the closing quote
    } else {
        while i < text.len() && text[i] != sp && text[i] != tab {
            i += 1;
        }
        args.push(text[..i].to_vec());
    }
    while i < text.len() {
        while i < text.len() && (text[i] == sp || text[i] == tab) {
            i += 1;
        }
        if i >= text.len() {
            break;
        }
        let mut arg = Vec::new();
        let mut quoted = false;
        while i < text.len() && (quoted || (text[i] != sp && text[i] != tab)) {
            if text[i] == bs {
                let mut n = 0;
                while i < text.len() && text[i] == bs {
                    n += 1;
                    i += 1;
                }
                if i < text.len() && text[i] == q {
                    arg.extend(std::iter::repeat_n(bs, n / 2));
                    if n % 2 == 1 {
                        arg.push(q);
                        i += 1;
                    }
                } else {
                    arg.extend(std::iter::repeat_n(bs, n));
                }
            } else if text[i] == q {
                quoted = !quoted;
                i += 1;
            } else {
                arg.push(text[i]);
                i += 1;
            }
        }
        args.push(arg);
    }
    let ptrs = (args.len() + 1) * 8;
    let chars: usize = args.iter().map(|a| (a.len() + 1) * 2).sum();
    let block = sys::calloc(1, ptrs + chars) as *mut u8;
    if block.is_null() {
        return std::ptr::null_mut();
    }
    let table = block as *mut *mut u16;
    let mut at = block.add(ptrs) as *mut u16;
    for (k, a) in args.iter().enumerate() {
        *table.add(k) = at;
        std::ptr::copy_nonoverlapping(a.as_ptr(), at, a.len());
        at = at.add(a.len() + 1);
    }
    if !argc.is_null() {
        *argc = args.len() as i32;
    }
    table
}
fn is_relative(p: &str) -> bool {
    let b = p.as_bytes();
    !(b.first() == Some(&b'\\') || (b.len() >= 2 && b[1] == b':'))
}
unsafe extern "win64" fn PathIsRelativeA(p: *const c_char) -> BOOL {
    BOOL::from(p.is_null() || is_relative(&crate::crt::stdio::cstr(p)))
}
unsafe extern "win64" fn PathIsRelativeW(p: *const u16) -> BOOL {
    BOOL::from(p.is_null() || is_relative(&wstr(p)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_paths() {
        assert_eq!(full_path("E:\\roms\\..\\saves\\a.srm"), "E:\\saves\\a.srm");
        assert_eq!(full_path("C:/x/./y/"), "C:\\x\\y\\");
        assert!(full_path("rel\\file").starts_with("C:\\"));
        assert!(full_path("rel\\file").ends_with("\\rel\\file"));
    }

    #[test]
    fn command_lines() {
        let line: Vec<u16> = "game.exe \"C:\\My Games\\x.rom\" -v a\\\\\"b\0"
            .encode_utf16()
            .collect();
        let mut argc = 0;
        let argv = unsafe { CommandLineToArgvW(line.as_ptr(), &mut argc) };
        let arg = |k: usize| unsafe { wstr(*argv.add(k)) };
        assert_eq!(argc, 4);
        assert_eq!(arg(0), "game.exe");
        assert_eq!(arg(1), "C:\\My Games\\x.rom");
        assert_eq!(arg(2), "-v");
        assert_eq!(arg(3), "a\\b");
    }

    #[test]
    fn command_line_program_names() {
        let parse = |s: &str| {
            let line: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
            let mut argc = 0;
            let argv = unsafe { CommandLineToArgvW(line.as_ptr(), &mut argc) };
            (0..argc as usize)
                .map(|k| unsafe { wstr(*argv.add(k)) })
                .collect::<Vec<_>>()
        };
        assert_eq!(parse(" game.exe -v"), ["", "game.exe", "-v"]);
        assert_eq!(parse("C:\\a\\b.exe x "), ["C:\\a\\b.exe", "x"]);
        assert_eq!(parse("\"C:\\My Games\\g.exe\"x y"), ["C:\\My Games\\g.exe", "x", "y"]);
        assert_eq!(parse("").len(), 1); // this program's path
    }

    #[test]
    fn inet_text() {
        let mut out = [0u8; 16];
        assert_eq!(unsafe { inet_pton(2, c"10.0.0.7".as_ptr(), out.as_mut_ptr()) }, 1);
        assert_eq!(&out[..4], &[10, 0, 0, 7]);
        assert_eq!(unsafe { inet_pton(2, c"nope".as_ptr(), out.as_mut_ptr()) }, 0);
        assert_eq!(unsafe { inet_pton(23, c"::1".as_ptr(), out.as_mut_ptr()) }, 1);
        assert_eq!(out[15], 1);
        assert_eq!(expand_env("%NOT_SET_HERE%\\x"), "%NOT_SET_HERE%\\x");
        // Variables set with SetEnvironmentVariable expand.
        crate::process::env_set("HEMATITE_TEST_ROMROOT", Some("E:\\roms".into()));
        assert_eq!(expand_env("%HEMATITE_TEST_ROMROOT%\\g.rom"), "E:\\roms\\g.rom");
    }

    #[test]
    fn time_zone_rules() {
        // US Eastern: UTC-5, daylight UTC-4 from the 2nd Sunday of March 02:00
        // to the 1st Sunday of November 02:00.
        let mut tz = [0u8; 172];
        let put = |tz: &mut [u8; 172], o: usize, v: &[u16]| {
            for (k, x) in v.iter().enumerate() {
                tz[o + k * 2..o + k * 2 + 2].copy_from_slice(&x.to_le_bytes());
            }
        };
        tz[0..4].copy_from_slice(&300i32.to_le_bytes());
        put(&mut tz, 68, &[0, 11, 0, 1, 2, 0, 0, 0]); // StandardDate
        put(&mut tz, 152, &[0, 3, 0, 2, 2, 0, 0, 0]); // DaylightDate
        tz[168..172].copy_from_slice(&(-60i32).to_le_bytes());
        let convert = |st: [u16; 8]| {
            let mut out = [0u16; 8];
            assert_eq!(
                unsafe { SystemTimeToTzSpecificLocalTime(tz.as_ptr(), &st, &mut out) },
                TRUE
            );
            out
        };
        // July 1, 2026 12:00 UTC is 08:00 EDT; January 15 12:00 UTC is 07:00 EST.
        assert_eq!(convert([2026, 7, 0, 1, 12, 0, 0, 0])[4], 8);
        assert_eq!(convert([2026, 1, 0, 15, 12, 0, 0, 0])[4], 7);
        // 2026's switches: March 8 07:00 UTC and November 1 06:00 UTC.
        assert_eq!(convert([2026, 3, 0, 8, 6, 59, 0, 0])[4], 1);
        assert_eq!(convert([2026, 3, 0, 8, 7, 0, 0, 0])[4], 3);
        assert_eq!(convert([2026, 11, 0, 1, 5, 59, 0, 0])[4], 1);
        assert_eq!(convert([2026, 11, 0, 1, 6, 0, 0, 0])[4], 1);
        // No transitions: a fixed bias.
        let mut fixed = [0u8; 172];
        fixed[0..4].copy_from_slice(&(-60i32).to_le_bytes()); // UTC+1
        let mut out = [0u16; 8];
        unsafe { SystemTimeToTzSpecificLocalTime(fixed.as_ptr(), &[2026, 7, 0, 1, 12, 0, 0, 0], &mut out) };
        assert_eq!(out[4], 13);
    }

    #[test]
    fn version_checks() {
        let mut info = [0u8; 284];
        let set = |info: &mut [u8; 284], o: usize, v: u32| info[o..o + 4].copy_from_slice(&v.to_le_bytes());
        set(&mut info, 4, 6); // Windows 7: 6.1
        set(&mut info, 8, 1);
        // major/minor >= 6.1: true on Windows 10.
        let ge = VerSetConditionMask(VerSetConditionMask(0, 2, 3), 1, 3);
        assert_eq!(unsafe { VerifyVersionInfoW(info.as_ptr(), 3, ge) }, TRUE);
        // major/minor == 6.1: false.
        let eq = VerSetConditionMask(VerSetConditionMask(0, 2, 1), 1, 1);
        assert_eq!(unsafe { VerifyVersionInfoW(info.as_ptr(), 3, eq) }, FALSE);
        // Product type == VER_NT_SERVER (3): false on a workstation.
        info[282] = 3;
        assert_eq!(
            unsafe { VerifyVersionInfoW(info.as_ptr(), 0x80, VerSetConditionMask(0, 0x80, 1)) },
            FALSE
        );
        info[282] = 1;
        assert_eq!(
            unsafe { VerifyVersionInfoW(info.as_ptr(), 0x80, VerSetConditionMask(0, 0x80, 1)) },
            TRUE
        );
    }

    #[test]
    fn condition_mask() {
        // VER_MAJORVERSION (2) with VER_GREATER_EQUAL (3): bits 3..6.
        assert_eq!(VerSetConditionMask(0, 2, 3), 3 << 3);
    }

    #[test]
    fn timer_fires() {
        let h = new_timer(true);
        let due = -100_000i64; // 10 ms from now
        assert_eq!(unsafe { SetWaitableTimer(h, &due, 0, 0, 0, FALSE) }, TRUE);
        let start = std::time::Instant::now();
        let fired = loop {
            let on = handles::with(h, |o| matches!(o, Object::Event { signaled: true, .. })).unwrap();
            if on || start.elapsed() > std::time::Duration::from_secs(2) {
                break on;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        };
        assert!(fired);
    }
}
