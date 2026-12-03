// SPDX-License-Identifier: GPL-3.0-or-later
//! The Microsoft C runtime: `msvcrt.dll`, `ucrtbase.dll` and the
//! `api-ms-win-crt-*` API sets, plus `vcruntime140*.dll`.
//!
//! UWP titles link the Universal CRT; mingw-built homebrew links msvcrt.
//! Both are served from the same implementation, keyed by export name.

#![allow(non_snake_case, non_upper_case_globals, clippy::missing_safety_doc)]

pub mod format;
mod posix;
mod scanf;
pub mod stdio;
mod time;
mod variadic;

use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CString};
use std::sync::{Mutex, OnceLock};

use format::Args;
use time::{_gmtime64, _gmtime64_s, _localtime32, _localtime64, _localtime64_s, _mkgmtime64, _mktime64};
use variadic::variadic;

use crate::ExportAddr;

// ------------------------------------------------------------------ libc

pub(crate) mod libc {
    use std::ffi::{c_char, c_int, c_long, c_void};
    extern "C" {
        pub fn malloc(n: usize) -> *mut c_void;
        pub fn calloc(n: usize, s: usize) -> *mut c_void;
        pub fn realloc(p: *mut c_void, n: usize) -> *mut c_void;
        pub fn free(p: *mut c_void);
        pub fn malloc_usable_size(p: *mut c_void) -> usize;
        pub fn posix_memalign(out: *mut *mut c_void, align: usize, n: usize) -> c_int;
        pub fn memcpy(d: *mut c_void, s: *const c_void, n: usize) -> *mut c_void;
        pub fn memmove(d: *mut c_void, s: *const c_void, n: usize) -> *mut c_void;
        pub fn memset(d: *mut c_void, c: c_int, n: usize) -> *mut c_void;
        pub fn memcmp(a: *const c_void, b: *const c_void, n: usize) -> c_int;
        pub fn memchr(s: *const c_void, c: c_int, n: usize) -> *mut c_void;
        pub fn strlen(s: *const c_char) -> usize;
        pub fn strnlen(s: *const c_char, n: usize) -> usize;
        pub fn strcmp(a: *const c_char, b: *const c_char) -> c_int;
        pub fn strncmp(a: *const c_char, b: *const c_char, n: usize) -> c_int;
        pub fn strcasecmp(a: *const c_char, b: *const c_char) -> c_int;
        pub fn strncasecmp(a: *const c_char, b: *const c_char, n: usize) -> c_int;
        pub fn strcpy(d: *mut c_char, s: *const c_char) -> *mut c_char;
        pub fn strncpy(d: *mut c_char, s: *const c_char, n: usize) -> *mut c_char;
        pub fn strcat(d: *mut c_char, s: *const c_char) -> *mut c_char;
        pub fn strncat(d: *mut c_char, s: *const c_char, n: usize) -> *mut c_char;
        pub fn strchr(s: *const c_char, c: c_int) -> *mut c_char;
        pub fn strrchr(s: *const c_char, c: c_int) -> *mut c_char;
        pub fn strstr(h: *const c_char, n: *const c_char) -> *mut c_char;
        pub fn strspn(s: *const c_char, a: *const c_char) -> usize;
        pub fn strcspn(s: *const c_char, r: *const c_char) -> usize;
        pub fn strpbrk(s: *const c_char, a: *const c_char) -> *mut c_char;
        pub fn strdup(s: *const c_char) -> *mut c_char;
        pub fn strtol(s: *const c_char, end: *mut *mut c_char, base: c_int) -> c_long;
        pub fn strtoll(s: *const c_char, end: *mut *mut c_char, base: c_int) -> i64;
        pub fn strtoull(s: *const c_char, end: *mut *mut c_char, base: c_int) -> u64;
        pub fn strtod(s: *const c_char, end: *mut *mut c_char) -> f64;
        pub fn strtof(s: *const c_char, end: *mut *mut c_char) -> f32;
        pub fn unlink(p: *const c_char) -> c_int;
        pub fn rename(a: *const c_char, b: *const c_char) -> c_int;
        pub fn time(t: *mut i64) -> i64;
        pub fn __errno_location() -> *mut c_int;
    }
}

// ------------------------------------------------------------------ export table

pub fn resolve(name: &str) -> Option<ExportAddr> {
    if let Some(a) = crate::cxx::resolve(name).or_else(|| posix::resolve(name)) {
        return Some(a);
    }
    macro_rules! table {
        ($($f:ident),* $(,)?) => {
            match name {
                $(stringify!($f) => return Some($f as *const () as usize),)*
                _ => {}
            }
        };
    }
    table!(
        // startup / process
        __set_app_type,
        _set_app_type,
        __setusermatherr,
        __getmainargs,
        __wgetmainargs,
        _initterm,
        _initterm_e,
        _amsg_exit,
        _cexit,
        _c_exit,
        exit,
        _exit,
        atexit,
        _onexit,
        _crt_atexit,
        _lock,
        _unlock,
        signal,
        _assert,
        _wassert,
        _beginthreadex,
        _endthreadex,
        _setmode,
        _read,
        _write,
        _errno,
        __p___argc,
        __p___argv,
        __p___wargv,
        _configure_narrow_argv,
        _configure_wide_argv,
        _initialize_narrow_environment,
        _initialize_wide_environment,
        _get_initial_narrow_environment,
        _register_onexit_function,
        _initialize_onexit_table,
        _execute_onexit_table,
        _seh_filter_exe,
        _seh_filter_dll,
        __p__commode,
        __p__fmode,
        _set_fmode,
        _configthreadlocale,
        _set_new_mode,
        _register_thread_local_exe_atexit_callback,
        terminate,
        _invalid_parameter_noinfo,
        _invalid_parameter_noinfo_noreturn,
        __iob_func,
        __acrt_iob_func,
        _crt_at_quick_exit,
        _cexit,
        __std_terminate,
        // locale
        ___lc_codepage_func,
        ___mb_cur_max_func,
        localeconv,
        setlocale,
        _create_locale,
        _free_locale,
        // stdio
        fopen,
        _wfopen,
        fopen_s,
        fclose,
        fflush,
        fputc,
        putc,
        _fputc_nolock,
        putchar,
        fputs,
        puts,
        fwrite,
        fread,
        fgets,
        fgetc,
        getc,
        ungetc,
        feof,
        ferror,
        clearerr,
        fseek,
        _fseeki64,
        ftell,
        _ftelli64,
        rewind,
        setvbuf,
        remove,
        _unlink,
        rename,
        vfprintf,
        vprintf,
        vsprintf,
        vsnprintf,
        _vsnprintf,
        _vscprintf,
        __stdio_common_vfprintf,
        __stdio_common_vsprintf,
        _fileno,
        fileno,
        // strings
        memcpy,
        memmove,
        memset,
        memcmp,
        memchr,
        strlen,
        strnlen,
        strcmp,
        strncmp,
        strcpy,
        strncpy,
        strcat,
        strncat,
        strchr,
        strrchr,
        strstr,
        strspn,
        strcspn,
        strpbrk,
        strdup,
        _strdup,
        _stricmp,
        _strnicmp,
        _strcmpi,
        wcslen,
        wcscmp,
        wcscpy,
        wcschr,
        tolower,
        toupper,
        isalpha,
        isdigit,
        isspace,
        isalnum,
        isupper,
        islower,
        isxdigit,
        isprint,
        ispunct,
        atoi,
        atol,
        atoll,
        strtol,
        strtoul,
        strtoll,
        strtoull,
        _strtoi64,
        _strtoui64,
        strtod,
        strtof,
        atof,
        strerror,
        getenv,
        qsort,
        strtok,
        strtok_s,
        strcpy_s,
        strncpy_s,
        strcat_s,
        wcscpy_s,
        wcscat_s,
        _wcsdup,
        isgraph,
        iscntrl,
        _itoa_s,
        _itoa,
        mbstowcs,
        wcstombs,
        _callnewh,
        _fpclass,
        rand,
        srand,
        _wfullpath,
        _fullpath,
        _get_narrow_winmain_command_line,
        _lseek,
        _fstat64,
        _fstat64i32,
        _isatty,
        _isctype,
        bsearch,
        _lseeki64,
        _open_osfhandle,
        _get_osfhandle,
        _chsize,
        _chsize_s,
        _fdopen,
        _wfsopen,
        _fsopen,
        __stdio_common_vsprintf_s,
        __stdio_common_vsscanf,
        vsscanf,
        // memory
        malloc,
        calloc,
        realloc,
        free,
        _msize,
        _aligned_malloc,
        _aligned_free,
        _recalloc,
        // math
        sqrt,
        sin,
        cos,
        tan,
        asin,
        acos,
        atan,
        atan2,
        pow,
        exp,
        log,
        log10,
        log2,
        floor,
        ceil,
        fabs,
        fmod,
        ldexp,
        round,
        trunc,
        sqrtf,
        sinf,
        cosf,
        tanf,
        atan2f,
        powf,
        expf,
        logf,
        floorf,
        ceilf,
        fabsf,
        fmodf,
        roundf,
        // time
        time,
        _time64,
        _localtime64,
        _localtime32,
        _localtime64_s,
        _gmtime64,
        _gmtime64_s,
        _mktime64,
        _mkgmtime64,
        _time32,
        clock,
    );
    // Data exports: the IAT gets the variable's address.
    match name {
        "__initenv" => Some(std::ptr::addr_of!(INITENV) as usize),
        "__argv" => Some(__p___argv() as usize),
        "__argc" => Some(__p___argc() as usize),
        "_scprintf" => Some(_scprintf_thunk as *const () as usize),
        "_commode" => Some(std::ptr::addr_of!(COMMODE) as usize),
        "_fmode" => Some(std::ptr::addr_of!(FMODE) as usize),
        "_iob" => Some(stdio::iob_base()),
        "abort" => Some(crate::seh::abort_export()),
        "__C_specific_handler" => Some(crate::seh::c_specific_handler as *const () as usize),
        "_setjmp" | "__intrinsic_setjmp" => Some(hematite_crt_setjmp as *const () as usize),
        "longjmp" => Some(hematite_crt_longjmp as *const () as usize),
        "strftime" => Some(time::crt_strftime as *const () as usize),
        "localtime" => Some(time::_localtime64 as *const () as usize),
        "gmtime" => Some(time::_gmtime64 as *const () as usize),
        "mktime" => Some(time::_mktime64 as *const () as usize),
        "sscanf" => Some(hematite_crt_sscanf as *const () as usize),
        "sscanf_s" => Some(hematite_crt_sscanf_s as *const () as usize),
        "printf" => Some(printf_thunk as *const () as usize),
        "fprintf" => Some(fprintf_thunk as *const () as usize),
        "sprintf" => Some(sprintf_thunk as *const () as usize),
        "snprintf" => Some(snprintf_thunk as *const () as usize),
        "_snprintf" => Some(_snprintf_thunk as *const () as usize),
        _ => None,
    }
}

