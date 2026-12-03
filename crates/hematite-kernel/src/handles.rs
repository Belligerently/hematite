// SPDX-License-Identifier: GPL-3.0-or-later
//! Guest HANDLE table and the waitable objects behind it.
//!
//! All waitable state lives under one lock with one condition variable.
//! That keeps WaitForMultipleObjects simple and correct; it can be made
//! finer-grained later if it shows up in profiles.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub type Handle = usize;

pub const INVALID_HANDLE_VALUE: Handle = usize::MAX;
/// GetCurrentProcess() / GetCurrentThread() pseudo-handles.
pub const CURRENT_PROCESS: Handle = usize::MAX;
pub const CURRENT_THREAD: Handle = usize::MAX - 1;

const FD_HANDLE_BASE: Handle = 0x1000;

/// STD_INPUT_HANDLE / STD_OUTPUT_HANDLE / STD_ERROR_HANDLE as passed in a DWORD.
pub fn std_handle(which: u32) -> Option<Handle> {
    let fd = match which as i32 {
        -10 => 0,
        -11 => 1,
        -12 => 2,
        _ => return None,
    };
    Some(FD_HANDLE_BASE + fd * 4)
}

/// The host file descriptor behind a standard-stream handle.
pub fn std_fd_of(h: Handle) -> Option<i32> {
    if (FD_HANDLE_BASE..FD_HANDLE_BASE + 12).contains(&h) && (h - FD_HANDLE_BASE).is_multiple_of(4) {
        Some(((h - FD_HANDLE_BASE) / 4) as i32)
    } else {
        None
    }
}

pub enum Object {
    Event {
        manual_reset: bool,
        signaled: bool,
    },
    Thread {
        done: bool,
        exit_code: u32,
        suspended: bool,
    },
    Mutex {
        owner: u32,
        count: u32,
        /// Its owner exited without releasing it; the next wait reports
        /// WAIT_ABANDONED.
        abandoned: bool,
    },
    Semaphore {
        count: i32,
        max: i32,
    },
    File(Arc<crate::files::OpenFile>),
    /// FindFirstFile results still to hand out.
    Find(crate::files::FindState),
    /// CreateFileMapping: a host fd (dup'd file or memfd) and its size.
    Mapping {
        fd: i32,
        size: u64,
        writable: bool,
    },
}

impl Object {
    fn is_signaled(&self, tid: u32) -> bool {
        match self {
            Object::Event { signaled, .. } => *signaled,
            Object::Thread { done, .. } => *done,
            Object::Mutex { owner, .. } => *owner == 0 || *owner == tid,
            Object::Semaphore { count, .. } => *count > 0,
            Object::File(_) | Object::Find(_) | Object::Mapping { .. } => true,
        }
    }

    /// Side effects of a successful wait (auto-reset, ownership, counts).
    /// True when it took over an abandoned mutex.
    fn consume(&mut self, tid: u32) -> bool {
        match self {
            Object::Event {
                manual_reset: false,
                signaled,
            } => *signaled = false,
            Object::Mutex {
                owner,
                count,
                abandoned,
            } => {
                *owner = tid;
                *count += 1;
                return std::mem::take(abandoned);
            }
            Object::Semaphore { count, .. } => *count -= 1,
            _ => {}
        }
        false
    }
}

struct Entry {
    obj: Object,
    refs: u32,
}

pub struct Table {
    next: Handle,
    objects: HashMap<Handle, Entry>,
}

static TABLE: Mutex<Option<Table>> = Mutex::new(None);
static CHANGED: Condvar = Condvar::new();

pub fn lock() -> MutexGuard<'static, Option<Table>> {
    TABLE.lock().unwrap_or_else(|e| e.into_inner())
}

fn table(g: &mut Option<Table>) -> &mut Table {
    // Handle values are multiples of 4 like on Windows, starting well away
    // from the std-stream range.
    g.get_or_insert_with(|| Table {
        next: 0x10000,
        objects: HashMap::new(),
    })
}

pub fn insert(obj: Object) -> Handle {
    let mut g = lock();
    let t = table(&mut g);
    let h = t.next;
    t.next += 4;
    t.objects.insert(h, Entry { obj, refs: 1 });
    h
}

/// Run `f` on the object behind `h` (with the table locked). Wakes waiters afterwards.
pub fn with<R>(h: Handle, f: impl FnOnce(&mut Object) -> R) -> Option<R> {
    let mut g = lock();
    let r = table(&mut g).objects.get_mut(&h).map(|e| f(&mut e.obj));
    drop(g);
    CHANGED.notify_all();
    r
}

pub fn close(h: Handle) -> bool {
    let mut g = lock();
    let t = table(&mut g);
    match t.objects.get_mut(&h) {
        Some(e) if e.refs > 1 => {
            e.refs -= 1;
            true
        }
        Some(_) => {
            if let Some(Entry {
                obj: Object::Mapping { fd, .. },
                ..
            }) = t.objects.remove(&h)
            {
                unsafe { crate::sys::close(fd) };
            }
            true
        }
        None => false,
    }
}

pub fn duplicate(h: Handle) -> Option<Handle> {
    let mut g = lock();
    let e = table(&mut g).objects.get_mut(&h)?;
    e.refs += 1;
    Some(h)
}

pub fn current_tid() -> u32 {
    unsafe { crate::sys::syscall(crate::sys::SYS_GETTID) as u32 }
}

pub enum WaitResult {
    Object(usize),
    /// The object at this index was a mutex whose owner exited holding it.
    Abandoned(usize),
    Timeout,
    Invalid,
}

