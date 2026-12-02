// SPDX-License-Identifier: GPL-3.0-or-later
//! `msvcp140`: what `<ppltasks.h>` (Concurrency `task<T>`) needs from the
//! library: scheduling work ("chores") on other threads, running
//! continuations in a captured context, and event-logging hooks.
//!
//! Behavior follows Microsoft's open-source STL (Apache-2.0 WITH
//! LLVM-exception), `ppltasks.cpp` and `taskscheduler.cpp`. Hematite has
//! no COM apartments, so there is never a context to capture: continuations
//! run on whichever thread completes the task, as in a desktop app.

#![allow(clippy::missing_safety_doc)]

use crate::ExportAddr;

pub fn resolve(name: &str) -> Option<ExportAddr> {
    const LOGGER: [&str; 7] = [
        "?_LogScheduleTask@_TaskEventLogger@details@Concurrency@@QEAAX_N@Z",
        "?_LogTaskCompleted@_TaskEventLogger@details@Concurrency@@QEAAXXZ",
        "?_LogCancelTask@_TaskEventLogger@details@Concurrency@@QEAAXXZ",
        "?_LogTaskExecutionCompleted@_TaskEventLogger@details@Concurrency@@QEAAXXZ",
        "?_LogWorkItemStarted@_TaskEventLogger@details@Concurrency@@QEAAXXZ",
        "?_LogWorkItemCompleted@_TaskEventLogger@details@Concurrency@@QEAAXXZ",
        "?_LogTaskCompleted@_TaskEventLogger@details@Concurrency@@QEAAXXZ",
    ];
    if LOGGER.contains(&name) {
        return Some(log_event as *const () as usize);
    }
    let f: usize = match name {
        "?_Schedule_chore@details@Concurrency@@YAHPEAU_Threadpool_chore@12@@Z" => schedule_chore as *const () as usize,
        "?_Reschedule_chore@details@Concurrency@@YAHPEBU_Threadpool_chore@12@@Z" => {
            reschedule_chore as *const () as usize
        }
        "?_Release_chore@details@Concurrency@@YAXPEAU_Threadpool_chore@12@@Z" => release_chore as *const () as usize,
        "?_ReportUnobservedException@details@Concurrency@@YAXXZ" => report_unobserved as *const () as usize,
        "?ReportUnhandledError@_ExceptionHolder@details@Concurrency@@AEAAXXZ" => {
            report_unhandled_error as *const () as usize
        }
        "?GetCurrentThreadId@platform@details@Concurrency@@YAJXZ" => current_thread_id as *const () as usize,
        "?GetNextAsyncId@platform@details@Concurrency@@YAIXZ" => next_async_id as *const () as usize,
        "?_IsNonBlockingThread@_Task_impl_base@details@Concurrency@@SA_NXZ" => no as *const () as usize,
        "?_IsCurrentOriginSTA@_ContextCallback@details@Concurrency@@CA_NXZ" => no as *const () as usize,
        "?_Capture@_ContextCallback@details@Concurrency@@AEAAXXZ" => context_capture as *const () as usize,
        "?_Reset@_ContextCallback@details@Concurrency@@AEAAXXZ" => context_reset as *const () as usize,
        "?_Assign@_ContextCallback@details@Concurrency@@AEAAXPEAX@Z" => context_assign as *const () as usize,
        "?_CallInContext@_ContextCallback@details@Concurrency@@QEBAXV?$function@$$A6AXXZ@std@@_N@Z" => {
            call_in_context as *const () as usize
        }
        _ => return None,
    };
    Some(f)
}

extern "win64" fn log_event(_this: u64, _arg: u64) {}

extern "win64" fn no() -> bool {
    false
}

extern "win64" fn current_thread_id() -> i32 {
    unsafe { crate::sys::syscall(crate::sys::SYS_GETTID) as i32 }
}

extern "win64" fn next_async_id() -> u32 {
    static ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

// ------------------------------------------------------------------ chores

/// `_Threadpool_chore`: `{ void* _M_work; void (*_M_callback)(void*); void* _M_data; }`.
#[repr(C)]
struct Chore {
    work: u64,
    callback: u64,
    data: u64,
}

/// Each run of a chore gets a thread of its own (Windows uses its thread
/// pool); `_M_work` is non-null while the chore is scheduled.
unsafe extern "win64" fn chore_thread(chore: *const Chore) -> u32 {
    let callback: unsafe extern "win64" fn(u64) = std::mem::transmute((*chore).callback);
    callback((*chore).data);
    0
}

unsafe extern "win64" fn reschedule_chore(chore: *const Chore) -> i32 {
    let h = crate::sync::CreateThread(
        0,
        0,
        chore_thread as *const () as usize,
        chore as usize,
        0,
        std::ptr::null_mut(),
    );
    if h == 0 {
        return 8; // ERROR_NOT_ENOUGH_MEMORY
    }
    crate::handles::close(h);
    0
}

unsafe extern "win64" fn schedule_chore(chore: *mut Chore) -> i32 {
    (*chore).work = 1;
    reschedule_chore(chore)
}

unsafe extern "win64" fn release_chore(chore: *mut Chore) {
    (*chore).work = 0;
}

// ------------------------------------------------------------------ errors

/// A task's exception was never observed: Windows fails fast.
extern "win64" fn report_unobserved() -> ! {
    eprintln!("hematite: a Concurrency task's exception was never observed (the title would be terminated)");
    crate::crt::stdio::flush_all();
    std::process::exit(3)
}

/// Called before `_ReportUnobservedException` for WinRT exceptions.
extern "win64" fn report_unhandled_error(_this: u64) {
    eprintln!("hematite: unhandled exception in a Concurrency task");
}

// ------------------------------------------------------------------ context callbacks

/// `_ContextCallback` is one pointer: the captured `IContextCallback`, or 1
/// while capture is deferred. There are no apartments to capture here.
unsafe extern "win64" fn context_capture(this: *mut u64) {
    *this = 0;
}

unsafe extern "win64" fn context_reset(_this: *mut u64) {}

unsafe extern "win64" fn context_assign(this: *mut u64, context: u64) {
    if *this != 1 && context != 0 {
        // IUnknown::AddRef
        let add_ref: unsafe extern "win64" fn(u64) -> u32 =
            std::mem::transmute(*((*(context as *const u64)) as *const u64).add(1));
        add_ref(context);
    }
    *this = context;
}

/// `_CallInContext(std::function<void()> f, bool)`: call `f` here. The
/// function arrives by value (a pointer to the caller's temporary), and
/// the callee destroys by-value arguments in the Microsoft ABI.
unsafe extern "win64" fn call_in_context(_this: u64, func: u64, _ignore_disconnect: bool) {
    // std::function<void()>: 7 pointers of small-object storage, then the
    // implementation pointer (`_Func_base`: _Copy, _Move, _Do_call,
    // _Target_type, _Delete_this, _Get).
    let imp = *((func + 56) as *const u64);
    if imp == 0 {
        crate::com::note_once("Concurrency: _CallInContext with an empty function".into());
        return;
    }
    let vt = *(imp as *const *const u64);
    let do_call: unsafe extern "win64" fn(u64) = std::mem::transmute(*vt.add(2));
    do_call(imp);
    let delete_this: unsafe extern "win64" fn(u64, bool) = std::mem::transmute(*vt.add(4));
    delete_this(imp, imp != func);
    *((func + 56) as *mut u64) = 0;
}