// ------------------------------------------------------------------ process & startup

static mut INITENV: *mut *mut c_char = std::ptr::null_mut();
static mut COMMODE: i32 = 0;
static mut FMODE: i32 = 0;

thread_local! {
    static ERRNO: Cell<i32> = const { Cell::new(0) };
}

pub fn set_errno(e: i32) {
    ERRNO.with(|c| c.set(e));
}

/// The guest's current errno.
fn _errno_value() -> i32 {
    ERRNO.with(|c| c.get())
}

static ARGS: OnceLock<Vec<String>> = OnceLock::new();

/// Set the guest's command line (argv[0] first). Call before running the title.
pub fn set_args(args: Vec<String>) {
    let _ = ARGS.set(args);
}

pub fn args() -> &'static [String] {
    ARGS.get().map(Vec::as_slice).unwrap_or(&[])
}

struct Argv {
    argc: i32,
    argv: *mut *mut c_char,
    wargv: *mut *mut u16,
    envp: *mut *mut c_char,
}
unsafe impl Send for Argv {}
unsafe impl Sync for Argv {}

fn argv() -> &'static Argv {
    static A: OnceLock<Argv> = OnceLock::new();
    A.get_or_init(|| {
        let mut list: Vec<String> = args().to_vec();
        if list.is_empty() {
            list.push("title.exe".into());
        }
        let narrow: Vec<*mut c_char> = list
            .iter()
            .map(|s| CString::new(s.as_str()).unwrap_or_default().into_raw())
            .chain(std::iter::once(std::ptr::null_mut()))
            .collect();
        let wide: Vec<*mut u16> = list
            .iter()
            .map(|s| Box::leak(s.encode_utf16().chain([0]).collect::<Vec<_>>().into_boxed_slice()).as_mut_ptr())
            .chain(std::iter::once(std::ptr::null_mut()))
            .collect();
        let env: Vec<*mut c_char> = vec![std::ptr::null_mut()];
        Argv {
            argc: list.len() as i32,
            argv: Box::leak(narrow.into_boxed_slice()).as_mut_ptr(),
            wargv: Box::leak(wide.into_boxed_slice()).as_mut_ptr(),
            envp: Box::leak(env.into_boxed_slice()).as_mut_ptr(),
        }
    })
}

/// (argc, wide argv) for other runtimes (C++/CX's GetCmdArguments).
pub(crate) fn wide_argv() -> (i32, *mut *mut u16) {
    let a = argv();
    (a.argc, a.wargv)
}

static mut ARGC_VAR: i32 = 0;
static mut ARGV_VAR: *mut *mut c_char = std::ptr::null_mut();
static mut WARGV_VAR: *mut *mut u16 = std::ptr::null_mut();

extern "win64" fn __set_app_type(_t: i32) {}
extern "win64" fn _set_app_type(_t: i32) {}
extern "win64" fn __setusermatherr(_f: usize) {}
extern "win64" fn _set_new_mode(_m: i32) -> i32 {
    0
}
extern "win64" fn _configthreadlocale(_m: i32) -> i32 {
    0
}
extern "win64" fn _set_fmode(m: i32) -> i32 {
    unsafe { FMODE = m };
    0
}
extern "win64" fn __p__commode() -> *mut i32 {
    std::ptr::addr_of_mut!(COMMODE)
}
extern "win64" fn __p__fmode() -> *mut i32 {
    std::ptr::addr_of_mut!(FMODE)
}

unsafe extern "win64" fn __getmainargs(
    argc: *mut i32,
    argvp: *mut *mut *mut c_char,
    envp: *mut *mut *mut c_char,
    _expand: i32,
    _startup: *mut c_void,
) -> i32 {
    let a = argv();
    *argc = a.argc;
    *argvp = a.argv;
    *envp = a.envp;
    INITENV = a.envp;
    0
}

unsafe extern "win64" fn __wgetmainargs(
    argc: *mut i32,
    argvp: *mut *mut *mut u16,
    envp: *mut *mut *mut u16,
    _expand: i32,
    _startup: *mut c_void,
) -> i32 {
    static EMPTY: [usize; 1] = [0];
    let a = argv();
    *argc = a.argc;
    *argvp = a.wargv;
    *envp = EMPTY.as_ptr() as *mut *mut u16;
    0
}

extern "win64" fn _configure_narrow_argv(_mode: i32) -> i32 {
    let a = argv();
    unsafe {
        ARGC_VAR = a.argc;
        ARGV_VAR = a.argv;
    }
    0
}
extern "win64" fn _configure_wide_argv(_mode: i32) -> i32 {
    let a = argv();
    unsafe {
        ARGC_VAR = a.argc;
        WARGV_VAR = a.wargv;
    }
    0
}
extern "win64" fn __p___argc() -> *mut i32 {
    _configure_narrow_argv(0);
    std::ptr::addr_of_mut!(ARGC_VAR)
}
extern "win64" fn __p___argv() -> *mut *mut *mut c_char {
    _configure_narrow_argv(0);
    std::ptr::addr_of_mut!(ARGV_VAR)
}
extern "win64" fn __p___wargv() -> *mut *mut *mut u16 {
    _configure_wide_argv(0);
    std::ptr::addr_of_mut!(WARGV_VAR)
}
extern "win64" fn _initialize_narrow_environment() -> i32 {
    unsafe { INITENV = argv().envp };
    0
}
extern "win64" fn _initialize_wide_environment() -> i32 {
    0
}
extern "win64" fn _get_initial_narrow_environment() -> *mut *mut c_char {
    argv().envp
}

type GuestFn = extern "win64" fn();
type GuestFnInt = extern "win64" fn() -> i32;

unsafe extern "win64" fn _initterm(begin: *const usize, end: *const usize) {
    let mut p = begin;
    while p < end {
        if *p != 0 {
            let f: GuestFn = std::mem::transmute(*p);
            f();
        }
        p = p.add(1);
    }
}

unsafe extern "win64" fn _initterm_e(begin: *const usize, end: *const usize) -> i32 {
    let mut p = begin;
    while p < end {
        if *p != 0 {
            let f: GuestFnInt = std::mem::transmute(*p);
            let r = f();
            if r != 0 {
                return r;
            }
        }
        p = p.add(1);
    }
    0
}

static AT_EXIT: Mutex<Vec<usize>> = Mutex::new(Vec::new());

fn run_atexit() {
    loop {
        let f = AT_EXIT.lock().unwrap_or_else(|e| e.into_inner()).pop();
        match f {
            Some(f) => {
                let f: GuestFn = unsafe { std::mem::transmute(f) };
                f();
            }
            None => break,
        }
    }
}

/// Called by `exit` and `ExitProcess`: run handlers, flush, leave.
pub fn process_exit(code: i32) -> ! {
    run_atexit();
    stdio::flush_all();
    std::process::exit(code)
}

extern "win64" fn atexit(f: usize) -> i32 {
    AT_EXIT.lock().unwrap_or_else(|e| e.into_inner()).push(f);
    0
}
extern "win64" fn _crt_atexit(f: usize) -> i32 {
    atexit(f)
}
extern "win64" fn _crt_at_quick_exit(_f: usize) -> i32 {
    0
}
extern "win64" fn _onexit(f: usize) -> usize {
    atexit(f);
    f
}
extern "win64" fn _register_thread_local_exe_atexit_callback(_f: usize) {}

/// `_onexit_table_t { first, last, end }` (UCRT).
#[repr(C)]
struct OnexitTable {
    first: *mut usize,
    last: *mut usize,
    end: *mut usize,
}

unsafe extern "win64" fn _initialize_onexit_table(t: *mut OnexitTable) -> i32 {
    if t.is_null() {
        return -1;
    }
    (*t).first = std::ptr::null_mut();
    (*t).last = std::ptr::null_mut();
    (*t).end = std::ptr::null_mut();
    0
}

