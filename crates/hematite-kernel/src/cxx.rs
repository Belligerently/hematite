// SPDX-License-Identifier: GPL-3.0-or-later
//! MSVC C++ exceptions: `_CxxThrowException` and `__CxxFrameHandler3`, the
//! runtime side of `throw`/`try`/`catch` in code built for the Microsoft ABI
//! (vcruntime140).
//!
//! - **Throwing** raises SEH exception `0xE06D7363` whose parameters are the
//!   thrown object and its `ThrowInfo`: how to destroy it, and the list of
//!   types it can be caught as (RVAs relative to the thrower's image).
//! - **Catching:** each function with `try` or destructors has a `FuncInfo`
//!   (the frame handler's language data) with an IP-to-state map, an unwind
//!   map (state -> parent state + cleanup funclet) and try blocks with their
//!   catch handlers. Catch blocks and cleanups are separate "funclets" that
//!   take the parent function's frame in RDX.
//! - **Running a catch:** the handler starts a `STATUS_UNWIND_CONSOLIDATE`
//!   unwind to the catching frame. Once frames up to it are unwound
//!   (destructors run), the consolidation callback runs the catch funclet
//!   *on top of* the current stack, so the thrown object (which lives in the
//!   thrower's frame) is still intact, then destroys the object and resumes
//!   at the address the funclet returned.
//! - **While a catch runs,** the parent frame's "unwind help" slot holds the
//!   state enclosing the try, so an exception escaping the catch block isn't
//!   matched against the same try's handlers again.
//!
//! The data structures are the documented-by-interoperability `ehdata.h`
//! layouts that compilers other than MSVC (Clang) emit too.

#![allow(clippy::missing_safety_doc)]

use std::cell::{Cell, RefCell};
use std::ffi::{c_char, CStr};

use crate::seh::{
    self, Context, DispatcherContext, ExceptionRecord, DISPOSITION_CONTINUE_SEARCH, EXCEPTION_EXIT_UNWIND,
    EXCEPTION_NONCONTINUABLE, EXCEPTION_TARGET_UNWIND, EXCEPTION_UNWINDING, STATUS_UNWIND_CONSOLIDATE,
};
use crate::ExportAddr;

pub fn resolve(name: &str) -> Option<ExportAddr> {
    let f: usize = match name {
        "_CxxThrowException" => seh::cxx_throw_export(),
        "__CxxFrameHandler" | "__CxxFrameHandler2" | "__CxxFrameHandler3" => frame_handler3 as *const () as usize,
        "__CxxFrameHandler4" => frame_handler4 as *const () as usize,
        "__current_exception" => current_exception as *const () as usize,
        "__current_exception_context" => current_exception_context as *const () as usize,
        "__uncaught_exception" => uncaught_exception as *const () as usize,
        "__uncaught_exceptions" => uncaught_exceptions as *const () as usize,
        "__std_exception_copy" => std_exception_copy as *const () as usize,
        "__std_exception_destroy" => std_exception_destroy as *const () as usize,
        "__std_type_info_compare" => type_info_compare as *const () as usize,
        "__std_type_info_hash" => type_info_hash as *const () as usize,
        "__std_type_info_name" => type_info_name as *const () as usize,
        "__std_type_info_destroy_list" => type_info_destroy_list as *const () as usize,
        "_purecall" => purecall as *const () as usize,
        _ => return None,
    };
    Some(f)
}

// ------------------------------------------------------------------ data structures (all RVAs)

pub(crate) const CXX_EXCEPTION: u32 = 0xe06d_7363;
const CXX_MAGIC_LOW: u64 = 0x1993_0520;
const CXX_MAGIC_HIGH: u64 = 0x1993_0522;

