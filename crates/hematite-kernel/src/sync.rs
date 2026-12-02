// SPDX-License-Identifier: GPL-3.0-or-later
//! Threads, waitable objects, critical sections and thread-local storage.

#![allow(non_snake_case)]

use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;

use crate::handles::{self, Handle, Object, WaitResult, CURRENT_THREAD};
use crate::kernel32::{set_error, BOOL, FALSE, TRUE};
use crate::ExportAddr;

const WAIT_OBJECT_0: u32 = 0;
const WAIT_TIMEOUT: u32 = 0x102;
const WAIT_FAILED: u32 = u32::MAX;
const STILL_ACTIVE: u32 = 259;
const CREATE_SUSPENDED: u32 = 0x4;
const CREATE_EVENT_MANUAL_RESET: u32 = 0x1;
const CREATE_EVENT_INITIAL_SET: u32 = 0x2;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_NOT_ENOUGH_MEMORY: u32 = 8;
const ERROR_TOO_MANY_POSTS: u32 = 298;
const ERROR_NOT_OWNER: u32 = 288;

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
        CloseHandle,
        DuplicateHandle,
        CreateEventA,
        CreateEventW,
        CreateEventExA,
        CreateEventExW,
        SetEvent,
        ResetEvent,
        CreateMutexA,
        CreateMutexW,
        CreateMutexExW,
        ReleaseMutex,
        CreateSemaphoreA,
        CreateSemaphoreW,
        CreateSemaphoreExW,
        ReleaseSemaphore,
        WaitForSingleObject,
        WaitForSingleObjectEx,
        WaitForMultipleObjects,
        WaitForMultipleObjectsEx,
        CreateThread,
        ResumeThread,
        GetExitCodeThread,
        GetThreadId,
        ExitThread,
        GetThreadPriority,
        SetThreadPriority,
        SuspendThread,
        GetThreadContext,
        SetThreadContext,
        InitializeCriticalSection,
        InitializeCriticalSectionAndSpinCount,
        InitializeCriticalSectionEx,
        EnterCriticalSection,
        TryEnterCriticalSection,
        LeaveCriticalSection,
        DeleteCriticalSection,
        TlsAlloc,
        TlsFree,
        TlsGetValue,
        TlsSetValue,
        FlsAlloc,
        FlsFree,
        FlsGetValue,
        FlsSetValue,
        InitializeSRWLock,
        AcquireSRWLockExclusive,
        ReleaseSRWLockExclusive,
        AcquireSRWLockShared,
        ReleaseSRWLockShared,
        TryAcquireSRWLockExclusive,
        InitOnceExecuteOnce,
    )
}

// ------------------------------------------------------------------ handles & waits

extern "win64" fn CloseHandle(h: Handle) -> BOOL {
    if handles::std_fd_of(h).is_some() || h == CURRENT_THREAD || h == handles::CURRENT_PROCESS {
        return TRUE;
    }
    if handles::close(h) {
        TRUE
    } else {
        set_error(ERROR_INVALID_HANDLE);
        FALSE
    }
}

unsafe extern "win64" fn DuplicateHandle(
    _src_proc: Handle,
    src: Handle,
    _dst_proc: Handle,
    out: *mut Handle,
    _access: u32,
    _inherit: BOOL,
    _options: u32,
) -> BOOL {
    let dup = if handles::std_fd_of(src).is_some() || src == handles::CURRENT_PROCESS {
        Some(src)
    } else if src == CURRENT_THREAD {
        // A real handle to the calling thread (winpthreads relies on this).
        handles::duplicate(current_thread_handle())
    } else {
        handles::duplicate(src)
    };
    match dup {
        Some(h) => {
            if !out.is_null() {
                *out = h;
            }
            TRUE
        }
        None => {
            set_error(ERROR_INVALID_HANDLE);
            FALSE
        }
    }
}

fn wait_code(r: WaitResult) -> u32 {
    match r {
        WaitResult::Object(i) => WAIT_OBJECT_0 + i as u32,
        WaitResult::Timeout => WAIT_TIMEOUT,
        WaitResult::Invalid => {
            set_error(ERROR_INVALID_HANDLE);
            WAIT_FAILED
        }
    }
}