unsafe extern "win64" fn _register_onexit_function(t: *mut OnexitTable, f: usize) -> i32 {
    if t.is_null() {
        return -1;
    }
    let t = &mut *t;
    let len = if t.first.is_null() {
        0
    } else {
        t.last.offset_from(t.first) as usize
    };
    let cap = if t.first.is_null() {
        0
    } else {
        t.end.offset_from(t.first) as usize
    };
    if len == cap {
        let new_cap = (cap * 2).max(8);
        let p = libc::realloc(t.first.cast(), new_cap * 8) as *mut usize;
        if p.is_null() {
            return -1;
        }
        t.first = p;
        t.end = p.add(new_cap);
    }
    *t.first.add(len) = f;
    t.last = t.first.add(len + 1);
    0
}

unsafe extern "win64" fn _execute_onexit_table(t: *mut OnexitTable) -> i32 {
    if t.is_null() || (*t).first.is_null() {
        return 0;
    }
    let t = &mut *t;
    while t.last > t.first {
        t.last = t.last.sub(1);
        let f: GuestFn = std::mem::transmute(*t.last);
        f();
    }
    0
}

extern "win64" fn exit(code: i32) -> ! {
    process_exit(code)
}
extern "win64" fn _exit(code: i32) -> ! {
    stdio::flush_all();
    std::process::exit(code)
}
extern "win64" fn _cexit() {
    run_atexit();
    stdio::flush_all();
}
extern "win64" fn _c_exit() {
    stdio::flush_all();
}
extern "win64" fn _amsg_exit(code: i32) -> ! {
    eprintln!("hematite: guest runtime error R60{code:02}");
    _exit(255)
}
extern "win64" fn terminate() -> ! {
    eprintln!("hematite: guest called terminate()");
    _exit(3)
}
extern "win64" fn __std_terminate() -> ! {
    terminate()
}
extern "win64" fn _invalid_parameter_noinfo() {
    eprintln!("hematite: guest CRT reported an invalid parameter");
}
extern "win64" fn _invalid_parameter_noinfo_noreturn() -> ! {
    eprintln!("hematite: guest CRT reported an invalid parameter");
    _exit(0xc000_0417u32 as i32)
}

/// The CRT's lock table (`_lock(n)`), backed by recursive critical sections.
static CRT_LOCKS: [u8; 64] = [0; 64];
extern "win64" fn _lock(n: i32) {
    crate::handles::crit_enter(CRT_LOCKS.as_ptr() as usize + (n as usize & 63), false);
}
extern "win64" fn _unlock(n: i32) {
    crate::handles::crit_leave(CRT_LOCKS.as_ptr() as usize + (n as usize & 63));
}

extern "win64" fn _seh_filter_dll(code: u32, ptrs: usize) -> i32 {
    _seh_filter_exe(code, ptrs)
}
extern "win64" fn _seh_filter_exe(_code: u32, _ptrs: usize) -> i32 {
    0 // EXCEPTION_CONTINUE_SEARCH
}

extern "win64" fn signal(_sig: i32, _handler: usize) -> usize {
    0 // SIG_DFL
}

extern "win64" fn _errno() -> *mut i32 {
    ERRNO.with(|c| c.as_ptr())
}

/// Copy the host errno into the guest's after a libc call.
pub(super) fn sync_errno() {
    set_errno(from_host_errno(unsafe { *libc::__errno_location() }));
}

/// Linux errno values to MSVC's: they agree below 35 (EDOM, ERANGE and
/// lower); above, MSVC has its own numbers, including its POSIX
/// supplement (100+) for sockets.
pub fn from_host_errno(e: i32) -> i32 {
    match e {
        0..=34 => e,
        35 => 36,   // EDEADLK
        36 => 38,   // ENAMETOOLONG
        37 => 39,   // ENOLCK
        38 => 40,   // ENOSYS
        39 => 41,   // ENOTEMPTY
        84 => 42,   // EILSEQ
        75 => 132,  // EOVERFLOW
        95 => 130,  // EOPNOTSUPP
        97 => 102,  // EAFNOSUPPORT
        98 => 100,  // EADDRINUSE
        99 => 101,  // EADDRNOTAVAIL
        103 => 106, // ECONNABORTED
        104 => 108, // ECONNRESET
        106 => 113, // EISCONN
        107 => 126, // ENOTCONN
        110 => 138, // ETIMEDOUT
        111 => 107, // ECONNREFUSED
        114 => 103, // EALREADY
        115 => 112, // EINPROGRESS
        125 => 105, // ECANCELED
        _ => 22,    // EINVAL: no MSVC equivalent
    }
}

/// MSVC errno values back to Linux's (for messages from the host libc).
fn to_host_errno(e: i32) -> i32 {
    match e {
        0..=34 => e,
        36 => 35,
        38 => 36,
        39 => 37,
        40 => 38,
        41 => 39,
        42 => 84,
        132 => 75,
        130 => 95,
        102 => 97,
        100 => 98,
        101 => 99,
        106 => 103,
        108 => 104,
        113 => 106,
        126 => 107,
        138 => 110,
        107 => 111,
        103 => 114,
        112 => 115,
        105 => 125,
        _ => e,
    }
}

// ------------------------------------------------------------------ locale

extern "win64" fn ___lc_codepage_func() -> u32 {
    0
}
extern "win64" fn ___mb_cur_max_func() -> i32 {
    1
}

extern "win64" fn localeconv() -> *mut c_void {
    struct Lconv(*mut c_void);
    unsafe impl Send for Lconv {}
    unsafe impl Sync for Lconv {}
    static L: OnceLock<Lconv> = OnceLock::new();
    L.get_or_init(|| {
        // struct lconv: decimal_point, thousands_sep, grouping, ... (all pointers first).
        let block = Box::leak(vec![0usize; 32].into_boxed_slice());
        block[0] = c".".as_ptr() as usize;
        block[1] = c"".as_ptr() as usize;
        block[2] = c"".as_ptr() as usize;
        for slot in block.iter_mut().take(10).skip(3) {
            *slot = c"".as_ptr() as usize;
        }
        Lconv(block.as_mut_ptr().cast())
    })
    .0
}

extern "win64" fn setlocale(_cat: i32, _locale: *const c_char) -> *const c_char {
    c"C".as_ptr()
}
extern "win64" fn _create_locale(_cat: i32, _locale: *const c_char) -> usize {
    1
}
extern "win64" fn _free_locale(_l: usize) {}

// ------------------------------------------------------------------ stdio

extern "win64" fn __iob_func() -> usize {
    stdio::iob_base()
}
extern "win64" fn __acrt_iob_func(i: u32) -> usize {
    stdio::iob_base() + (i as usize).min(2) * stdio::FILE_SIZE
}