/// `FuncInfo` (the frame handler's language-specific data).
#[derive(Clone, Copy, Default)]
struct FuncInfo {
    max_state: i32,
    unwind_map: u32,
    n_try: u32,
    try_map: u32,
    n_ip: u32,
    ip_map: u32,
    unwind_help: i32,
    /// FI_EHS_FLAG: built with synchronous exceptions only (`/EHs`), so
    /// `catch (...)` doesn't catch SEH exceptions.
    synchronous: bool,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct UnwindEntry {
    to_state: i32,
    action: u32,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct TryBlock {
    try_low: i32,
    try_high: i32,
    catch_high: i32,
    n_catches: i32,
    handlers: u32,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct HandlerType {
    adjectives: u32,
    type_desc: u32,
    disp_catch_obj: i32,
    handler: u32,
    /// Catch funclets only: where in the funclet's frame the parent frame
    /// pointer is saved.
    disp_frame: i32,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct ThrowInfo {
    attributes: u32,
    destructor: u32,
    forward_compat: u32,
    catchable_types: u32,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct CatchableType {
    properties: u32,
    type_desc: u32,
    /// PMD: how to get from the thrown object to this base.
    mdisp: i32,
    pdisp: i32,
    vdisp: i32,
    size: i32,
    copy_ctor: u32,
}

const HT_CONST: u32 = 0x1;
const HT_VOLATILE: u32 = 0x2;
const HT_UNALIGNED: u32 = 0x4;
const HT_REFERENCE: u32 = 0x8;

const TI_CONST: u32 = 0x1;
const TI_VOLATILE: u32 = 0x2;
const TI_UNALIGNED: u32 = 0x4;

const CT_SIMPLE_TYPE: u32 = 0x1;
const CT_BY_REFERENCE_ONLY: u32 = 0x2;
const CT_HAS_VIRTUAL_BASE: u32 = 0x4;
/// A C++/CX handle (`T^`): the catch parameter holds a reference.
const CT_WINRT_HANDLE: u32 = 0x8;
pub(crate) const TI_WINRT: u32 = 0x10;

unsafe fn rd<T: Copy>(addr: u64) -> T {
    (addr as *const T).read_unaligned()
}

unsafe fn func_info(addr: u64) -> Option<FuncInfo> {
    let magic = (rd::<u32>(addr) & 0x1fff_ffff) as u64;
    if !(CXX_MAGIC_LOW..=CXX_MAGIC_HIGH).contains(&magic) {
        return None;
    }
    let field = |i: u64| rd::<u32>(addr + 4 * i);
    Some(FuncInfo {
        max_state: field(1) as i32,
        unwind_map: field(2),
        n_try: field(3),
        try_map: field(4),
        n_ip: field(5),
        ip_map: field(6),
        unwind_help: field(7) as i32,
        synchronous: magic >= 0x1993_0522 && field(9) & 1 != 0,
    })
}

/// Name of a TypeDescriptor (`.H`, `.?AVFoo@@`); empty for catch-all.
unsafe fn type_name<'a>(desc: u64) -> &'a CStr {
    CStr::from_ptr((desc + 16) as *const c_char)
}

fn is_cxx(rec: &ExceptionRecord) -> bool {
    rec.code == CXX_EXCEPTION && rec.nparams >= 3 && (CXX_MAGIC_LOW..=CXX_MAGIC_HIGH).contains(&rec.info[0])
}

// ------------------------------------------------------------------ per-thread state

/// An exception whose catch block is running (innermost last).
struct Caught {
    record: Box<ExceptionRecord>,
    context: Box<Context>,
    /// FH4: the catching frame and its states while this catch runs.
    state_frame: u64,
    search_state: i32,
    unwind_state: i32,
}

thread_local! {
    static CAUGHT: RefCell<Vec<Caught>> = const { RefCell::new(Vec::new()) };
    static CURRENT: Cell<[usize; 2]> = const { Cell::new([0; 2]) };
    static UNCAUGHT: Cell<i32> = const { Cell::new(0) };
    /// FH4: catches an exception left (by `throw;` or a new throw) whose
    /// parent frame hasn't been unwound yet: (frame, its unwind state).
    /// The try block's own objects were destroyed when the catch began, so
    /// the parent must unwind from here, not from the call site again.
    static LEFT_CATCHES: RefCell<Vec<(u64, i32)>> = const { RefCell::new(Vec::new()) };
}

fn update_current() {
    let cur = CAUGHT.with(|c| {
        c.borrow()
            .last()
            .map(|e| [&*e.record as *const _ as usize, &*e.context as *const _ as usize])
            .unwrap_or([0; 2])
    });
    CURRENT.with(|c| c.set(cur));
}

/// Destroy a thrown object unless an enclosing catch is still using it
/// (after a rethrow caught further in).
unsafe fn destroy_if_unused(rec: &ExceptionRecord) {
    if !is_cxx(rec) || rec.info[1] == 0 || rec.info[2] == 0 {
        return;
    }
    let object = rec.info[1];
    if CAUGHT.with(|c| c.borrow().iter().any(|e| e.record.info[1] == object)) {
        return;
    }
    let ti: ThrowInfo = rd(rec.info[2]);
    if ti.destructor != 0 {
        let dtor: unsafe extern "win64" fn(u64) = std::mem::transmute(rec.info[3] + ti.destructor as u64);
        dtor(object);
    }
}

// ------------------------------------------------------------------ throw

/// Implementation behind the `_CxxThrowException(object, throw_info)` thunk.
/// `throw;` passes nulls: rethrow the exception being handled.
pub(crate) unsafe extern "win64" fn throw_exception(
    object: u64,
    info: u64,
    _r8: u64,
    _r9: u64,
    ctx: *mut Context,
) -> ! {
    let mut rec = ExceptionRecord {
        code: CXX_EXCEPTION,
        flags: EXCEPTION_NONCONTINUABLE,
        record: std::ptr::null_mut(),
        address: (*ctx).rip,
        nparams: 4,
        info: [0; 15],
    };
    if info == 0 {
        let current = CAUGHT.with(|c| c.borrow().last().map(|e| (e.record.nparams, e.record.info)));
        let Some((n, params)) = current else {
            eprintln!("hematite: `throw;` with no exception being handled");
            crate::crt::stdio::flush_all();
            std::process::exit(3)
        };
        rec.nparams = n;
        rec.info = params;
    } else {
        let base = hematite_loader::module_containing(info as usize).map_or(0, |m| m.base as u64);
        rec.info[..4].copy_from_slice(&[CXX_MAGIC_LOW, object, info, base]);
    }
    UNCAUGHT.with(|u| u.set(u.get() + 1));
    seh::dispatch(&mut rec, &mut *ctx)
}

/// Throw `object` (the address of the thrown value) with a `ThrowInfo` whose
/// RVAs are relative to `base`: for exceptions the host itself throws.
pub(crate) fn raise_with_base(object: u64, info: u64, base: u64, ctx: &mut Context) -> ! {
    let mut rec = ExceptionRecord {
        code: CXX_EXCEPTION,
        flags: EXCEPTION_NONCONTINUABLE,
        record: std::ptr::null_mut(),
        address: ctx.rip,
        nparams: 4,
        info: [0; 15],
    };
    rec.info[..4].copy_from_slice(&[CXX_MAGIC_LOW, object, info, base]);
    UNCAUGHT.with(|u| u.set(u.get() + 1));
    seh::dispatch(&mut rec, ctx)
}

/// Parameters of the exception the innermost running catch block handles.
pub(crate) fn current_exception_params() -> Option<[u64; 15]> {
    CAUGHT.with(|c| c.borrow().last().filter(|e| is_cxx(&e.record)).map(|e| e.record.info))
}

/// The `ThrowInfo` attributes of a C++ exception's parameters.
pub(crate) unsafe fn throw_attributes(params: &[u64; 15]) -> u32 {
    if params[2] == 0 {
        0
    } else {
        rd::<ThrowInfo>(params[2]).attributes
    }
}

// ------------------------------------------------------------------ frame handler

/// Parameters of our consolidation record (`ExceptionRecord::info`).
mod param {
    pub const CALLBACK: usize = 0;
    pub const PARENT_FRAME: usize = 1;
    pub const HANDLER: usize = 2;
    pub const ORIGINAL: usize = 3;
    pub const CONTEXT: usize = 4;
    /// Unwind the catching frame down to this state (exclusive).
    pub const TARGET_STATE: usize = 5;
    pub const ADJECTIVES: usize = 6;
    /// FH3: the frame's unwind-help slot (0 if none).
    pub const UNWIND_HELP: usize = 7;
    pub const CATCHABLE: usize = 8;
    pub const CATCH_OFFSET: usize = 9;
    /// FH4: continuation addresses (0 = use the funclet's return value).
    pub const RET0: usize = 10;
    pub const RET1: usize = 11;
    /// FH4: the catching frame, and its search state while the catch runs.
    pub const STATE_FRAME: usize = 12;
    pub const SEARCH_STATE: usize = 13;
    pub const COUNT: u32 = 14;
}

/// Everything needed to run one catch block.
struct CatchPlan {
    /// Establisher frame of the frame that catches (a funclet's own frame).
    frame: u64,
    /// The parent function's frame (what funclets receive).
    parent: u64,
    handler: u64,
    adjectives: u32,
    catch_offset: i32,
    catchable: u64,
    target_state: i32,
    unwind_help: u64,
    ret: [u64; 2],
    /// FH4: while the catch runs, the catching frame searches from this state.
    search_state: Option<i32>,
}

/// Start a consolidated unwind to `plan.frame` that runs the catch block.
unsafe fn start_catch(rec: *mut ExceptionRecord, ctx: *mut Context, control_pc: u64, plan: CatchPlan) -> ! {
    let mut unwind = ExceptionRecord {
        code: STATUS_UNWIND_CONSOLIDATE,
        flags: EXCEPTION_NONCONTINUABLE,
        record: rec,
        address: (*rec).address,
        nparams: param::COUNT,
        info: [0; 15],
    };
    let i = &mut unwind.info;
    i[param::CALLBACK] = call_catch_block as *const () as u64;
    i[param::PARENT_FRAME] = plan.parent;
    i[param::HANDLER] = plan.handler;
    i[param::ORIGINAL] = rec as u64;
    i[param::CONTEXT] = ctx as u64;
    i[param::TARGET_STATE] = plan.target_state as i64 as u64;
    i[param::ADJECTIVES] = plan.adjectives as u64;
    i[param::UNWIND_HELP] = plan.unwind_help;
    i[param::CATCHABLE] = plan.catchable;
    i[param::CATCH_OFFSET] = plan.catch_offset as i64 as u64;
    i[param::RET0] = plan.ret[0];
    i[param::RET1] = plan.ret[1];
    if let Some(s) = plan.search_state {
        i[param::STATE_FRAME] = plan.frame;
        i[param::SEARCH_STATE] = s as i64 as u64;
    }
    let start = seh::innermost_resume().unwrap_or(*ctx);
    seh::unwind_to(start, plan.frame, control_pc, &mut unwind, 0)
}

/// While a catch block runs, the state its frame is in for the search
/// phase (FH4 frames keep no unwind-help slot): `None` if no catch of
/// that frame is running.
fn running_catch_state(frame: u64, unwinding: bool) -> Option<i32> {
    let running = CAUGHT.with(|c| {
        c.borrow()
            .iter()
            .rev()
            .find(|e| e.state_frame == frame && frame != 0)
            .map(|e| if unwinding { e.unwind_state } else { e.search_state })
    });
    if running.is_some() || !unwinding || frame == 0 {
        return running;
    }
    // A catch of this frame was just left: unwind from its state. This frame
    // is being unwound now, so its entry (and any of frames inside it, at
    // lower addresses) is done with.
    LEFT_CATCHES.with(|l| {
        let mut l = l.borrow_mut();
        let found = l.iter().rev().find(|(f, _)| *f == frame).map(|&(_, s)| s);
        l.retain(|(f, _)| *f > frame);
        found
    })
}

/// A catch funclet is being left by an exception: abandon the exception it
/// was handling, unless that same object is the one now in flight
/// (rethrown).
unsafe fn abandon_catch(rec: &ExceptionRecord) {
    let in_flight = if is_our_consolidation(rec) {
        let orig = &*(rec.info[param::ORIGINAL] as *const ExceptionRecord);
        is_cxx(orig).then(|| orig.info[1])
    } else {
        is_cxx(rec).then(|| rec.info[1])
    };
    if let Some(entry) = CAUGHT.with(|c| c.borrow_mut().pop()) {
        update_current();
        if entry.state_frame != 0 {
            LEFT_CATCHES.with(|l| l.borrow_mut().push((entry.state_frame, entry.unwind_state)));
        }
        if in_flight != Some(entry.record.info[1]) {
            destroy_if_unused(&entry.record);
        }
    }
}

fn is_our_consolidation(rec: &ExceptionRecord) -> bool {
    rec.code == STATUS_UNWIND_CONSOLIDATE
        && rec.nparams >= param::COUNT
        && rec.info[param::CALLBACK] == call_catch_block as *const () as u64
}

/// If this frame is a catch funclet, the try block and handler it belongs to.
unsafe fn catch_funclet(fi: &FuncInfo, base: u64, disp: &DispatcherContext) -> Option<(TryBlock, HandlerType)> {
    if disp.function_entry.is_null() {
        return None;
    }
    let begin = base + (*disp.function_entry).begin as u64;
    for i in 0..fi.n_try as u64 {
        let tb: TryBlock = rd(base + fi.try_map as u64 + i * 20);
        for j in 0..tb.n_catches.max(0) as u64 {
            let ht: HandlerType = rd(base + tb.handlers as u64 + j * 20);
            if base + ht.handler as u64 == begin {
                return Some((tb, ht));
            }
        }
    }
    None
}

/// The state at `pc`: the parent frame's unwind-help slot while one of its
/// catch blocks runs, otherwise the IP-to-state map.
unsafe fn current_state(fi: &FuncInfo, base: u64, pc: u64, frame: u64, use_help: bool) -> i32 {
    if use_help && fi.unwind_help != 0 {
        let help: i64 = rd(frame.wrapping_add_signed(fi.unwind_help as i64));
        if help != -2 {
            return help as i32;
        }
    }
    let rva = pc.wrapping_sub(base) as u32;
    let mut state = -1;
    for i in 0..fi.n_ip as u64 {
        let ip: u32 = rd(base + fi.ip_map as u64 + i * 8);
        if ip > rva {
            break;
        }
        state = rd::<i32>(base + fi.ip_map as u64 + i * 8 + 4);
    }
    state
}

/// The state enclosing a try block (its first state's parent).
unsafe fn enclosing_state(fi: &FuncInfo, base: u64, tb: &TryBlock) -> i32 {
    if tb.try_low < 0 || tb.try_low >= fi.max_state {
        return -1;
    }
    rd::<UnwindEntry>(base + fi.unwind_map as u64 + tb.try_low as u64 * 8).to_state
}

/// Run cleanup funclets from state `from` down to (not including) `to`.
unsafe fn unwind_states(fi: &FuncInfo, base: u64, parent: u64, from: i32, to: i32) {
    let mut s = from;
    while s > to && s < fi.max_state {
        let e: UnwindEntry = rd(base + fi.unwind_map as u64 + s as u64 * 8);
        s = e.to_state;
        if e.action != 0 {
            let cleanup: unsafe extern "win64" fn(u64, u64) = std::mem::transmute(base + e.action as u64);
            cleanup(0, parent);
        }
    }
}

/// Which of the thrown object's types (if any) `ht` catches. `Some(0)` is
/// a catch-all (no catch object to build).
unsafe fn match_handler(ht: &HandlerType, base: u64, rec: &ExceptionRecord) -> Option<u64> {
    if ht.type_desc == 0 || type_name(base + ht.type_desc as u64).is_empty() {
        return Some(0);
    }
    if !is_cxx(rec) {
        return None;
    }
    let want = base + ht.type_desc as u64;
    let tbase = rec.info[3];
    let ti: ThrowInfo = rd(rec.info[2]);
    let list = tbase + ti.catchable_types as u64;
    let n: i32 = rd(list);
    for k in 0..n.max(0) as u64 {
        let ct_addr = tbase + rd::<u32>(list + 4 + 4 * k) as u64;
        let ct: CatchableType = rd(ct_addr);
        let have = tbase + ct.type_desc as u64;
        if have != want && type_name(have) != type_name(want) {
            continue;
        }
        if ct.properties & CT_BY_REFERENCE_ONLY != 0 && ht.adjectives & HT_REFERENCE == 0 {
            continue;
        }
        if (ti.attributes & TI_CONST != 0 && ht.adjectives & HT_CONST == 0)
            || (ti.attributes & TI_VOLATILE != 0 && ht.adjectives & HT_VOLATILE == 0)
            || (ti.attributes & TI_UNALIGNED != 0 && ht.adjectives & HT_UNALIGNED == 0)
        {
            continue;
        }
        return Some(ct_addr);
    }
    None
}

/// Apply a pointer-to-member displacement (base class adjustment).
unsafe fn adjust(object: u64, ct: &CatchableType) -> u64 {
    let mut p = object.wrapping_add_signed(ct.mdisp as i64);
    if ct.pdisp >= 0 {
        let vbtable: u64 = rd(object + ct.pdisp as u64);
        let off: i32 = rd(vbtable.wrapping_add_signed(ct.vdisp as i64));
        p = p.wrapping_add_signed(off as i64 + ct.pdisp as i64);
    }
    p
}

/// Initialize the catch clause's parameter from the thrown object.
unsafe fn build_catch_object(parent: u64, ht: &HandlerType, ct_addr: u64, rec: &ExceptionRecord) {
    if ct_addr == 0 || ht.disp_catch_obj == 0 {
        return;
    }
    let dest = parent.wrapping_add_signed(ht.disp_catch_obj as i64);
    let object = rec.info[1];
    let ct: CatchableType = rd(ct_addr);
    if ht.adjectives & HT_REFERENCE != 0 {
        (dest as *mut u64).write_unaligned(adjust(object, &ct));
    } else if ct.properties & CT_SIMPLE_TYPE != 0 {
        std::ptr::copy(object as *const u8, dest as *mut u8, ct.size.max(0) as usize);
        let p = if ct.size == 8 { rd::<u64>(dest) } else { 0 };
        if p != 0 {
            // A pointer: convert it to the caught base class.
            let p = adjust(p, &ct);
            (dest as *mut u64).write_unaligned(p);
            if ct.properties & CT_WINRT_HANDLE != 0 {
                // The catch parameter is a hat: it holds its own reference.
                let add_ref: unsafe extern "win64" fn(u64) -> u32 = std::mem::transmute(rd::<u64>(rd::<u64>(p) + 8));
                add_ref(p);
            }
        }
    } else if ct.copy_ctor == 0 {
        std::ptr::copy(
            adjust(object, &ct) as *const u8,
            dest as *mut u8,
            ct.size.max(0) as usize,
        );
    } else {
        let ctor = rec.info[3] + ct.copy_ctor as u64;
        if ct.properties & CT_HAS_VIRTUAL_BASE != 0 {
            let f: unsafe extern "win64" fn(u64, u64, i32) = std::mem::transmute(ctor);
            f(dest, adjust(object, &ct), 1);
        } else {
            let f: unsafe extern "win64" fn(u64, u64) = std::mem::transmute(ctor);
            f(dest, adjust(object, &ct));
        }
    }
}

/// `__CxxFrameHandler3` (also `__CxxFrameHandler`/`2`, same data format).
pub(crate) unsafe extern "win64" fn frame_handler3(
    rec: *mut ExceptionRecord,
    frame: u64,
    ctx: *mut Context,
    disp: *mut DispatcherContext,
) -> u32 {
    let rec_ref = &mut *rec;
    let disp = &mut *disp;
    let base = disp.image_base;
    let Some(fi) = func_info(base + rd::<u32>(disp.handler_data as u64) as u64) else {
        return DISPOSITION_CONTINUE_SEARCH;
    };
    let funclet = catch_funclet(&fi, base, disp);
    // Funclets address the parent function's frame.
    let parent = match &funclet {
        Some((_, ht)) => rd::<u64>(frame.wrapping_add_signed(ht.disp_frame as i64)),
        None => frame,
    };
    let state = current_state(&fi, base, disp.control_pc, frame, funclet.is_none());

    if rec_ref.flags & (EXCEPTION_UNWINDING | EXCEPTION_EXIT_UNWIND) != 0 {
        if rec_ref.flags & EXCEPTION_TARGET_UNWIND != 0 {
            // The catching frame: unwind to the state enclosing the try.
            if is_our_consolidation(rec_ref) {
                unwind_states(&fi, base, parent, state, rec_ref.info[param::TARGET_STATE] as i32);
            }
        } else if let Some((tb, _)) = funclet {
            // Leaving a catch block by exception: unwind its own states and
            // abandon the exception it was handling (unless that's the one
            // now in flight, i.e. it was rethrown).
            unwind_states(&fi, base, parent, state, enclosing_state(&fi, base, &tb));
            abandon_catch(rec_ref);
        } else {
            unwind_states(&fi, base, parent, state, -1);
        }
        return DISPOSITION_CONTINUE_SEARCH;
    }

    // Search phase.
    if !is_cxx(rec_ref) && fi.synchronous {
        return DISPOSITION_CONTINUE_SEARCH;
    }
    // Inside a catch funclet only the try blocks nested in it apply.
    let min_try_low = funclet.map_or(i32::MIN, |(tb, _)| tb.try_high + 1);
    for i in 0..fi.n_try as u64 {
        let tb: TryBlock = rd(base + fi.try_map as u64 + i * 20);
        if tb.try_low < min_try_low || state < tb.try_low || state > tb.try_high {
            continue;
        }
        for j in 0..tb.n_catches.max(0) as u64 {
            let ht: HandlerType = rd(base + tb.handlers as u64 + j * 20);
            let Some(ct) = match_handler(&ht, base, rec_ref) else {
                continue;
            };
            let help = if funclet.is_none() && fi.unwind_help != 0 {
                frame.wrapping_add_signed(fi.unwind_help as i64)
            } else {
                0
            };
            let plan = CatchPlan {
                frame,
                parent,
                handler: base + ht.handler as u64,
                adjectives: ht.adjectives,
                catch_offset: ht.disp_catch_obj,
                catchable: ct,
                target_state: enclosing_state(&fi, base, &tb),
                unwind_help: help,
                ret: [0; 2],
                search_state: None,
            };
            start_catch(rec, ctx, disp.control_pc, plan);
        }
    }
    DISPOSITION_CONTINUE_SEARCH
}

/// Consolidation callback: run the catch block, then return where to resume.
unsafe extern "win64" fn call_catch_block(rec: *mut ExceptionRecord) -> u64 {
    let rec = &*rec;
    let orig = &*(rec.info[param::ORIGINAL] as *const ExceptionRecord);
    let parent = rec.info[param::PARENT_FRAME];
    let ht = HandlerType {
        adjectives: rec.info[param::ADJECTIVES] as u32,
        type_desc: 0,
        disp_catch_obj: rec.info[param::CATCH_OFFSET] as i32,
        handler: 0,
        disp_frame: 0,
    };
    build_catch_object(parent, &ht, rec.info[param::CATCHABLE], orig);

    let mut record = Box::new(std::ptr::read(orig));
    record.record = std::ptr::null_mut();
    let context = Box::new(*(rec.info[param::CONTEXT] as *const Context));
    let object = if is_cxx(orig) { orig.info[1] } else { 0 };
    CAUGHT.with(|c| {
        c.borrow_mut().push(Caught {
            record,
            context,
            state_frame: rec.info[param::STATE_FRAME],
            search_state: rec.info[param::SEARCH_STATE] as i32,
            unwind_state: rec.info[param::TARGET_STATE] as i32,
        })
    });
    update_current();
    if is_cxx(orig) {
        UNCAUGHT.with(|u| u.set((u.get() - 1).max(0)));
    }

    let help = rec.info[param::UNWIND_HELP];
    if help != 0 {
        *(help as *mut i64) = rec.info[param::TARGET_STATE] as i64;
    }
    // Catch funclets take the parent frame in RDX (and flags in R8, as
    // vcruntime passes them); they return the continuation address, or
    // with FH4 possibly which of two listed continuations to use.
    let handler: unsafe extern "win64" fn(u64, u64, u64) -> u64 = std::mem::transmute(rec.info[param::HANDLER]);
    let ret = handler(object, parent, 0x100);
    if help != 0 {
        *(help as *mut i64) = -2;
    }
    let continuation = match (rec.info[param::RET0], rec.info[param::RET1]) {
        (r0, r1) if r1 != 0 => {
            if ret > 1 {
                eprintln!("hematite: catch block returned an invalid continuation index {ret}");
                crate::crt::stdio::flush_all();
                std::process::exit(3)
            }
            [r0, r1][ret as usize]
        }
        (r0, _) if r0 != 0 => r0,
        _ => ret,
    };

    if let Some(entry) = CAUGHT.with(|c| c.borrow_mut().pop()) {
        update_current();
        destroy_if_unused(&entry.record);
    }
    continuation
}

// ------------------------------------------------------------------ __CxxFrameHandler4

// MSVC 2019+ ("FH4") encodes the same information as FH3 far more compactly:
// variable-length integers, unwind entries chained by backward byte
// offsets, and a descriptor per catch funclet. Layouts follow Wine's
// handler4.c as a reference and were checked against RetroArch's tables.

const FH4_IS_CATCH: u8 = 0x01;
const FH4_SEPARATED: u8 = 0x02;
const FH4_BBT: u8 = 0x04;
const FH4_UNWIND_MAP: u8 = 0x08;
const FH4_TRY_MAP: u8 = 0x10;
const FH4_EHS: u8 = 0x20;
const FH4_NO_EXCEPT: u8 = 0x40;

const STATUS_LONGJUMP: u32 = 0x8000_0026;

/// Reads FH4's compressed fields.
struct Reader(u64);

impl Reader {
    unsafe fn byte(&mut self) -> u8 {
        let b = rd::<u8>(self.0);
        self.0 += 1;
        b
    }
    unsafe fn rva(&mut self) -> u32 {
        let v = rd::<u32>(self.0);
        self.0 += 4;
        v
    }
    /// Little-endian integer whose low bits give its length: `0` = 1 byte,
    /// `01` = 2, `011` = 3, `0111` = 4, `1111` = a full u32 follows.
    unsafe fn uint(&mut self) -> u32 {
        let b = |i: u64| rd::<u8>(self.0 + i) as u32;
        let b0 = b(0);
        let (v, len) = if b0 & 1 == 0 {
            (b0 >> 1, 1)
        } else if b0 & 3 == 1 {
            ((b0 >> 2) | (b(1) << 6), 2)
        } else if b0 & 7 == 3 {
            ((b0 >> 3) | (b(1) << 5) | (b(2) << 13), 3)
        } else if b0 & 15 == 7 {
            ((b0 >> 4) | (b(1) << 4) | (b(2) << 12) | (b(3) << 20), 4)
        } else {
            (rd::<u32>(self.0 + 1), 5)
        };
        self.0 += len;
        v
    }
}

struct FuncInfo4 {
    header: u8,
    unwind_map: u32,
    try_map: u32,
    ip_map: u32,
    /// Catch funclets: where the parent frame pointer is saved.
    frame: u32,
}

/// Parse the descriptor at `addr` for the function starting at `func_rva`.
unsafe fn func_info4(base: u64, addr: u64, func_rva: u32) -> Option<FuncInfo4> {
    let mut r = Reader(addr);
    let header = r.byte();
    if header & !(FH4_IS_CATCH | FH4_SEPARATED | FH4_BBT | FH4_UNWIND_MAP | FH4_TRY_MAP | FH4_EHS | FH4_NO_EXCEPT) != 0
    {
        return None;
    }
    if header & FH4_BBT != 0 {
        r.uint();
    }
    let unwind_map = if header & FH4_UNWIND_MAP != 0 { r.rva() } else { 0 };
    let try_map = if header & FH4_TRY_MAP != 0 { r.rva() } else { 0 };
    let mut ip_map = r.rva();
    if header & FH4_SEPARATED != 0 {
        // A table of (function RVA, IP map RVA) for the separated pieces.
        let mut t = Reader(base + ip_map as u64);
        let n = t.uint();
        ip_map = 0;
        for _ in 0..n {
            let (f, m) = (t.rva(), t.rva());
            if f == func_rva {
                ip_map = m;
            }
        }
        if ip_map == 0 {
            return None;
        }
    }
    let frame = if header & FH4_IS_CATCH != 0 { r.uint() } else { 0 };
    Some(FuncInfo4 {
        header,
        unwind_map,
        try_map,
        ip_map,
        frame,
    })
}

/// One unwind map entry; `prev` is the parent state (an entry index).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Unwind4 {
    kind: u32,
    prev: i32,
    action: u32,
    object: u32,
}

const UNWIND4_NONE: u32 = 0;
const UNWIND4_DTOR_OBJECT: u32 = 1;
const UNWIND4_DTOR_POINTER: u32 = 2;
const UNWIND4_FUNCTION: u32 = 3;

unsafe fn unwind_map4(addr: u64) -> Vec<Unwind4> {
    let mut r = Reader(addr);
    let n = r.uint();
    let mut starts = Vec::with_capacity(n as usize);
    let mut entries = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let start = r.0;
        let tf = r.uint();
        let kind = tf & 3;
        // Back-offset to the parent entry; pointing before the first entry
        // (at the count) means state -1.
        let target = start - (tf >> 2) as u64;
        let prev = starts.iter().position(|&s| s == target).map_or(-1, |i| i as i32);
        let (action, object) = match kind {
            UNWIND4_DTOR_OBJECT | UNWIND4_DTOR_POINTER => (r.rva(), r.uint()),
            UNWIND4_FUNCTION => (r.rva(), 0),
            _ => (0, 0),
        };
        starts.push(start);
        entries.push(Unwind4 {
            kind,
            prev,
            action,
            object,
        });
    }
    entries
}

/// Run cleanups from state `from` down to (not including) `to`.
unsafe fn unwind_states4(map: &[Unwind4], base: u64, frame: u64, from: i32, to: i32) {
    let mut s = from;
    while s > to && (s as usize) < map.len() {
        let e = map[s as usize];
        s = e.prev;
        if e.action == 0 || e.kind == UNWIND4_NONE {
            continue;
        }
        let object = match e.kind {
            UNWIND4_DTOR_OBJECT => frame + e.object as u64,
            UNWIND4_DTOR_POINTER => rd::<u64>(frame + e.object as u64),
            _ => frame,
        };
        let cleanup: unsafe extern "win64" fn(u64, u64) = std::mem::transmute(base + e.action as u64);
        cleanup(object, frame);
    }
}

/// The state at `pc` from an IP map of (delta, state + 1) pairs counted from
/// the function start.
unsafe fn state4(base: u64, ip_map: u32, func_rva: u32, pc: u64) -> i32 {
    let mut r = Reader(base + ip_map as u64);
    let n = r.uint();
    let mut ip = base + func_rva as u64;
    let mut state = -1;
    for _ in 0..n {
        ip += r.uint() as u64;
        let s = r.uint() as i32 - 1;
        if pc < ip {
            break;
        }
        state = s;
    }
    state
}

struct Catch4 {
    adjectives: u32,
    type_desc: u32,
    offset: i32,
    handler: u32,
    ret: [u64; 2],
}

struct Try4 {
    low: i32,
    high: i32,
    catch_level: i32,
    catches: Vec<Catch4>,
}

unsafe fn try_map4(base: u64, addr: u64, func_rva: u32) -> Vec<Try4> {
    let mut r = Reader(addr);
    let n = r.uint();
    let mut tries = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let low = r.uint() as i32;
        let high = r.uint() as i32;
        let catch_level = r.uint() as i32;
        let list = r.rva();
        let mut catches = Vec::new();
        if list != 0 {
            let mut c = Reader(base + list as u64);
            for _ in 0..c.uint() {
                let h = c.byte();
                let adjectives = if h & 0x01 != 0 { c.uint() } else { 0 };
                let type_desc = if h & 0x02 != 0 { c.rva() } else { 0 };
                let offset = if h & 0x04 != 0 { c.uint() as i32 } else { 0 };
                let handler = c.rva();
                let count = match h & 0x30 {
                    0x10 => 1,
                    0x20 => 2,
                    _ => 0,
                };
                let mut ret = [0u64; 2];
                for slot in ret.iter_mut().take(count) {
                    // Separated: full RVAs; otherwise offsets from the function.
                    let rva = if h & 0x08 != 0 { c.rva() } else { c.uint() + func_rva };
                    *slot = base + rva as u64;
                }
                catches.push(Catch4 {
                    adjectives,
                    type_desc,
                    offset,
                    handler,
                    ret,
                });
            }
        }
        tries.push(Try4 {
            low,
            high,
            catch_level,
            catches,
        });
    }
    tries
}

/// `__CxxFrameHandler4`.
pub(crate) unsafe extern "win64" fn frame_handler4(
    rec: *mut ExceptionRecord,
    frame: u64,
    ctx: *mut Context,
    disp: *mut DispatcherContext,
) -> u32 {
    let rec_ref = &mut *rec;
    let disp = &mut *disp;
    if disp.function_entry.is_null() {
        return DISPOSITION_CONTINUE_SEARCH;
    }
    let base = disp.image_base;
    let func_rva = (*disp.function_entry).begin;
    let Some(fi) = func_info4(base, base + rd::<u32>(disp.handler_data as u64) as u64, func_rva) else {
        return DISPOSITION_CONTINUE_SEARCH;
    };
    let is_catch = fi.header & FH4_IS_CATCH != 0;
    // Catch funclets work on the parent function's frame.
    let parent = if is_catch {
        rd::<u64>(frame + fi.frame as u64)
    } else {
        frame
    };
    if fi.header & FH4_EHS != 0
        && !is_cxx(rec_ref)
        && rec_ref.code != STATUS_UNWIND_CONSOLIDATE
        && rec_ref.code != STATUS_LONGJUMP
    {
        return DISPOSITION_CONTINUE_SEARCH;
    }
    let unwinding = rec_ref.flags & (EXCEPTION_UNWINDING | EXCEPTION_EXIT_UNWIND) != 0;
    let state = (!is_catch)
        .then(|| running_catch_state(frame, unwinding))
        .flatten()
        .unwrap_or_else(|| state4(base, fi.ip_map, func_rva, disp.control_pc));

    if unwinding {
        let map = if fi.unwind_map != 0 {
            unwind_map4(base + fi.unwind_map as u64)
        } else {
            Vec::new()
        };
        let target = rec_ref.flags & EXCEPTION_TARGET_UNWIND != 0;
        let to = if target && is_our_consolidation(rec_ref) {
            rec_ref.info[param::TARGET_STATE] as i32
        } else if target && rec_ref.code == STATUS_LONGJUMP {
            state4(base, fi.ip_map, func_rva, disp.target_ip)
        } else {
            -1
        };
        unwind_states4(&map, base, parent, state, to);
        if !target && is_catch {
            abandon_catch(rec_ref);
        }
        return DISPOSITION_CONTINUE_SEARCH;
    }

    if fi.header & FH4_TRY_MAP != 0 {
        for tb in try_map4(base, base + fi.try_map as u64, func_rva) {
            if state < tb.low || state > tb.high {
                continue;
            }
            for c in &tb.catches {
                let ht = HandlerType {
                    adjectives: c.adjectives,
                    type_desc: c.type_desc,
                    disp_catch_obj: c.offset,
                    handler: c.handler,
                    disp_frame: 0,
                };
                let Some(ct) = match_handler(&ht, base, rec_ref) else {
                    continue;
                };
                let plan = CatchPlan {
                    frame,
                    parent,
                    handler: base + c.handler as u64,
                    adjectives: c.adjectives,
                    catch_offset: c.offset,
                    catchable: ct,
                    target_state: tb.low,
                    unwind_help: 0,
                    ret: c.ret,
                    search_state: (!is_catch).then_some(tb.catch_level),
                };
                start_catch(rec, ctx, disp.control_pc, plan);
            }
        }
    }
    if fi.header & FH4_NO_EXCEPT != 0 && !is_catch && is_cxx(rec_ref) {
        eprintln!("hematite: a C++ exception left a noexcept function; terminating");
        crate::crt::stdio::flush_all();
        std::process::exit(3)
    }
    DISPOSITION_CONTINUE_SEARCH
}

// ------------------------------------------------------------------ smaller vcruntime exports

/// `EXCEPTION_RECORD**` of the exception being handled (for `std::current_exception`).
extern "win64" fn current_exception() -> *mut usize {
    CURRENT.with(|c| c.as_ptr() as *mut usize)
}

extern "win64" fn current_exception_context() -> *mut usize {
    CURRENT.with(|c| unsafe { (c.as_ptr() as *mut usize).add(1) })
}

extern "win64" fn uncaught_exceptions() -> i32 {
    UNCAUGHT.with(|u| u.get())
}

extern "win64" fn uncaught_exception() -> bool {
    uncaught_exceptions() > 0
}

/// `__std_exception_data`: the message behind `std::exception::what()`.
#[repr(C)]
struct StdExceptionData {
    what: *const c_char,
    do_free: bool,
}

unsafe extern "win64" fn std_exception_copy(from: *const StdExceptionData, to: *mut StdExceptionData) {
    let from = &*from;
    let to = &mut *to;
    if from.do_free && !from.what.is_null() {
        let s = CStr::from_ptr(from.what).to_bytes_with_nul();
        let copy = crate::crt::libc::malloc(s.len()) as *mut u8;
        if !copy.is_null() {
            std::ptr::copy_nonoverlapping(s.as_ptr(), copy, s.len());
            to.what = copy as *const c_char;
            to.do_free = true;
            return;
        }
    }
    to.what = from.what;
    to.do_free = false;
}

unsafe extern "win64" fn std_exception_destroy(data: *mut StdExceptionData) {
    let data = &mut *data;
    if data.do_free {
        crate::crt::libc::free(data.what as *mut _);
    }
    data.what = std::ptr::null();
    data.do_free = false;
}

/// `__std_type_info_data`: `{ undecorated name (lazily filled), ".?AVFoo@@" }`.
unsafe fn decorated<'a>(data: *const u8) -> &'a [u8] {
    CStr::from_ptr(data.add(8) as *const c_char).to_bytes()
}

unsafe extern "win64" fn type_info_compare(a: *const u8, b: *const u8) -> i32 {
    if a == b {
        return 0;
    }
    // Skip the leading '.', like vcruntime.
    match decorated(a).get(1..).cmp(&decorated(b).get(1..)) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

unsafe extern "win64" fn type_info_hash(data: *const u8) -> usize {
    // FNV-1a over the decorated name.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in decorated(data).get(1..).unwrap_or(&[]) {
        h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
    }
    h as usize
}

/// `type_info::name()`. We don't demangle yet: the decorated name is returned.
unsafe extern "win64" fn type_info_name(data: *mut u8, _list: usize) -> *const c_char {
    let slot = data as *mut *const c_char;
    if (*slot).is_null() {
        *slot = data.add(8) as *const c_char;
    }
    *slot
}

extern "win64" fn type_info_destroy_list(_list: usize) {}

extern "win64" fn purecall() -> ! {
    eprintln!("hematite: guest called a pure virtual function");
    crate::crt::stdio::flush_all();
    std::process::exit(3)
}

// ------------------------------------------------------------------ copies (std::exception_ptr)

/// The most-derived catchable type of a thrown C++ exception.
unsafe fn first_catchable(params: &[u64; 15]) -> Option<(ThrowInfo, CatchableType)> {
    if params[2] == 0 {
        return None;
    }
    let ti: ThrowInfo = rd(params[2]);
    if ti.catchable_types == 0 || rd::<i32>(params[3] + ti.catchable_types as u64) < 1 {
        return None;
    }
    let first: u32 = rd(params[3] + ti.catchable_types as u64 + 4);
    Some((ti, rd(params[3] + first as u64)))
}

/// Size in bytes of a thrown object (0 if unknown).
pub(crate) unsafe fn thrown_size(params: &[u64; 15]) -> usize {
    first_catchable(params).map_or(0, |(ti, ct)| {
        if ti.attributes & TI_WINRT != 0 || ct.properties & CT_WINRT_HANDLE != 0 {
            8
        } else {
            ct.size.max(0) as usize
        }
    })
}

/// Copy-construct the thrown object `params[1]` into `dst` (`thrown_size`
/// bytes), the way the runtime copies one into a catch parameter.
pub(crate) unsafe fn copy_thrown(params: &[u64; 15], dst: u64) {
    let Some((ti, ct)) = first_catchable(params) else {
        return;
    };
    let src = params[1];
    if ti.attributes & TI_WINRT != 0 || ct.properties & CT_WINRT_HANDLE != 0 {
        // A WinRT handle: copy the reference and add one.
        let p: u64 = rd(src);
        *(dst as *mut u64) = p;
        if p != 0 {
            let add_ref: unsafe extern "win64" fn(u64) -> u32 = std::mem::transmute(rd::<u64>(rd::<u64>(p) + 8));
            add_ref(p);
        }
    } else if ct.properties & CT_SIMPLE_TYPE == 0 && ct.copy_ctor != 0 {
        let ctor = params[3] + ct.copy_ctor as u64;
        if ct.properties & CT_HAS_VIRTUAL_BASE != 0 {
            let f: unsafe extern "win64" fn(u64, u64, i32) -> u64 = std::mem::transmute(ctor);
            f(dst, src, 1);
        } else {
            let f: unsafe extern "win64" fn(u64, u64) -> u64 = std::mem::transmute(ctor);
            f(dst, src);
        }
    } else {
        std::ptr::copy_nonoverlapping(src as *const u8, dst as *mut u8, ct.size.max(0) as usize);
    }
}

/// Run a thrown object's destructor (from its `ThrowInfo`) on `object`.
pub(crate) unsafe fn destroy_thrown(params: &[u64; 15], object: u64) {
    if params[2] == 0 {
        return;
    }
    let ti: ThrowInfo = rd(params[2]);
    if ti.destructor != 0 {
        let dtor: unsafe extern "win64" fn(u64) = std::mem::transmute(params[3] + ti.destructor as u64);
        dtor(object);
    }
}

/// The parameters `_CxxThrowException(object, info)` would raise with.
pub(crate) fn throw_params(object: u64, info: u64) -> [u64; 15] {
    let base = hematite_loader::module_containing(info as usize).map_or(0, |m| m.base as u64);
    let mut p = [0u64; 15];
    p[..4].copy_from_slice(&[CXX_MAGIC_LOW, object, info, base]);
    p
}

/// `__uncaught_exception()`.
pub(crate) fn uncaught() -> bool {
    uncaught_exception()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Encode like MSVC: the shortest form that fits.
    fn enc(v: u32) -> Vec<u8> {
        match v {
            0..0x80 => vec![(v << 1) as u8],
            0x80..0x4000 => vec![((v << 2) | 1) as u8, (v >> 6) as u8],
            0x4000..0x20_0000 => vec![((v << 3) | 3) as u8, (v >> 5) as u8, (v >> 13) as u8],
            0x20_0000..0x1000_0000 => vec![((v << 4) | 7) as u8, (v >> 4) as u8, (v >> 12) as u8, (v >> 20) as u8],
            _ => {
                let mut b = vec![0x0f];
                b.extend_from_slice(&v.to_le_bytes());
                b
            }
        }
    }

    #[test]
    fn fh4_integers_round_trip() {
        for v in [
            0,
            1,
            0x7f,
            0x80,
            0x3fff,
            0x4000,
            0x1f_ffff,
            0x20_0000,
            0xfff_ffff,
            0x1000_0000,
            u32::MAX,
        ] {
            let b = enc(v);
            let mut r = Reader(b.as_ptr() as u64);
            assert_eq!(unsafe { r.uint() }, v, "value {v:#x}");
            assert_eq!(r.0, b.as_ptr() as u64 + b.len() as u64, "length of {v:#x}");
        }
    }

    #[test]
    fn fh4_unwind_chain_and_ip_map() {
        // Three entries: 0 (parent -1), 1 -> 0, 2 -> -1; offsets are byte
        // distances back from each entry's start.
        let mut m = enc(3);
        let e0 = m.len();
        m.extend(enc(((e0 as u32) << 2) | UNWIND4_FUNCTION)); // back to the count: -1
        m.extend_from_slice(&0x1000u32.to_le_bytes());
        let e1 = m.len();
        m.extend(enc((((e1 - e0) as u32) << 2) | UNWIND4_DTOR_OBJECT));
        m.extend_from_slice(&0x2000u32.to_le_bytes());
        m.extend(enc(0x28));
        let e2 = m.len();
        m.extend(enc(((e2 as u32) << 2) | UNWIND4_NONE));
        let map = unsafe { unwind_map4(m.as_ptr() as u64) };
        assert_eq!(map.iter().map(|e| e.prev).collect::<Vec<_>>(), [-1, 0, -1]);
        assert_eq!(
            map[1],
            Unwind4 {
                kind: UNWIND4_DTOR_OBJECT,
                prev: 0,
                action: 0x2000,
                object: 0x28
            }
        );

        // IP map relative to a function at RVA 0x100: state -1 until +0x10,
        // 0 until +0x30, then 2.
        let mut ip = enc(3);
        for (delta, state) in [(0u32, 0u32), (0x10, 1), (0x20, 3)] {
            ip.extend(enc(delta));
            ip.extend(enc(state));
        }
        let base = ip.as_ptr() as u64 - 0x40;
        let at = |off: u64| unsafe { state4(base, 0x40, 0x100, base + 0x100 + off) };
        assert_eq!(
            (at(0), at(0xf), at(0x10), at(0x2f), at(0x30), at(0x100)),
            (-1, -1, 0, 0, 2, 2)
        );
    }
}