extern "win64" fn WaitForSingleObject(h: Handle, ms: u32) -> u32 {
    wait_code(handles::wait(&[h], false, ms))
}
extern "win64" fn WaitForSingleObjectEx(h: Handle, ms: u32, _alertable: BOOL) -> u32 {
    WaitForSingleObject(h, ms)
}
unsafe extern "win64" fn WaitForMultipleObjects(n: u32, hs: *const Handle, all: BOOL, ms: u32) -> u32 {
    let list = std::slice::from_raw_parts(hs, n as usize);
    wait_code(handles::wait(list, all != 0, ms))
}
unsafe extern "win64" fn WaitForMultipleObjectsEx(n: u32, hs: *const Handle, all: BOOL, ms: u32, _a: BOOL) -> u32 {
    WaitForMultipleObjects(n, hs, all, ms)
}

// ------------------------------------------------------------------ events, mutexes, semaphores

fn new_event(manual: bool, initial: bool) -> Handle {
    handles::insert(Object::Event {
        manual_reset: manual,
        signaled: initial,
    })
}
extern "win64" fn CreateEventA(_sa: usize, manual: BOOL, initial: BOOL, _name: usize) -> Handle {
    new_event(manual != 0, initial != 0)
}
extern "win64" fn CreateEventW(_sa: usize, manual: BOOL, initial: BOOL, _name: usize) -> Handle {
    new_event(manual != 0, initial != 0)
}
extern "win64" fn CreateEventExA(_sa: usize, _name: usize, flags: u32, _access: u32) -> Handle {
    new_event(
        flags & CREATE_EVENT_MANUAL_RESET != 0,
        flags & CREATE_EVENT_INITIAL_SET != 0,
    )
}
extern "win64" fn CreateEventExW(_sa: usize, _name: usize, flags: u32, _access: u32) -> Handle {
    CreateEventExA(_sa, _name, flags, _access)
}
fn set_event(h: Handle, value: bool) -> BOOL {
    let ok = handles::with(h, |o| match o {
        Object::Event { signaled, .. } => {
            *signaled = value;
            true
        }
        _ => false,
    });
    if ok == Some(true) {
        TRUE
    } else {
        set_error(ERROR_INVALID_HANDLE);
        FALSE
    }
}
extern "win64" fn SetEvent(h: Handle) -> BOOL {
    set_event(h, true)
}
extern "win64" fn ResetEvent(h: Handle) -> BOOL {
    set_event(h, false)
}

fn new_mutex(owned: bool) -> Handle {
    let (owner, count) = if owned { (handles::current_tid(), 1) } else { (0, 0) };
    handles::insert(Object::Mutex { owner, count })
}
extern "win64" fn CreateMutexA(_sa: usize, owned: BOOL, _name: usize) -> Handle {
    new_mutex(owned != 0)
}
extern "win64" fn CreateMutexW(_sa: usize, owned: BOOL, _name: usize) -> Handle {
    new_mutex(owned != 0)
}
extern "win64" fn CreateMutexExW(_sa: usize, _name: usize, flags: u32, _access: u32) -> Handle {
    new_mutex(flags & 1 != 0)
}
extern "win64" fn ReleaseMutex(h: Handle) -> BOOL {
    let me = handles::current_tid();
    let r = handles::with(h, |o| match o {
        Object::Mutex { owner, count } if *owner == me && *count > 0 => {
            *count -= 1;
            if *count == 0 {
                *owner = 0;
            }
            Ok(())
        }
        Object::Mutex { .. } => Err(ERROR_NOT_OWNER),
        _ => Err(ERROR_INVALID_HANDLE),
    });
    match r {
        Some(Ok(())) => TRUE,
        Some(Err(e)) => {
            set_error(e);
            FALSE
        }
        None => {
            set_error(ERROR_INVALID_HANDLE);
            FALSE
        }
    }
}

extern "win64" fn CreateSemaphoreA(_sa: usize, initial: i32, max: i32, _name: usize) -> Handle {
    handles::insert(Object::Semaphore { count: initial, max })
}
extern "win64" fn CreateSemaphoreW(_sa: usize, initial: i32, max: i32, _name: usize) -> Handle {
    CreateSemaphoreA(_sa, initial, max, _name)
}
extern "win64" fn CreateSemaphoreExW(_sa: usize, initial: i32, max: i32, _name: usize, _f: u32, _a: u32) -> Handle {
    CreateSemaphoreA(_sa, initial, max, _name)
}
unsafe extern "win64" fn ReleaseSemaphore(h: Handle, n: i32, prev: *mut i32) -> BOOL {
    let r = handles::with(h, |o| match o {
        Object::Semaphore { count, max } => {
            if *count + n > *max {
                return Err(ERROR_TOO_MANY_POSTS);
            }
            let old = *count;
            *count += n;
            Ok(old)
        }
        _ => Err(ERROR_INVALID_HANDLE),
    });
    match r {
        Some(Ok(old)) => {
            if !prev.is_null() {
                *prev = old;
            }
            TRUE
        }
        Some(Err(e)) => {
            set_error(e);
            FALSE
        }
        None => {
            set_error(ERROR_INVALID_HANDLE);
            FALSE
        }
    }
}