unsafe extern "win64" fn fopen(path: *const c_char, mode: *const c_char) -> usize {
    stdio::open(&stdio::cstr(path), &stdio::cstr(mode))
}
unsafe extern "win64" fn _wfopen(path: *const u16, mode: *const u16) -> usize {
    stdio::open(&stdio::wstr(path), &stdio::wstr(mode))
}
unsafe extern "win64" fn fopen_s(out: *mut usize, path: *const c_char, mode: *const c_char) -> i32 {
    let f = fopen(path, mode);
    if !out.is_null() {
        *out = f;
    }
    if f == 0 {
        ERRNO.with(|c| c.get())
    } else {
        0
    }
}
extern "win64" fn fclose(fp: usize) -> i32 {
    if stdio::close(fp) {
        0
    } else {
        -1
    }
}
extern "win64" fn fflush(fp: usize) -> i32 {
    if fp == 0 {
        stdio::flush_all();
        return 0;
    }
    stdio::with_stream(fp, -1, |s| if s.flush() { 0 } else { -1 })
}
extern "win64" fn fputc(c: i32, fp: usize) -> i32 {
    stdio::with_stream(fp, -1, |s| if s.write_all(&[c as u8]) { c & 0xff } else { -1 })
}
extern "win64" fn putc(c: i32, fp: usize) -> i32 {
    fputc(c, fp)
}
extern "win64" fn _fputc_nolock(c: i32, fp: usize) -> i32 {
    fputc(c, fp)
}
extern "win64" fn putchar(c: i32) -> i32 {
    fputc(c, stdio::stdout_fp())
}
unsafe extern "win64" fn fputs(s: *const c_char, fp: usize) -> i32 {
    let bytes = std::ffi::CStr::from_ptr(s).to_bytes();
    stdio::with_stream(fp, -1, |st| if st.write_all(bytes) { 0 } else { -1 })
}
unsafe extern "win64" fn puts(s: *const c_char) -> i32 {
    let mut bytes = std::ffi::CStr::from_ptr(s).to_bytes().to_vec();
    bytes.push(b'\n');
    stdio::with_stream(stdio::stdout_fp(), -1, |st| if st.write_all(&bytes) { 0 } else { -1 })
}
unsafe extern "win64" fn fwrite(p: *const c_void, size: usize, n: usize, fp: usize) -> usize {
    let total = size.saturating_mul(n);
    if total == 0 {
        return 0;
    }
    let data = std::slice::from_raw_parts(p as *const u8, total);
    stdio::with_stream(fp, 0, |s| if s.write_all(data) { n } else { 0 })
}
unsafe extern "win64" fn fread(p: *mut c_void, size: usize, n: usize, fp: usize) -> usize {
    let total = size.saturating_mul(n);
    if total == 0 {
        return 0;
    }
    let buf = std::slice::from_raw_parts_mut(p as *mut u8, total);
    stdio::with_stream(fp, 0, |s| s.read(buf) / size)
}
unsafe extern "win64" fn fgets(buf: *mut c_char, n: i32, fp: usize) -> *mut c_char {
    if n <= 0 {
        return std::ptr::null_mut();
    }
    stdio::with_stream(fp, std::ptr::null_mut(), |s| {
        let mut i = 0usize;
        while i + 1 < n as usize {
            match s.getc() {
                Some(c) => {
                    *buf.add(i) = c as c_char;
                    i += 1;
                    if c == b'\n' {
                        break;
                    }
                }
                None => break,
            }
        }
        if i == 0 {
            return std::ptr::null_mut();
        }
        *buf.add(i) = 0;
        buf
    })
}
extern "win64" fn fgetc(fp: usize) -> i32 {
    stdio::with_stream(fp, -1, |s| s.getc().map_or(-1, i32::from))
}
extern "win64" fn getc(fp: usize) -> i32 {
    fgetc(fp)
}
extern "win64" fn ungetc(c: i32, fp: usize) -> i32 {
    if c == -1 {
        return -1;
    }
    stdio::with_stream(fp, -1, |s| {
        s.unget(c as u8);
        c & 0xff
    })
}
extern "win64" fn feof(fp: usize) -> i32 {
    stdio::with_stream(fp, 0, |s| i32::from(s.flags().0))
}
extern "win64" fn ferror(fp: usize) -> i32 {
    stdio::with_stream(fp, 0, |s| i32::from(s.flags().1))
}
extern "win64" fn clearerr(fp: usize) {
    stdio::with_stream(fp, (), |s| s.clear_flags())
}
extern "win64" fn fseek(fp: usize, off: i32, whence: i32) -> i32 {
    _fseeki64(fp, off as i64, whence)
}
extern "win64" fn _fseeki64(fp: usize, off: i64, whence: i32) -> i32 {
    stdio::with_stream(fp, -1, |s| if s.seek(off, whence) { 0 } else { -1 })
}
extern "win64" fn ftell(fp: usize) -> i32 {
    _ftelli64(fp) as i32
}
extern "win64" fn _ftelli64(fp: usize) -> i64 {
    stdio::with_stream(fp, -1, |s| s.tell())
}
extern "win64" fn rewind(fp: usize) {
    stdio::with_stream(fp, (), |s| {
        s.seek(0, 0);
        s.clear_flags();
    })
}
extern "win64" fn setvbuf(_fp: usize, _buf: *mut c_char, _mode: i32, _size: usize) -> i32 {
    0
}
/// The stream's descriptor (CRT descriptors are host descriptors).
extern "win64" fn _fileno(fp: usize) -> i32 {
    stdio::fd_of(fp).unwrap_or_else(|| {
        set_errno(9); // EBADF
        -1
    })
}
extern "win64" fn fileno(fp: usize) -> i32 {
    _fileno(fp)
}
unsafe extern "win64" fn remove(path: *const c_char) -> i32 {
    _unlink(path)
}
unsafe extern "win64" fn _unlink(path: *const c_char) -> i32 {
    let p = CString::new(stdio::host_path(&stdio::cstr(path))).unwrap_or_default();
    let r = libc::unlink(p.as_ptr());
    sync_errno();
    r
}
unsafe extern "win64" fn rename(a: *const c_char, b: *const c_char) -> i32 {
    let a = CString::new(stdio::host_path(&stdio::cstr(a))).unwrap_or_default();
    let b = CString::new(stdio::host_path(&stdio::cstr(b))).unwrap_or_default();
    let r = libc::rename(a.as_ptr(), b.as_ptr());
    sync_errno();
    r
}

unsafe extern "win64" fn vfprintf(fp: usize, fmt: *const c_char, va: *const u64) -> i32 {
    stdio::vfprintf(fp, fmt, &mut Args::new(va))
}
unsafe extern "win64" fn vprintf(fmt: *const c_char, va: *const u64) -> i32 {
    stdio::vfprintf(stdio::stdout_fp(), fmt, &mut Args::new(va))
}
unsafe extern "win64" fn vsprintf(buf: *mut u8, fmt: *const c_char, va: *const u64) -> i32 {
    stdio::vsnprintf(buf, usize::MAX, fmt, &mut Args::new(va), true)
}
unsafe extern "win64" fn vsnprintf(buf: *mut u8, n: usize, fmt: *const c_char, va: *const u64) -> i32 {
    stdio::vsnprintf(buf, n, fmt, &mut Args::new(va), true)
}
unsafe extern "win64" fn _vsnprintf(buf: *mut u8, n: usize, fmt: *const c_char, va: *const u64) -> i32 {
    stdio::vsnprintf(buf, n, fmt, &mut Args::new(va), false)
}
unsafe extern "win64" fn _vscprintf(fmt: *const c_char, va: *const u64) -> i32 {
    format::format(fmt, &mut Args::new(va)).len() as i32
}

/// UCRT: `int __stdio_common_vfprintf(u64 options, FILE*, fmt, locale, va_list)`.
unsafe extern "win64" fn __stdio_common_vfprintf(
    _opts: u64,
    fp: usize,
    fmt: *const c_char,
    _locale: usize,
    va: *const u64,
) -> i32 {
    stdio::vfprintf(fp, fmt, &mut Args::new(va))
}

/// UCRT: `int __stdio_common_vsprintf(u64 options, buf, n, fmt, locale, va_list)`.
unsafe extern "win64" fn __stdio_common_vsprintf(
    opts: u64,
    buf: *mut u8,
    n: usize,
    fmt: *const c_char,
    _locale: usize,
    va: *const u64,
) -> i32 {
    const STANDARD_SNPRINTF: u64 = 2;
    stdio::vsnprintf(buf, n, fmt, &mut Args::new(va), opts & STANDARD_SNPRINTF != 0)
}

// Variadic entry points: each receives a pointer to its argument slots.
unsafe extern "win64" fn printf_impl(a: *const u64) -> i32 {
    let mut args = Args::new(a);
    let fmt = args.next_slot() as *const c_char;
    stdio::vfprintf(stdio::stdout_fp(), fmt, &mut args)
}
unsafe extern "win64" fn fprintf_impl(a: *const u64) -> i32 {
    let mut args = Args::new(a);
    let fp = args.next_slot() as usize;
    let fmt = args.next_slot() as *const c_char;
    stdio::vfprintf(fp, fmt, &mut args)
}
unsafe extern "win64" fn sprintf_impl(a: *const u64) -> i32 {
    let mut args = Args::new(a);
    let buf = args.next_slot() as *mut u8;
    let fmt = args.next_slot() as *const c_char;
    stdio::vsnprintf(buf, usize::MAX, fmt, &mut args, true)
}
unsafe extern "win64" fn snprintf_impl(a: *const u64) -> i32 {
    let mut args = Args::new(a);
    let buf = args.next_slot() as *mut u8;
    let n = args.next_slot() as usize;
    let fmt = args.next_slot() as *const c_char;
    stdio::vsnprintf(buf, n, fmt, &mut args, true)
}
unsafe extern "win64" fn _snprintf_impl(a: *const u64) -> i32 {
    let mut args = Args::new(a);
    let buf = args.next_slot() as *mut u8;
    let n = args.next_slot() as usize;
    let fmt = args.next_slot() as *const c_char;
    stdio::vsnprintf(buf, n, fmt, &mut args, false)
}

/// `_scprintf(fmt, ...)`: the length the output would have.
unsafe extern "win64" fn _scprintf_impl(a: *const u64) -> i32 {
    let mut args = Args::new(a);
    let fmt = args.next_slot() as *const c_char;
    format::format(fmt, &mut args).len() as i32
}
/// USER32's `wsprintfA(buf, fmt, ...)`: the buffer is at most 1024 bytes,
/// so at most 1023 characters and the NUL.
unsafe extern "win64" fn wsprintf_impl(a: *const u64) -> i32 {
    let mut args = Args::new(a);
    let buf = args.next_slot() as *mut u8;
    let fmt = args.next_slot() as *const c_char;
    let out = format::format(fmt, &mut args);
    let n = out.len().min(1023);
    std::ptr::copy_nonoverlapping(out.as_ptr(), buf, n);
    *buf.add(n) = 0;
    n as i32
}
/// For USER32's export table.
pub(crate) fn wsprintf_a() -> usize {
    hematite_crt_wsprintf as *const () as usize
}

variadic!(hematite_crt__scprintf => _scprintf_impl);
variadic!(hematite_crt_wsprintf => wsprintf_impl);
use hematite_crt__scprintf as _scprintf_thunk;
variadic!(hematite_crt_printf => printf_impl);
variadic!(hematite_crt_fprintf => fprintf_impl);
variadic!(hematite_crt_sprintf => sprintf_impl);
variadic!(hematite_crt_snprintf => snprintf_impl);
variadic!(hematite_crt__snprintf => _snprintf_impl);
use hematite_crt__snprintf as _snprintf_thunk;
use hematite_crt_fprintf as fprintf_thunk;
use hematite_crt_printf as printf_thunk;
use hematite_crt_snprintf as snprintf_thunk;
use hematite_crt_sprintf as sprintf_thunk;

// ------------------------------------------------------------------ strings & memory

macro_rules! forward {
    ($(fn $name:ident($($arg:ident: $ty:ty),*) -> $ret:ty = $target:path;)*) => {
        $(unsafe extern "win64" fn $name($($arg: $ty),*) -> $ret { $target($($arg),*) })*
    };
}