/// WaitForSingleObject / WaitForMultipleObjects. `timeout_ms == u32::MAX` waits forever.
pub fn wait(handles: &[Handle], wait_all: bool, timeout_ms: u32) -> WaitResult {
    let tid = current_tid();
    let deadline = (timeout_ms != u32::MAX).then(|| Instant::now() + Duration::from_millis(timeout_ms as u64));
    let mut g = lock();
    loop {
        let t = table(&mut g);
        if handles.iter().any(|h| !t.objects.contains_key(h)) {
            return WaitResult::Invalid;
        }
        let ready: Vec<bool> = handles.iter().map(|h| t.objects[h].obj.is_signaled(tid)).collect();
        if wait_all {
            if ready.iter().all(|&r| r) {
                let mut abandoned = None;
                for (i, h) in handles.iter().enumerate() {
                    if t.objects.get_mut(h).unwrap().obj.consume(tid) && abandoned.is_none() {
                        abandoned = Some(i);
                    }
                }
                return abandoned.map_or(WaitResult::Object(0), WaitResult::Abandoned);
            }
        } else if let Some(i) = ready.iter().position(|&r| r) {
            if t.objects.get_mut(&handles[i]).unwrap().obj.consume(tid) {
                return WaitResult::Abandoned(i);
            }
            return WaitResult::Object(i);
        }
        match deadline {
            None => g = CHANGED.wait(g).unwrap_or_else(|e| e.into_inner()),
            Some(d) => {
                let now = Instant::now();
                if now >= d {
                    return WaitResult::Timeout;
                }
                g = CHANGED.wait_timeout(g, d - now).unwrap_or_else(|e| e.into_inner()).0;
            }
        }
    }
}

/// A thread exited: release the mutexes it still owns, marked abandoned.
pub fn abandon_mutexes(tid: u32) {
    let mut g = lock();
    for e in table(&mut g).objects.values_mut() {
        if let Object::Mutex {
            owner,
            count,
            abandoned,
        } = &mut e.obj
        {
            if *owner == tid && *count > 0 {
                *owner = 0;
                *count = 0;
                *abandoned = true;
            }
        }
    }
    drop(g);
    CHANGED.notify_all();
}

/// Block until `cond` holds for the object behind `h` (used for CREATE_SUSPENDED).
pub fn wait_until(h: Handle, cond: impl Fn(&Object) -> bool) {
    let mut g = lock();
    loop {
        match table(&mut g).objects.get(&h) {
            Some(e) if !cond(&e.obj) => g = CHANGED.wait(g).unwrap_or_else(|e| e.into_inner()),
            _ => return,
        }
    }
}

// ------------------------------------------------------------------ critical sections

/// CRITICAL_SECTION is a guest struct; we key our own recursive lock by its address.
struct CritSec {
    state: Mutex<(u32, u32)>, // (owner tid, recursion count)
    cv: Condvar,
}

static CRIT: Mutex<Option<HashMap<usize, Arc<CritSec>>>> = Mutex::new(None);

fn crit(addr: usize) -> Arc<CritSec> {
    let mut g = CRIT.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(HashMap::new)
        .entry(addr)
        .or_insert_with(|| {
            Arc::new(CritSec {
                state: Mutex::new((0, 0)),
                cv: Condvar::new(),
            })
        })
        .clone()
}

pub fn crit_init(addr: usize) {
    let mut g = CRIT.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(HashMap::new).insert(
        addr,
        Arc::new(CritSec {
            state: Mutex::new((0, 0)),
            cv: Condvar::new(),
        }),
    );
}

pub fn crit_delete(addr: usize) {
    let mut g = CRIT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(m) = g.as_mut() {
        m.remove(&addr);
    }
}

pub fn crit_enter(addr: usize, try_only: bool) -> bool {
    let cs = crit(addr);
    let me = current_tid();
    let mut s = cs.state.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if s.0 == 0 || s.0 == me {
            s.0 = me;
            s.1 += 1;
            return true;
        }
        if try_only {
            return false;
        }
        s = cs.cv.wait(s).unwrap_or_else(|e| e.into_inner());
    }
}

/// Fully release a critical section held by this thread; returns the
/// recursion count to restore later with [`crit_reenter`].
pub fn crit_release_all(addr: usize) -> u32 {
    let cs = crit(addr);
    let mut s = cs.state.lock().unwrap_or_else(|e| e.into_inner());
    let n = s.1;
    s.0 = 0;
    s.1 = 0;
    drop(s);
    cs.cv.notify_one();
    n
}

/// Re-acquire a critical section with the given recursion count.
pub fn crit_reenter(addr: usize, count: u32) {
    crit_enter(addr, false);
    let cs = crit(addr);
    let mut s = cs.state.lock().unwrap_or_else(|e| e.into_inner());
    s.1 = count.max(1);
}

/// Whether the calling thread holds the critical section at `addr`.
pub fn crit_owned_by_current(addr: usize) -> bool {
    let cs = crit(addr);
    let s = cs.state.lock().unwrap_or_else(|e| e.into_inner());
    s.0 == current_tid() && s.1 > 0
}

pub fn crit_leave(addr: usize) {
    let cs = crit(addr);
    let mut s = cs.state.lock().unwrap_or_else(|e| e.into_inner());
    if s.1 > 0 {
        s.1 -= 1;
        if s.1 == 0 {
            s.0 = 0;
            drop(s);
            cs.cv.notify_one();
        }
    }
}