// ------------------------------------------------------------------ threads

/// ExitThread: return from the thread's start routine with `code`, from any depth.
extern "win64" fn ExitThread(code: u32) -> ! {
    hematite_loader::exit_guest_thread(code)
}

extern "win64" fn GetThreadPriority(_h: Handle) -> i32 {
    0 // THREAD_PRIORITY_NORMAL
}

/// Priorities are accepted but not applied yet.
extern "win64" fn SetThreadPriority(_h: Handle, _prio: i32) -> BOOL {
    TRUE
}

/// Suspending a running thread asynchronously isn't supported yet.
extern "win64" fn SuspendThread(_h: Handle) -> u32 {
    set_error(50); // ERROR_NOT_SUPPORTED
    u32::MAX
}

/// Reading or writing another thread's registers isn't supported yet.
extern "win64" fn GetThreadContext(_h: Handle, _ctx: usize) -> BOOL {
    set_error(50);
    FALSE
}

extern "win64" fn SetThreadContext(_h: Handle, _ctx: usize) -> BOOL {
    set_error(50);
    FALSE
}

thread_local! {
    /// Handle of the thread object for the current thread (0 until needed).
    static SELF_HANDLE: std::cell::Cell<Handle> = const { std::cell::Cell::new(0) };
}

/// The thread object for the calling thread. Threads made by CreateThread
/// already have one; others (the main thread) get one on first use.
fn current_thread_handle() -> Handle {
    SELF_HANDLE.with(|c| {
        if c.get() == 0 {
            c.set(handles::insert(Object::Thread {
                done: false,
                exit_code: STILL_ACTIVE,
                suspended: false,
            }));
        }
        c.get()
    })
}

pub(crate) unsafe extern "win64" fn CreateThread(
    _sa: usize,
    stack: usize,
    start: usize,
    param: usize,
    flags: u32,
    tid_out: *mut u32,
) -> Handle {
    let suspended = flags & CREATE_SUSPENDED != 0;
    let h = handles::insert(Object::Thread {
        done: false,
        exit_code: STILL_ACTIVE,
        suspended,
    });
    let (tx, rx) = mpsc::channel();
    let before = Box::new(move || {
        SELF_HANDLE.with(|c| c.set(h));
        let _ = tx.send(handles::current_tid());
        handles::wait_until(h, |o| !matches!(o, Object::Thread { suspended: true, .. }));
    });
    let on_exit = Box::new(move |code: u32| {
        handles::with(h, |o| {
            if let Object::Thread { done, exit_code, .. } = o {
                *done = true;
                *exit_code = code;
            }
        });
    });
    if let Err(e) = hematite_loader::spawn_guest_thread(start, param, stack, before, on_exit) {
        eprintln!("hematite: CreateThread: {e}");
        handles::close(h);
        set_error(ERROR_NOT_ENOUGH_MEMORY);
        return 0;
    }
    let tid = rx.recv().unwrap_or(0);
    if !tid_out.is_null() {
        *tid_out = tid;
    }
    h
}

extern "win64" fn ResumeThread(h: Handle) -> u32 {
    handles::with(h, |o| match o {
        Object::Thread { suspended, .. } => {
            let was = u32::from(*suspended);
            *suspended = false;
            was
        }
        _ => u32::MAX,
    })
    .unwrap_or(u32::MAX)
}

unsafe extern "win64" fn GetExitCodeThread(h: Handle, out: *mut u32) -> BOOL {
    let code = handles::with(h, |o| match o {
        Object::Thread { exit_code, .. } => Some(*exit_code),
        _ => None,
    })
    .flatten();
    match code {
        Some(c) => {
            *out = c;
            TRUE
        }
        None => {
            set_error(ERROR_INVALID_HANDLE);
            FALSE
        }
    }
}

extern "win64" fn GetThreadId(_h: Handle) -> u32 {
    // Thread ids of other threads aren't tracked yet; the caller's is the common case.
    handles::current_tid()
}