forward! {
    fn malloc(n: usize) -> *mut c_void = libc::malloc;
    fn calloc(n: usize, s: usize) -> *mut c_void = libc::calloc;
    fn realloc(p: *mut c_void, n: usize) -> *mut c_void = libc::realloc;
    fn _msize(p: *mut c_void) -> usize = libc::malloc_usable_size;
    fn memcpy(d: *mut c_void, s: *const c_void, n: usize) -> *mut c_void = libc::memcpy;
    fn memmove(d: *mut c_void, s: *const c_void, n: usize) -> *mut c_void = libc::memmove;
    fn memset(d: *mut c_void, c: i32, n: usize) -> *mut c_void = libc::memset;
    fn memcmp(a: *const c_void, b: *const c_void, n: usize) -> i32 = libc::memcmp;
    fn memchr(s: *const c_void, c: i32, n: usize) -> *mut c_void = libc::memchr;
    fn strlen(s: *const c_char) -> usize = libc::strlen;
    fn strnlen(s: *const c_char, n: usize) -> usize = libc::strnlen;
    fn strcmp(a: *const c_char, b: *const c_char) -> i32 = libc::strcmp;
    fn strncmp(a: *const c_char, b: *const c_char, n: usize) -> i32 = libc::strncmp;
    fn _stricmp(a: *const c_char, b: *const c_char) -> i32 = libc::strcasecmp;
    fn _strcmpi(a: *const c_char, b: *const c_char) -> i32 = libc::strcasecmp;
    fn _strnicmp(a: *const c_char, b: *const c_char, n: usize) -> i32 = libc::strncasecmp;
    fn strcpy(d: *mut c_char, s: *const c_char) -> *mut c_char = libc::strcpy;
    fn strncpy(d: *mut c_char, s: *const c_char, n: usize) -> *mut c_char = libc::strncpy;
    fn strcat(d: *mut c_char, s: *const c_char) -> *mut c_char = libc::strcat;
    fn strncat(d: *mut c_char, s: *const c_char, n: usize) -> *mut c_char = libc::strncat;
    fn strchr(s: *const c_char, c: i32) -> *mut c_char = libc::strchr;
    fn strrchr(s: *const c_char, c: i32) -> *mut c_char = libc::strrchr;
    fn strstr(h: *const c_char, n: *const c_char) -> *mut c_char = libc::strstr;
    fn strspn(s: *const c_char, a: *const c_char) -> usize = libc::strspn;
    fn strcspn(s: *const c_char, r: *const c_char) -> usize = libc::strcspn;
    fn strpbrk(s: *const c_char, a: *const c_char) -> *mut c_char = libc::strpbrk;
    fn strdup(s: *const c_char) -> *mut c_char = libc::strdup;
    fn _strdup(s: *const c_char) -> *mut c_char = libc::strdup;
    fn strtoll(s: *const c_char, e: *mut *mut c_char, b: i32) -> i64 = libc::strtoll;
    fn strtoull(s: *const c_char, e: *mut *mut c_char, b: i32) -> u64 = libc::strtoull;
    fn _strtoi64(s: *const c_char, e: *mut *mut c_char, b: i32) -> i64 = libc::strtoll;
    fn _strtoui64(s: *const c_char, e: *mut *mut c_char, b: i32) -> u64 = libc::strtoull;
    fn strtod(s: *const c_char, e: *mut *mut c_char) -> f64 = libc::strtod;
    fn strtof(s: *const c_char, e: *mut *mut c_char) -> f32 = libc::strtof;
}

unsafe extern "win64" fn free(p: *mut c_void) {
    libc::free(p)
}
unsafe extern "win64" fn _recalloc(p: *mut c_void, n: usize, size: usize) -> *mut c_void {
    let total = n.saturating_mul(size);
    let old = if p.is_null() { 0 } else { libc::malloc_usable_size(p) };
    let q = libc::realloc(p, total);
    if !q.is_null() && total > old {
        libc::memset((q as *mut u8).add(old).cast(), 0, total - old);
    }
    q
}
unsafe extern "win64" fn _aligned_malloc(n: usize, align: usize) -> *mut c_void {
    let mut out = std::ptr::null_mut();
    if libc::posix_memalign(&mut out, align.max(8).next_power_of_two(), n) != 0 {
        return std::ptr::null_mut();
    }
    out
}
unsafe extern "win64" fn _aligned_free(p: *mut c_void) {
    libc::free(p)
}

// `long` is 32-bit on Windows, so these clamp the host's 64-bit results.
unsafe extern "win64" fn strtol(s: *const c_char, e: *mut *mut c_char, b: i32) -> i32 {
    libc::strtoll(s, e, b).clamp(i32::MIN as i64, i32::MAX as i64) as i32
}
unsafe extern "win64" fn strtoul(s: *const c_char, e: *mut *mut c_char, b: i32) -> u32 {
    let v = libc::strtoll(s, e, b);
    if v > u32::MAX as i64 {
        u32::MAX
    } else {
        v as u32
    }
}
unsafe extern "win64" fn atoi(s: *const c_char) -> i32 {
    libc::strtol(s, std::ptr::null_mut(), 10) as i32
}
unsafe extern "win64" fn atol(s: *const c_char) -> i32 {
    atoi(s)
}
unsafe extern "win64" fn atoll(s: *const c_char) -> i64 {
    libc::strtoll(s, std::ptr::null_mut(), 10)
}
unsafe extern "win64" fn atof(s: *const c_char) -> f64 {
    libc::strtod(s, std::ptr::null_mut())
}

unsafe extern "win64" fn wcslen(s: *const u16) -> usize {
    let mut n = 0;
    while *s.add(n) != 0 {
        n += 1;
    }
    n
}
unsafe extern "win64" fn wcscmp(a: *const u16, b: *const u16) -> i32 {
    let mut i = 0;
    loop {
        let (x, y) = (*a.add(i), *b.add(i));
        if x != y || x == 0 {
            return x as i32 - y as i32;
        }
        i += 1;
    }
}
unsafe extern "win64" fn wcscpy(d: *mut u16, s: *const u16) -> *mut u16 {
    let n = wcslen(s);
    std::ptr::copy(s, d, n + 1);
    d
}
unsafe extern "win64" fn wcschr(s: *const u16, c: u16) -> *const u16 {
    let mut p = s;
    loop {
        if *p == c {
            return p;
        }
        if *p == 0 {
            return std::ptr::null();
        }
        p = p.add(1);
    }
}

macro_rules! ctype {
    ($($name:ident => $test:expr;)*) => {
        $(extern "win64" fn $name(c: i32) -> i32 {
            let f: fn(u8) -> bool = $test;
            i32::from((0..=255).contains(&c) && f(c as u8))
        })*
    };
}
ctype! {
    isalpha => |c| c.is_ascii_alphabetic();
    isdigit => |c| c.is_ascii_digit();
    isspace => |c| c.is_ascii_whitespace() || c == 0x0b;
    isalnum => |c| c.is_ascii_alphanumeric();
    isupper => |c| c.is_ascii_uppercase();
    islower => |c| c.is_ascii_lowercase();
    isxdigit => |c| c.is_ascii_hexdigit();
    isprint => |c| (0x20..0x7f).contains(&c);
    ispunct => |c| c.is_ascii_punctuation();
}
extern "win64" fn tolower(c: i32) -> i32 {
    if (b'A' as i32..=b'Z' as i32).contains(&c) {
        c + 32
    } else {
        c
    }
}
extern "win64" fn toupper(c: i32) -> i32 {
    if (b'a' as i32..=b'z' as i32).contains(&c) {
        c - 32
    } else {
        c
    }
}

extern "win64" fn strerror(e: i32) -> *const c_char {
    static CACHE: Mutex<Option<HashMap<i32, CString>>> = Mutex::new(None);
    let mut g = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(HashMap::new);
    m.entry(e)
        .or_insert_with(|| {
            let msg = std::io::Error::from_raw_os_error(to_host_errno(e)).to_string();
            let msg = msg.split(" (os error").next().unwrap_or(&msg).to_string();
            CString::new(msg).unwrap_or_default()
        })
        .as_ptr()
}

/// The guest gets a Windows-like, nearly empty environment.
/// Only variables the title set itself with `_putenv`; the host's
/// environment isn't the title's.
unsafe extern "win64" fn getenv(name: *const c_char) -> *const c_char {
    posix::getenv(&stdio::cstr(name)).unwrap_or(std::ptr::null())
}

/// In-place heapsort on the guest's array. Unlike `slice::sort_by` it can't
/// panic (and abort) when the guest's comparator isn't a total order.
unsafe extern "win64" fn qsort(base: *mut u8, n: usize, size: usize, cmp: usize) {
    if n < 2 || size == 0 {
        return;
    }
    let cmp: extern "win64" fn(*const u8, *const u8) -> i32 = std::mem::transmute(cmp);
    let at = |i: usize| base.add(i * size);
    let swap = |i: usize, j: usize| std::ptr::swap_nonoverlapping(at(i), at(j), size);
    let sift = |mut root: usize, end: usize| loop {
        let mut child = 2 * root + 1;
        if child >= end {
            break;
        }
        if child + 1 < end && cmp(at(child), at(child + 1)) < 0 {
            child += 1;
        }
        if cmp(at(root), at(child)) >= 0 {
            break;
        }
        swap(root, child);
        root = child;
    };
    for start in (0..n / 2).rev() {
        sift(start, n);
    }
    for end in (1..n).rev() {
        swap(0, end);
        sift(0, end);
    }
}

// ------------------------------------------------------------------ math & time

