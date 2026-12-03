// SPDX-License-Identifier: GPL-3.0-or-later
//! WinRT async operations (`IAsyncAction`/`IAsyncInfo`) completed by the
//! host.
//!
//! An action starts in `Started`; [`complete`] moves it to `Completed` (or
//! `Error`) and calls its completion handler, which may be set before or
//! after completion (a late handler is called right away, as on Windows).

#![allow(clippy::missing_safety_doc)]

use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::com::{self, guid, Class, ClassInfo, Guid, Interface, E_POINTER, HRESULT, S_OK};

const IID_IASYNCACTION: Guid = guid(
    0x5a648006,
    0x843a,
    0x4da9,
    [0x86, 0x5b, 0x9d, 0x26, 0xe5, 0xdf, 0xad, 0x7b],
);
const IID_IASYNCINFO: Guid = guid(0x00000036, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);

const E_ILLEGAL_METHOD_CALL: HRESULT = 0x8000_000Eu32 as i32;
const E_ILLEGAL_DELEGATE_ASSIGNMENT: HRESULT = 0x8000_0018u32 as i32;

/// `AsyncStatus`.
const STARTED: u32 = 0;
const COMPLETED: u32 = 1;
const CANCELED: u32 = 2;
const ERROR: u32 = 3;

struct Action {
    id: u32,
    status: AtomicU32,
    error: AtomicI32,
    /// (handler, already called)
    handler: Mutex<(u64, bool)>,
}

/// A handler set but never invoked (the action never finished) is released
/// with the action.
impl Drop for Action {
    fn drop(&mut self) {
        let h = self.handler.get_mut().unwrap_or_else(|e| e.into_inner()).0;
        if h != 0 {
            unsafe { guest_release(h) };
        }
    }
}

static NEXT_ID: AtomicU32 = AtomicU32::new(1);

macro_rules! p {
    ($f:expr) => {
        Some($f as *const () as usize)
    };
}

/// A new, started `IAsyncAction` (one reference).
pub(crate) fn new_action() -> u64 {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let class = com::class_info(&CLASS, || Class {
        name: "Windows.Foundation.IAsyncAction",
        interfaces: vec![
            Interface {
                name: "IAsyncAction",
                iid: IID_IASYNCACTION,
                methods: vec![
                    ("put_Completed", p!(put_completed)),
                    ("get_Completed", p!(get_completed)),
                    ("GetResults", p!(get_results)),
                ],
            },
            Interface {
                name: "IAsyncInfo",
                iid: IID_IASYNCINFO,
                methods: vec![
                    ("get_Id", p!(get_id)),
                    ("get_Status", p!(get_status)),
                    ("get_ErrorCode", p!(get_error_code)),
                    ("Cancel", p!(cancel)),
                    ("Close", p!(close)),
                ],
            },
        ],
    });
    com::create(
        class,
        Action {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            status: AtomicU32::new(STARTED),
            error: AtomicI32::new(0),
            handler: Mutex::new((0, false)),
        },
    )
}

unsafe fn action<'a>(this: u64) -> &'a Action {
    com::data::<Action>(this)
}

/// The action's `IAsyncAction` pointer (whichever interface `this` is).
unsafe fn default_iface(this: u64) -> u64 {
    let mut p = 0u64;
    com::query(this, &IID_IASYNCACTION, &mut p);
    com::release(p);
    p
}

/// Finish the action with `hr` and call its completion handler.
pub(crate) unsafe fn complete(this: u64, hr: HRESULT) {
    let a = action(this);
    let status = if hr >= 0 { COMPLETED } else { ERROR };
    if a.status.load(Ordering::Acquire) != STARTED {
        return; // already canceled
    }
    // The error code first: a thread that sees the new status must see it.
    a.error.store(hr, Ordering::Release);
    if a.status
        .compare_exchange(STARTED, status, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return; // canceled meanwhile
    }
    com::trace!("async action {} completed with {:#010x}", a.id, hr as u32);
    notify(this);
}