// ------------------------------------------------------------------ critical sections & SRW locks

extern "win64" fn InitializeCriticalSection(cs: usize) {
    handles::crit_init(cs);
}
extern "win64" fn InitializeCriticalSectionAndSpinCount(cs: usize, _spin: u32) -> BOOL {
    handles::crit_init(cs);
    TRUE
}
extern "win64" fn InitializeCriticalSectionEx(cs: usize, _spin: u32, _flags: u32) -> BOOL {
    handles::crit_init(cs);
    TRUE
}
extern "win64" fn EnterCriticalSection(cs: usize) {
    handles::crit_enter(cs, false);
}
extern "win64" fn TryEnterCriticalSection(cs: usize) -> BOOL {
    BOOL::from(handles::crit_enter(cs, true))
}
extern "win64" fn LeaveCriticalSection(cs: usize) {
    handles::crit_leave(cs);
}
extern "win64" fn DeleteCriticalSection(cs: usize) {
    handles::crit_delete(cs);
}

// SRW locks are treated as exclusive locks for now (correct, just less concurrent).
extern "win64" fn InitializeSRWLock(_l: usize) {}
extern "win64" fn AcquireSRWLockExclusive(l: usize) {
    handles::crit_enter(l, false);
}
extern "win64" fn ReleaseSRWLockExclusive(l: usize) {
    handles::crit_leave(l);
}
extern "win64" fn AcquireSRWLockShared(l: usize) {
    handles::crit_enter(l, false);
}
extern "win64" fn ReleaseSRWLockShared(l: usize) {
    handles::crit_leave(l);
}
extern "win64" fn TryAcquireSRWLockExclusive(l: usize) -> u8 {
    u8::from(handles::crit_enter(l, true))
}

/// `InitOnceExecuteOnce(INIT_ONCE*, PINIT_ONCE_FN, param, context)`.
unsafe extern "win64" fn InitOnceExecuteOnce(once: *mut usize, f: usize, param: usize, ctx: *mut usize) -> BOOL {
    let key = once as usize;
    handles::crit_enter(key ^ 0x1, false);
    let mut ok = TRUE;
    if *once == 0 {
        let f: extern "win64" fn(*mut usize, usize, *mut usize) -> BOOL = std::mem::transmute(f);
        ok = f(once, param, ctx);
        if ok != 0 {
            *once = 1;
        }
    }
    handles::crit_leave(key ^ 0x1);
    ok
}

// ------------------------------------------------------------------ thread-local storage

const TLS_SLOTS: u32 = 1088;
static NEXT_TLS: AtomicU32 = AtomicU32::new(0);
static NEXT_FLS: AtomicU32 = AtomicU32::new(0);

thread_local! {
    static TLS: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    static FLS: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

fn slot_get(v: &'static std::thread::LocalKey<RefCell<Vec<usize>>>, i: u32) -> usize {
    v.with(|s| s.borrow().get(i as usize).copied().unwrap_or(0))
}
fn slot_set(v: &'static std::thread::LocalKey<RefCell<Vec<usize>>>, i: u32, val: usize) {
    v.with(|s| {
        let mut s = s.borrow_mut();
        if s.len() <= i as usize {
            s.resize(i as usize + 1, 0);
        }
        s[i as usize] = val;
    })
}

extern "win64" fn TlsAlloc() -> u32 {
    let i = NEXT_TLS.fetch_add(1, Ordering::Relaxed);
    if i >= TLS_SLOTS {
        u32::MAX // TLS_OUT_OF_INDEXES
    } else {
        i
    }
}
extern "win64" fn TlsFree(_i: u32) -> BOOL {
    TRUE
}
extern "win64" fn TlsGetValue(i: u32) -> usize {
    set_error(0);
    slot_get(&TLS, i)
}
extern "win64" fn TlsSetValue(i: u32, v: usize) -> BOOL {
    slot_set(&TLS, i, v);
    TRUE
}
extern "win64" fn FlsAlloc(_callback: usize) -> u32 {
    NEXT_FLS.fetch_add(1, Ordering::Relaxed)
}
extern "win64" fn FlsFree(_i: u32) -> BOOL {
    TRUE
}
extern "win64" fn FlsGetValue(i: u32) -> usize {
    slot_get(&FLS, i)
}
extern "win64" fn FlsSetValue(i: u32, v: usize) -> BOOL {
    slot_set(&FLS, i, v);
    TRUE
}