macro_rules! math1 { ($($name:ident: $t:ty => $f:expr;)*) => { $(extern "win64" fn $name(x: $t) -> $t { let f: fn($t) -> $t = $f; f(x) })* }; }
macro_rules! math2 { ($($name:ident: $t:ty => $f:expr;)*) => { $(extern "win64" fn $name(x: $t, y: $t) -> $t { let f: fn($t, $t) -> $t = $f; f(x, y) })* }; }
math1! {
    sqrt: f64 => f64::sqrt; sin: f64 => f64::sin; cos: f64 => f64::cos; tan: f64 => f64::tan;
    asin: f64 => f64::asin; acos: f64 => f64::acos; atan: f64 => f64::atan; exp: f64 => f64::exp;
    log: f64 => f64::ln; log10: f64 => f64::log10; log2: f64 => f64::log2; floor: f64 => f64::floor;
    ceil: f64 => f64::ceil; fabs: f64 => f64::abs; round: f64 => f64::round; trunc: f64 => f64::trunc;
    sqrtf: f32 => f32::sqrt; sinf: f32 => f32::sin; cosf: f32 => f32::cos; tanf: f32 => f32::tan;
    expf: f32 => f32::exp; logf: f32 => f32::ln; floorf: f32 => f32::floor; ceilf: f32 => f32::ceil;
    fabsf: f32 => f32::abs; roundf: f32 => f32::round;
}
math2! {
    atan2: f64 => f64::atan2; pow: f64 => f64::powf; fmod: f64 => |a, b| a % b;
    atan2f: f32 => f32::atan2; powf: f32 => f32::powf; fmodf: f32 => |a, b| a % b;
}
extern "win64" fn ldexp(x: f64, e: i32) -> f64 {
    x * 2f64.powi(e)
}

unsafe extern "win64" fn time(t: *mut i64) -> i64 {
    libc::time(t)
}
unsafe extern "win64" fn _time64(t: *mut i64) -> i64 {
    libc::time(t)
}
unsafe extern "win64" fn _time32(t: *mut i32) -> i32 {
    let v = libc::time(std::ptr::null_mut()) as i32;
    if !t.is_null() {
        *t = v;
    }
    v
}
/// MSVC's CLOCKS_PER_SEC is 1000.
/// Wall-clock milliseconds since the process started (MSVC's clock() is
/// elapsed time, not CPU time).
extern "win64" fn clock() -> i32 {
    static START: OnceLock<u64> = OnceLock::new();
    let start = *START.get_or_init(crate::sys::monotonic_ns);
    ((crate::sys::monotonic_ns() - start) / 1_000_000) as i32
}

// ------------------------------------------------------------------ misc runtime

unsafe extern "win64" fn _assert(msg: *const c_char, file: *const c_char, line: u32) -> ! {
    eprintln!(
        "hematite: guest assertion failed: {} ({}:{line})",
        stdio::cstr(msg),
        stdio::cstr(file)
    );
    _exit(3)
}

unsafe extern "win64" fn _wassert(msg: *const u16, file: *const u16, line: u32) -> ! {
    eprintln!(
        "hematite: guest assertion failed: {} ({}:{line})",
        stdio::wstr(msg),
        stdio::wstr(file)
    );
    _exit(3)
}

/// _beginthreadex has the same shape as CreateThread (the start routine returns `unsigned`).
unsafe extern "win64" fn _beginthreadex(
    _security: usize,
    stack: u32,
    start: usize,
    arg: usize,
    flags: u32,
    tid: *mut u32,
) -> usize {
    crate::sync::CreateThread(0, stack as usize, start, arg, flags, tid)
}

extern "win64" fn _endthreadex(code: u32) -> ! {
    hematite_loader::exit_guest_thread(code)
}

extern "win64" fn _setmode(_fd: i32, _mode: i32) -> i32 {
    0x4000 // _O_TEXT: there is no text/binary distinction on the host
}

unsafe extern "win64" fn _read(fd: i32, buf: *mut u8, n: u32) -> i32 {
    let r = crate::sys::read(fd, buf.cast(), n as usize) as i32;
    sync_errno();
    r
}

unsafe extern "win64" fn _write(fd: i32, buf: *const u8, n: u32) -> i32 {
    let r = crate::sys::write(fd, buf.cast(), n as usize) as i32;
    sync_errno();
    r
}

// setjmp/longjmp with the x64 _JUMP_BUFFER layout:
// 0x00 Frame, 0x08 Rbx, 0x10 Rsp, 0x18 Rbp, 0x20 Rsi, 0x28 Rdi, 0x30-0x48 R12-R15,
// 0x50 Rip, 0x58 MxCsr, 0x5c FpCsr, 0x60-0xf0 Xmm6-Xmm15.
// longjmp restores registers directly; it doesn't run unwind handlers
// (msvcrt does when Frame is set, for C++ destructors and __finally).
std::arch::global_asm!(
    ".text",
    ".globl hematite_crt_setjmp",
    ".p2align 4",
    "hematite_crt_setjmp:",
    "mov [rcx], rdx",
    "mov [rcx+0x08], rbx",
    "lea rax, [rsp+8]",
    "mov [rcx+0x10], rax",
    "mov [rcx+0x18], rbp",
    "mov [rcx+0x20], rsi",
    "mov [rcx+0x28], rdi",
    "mov [rcx+0x30], r12",
    "mov [rcx+0x38], r13",
    "mov [rcx+0x40], r14",
    "mov [rcx+0x48], r15",
    "mov rax, [rsp]",
    "mov [rcx+0x50], rax",
    "stmxcsr [rcx+0x58]",
    "fnstcw [rcx+0x5c]",
    "movdqu [rcx+0x60], xmm6",
    "movdqu [rcx+0x70], xmm7",
    "movdqu [rcx+0x80], xmm8",
    "movdqu [rcx+0x90], xmm9",
    "movdqu [rcx+0xa0], xmm10",
    "movdqu [rcx+0xb0], xmm11",
    "movdqu [rcx+0xc0], xmm12",
    "movdqu [rcx+0xd0], xmm13",
    "movdqu [rcx+0xe0], xmm14",
    "movdqu [rcx+0xf0], xmm15",
    "xor eax, eax",
    "ret",
    ".globl hematite_crt_longjmp",
    ".p2align 4",
    "hematite_crt_longjmp:",
    "mov eax, edx",
    "test eax, eax",
    "jnz 2f",
    "mov eax, 1",
    "2:",
    "mov rbx, [rcx+0x08]",
    "mov rbp, [rcx+0x18]",
    "mov rsi, [rcx+0x20]",
    "mov rdi, [rcx+0x28]",
    "mov r12, [rcx+0x30]",
    "mov r13, [rcx+0x38]",
    "mov r14, [rcx+0x40]",
    "mov r15, [rcx+0x48]",
    "ldmxcsr [rcx+0x58]",
    "fldcw [rcx+0x5c]",
    "movdqu xmm6, [rcx+0x60]",
    "movdqu xmm7, [rcx+0x70]",
    "movdqu xmm8, [rcx+0x80]",
    "movdqu xmm9, [rcx+0x90]",
    "movdqu xmm10, [rcx+0xa0]",
    "movdqu xmm11, [rcx+0xb0]",
    "movdqu xmm12, [rcx+0xc0]",
    "movdqu xmm13, [rcx+0xd0]",
    "movdqu xmm14, [rcx+0xe0]",
    "movdqu xmm15, [rcx+0xf0]",
    "mov rsp, [rcx+0x10]",
    "jmp qword ptr [rcx+0x50]",
);

extern "C" {
    fn hematite_crt_setjmp();
    fn hematite_crt_longjmp();
}

// ------------------------------------------------------------------ scanf

unsafe fn input_bytes<'a>(buf: *const u8, len: usize) -> &'a [u8] {
    if len == usize::MAX {
        std::ffi::CStr::from_ptr(buf.cast()).to_bytes()
    } else {
        // Stop at a NUL inside the given length too.
        let s = std::slice::from_raw_parts(buf, len);
        &s[..s.iter().position(|&b| b == 0).unwrap_or(len)]
    }
}

/// UCRT: `int __stdio_common_vsscanf(u64 options, buf, buflen, fmt, locale, va_list)`.
unsafe extern "win64" fn __stdio_common_vsscanf(
    opts: u64,
    buf: *const u8,
    len: usize,
    fmt: *const c_char,
    _locale: usize,
    va: *const u64,
) -> i32 {
    const SECURECRT: u64 = 1;
    scanf::scan(input_bytes(buf, len), fmt, &mut Args::new(va), opts & SECURECRT != 0)
}

unsafe extern "win64" fn vsscanf(buf: *const u8, fmt: *const c_char, va: *const u64) -> i32 {
    scanf::scan(input_bytes(buf, usize::MAX), fmt, &mut Args::new(va), false)
}

unsafe extern "win64" fn sscanf_impl(a: *const u64) -> i32 {
    let mut args = Args::new(a);
    let buf = args.next_slot() as *const u8;
    let fmt = args.next_slot() as *const c_char;
    scanf::scan(input_bytes(buf, usize::MAX), fmt, &mut args, false)
}
unsafe extern "win64" fn sscanf_s_impl(a: *const u64) -> i32 {
    let mut args = Args::new(a);
    let buf = args.next_slot() as *const u8;
    let fmt = args.next_slot() as *const c_char;
    scanf::scan(input_bytes(buf, usize::MAX), fmt, &mut args, true)
}
variadic!(hematite_crt_sscanf => sscanf_impl);
variadic!(hematite_crt_sscanf_s => sscanf_s_impl);

/// UCRT `__stdio_common_vsprintf_s`: like snprintf, but truncation is an
/// error that empties the buffer.
unsafe extern "win64" fn __stdio_common_vsprintf_s(
    _opts: u64,
    buf: *mut u8,
    n: usize,
    fmt: *const c_char,
    _locale: usize,
    va: *const u64,
) -> i32 {
    let bytes = format::format(fmt, &mut Args::new(va));
    if buf.is_null() || n == 0 {
        set_errno(22);
        return -1;
    }
    if bytes.len() >= n {
        *buf = 0;
        set_errno(34); // ERANGE
        return -1;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf, bytes.len());
    *buf.add(bytes.len()) = 0;
    bytes.len() as i32
}

