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
        TryAcquireSRWLockShared,
        InitOnceExecuteOnce,
        InitOnceBeginInitialize,
        InitOnceComplete,
        InitializeConditionVariable,
        SleepConditionVariableCS,
        SleepConditionVariableSRW,
        WakeConditionVariable,
        WakeAllConditionVariable,
        InitializeSListHead,
        InterlockedPushEntrySList,
        InterlockedPopEntrySList,
        InterlockedFlushSList,
        QueryDepthSList,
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
        WaitResult::Abandoned(i) => 0x80 + i as u32, // WAIT_ABANDONED_0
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
    // MAXIMUM_WAIT_OBJECTS is 64.
    if n == 0 || n > 64 || hs.is_null() {
        set_error(87); // ERROR_INVALID_PARAMETER
        return WAIT_FAILED;
    }
    let list = std::slice::from_raw_parts(hs, n as usize);
    wait_code(handles::wait(list, all != 0, ms))
}
unsafe extern "win64" fn WaitForMultipleObjectsEx(n: u32, hs: *const Handle, all: BOOL, ms: u32, _a: BOOL) -> u32 {
    WaitForMultipleObjects(n, hs, all, ms)
}

// ------------------------------------------------------------------ events, mutexes, semaphores

pub(crate) fn new_event(manual: bool, initial: bool) -> Handle {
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
    handles::insert(Object::Mutex {
        owner,
        count,
        abandoned: false,
    })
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
        Object::Mutex { owner, count, .. } if *owner == me && *count > 0 => {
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
            if n <= 0 {
                return Err(87); // ERROR_INVALID_PARAMETER
            }
            if count.checked_add(n).is_none_or(|c| c > *max) {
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
    // The running thread holds its own reference to its object, so the
    // creator closing its handle right away (a common "detach") doesn't
    // destroy it while the thread still uses it.
    handles::duplicate(h);
    let on_exit = Box::new(move |code: u32| {
        handles::abandon_mutexes(handles::current_tid());
        handles::with(h, |o| {
            if let Object::Thread { done, exit_code, .. } = o {
                *done = true;
                *exit_code = code;
            }
        });
        handles::close(h);
    });
    if let Err(e) = hematite_loader::spawn_guest_thread(start, param, stack, before, on_exit) {
        eprintln!("hematite: CreateThread: {e}");
        handles::close(h);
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

/// An SRW lock (keyed by its guest address): any number of readers, or
/// one writer. Not re-entrant, as on Windows.
struct Srw {
    state: std::sync::Mutex<(u32, bool)>, // (readers, writer)
    cv: std::sync::Condvar,
}
static SRWS: std::sync::Mutex<Option<std::collections::HashMap<usize, std::sync::Arc<Srw>>>> =
    std::sync::Mutex::new(None);

fn srw(addr: usize) -> std::sync::Arc<Srw> {
    SRWS.lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(Default::default)
        .entry(addr)
        .or_insert_with(|| {
            std::sync::Arc::new(Srw {
                state: std::sync::Mutex::new((0, false)),
                cv: std::sync::Condvar::new(),
            })
        })
        .clone()
}

fn srw_acquire(addr: usize, shared: bool, try_only: bool) -> bool {
    let l = srw(addr);
    let mut s = l.state.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        let free = if shared { !s.1 } else { !s.1 && s.0 == 0 };
        if free {
            if shared {
                s.0 += 1;
            } else {
                s.1 = true;
            }
            return true;
        }
        if try_only {
            return false;
        }
        s = l.cv.wait(s).unwrap_or_else(|e| e.into_inner());
    }
}

fn srw_release(addr: usize, shared: bool) {
    let l = srw(addr);
    let mut s = l.state.lock().unwrap_or_else(|e| e.into_inner());
    if shared {
        s.0 = s.0.saturating_sub(1);
    } else {
        s.1 = false;
    }
    if s.0 == 0 && !s.1 {
        drop(s);
        l.cv.notify_all();
    }
}

extern "win64" fn InitializeSRWLock(_l: usize) {}
extern "win64" fn AcquireSRWLockExclusive(l: usize) {
    srw_acquire(l, false, false);
}
extern "win64" fn ReleaseSRWLockExclusive(l: usize) {
    srw_release(l, false);
}
extern "win64" fn AcquireSRWLockShared(l: usize) {
    srw_acquire(l, true, false);
}
extern "win64" fn ReleaseSRWLockShared(l: usize) {
    srw_release(l, true);
}
extern "win64" fn TryAcquireSRWLockExclusive(l: usize) -> u8 {
    u8::from(srw_acquire(l, false, true))
}
extern "win64" fn TryAcquireSRWLockShared(l: usize) -> u8 {
    u8::from(srw_acquire(l, true, true))
}

/// `InitOnceExecuteOnce(INIT_ONCE*, PINIT_ONCE_FN, param, context)`.
// INIT_ONCE is one pointer-sized value. We store `context | INIT_DONE` once
// initialization completes (contexts are at least 4-byte aligned, as on Windows).
const INIT_DONE: usize = 2;
const INIT_ONCE_CHECK_ONLY: u32 = 1;
const INIT_ONCE_INIT_FAILED: u32 = 4;

/// The lock serialising one INIT_ONCE's initializers (keyed off its address).
fn once_lock(once: *mut usize) -> usize {
    once as usize ^ 0x1
}

/// `InitOnceExecuteOnce(INIT_ONCE*, PINIT_ONCE_FN, param, context)`.
unsafe extern "win64" fn InitOnceExecuteOnce(once: *mut usize, f: usize, param: usize, ctx: *mut usize) -> BOOL {
    let lock = once_lock(once);
    handles::crit_enter(lock, false);
    let mut ok = TRUE;
    if *once & INIT_DONE == 0 {
        let f: extern "win64" fn(*mut usize, usize, *mut usize) -> BOOL = std::mem::transmute(f);
        let mut produced = 0usize;
        ok = f(once, param, &mut produced);
        if ok != 0 {
            *once = (produced & !3) | INIT_DONE;
        }
    }
    if ok != 0 && !ctx.is_null() {
        *ctx = *once & !3;
    }
    handles::crit_leave(lock);
    ok
}

/// `InitOnceBeginInitialize(INIT_ONCE*, flags, BOOL *pending, void **context)`.
/// The first caller gets `pending = TRUE` and holds the once-lock until
/// InitOnceComplete; later callers block until then.
unsafe extern "win64" fn InitOnceBeginInitialize(
    once: *mut usize,
    flags: u32,
    pending: *mut BOOL,
    ctx: *mut usize,
) -> BOOL {
    let done = |once: *mut usize| *once & INIT_DONE != 0;
    if flags & INIT_ONCE_CHECK_ONLY != 0 {
        if !done(once) {
            set_error(87);
            return FALSE;
        }
    } else if !done(once) {
        handles::crit_enter(once_lock(once), false);
        if !done(once) {
            *pending = TRUE;
            return TRUE; // caller initializes, then calls InitOnceComplete
        }
        handles::crit_leave(once_lock(once));
    }
    *pending = FALSE;
    if !ctx.is_null() {
        *ctx = *once & !3;
    }
    TRUE
}

/// `InitOnceComplete(INIT_ONCE*, flags, context)`.
unsafe extern "win64" fn InitOnceComplete(once: *mut usize, flags: u32, ctx: usize) -> BOOL {
    if flags & INIT_ONCE_INIT_FAILED == 0 {
        *once = (ctx & !3) | INIT_DONE;
    }
    handles::crit_leave(once_lock(once));
    TRUE
}

// ------------------------------------------------------------------ condition variables

/// Per-CONDITION_VARIABLE state, keyed by address. Waiters hold the
/// generation lock from before releasing their critical section until they
/// sleep, so a wake can't slip in between and be lost.
struct CondVar {
    generation: std::sync::Mutex<u64>,
    cv: std::sync::Condvar,
}

static CONDVARS: std::sync::Mutex<Option<std::collections::HashMap<usize, std::sync::Arc<CondVar>>>> =
    std::sync::Mutex::new(None);

fn condvar(addr: usize) -> std::sync::Arc<CondVar> {
    let mut g = CONDVARS.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(Default::default)
        .entry(addr)
        .or_insert_with(|| {
            std::sync::Arc::new(CondVar {
                generation: std::sync::Mutex::new(0),
                cv: std::sync::Condvar::new(),
            })
        })
        .clone()
}

const ERROR_TIMEOUT: u32 = 1460;

/// Sleep on a condition variable, releasing the critical section `lock`
/// while asleep.
pub(crate) fn condvar_sleep(cv_addr: usize, lock: usize, ms: u32) -> BOOL {
    condvar_sleep_with(cv_addr, ms, || {
        let depth = handles::crit_release_all(lock);
        move || handles::crit_reenter(lock, depth)
    })
}

/// Sleep on a condition variable: `release` drops the caller's lock (after
/// the wake generation is read, so no wake-up is lost) and returns how to
/// take it back.
fn condvar_sleep_with<R: FnOnce()>(cv_addr: usize, ms: u32, release: impl FnOnce() -> R) -> BOOL {
    let cv = condvar(cv_addr);
    let mut gen = cv.generation.lock().unwrap_or_else(|e| e.into_inner());
    let start = *gen;
    let reacquire = release();
    let mut timed_out = false;
    if ms == u32::MAX {
        while *gen == start {
            gen = cv.cv.wait(gen).unwrap_or_else(|e| e.into_inner());
        }
    } else {
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(ms as u64);
        while *gen == start {
            let now = std::time::Instant::now();
            if now >= deadline {
                timed_out = true;
                break;
            }
            gen = cv
                .cv
                .wait_timeout(gen, deadline - now)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
    drop(gen);
    reacquire();
    if timed_out {
        set_error(ERROR_TIMEOUT);
        FALSE
    } else {
        TRUE
    }
}

extern "win64" fn InitializeConditionVariable(cv: *mut usize) {
    if !cv.is_null() {
        unsafe { *cv = 0 };
    }
}
extern "win64" fn SleepConditionVariableCS(cv: usize, cs: usize, ms: u32) -> BOOL {
    condvar_sleep(cv, cs, ms)
}
/// CONDITION_VARIABLE_LOCKMODE_SHARED (1): the caller holds `srw` shared.
extern "win64" fn SleepConditionVariableSRW(cv: usize, srw: usize, ms: u32, flags: u32) -> BOOL {
    let shared = flags & 1 != 0;
    condvar_sleep_with(cv, ms, || {
        srw_release(srw, shared);
        move || {
            srw_acquire(srw, shared, false);
        }
    })
}
/// Wake one or all sleepers on the condition variable at `cv`.
pub(crate) fn condvar_wake(cv: usize, all: bool) {
    let c = condvar(cv);
    *c.generation.lock().unwrap_or_else(|e| e.into_inner()) += 1;
    if all {
        c.cv.notify_all();
    } else {
        c.cv.notify_one();
    }
}

extern "win64" fn WakeConditionVariable(cv: usize) {
    let c = condvar(cv);
    *c.generation.lock().unwrap_or_else(|e| e.into_inner()) += 1;
    c.cv.notify_one();
}
extern "win64" fn WakeAllConditionVariable(cv: usize) {
    let c = condvar(cv);
    *c.generation.lock().unwrap_or_else(|e| e.into_inner()) += 1;
    c.cv.notify_all();
}

// ------------------------------------------------------------------ interlocked singly linked lists

// SLIST_HEADER is 16 bytes: we keep the first entry pointer in the low
// 8 bytes and the depth in the high 8, guarded by one lock. SLIST_ENTRY
// is a single `Next` pointer.
static SLIST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

unsafe extern "win64" fn InitializeSListHead(head: *mut u64) {
    *head = 0;
    *head.add(1) = 0;
}
unsafe extern "win64" fn InterlockedPushEntrySList(head: *mut u64, entry: *mut u64) -> u64 {
    let _g = SLIST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let old = *head;
    *entry = old;
    *head = entry as u64;
    *head.add(1) += 1;
    old
}
unsafe extern "win64" fn InterlockedPopEntrySList(head: *mut u64) -> u64 {
    let _g = SLIST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let first = *head;
    if first != 0 {
        *head = *(first as *const u64);
        *head.add(1) -= 1;
    }
    first
}
unsafe extern "win64" fn InterlockedFlushSList(head: *mut u64) -> u64 {
    let _g = SLIST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let first = *head;
    *head = 0;
    *head.add(1) = 0;
    first
}
unsafe extern "win64" fn QueryDepthSList(head: *mut u64) -> u16 {
    let _g = SLIST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    *head.add(1) as u16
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

/// Freed TLS indexes, reused by TlsAlloc. Each index has a generation;
/// a value stored under an older generation reads as 0, as Windows clears
/// a reused index in every thread.
static FREE_TLS: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());
static TLS_GEN: [AtomicU32; TLS_SLOTS as usize] = [const { AtomicU32::new(0) }; TLS_SLOTS as usize];
thread_local! {
    static TLS_SET_GEN: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
}

extern "win64" fn TlsAlloc() -> u32 {
    if let Some(i) = FREE_TLS.lock().unwrap_or_else(|e| e.into_inner()).pop() {
        return i;
    }
    let i = NEXT_TLS.fetch_add(1, Ordering::Relaxed);
    if i >= TLS_SLOTS {
        u32::MAX // TLS_OUT_OF_INDEXES
    } else {
        i
    }
}
extern "win64" fn TlsFree(i: u32) -> BOOL {
    if i >= NEXT_TLS.load(Ordering::Relaxed).min(TLS_SLOTS) {
        set_error(87);
        return FALSE;
    }
    TLS_GEN[i as usize].fetch_add(1, Ordering::AcqRel);
    FREE_TLS.lock().unwrap_or_else(|e| e.into_inner()).push(i);
    TRUE
}
extern "win64" fn TlsGetValue(i: u32) -> usize {
    set_error(0);
    if i >= TLS_SLOTS {
        return 0;
    }
    let current = TLS_GEN[i as usize].load(Ordering::Acquire);
    let set = TLS_SET_GEN.with(|g| g.borrow().get(i as usize).copied().unwrap_or(0));
    if set != current {
        return 0;
    }
    slot_get(&TLS, i)
}
extern "win64" fn TlsSetValue(i: u32, v: usize) -> BOOL {
    if i >= TLS_SLOTS {
        set_error(87);
        return FALSE;
    }
    let current = TLS_GEN[i as usize].load(Ordering::Acquire);
    TLS_SET_GEN.with(|g| {
        let mut g = g.borrow_mut();
        if g.len() <= i as usize {
            g.resize(i as usize + 1, 0);
        }
        g[i as usize] = current;
    });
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