unsafe fn notify(this: u64) {
    let a = action(this);
    let handler = {
        let mut h = a.handler.lock().unwrap_or_else(|e| e.into_inner());
        if h.0 == 0 || h.1 {
            return;
        }
        h.1 = true;
        h.0
    };
    // AsyncActionCompletedHandler::Invoke(asyncInfo, status)
    let invoke: unsafe extern "win64" fn(u64, u64, u32) -> HRESULT =
        std::mem::transmute(*(*(handler as *const *const usize)).add(3));
    invoke(handler, default_iface(this), a.status.load(Ordering::Acquire));
    // Invoked once: drop our reference (and whatever the handler captured).
    let h = std::mem::take(&mut a.handler.lock().unwrap_or_else(|e| e.into_inner()).0);
    if h != 0 {
        guest_release(h);
    }
}

unsafe fn guest_release(p: u64) {
    let f: unsafe extern "win64" fn(u64) -> u32 = std::mem::transmute(*(*(p as *const *const usize)).add(2));
    f(p);
}

unsafe fn guest_add_ref(p: u64) {
    let f: unsafe extern "win64" fn(u64) -> u32 = std::mem::transmute(*(*(p as *const *const usize)).add(1));
    f(p);
}

unsafe extern "win64" fn put_completed(this: u64, handler: u64) -> HRESULT {
    let a = action(this);
    {
        let mut h = a.handler.lock().unwrap_or_else(|e| e.into_inner());
        if h.0 != 0 {
            return E_ILLEGAL_DELEGATE_ASSIGNMENT;
        }
        if handler != 0 {
            guest_add_ref(handler);
        }
        h.0 = handler;
    }
    com::trace!("async action {}: completion handler set", a.id);
    if a.status.load(Ordering::Acquire) != STARTED {
        notify(this);
    }
    S_OK
}

unsafe extern "win64" fn get_completed(this: u64, out: *mut u64) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    let h = action(this).handler.lock().unwrap_or_else(|e| e.into_inner()).0;
    if h != 0 {
        guest_add_ref(h);
    }
    *out = h;
    S_OK
}

unsafe extern "win64" fn get_results(this: u64) -> HRESULT {
    let a = action(this);
    match a.status.load(Ordering::Acquire) {
        COMPLETED => S_OK,
        ERROR => a.error.load(Ordering::Acquire),
        _ => E_ILLEGAL_METHOD_CALL,
    }
}

unsafe extern "win64" fn get_id(this: u64, out: *mut u32) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = action(this).id;
    S_OK
}

unsafe extern "win64" fn get_status(this: u64, out: *mut u32) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = action(this).status.load(Ordering::Acquire);
    S_OK
}

unsafe extern "win64" fn get_error_code(this: u64, out: *mut i32) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    let a = action(this);
    *out = if a.status.load(Ordering::Acquire) == ERROR {
        a.error.load(Ordering::Acquire)
    } else {
        0
    };
    S_OK
}

unsafe extern "win64" fn cancel(this: u64) -> HRESULT {
    let a = action(this);
    if a.status
        .compare_exchange(STARTED, CANCELED, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        notify(this);
    }
    S_OK
}

unsafe extern "win64" fn close(_this: u64) -> HRESULT {
    S_OK
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_completes_and_reports_results() {
        unsafe {
            let a = new_action();
            assert_eq!(get_results(a), E_ILLEGAL_METHOD_CALL, "not finished yet");
            complete(a, S_OK);
            let mut status = 9;
            let mut info = 0u64;
            assert_eq!(com::query(a, &IID_IASYNCINFO, &mut info), S_OK);
            get_status(info, &mut status);
            assert_eq!((status, get_results(a)), (COMPLETED, S_OK));
            com::release(info);
            com::release(a);

            let b = new_action();
            cancel(b);
            complete(b, S_OK); // too late: stays canceled
            let mut status = 9;
            get_status(b, &mut status);
            assert_eq!(status, CANCELED);
            com::release(b);
        }
    }
}