// ------------------------------------------------------------------ more strings

thread_local! {
    static STRTOK_NEXT: Cell<*mut c_char> = const { Cell::new(std::ptr::null_mut()) };
}

unsafe fn tokenize(s: *mut c_char, delim: *const c_char, state: &mut *mut c_char) -> *mut c_char {
    let mut p = if s.is_null() { *state } else { s };
    if p.is_null() {
        return std::ptr::null_mut();
    }
    p = p.add(libc::strspn(p, delim));
    if *p == 0 {
        *state = std::ptr::null_mut();
        return std::ptr::null_mut();
    }
    let end = p.add(libc::strcspn(p, delim));
    if *end == 0 {
        *state = std::ptr::null_mut();
    } else {
        *end = 0;
        *state = end.add(1);
    }
    p
}

/// strtok keeps its position per thread, like the Microsoft CRT.
unsafe extern "win64" fn strtok(s: *mut c_char, delim: *const c_char) -> *mut c_char {
    let mut state = STRTOK_NEXT.with(|c| c.get());
    let r = tokenize(s, delim, &mut state);
    STRTOK_NEXT.with(|c| c.set(state));
    r
}
unsafe extern "win64" fn strtok_s(s: *mut c_char, delim: *const c_char, ctx: *mut *mut c_char) -> *mut c_char {
    tokenize(s, delim, &mut *ctx)
}

const EINVAL: i32 = 22;
const ERANGE: i32 = 34;

/// Shared `*_s` copy: `dst` holds `cap` elements; `src` already measured.
unsafe fn copy_s<T: Copy + Default>(dst: *mut T, cap: usize, src: &[T], at: usize) -> i32 {
    if dst.is_null() || cap == 0 {
        return EINVAL;
    }
    if at + src.len() >= cap {
        *dst = T::default();
        return ERANGE;
    }
    std::ptr::copy_nonoverlapping(src.as_ptr(), dst.add(at), src.len());
    *dst.add(at + src.len()) = T::default();
    0
}

unsafe fn wide_slice<'a>(p: *const u16) -> &'a [u16] {
    std::slice::from_raw_parts(p, wcslen(p))
}

unsafe extern "win64" fn strcpy_s(dst: *mut u8, cap: usize, src: *const c_char) -> i32 {
    if src.is_null() {
        return EINVAL;
    }
    copy_s(dst, cap, std::ffi::CStr::from_ptr(src).to_bytes(), 0)
}
unsafe extern "win64" fn strncpy_s(dst: *mut u8, cap: usize, src: *const c_char, count: usize) -> i32 {
    if src.is_null() {
        return EINVAL;
    }
    let s = std::ffi::CStr::from_ptr(src).to_bytes();
    // _TRUNCATE (usize::MAX) copies as much as fits.
    let s = if count == usize::MAX {
        &s[..s.len().min(cap.saturating_sub(1))]
    } else {
        &s[..s.len().min(count)]
    };
    copy_s(dst, cap, s, 0)
}
unsafe extern "win64" fn strcat_s(dst: *mut u8, cap: usize, src: *const c_char) -> i32 {
    if dst.is_null() || src.is_null() {
        return EINVAL;
    }
    let at = libc::strnlen(dst.cast(), cap);
    copy_s(dst, cap, std::ffi::CStr::from_ptr(src).to_bytes(), at)
}
unsafe extern "win64" fn wcscpy_s(dst: *mut u16, cap: usize, src: *const u16) -> i32 {
    if src.is_null() {
        return EINVAL;
    }
    copy_s(dst, cap, wide_slice(src), 0)
}
unsafe extern "win64" fn wcscat_s(dst: *mut u16, cap: usize, src: *const u16) -> i32 {
    if dst.is_null() || src.is_null() {
        return EINVAL;
    }
    let at = wcslen(dst).min(cap);
    copy_s(dst, cap, wide_slice(src), at)
}
unsafe extern "win64" fn _wcsdup(s: *const u16) -> *mut u16 {
    if s.is_null() {
        return std::ptr::null_mut();
    }
    let n = wcslen(s) + 1;
    let p = libc::malloc(n * 2) as *mut u16;
    if !p.is_null() {
        std::ptr::copy_nonoverlapping(s, p, n);
    }
    p
}

extern "win64" fn isgraph(c: i32) -> i32 {
    i32::from((0x21..0x7f).contains(&c))
}
extern "win64" fn iscntrl(c: i32) -> i32 {
    i32::from((0..0x20).contains(&c) || c == 0x7f)
}

fn itoa_text(value: i32, radix: u32) -> Option<String> {
    if !(2..=36).contains(&radix) {
        return None;
    }
    // Negative numbers are signed only in base 10 (MS behavior).
    let (neg, mut v) = if radix == 10 && value < 0 {
        (true, value.unsigned_abs())
    } else {
        (false, value as u32)
    };
    let mut digits = Vec::new();
    loop {
        digits.push(std::char::from_digit(v % radix, radix).unwrap_or('?'));
        v /= radix;
        if v == 0 {
            break;
        }
    }
    if neg {
        digits.push('-');
    }
    Some(digits.into_iter().rev().collect())
}
unsafe extern "win64" fn _itoa_s(value: i32, buf: *mut u8, cap: usize, radix: i32) -> i32 {
    match itoa_text(value, radix as u32) {
        Some(t) => copy_s(buf, cap, t.as_bytes(), 0),
        None => EINVAL,
    }
}
unsafe extern "win64" fn _itoa(value: i32, buf: *mut u8, radix: i32) -> *mut u8 {
    if let Some(t) = itoa_text(value, radix as u32) {
        std::ptr::copy_nonoverlapping(t.as_ptr(), buf, t.len());
        *buf.add(t.len()) = 0;
    }
    buf
}

/// In the default "C" locale each byte is one character.
unsafe extern "win64" fn mbstowcs(dst: *mut u16, src: *const c_char, n: usize) -> usize {
    let s = std::ffi::CStr::from_ptr(src).to_bytes();
    if dst.is_null() {
        return s.len();
    }
    let count = s.len().min(n);
    for (i, &b) in s[..count].iter().enumerate() {
        *dst.add(i) = b as u16;
    }
    if count < n {
        *dst.add(count) = 0;
    }
    count
}
unsafe extern "win64" fn wcstombs(dst: *mut u8, src: *const u16, n: usize) -> usize {
    let s = wide_slice(src);
    if s.iter().any(|&c| c > 0xff) {
        set_errno(42); // EILSEQ
        return usize::MAX;
    }
    if dst.is_null() {
        return s.len();
    }
    let count = s.len().min(n);
    for (i, &c) in s[..count].iter().enumerate() {
        *dst.add(i) = c as u8;
    }
    if count < n {
        *dst.add(count) = 0;
    }
    count
}

/// No `new` handler is ever installed.
extern "win64" fn _callnewh(_size: usize) -> i32 {
    0
}

extern "win64" fn _fpclass(x: f64) -> i32 {
    use std::num::FpCategory::*;
    let neg = x.is_sign_negative();
    match (x.classify(), neg) {
        (Nan, _) => 0x0002,           // _FPCLASS_QNAN
        (Infinite, true) => 0x0004,   // _FPCLASS_NINF
        (Normal, true) => 0x0008,     // _FPCLASS_NN
        (Subnormal, true) => 0x0010,  // _FPCLASS_ND
        (Zero, true) => 0x0020,       // _FPCLASS_NZ
        (Zero, false) => 0x0040,      // _FPCLASS_PZ
        (Subnormal, false) => 0x0080, // _FPCLASS_PD
        (Normal, false) => 0x0100,    // _FPCLASS_PN
        (Infinite, false) => 0x0200,  // _FPCLASS_PINF
    }
}

thread_local! {
    static RAND_SEED: Cell<u32> = const { Cell::new(1) };
}
/// The Microsoft CRT's per-thread linear congruential generator.
extern "win64" fn rand() -> i32 {
    RAND_SEED.with(|s| {
        let v = s.get().wrapping_mul(214_013).wrapping_add(2_531_011);
        s.set(v);
        ((v >> 16) & 0x7fff) as i32
    })
}
extern "win64" fn srand(seed: u32) {
    RAND_SEED.with(|s| s.set(seed));
}

/// Make a Windows-style absolute path from `rel` (relative to the host cwd, seen as `C:`).
fn full_path(rel: &str) -> String {
    let unified = rel.replace('/', "\\");
    let absolute = if unified.len() >= 2 && unified.as_bytes()[1] == b':' {
        unified
    } else if unified.starts_with('\\') {
        format!("C:{unified}")
    } else {
        let cwd = std::env::current_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        format!("C:{}\\{unified}", cwd.replace('/', "\\"))
    };
    let (drive, rest) = absolute.split_at(2);
    let mut parts: Vec<&str> = Vec::new();
    for p in rest.split('\\') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    format!("{drive}\\{}", parts.join("\\"))
}
unsafe extern "win64" fn _wfullpath(buf: *mut u16, rel: *const u16, cap: usize) -> *mut u16 {
    let w: Vec<u16> = full_path(&stdio::wstr(rel)).encode_utf16().collect();
    let (dst, cap) = if buf.is_null() {
        (libc::malloc((w.len() + 1) * 2) as *mut u16, w.len() + 1)
    } else {
        (buf, cap)
    };
    if dst.is_null() || copy_s(dst, cap, &w, 0) != 0 {
        return std::ptr::null_mut();
    }
    dst
}
unsafe extern "win64" fn _fullpath(buf: *mut u8, rel: *const c_char, cap: usize) -> *mut u8 {
    let s = full_path(&stdio::cstr(rel));
    let (dst, cap) = if buf.is_null() {
        (libc::malloc(s.len() + 1) as *mut u8, s.len() + 1)
    } else {
        (buf, cap)
    };
    if dst.is_null() || copy_s(dst, cap, s.as_bytes(), 0) != 0 {
        return std::ptr::null_mut();
    }
    dst
}

/// The command line after the program name, for WinMain's lpCmdLine.
extern "win64" fn _get_narrow_winmain_command_line() -> *const u8 {
    static LINE: OnceLock<Vec<u8>> = OnceLock::new();
    LINE.get_or_init(|| {
        let rest: Vec<&str> = args().iter().skip(1).map(String::as_str).collect();
        let mut v = rest.join(" ").into_bytes();
        v.push(0);
        v
    })
    .as_ptr()
}

// ------------------------------------------------------------------ low-level file descriptors

unsafe extern "win64" fn _lseek(fd: i32, off: i32, whence: i32) -> i32 {
    let r = crate::sys::lseek(fd, off as i64, whence);
    sync_errno();
    if r > i32::MAX as i64 {
        set_errno(EINVAL);
        return -1;
    }
    r as i32
}
unsafe extern "win64" fn _lseeki64(fd: i32, off: i64, whence: i32) -> i64 {
    let r = crate::sys::lseek(fd, off, whence);
    sync_errno();
    r
}

/// Descriptors made by `_open_osfhandle` and the Win32 handle each owns.
static OSF: Mutex<Option<HashMap<i32, usize>>> = Mutex::new(None);

/// Held across each descriptor operation that adopts, closes or replaces a
/// descriptor (`_open_osfhandle`, `_close`, `_dup2`, `fclose`, `freopen`),
/// so the table and the host's descriptor numbers change together: no
/// other such operation can reuse a number between the two.
pub(crate) static FD_OPS: Mutex<()> = Mutex::new(());

/// A descriptor is about to be closed (`_close`, `fclose`, `_dup2` over it):
/// take the handle it owns out of the table. Call this *before* closing the
/// descriptor, so its number can't be reused (and re-registered) by another
/// thread in between; then close the handle with [`osf_close`].
pub(crate) fn osf_take(fd: i32) -> Option<usize> {
    OSF.lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_mut()
        .and_then(|m| m.remove(&fd))
}

/// Give the handle back to `fd` (an operation that would have closed it
/// failed, so `fd` is still open and its number can't have been reused).
pub(crate) fn osf_restore(fd: i32, h: Option<usize>) {
    if let Some(h) = h {
        OSF.lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(fd, h);
    }
}

/// Close the Win32 handle a descriptor owned (as on Windows, it closes with it).
pub(crate) fn osf_close(h: Option<usize>) {
    if let Some(h) = h {
        crate::handles::close(h);
    }
}

/// Give a Win32 file HANDLE a CRT file descriptor (a copy of its host
/// descriptor). The descriptor owns the handle: `_get_osfhandle` returns
/// it, and closing the descriptor (or a FILE* made from it) closes it.
extern "win64" fn _open_osfhandle(h: usize, _flags: i32) -> i32 {
    if let Some(fd) = crate::handles::std_fd_of(h) {
        return fd;
    }
    let _ops = FD_OPS.lock().unwrap_or_else(|e| e.into_inner());
    match crate::files::raw_fd(h) {
        Some(fd) => {
            let fd = unsafe { crate::sys::dup(fd) };
            if fd >= 0 {
                OSF.lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get_or_insert_with(HashMap::new)
                    .insert(fd, h);
            }
            fd
        }
        None => {
            set_errno(9); // EBADF
            -1
        }
    }
}
/// The handle a descriptor was made from (or a standard stream's).
extern "win64" fn _get_osfhandle(fd: i32) -> isize {
    // Serialized with adoption, close and replacement, so a lookup never
    // sees a replacement that's still in progress.
    let _ops = FD_OPS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&h) = OSF
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|m| m.get(&fd))
    {
        return h as isize;
    }
    match fd {
        0 => crate::handles::std_handle(-10i32 as u32).unwrap_or(usize::MAX) as isize,
        1 => crate::handles::std_handle(-11i32 as u32).unwrap_or(usize::MAX) as isize,
        2 => crate::handles::std_handle(-12i32 as u32).unwrap_or(usize::MAX) as isize,
        _ => {
            set_errno(9);
            -1
        }
    }
}
unsafe extern "win64" fn _chsize(fd: i32, size: i32) -> i32 {
    let r = crate::sys::ftruncate(fd, size as i64);
    sync_errno();
    r
}
unsafe extern "win64" fn _chsize_s(fd: i32, size: i64) -> i32 {
    if crate::sys::ftruncate(fd, size) == 0 {
        0
    } else {
        *libc::__errno_location()
    }
}
/// Wrap a CRT file descriptor in a FILE* (the stream owns the descriptor).
unsafe extern "win64" fn _fdopen(fd: i32, _mode: *const c_char) -> usize {
    use std::os::fd::FromRawFd;
    if fd < 0 {
        set_errno(9);
        return 0;
    }
    // The standard descriptors stay the host's: the stream gets a copy, so
    // fclose doesn't close the host's stdout.
    let fd = if fd < 3 { crate::sys::dup(fd) } else { fd };
    if fd < 0 {
        sync_errno();
        return 0;
    }
    stdio::from_file(std::fs::File::from_raw_fd(fd))
}
unsafe extern "win64" fn _wfsopen(path: *const u16, mode: *const u16, _share: i32) -> usize {
    _wfopen(path, mode)
}
unsafe extern "win64" fn _fsopen(path: *const c_char, mode: *const c_char, _share: i32) -> usize {
    fopen(path, mode)
}

// ------------------------------------------------------------------ fstat, isatty, _isctype, bsearch

/// `_fstat64(fd, struct _stat64*)`: dev, ino (16-bit), mode, nlink, uid,
/// gid at 0..14, rdev at 16, then 64-bit size and three 64-bit times.
pub(super) unsafe fn fstat_into(fd: i32, out: *mut u8, wide_times: bool) -> i32 {
    use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
    if fd < 0 || out.is_null() {
        set_errno(9); // EBADF
        return -1;
    }
    let f = std::mem::ManuallyDrop::new(<std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(fd));
    let m = match f.metadata() {
        Ok(m) => m,
        Err(_) => {
            set_errno(9); // EBADF
            return -1;
        }
    };
    let ft = m.file_type();
    let mut mode: u16 = if ft.is_dir() {
        0x4000
    } else if ft.is_file() {
        0x8000
    } else if ft.is_fifo() {
        0x1000
    } else {
        0x2000 // _S_IFCHR: terminals, devices
    };
    // The owner's permissions as _S_IREAD (0x100), _S_IWRITE (0x80),
    // _S_IEXEC (0x40).
    mode |= ((m.permissions().mode() >> 6) & 7) as u16 * 0x40;
    let r = |off: usize, v: u64, n: usize| std::ptr::copy_nonoverlapping(v.to_le_bytes().as_ptr(), out.add(off), n);
    std::ptr::write_bytes(out, 0, if wide_times { 56 } else { 48 });
    r(0, m.dev(), 4);
    r(4, m.ino(), 2);
    r(6, mode as u64, 2);
    r(8, m.nlink(), 2);
    r(16, m.rdev(), 4);
    if wide_times {
        r(24, m.size(), 8);
        r(32, m.atime() as u64, 8);
        r(40, m.mtime() as u64, 8);
        r(48, m.ctime() as u64, 8);
    } else {
        // _stat64i32: 32-bit size, 64-bit times
        r(20, m.size(), 4);
        r(24, m.atime() as u64, 8);
        r(32, m.mtime() as u64, 8);
        r(40, m.ctime() as u64, 8);
    }
    0
}

unsafe extern "win64" fn _fstat64(fd: i32, out: *mut u8) -> i32 {
    fstat_into(fd, out, true)
}

unsafe extern "win64" fn _fstat64i32(fd: i32, out: *mut u8) -> i32 {
    fstat_into(fd, out, false)
}

extern "win64" fn _isatty(fd: i32) -> i32 {
    extern "C" {
        fn isatty(fd: i32) -> i32;
    }
    unsafe { isatty(fd) }
}

/// `_isctype(c, mask)` in the "C" locale (`_UPPER` 1, `_LOWER` 2, `_DIGIT`
/// 4, `_SPACE` 8, `_PUNCT` 0x10, `_CONTROL` 0x20, `_BLANK` 0x40, `_HEX`
/// 0x80, `_ALPHA` 0x103).
extern "win64" fn _isctype(c: i32, mask: i32) -> i32 {
    crate::iostream::classify(c) as i32 & mask
}

/// `bsearch(key, base, n, size, compare)` with a guest comparator.
unsafe extern "win64" fn bsearch(key: *const u8, base: *const u8, n: usize, size: usize, cmp: usize) -> *const u8 {
    let cmp: unsafe extern "win64" fn(*const u8, *const u8) -> i32 = std::mem::transmute(cmp);
    let (mut lo, mut hi) = (0usize, n);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let p = base.add(mid * size);
        match cmp(key, p) {
            0 => return p,
            c if c < 0 => hi = mid,
            _ => lo = mid + 1,
        }
    }
    std::ptr::null()
}
