// SPDX-License-Identifier: GPL-3.0-or-later
//! `msvcp140`: the standard exceptions the library throws for inline code
//! (`std::_Xlength_error` and friends), `std::exception_ptr`, and
//! `uncaught_exception`.
//!
//! Thrown exceptions are real MSVC C++ exceptions: objects laid out like
//! `std::exception` (vtable, `__std_exception_data`) with `ThrowInfo` tables
//! naming every base, so `catch (const std::length_error&)`,
//! `catch (const std::logic_error&)` and `catch (const std::exception&)` all
//! match by type name. Behavior follows Microsoft's open-source STL
//! (Apache-2.0 WITH LLVM-exception), `xthrow.cpp` and `excptptr.cpp`.

#![allow(clippy::missing_safety_doc)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use crate::seh::Context;
use crate::ExportAddr;

macro_rules! throw_stubs {
    ($($sym:ident = $kind:literal),* $(,)?) => {
        $(
            // The message (rcx) moves to rdx, the kind goes in ecx; the jump
            // keeps the guest's return address on top, so the throw is
            // captured at the guest's call site.
            std::arch::global_asm!(
                ".text",
                concat!(".globl ", stringify!($sym)),
                ".p2align 4",
                concat!(stringify!($sym), ":"),
                "mov rdx, rcx",
                concat!("mov ecx, ", stringify!($kind)),
                "jmp hematite_StlThrow",
            );
        )*
        extern "C" {
            $(fn $sym();)*
        }
    };
}

throw_stubs!(
    hematite_x_bad_alloc = 0,
    hematite_x_invalid_argument = 1,
    hematite_x_length_error = 2,
    hematite_x_out_of_range = 3,
    hematite_x_bad_function_call = 4,
    hematite_x_c_error = 5,
);

/// The exception classes we throw: name, default message, bases (most
/// derived first, `std::exception` last implied).
const KINDS: [(&str, &std::ffi::CStr, &[&str]); 7] = [
    ("bad_alloc", c"bad allocation", &[]),
    ("invalid_argument", c"invalid argument", &["logic_error"]),
    ("length_error", c"length error", &["logic_error"]),
    ("out_of_range", c"out of range", &["logic_error"]),
    ("bad_function_call", c"bad function call", &[]),
    ("system_error", c"system error", &["_System_error", "runtime_error"]),
    ("bad_exception", c"bad exception", &[]),
];
const KIND_C_ERROR: usize = 5;
const KIND_BAD_EXCEPTION: usize = 6;

/// Object size: `std::exception` is a vtable and `__std_exception_data`;
/// `system_error` adds an `error_code`.
fn object_size(kind: usize) -> usize {
    if kind == KIND_C_ERROR {
        40
    } else {
        24
    }
}

pub fn resolve(name: &str) -> Option<ExportAddr> {
    let f: usize = match name {
        "?_Xbad_alloc@std@@YAXXZ" => hematite_x_bad_alloc as *const () as usize,
        "?_Xinvalid_argument@std@@YAXPEBD@Z" => hematite_x_invalid_argument as *const () as usize,
        "?_Xlength_error@std@@YAXPEBD@Z" => hematite_x_length_error as *const () as usize,
        "?_Xout_of_range@std@@YAXPEBD@Z" => hematite_x_out_of_range as *const () as usize,
        "?_Xbad_function_call@std@@YAXXZ" => hematite_x_bad_function_call as *const () as usize,
        "?_Throw_C_error@std@@YAXH@Z" => hematite_x_c_error as *const () as usize,
        "?uncaught_exception@std@@YA_NXZ" => uncaught_exception as *const () as usize,
        "?__ExceptionPtrCreate@@YAXPEAX@Z" => exception_ptr_create as *const () as usize,
        "?__ExceptionPtrDestroy@@YAXPEAX@Z" => exception_ptr_destroy as *const () as usize,
        "?__ExceptionPtrCopy@@YAXPEAXPEBX@Z" => exception_ptr_copy as *const () as usize,
        "?__ExceptionPtrAssign@@YAXPEAXPEBX@Z" => exception_ptr_assign as *const () as usize,
        "?__ExceptionPtrToBool@@YA_NPEBX@Z" => exception_ptr_to_bool as *const () as usize,
        "?__ExceptionPtrCompare@@YA_NPEBX0@Z" => exception_ptr_compare as *const () as usize,
        "?__ExceptionPtrSwap@@YAXPEAX0@Z" => exception_ptr_swap as *const () as usize,
        "?__ExceptionPtrCurrentException@@YAXPEAX@Z" => exception_ptr_current as *const () as usize,
        "?__ExceptionPtrCopyException@@YAXPEAXPEBX1@Z" => exception_ptr_copy_exception as *const () as usize,
        "?__ExceptionPtrRethrow@@YAXPEBX@Z" => crate::seh::stl_rethrow_export(),
        _ => return None,
    };
    Some(f)
}

extern "win64" fn uncaught_exception() -> bool {
    crate::cxx::uncaught()
}

// ------------------------------------------------------------------ throwing

/// Our exceptions' vtable: `[locator, scalar deleting destructor, what]`.
fn vtable() -> u64 {
    static V: OnceLock<usize> = OnceLock::new();
    *V.get_or_init(|| {
        let v: &'static [usize; 3] = Box::leak(Box::new([
            0,
            exc_dtor as *const () as usize,
            exc_what as *const () as usize,
        ]));
        &v[1] as *const usize as usize
    }) as u64
}

/// Messages are never owned (guest literals or ours), so there's nothing
/// to free; heap copies (`delete`) aren't made of our objects.
extern "win64" fn exc_dtor(this: u64, _flags: u32) -> u64 {
    this
}

unsafe extern "win64" fn exc_what(this: u64) -> *const u8 {
    let p = *((this + 8) as *const *const u8);
    if p.is_null() {
        c"Unknown exception".as_ptr().cast()
    } else {
        p
    }
}

struct Tables {
    base: u64,
    infos: Vec<u64>,
}

fn tables() -> &'static Tables {
    static T: OnceLock<Tables> = OnceLock::new();
    T.get_or_init(|| {
        // ThrowInfo fields are 32-bit offsets from an "image base": ours is
        // this block.
        let mut blob: Vec<u8> = Vec::new();
        let push = |blob: &mut Vec<u8>, bytes: &[u8], align: usize| -> u32 {
            while !blob.len().is_multiple_of(align) {
                blob.push(0);
            }
            let at = blob.len() as u32;
            blob.extend_from_slice(bytes);
            at
        };
        let mut patch = Vec::new(); // (kind, throw info offset)
        for (kind, (name, _, bases)) in KINDS.iter().enumerate() {
            let size = object_size(kind) as i32;
            let mut list = Vec::new();
            for class in std::iter::once(*name)
                .chain(bases.iter().copied())
                .chain(std::iter::once("exception"))
            {
                let mut td = vec![0u8; 16];
                td.extend_from_slice(format!(".?AV{class}@std@@").as_bytes());
                td.push(0);
                let td = push(&mut blob, &td, 8);
                let mut ct = Vec::new();
                // simple type (copied with memcpy), at offset 0
                for v in [1i32, td as i32, 0, -1, 0, size, 0] {
                    ct.extend_from_slice(&v.to_le_bytes());
                }
                list.push(push(&mut blob, &ct, 4));
            }
            let mut arr = (list.len() as u32).to_le_bytes().to_vec();
            for rva in list {
                arr.extend_from_slice(&rva.to_le_bytes());
            }
            let arr = push(&mut blob, &arr, 4);
            let mut ti = Vec::new();
            for v in [0u32, 0, 0, arr] {
                ti.extend_from_slice(&v.to_le_bytes());
            }
            patch.push(push(&mut blob, &ti, 4));
        }
        let base = Box::leak(blob.into_boxed_slice()).as_ptr() as u64;
        Tables {
            base,
            infos: patch.into_iter().map(|off| base + off as u64).collect(),
        }
    })
}

/// `_Throw_C_error(code)`: thread errors become `std::system_error`.
fn c_error(code: u64) -> (i32, &'static std::ffi::CStr) {
    match code as i32 {
        // _Thrd_result: _Busy, _Nomem, _Timedout, other (_Error)
        1 => (16, c"device or resource busy"),
        2 | 4 => (11, c"resource unavailable try again"),
        _ => (22, c"invalid argument"),
    }
}

/// Behind the `_X*` stubs (via the capturing thunk): throw `KINDS[kind]`
/// with `message` (a guest string, or the error code for `_Throw_C_error`).
pub(crate) unsafe extern "win64" fn throw_std(kind: u64, message: u64, _r8: u64, _r9: u64, ctx: *mut Context) -> ! {
    let kind = (kind as usize).min(KINDS.len() - 1);
    let mut object = [0u64; 5];
    object[0] = vtable();
    if kind == KIND_C_ERROR {
        let (errc, text) = c_error(message);
        object[1] = text.as_ptr() as u64;
        object[3] = errc as u32 as u64;
        object[4] = generic_category();
    } else if message != 0 && !matches!(kind, 0 | 4) {
        object[1] = message;
    } else {
        object[1] = KINDS[kind].1.as_ptr() as u64;
    }
    let t = tables();
    crate::cxx::raise_with_base(object.as_ptr() as u64, t.infos[kind], t.base, &mut *ctx)
}

/// A `std::error_category` for `system_error::code()`: `name()` works,
/// everything else is a named trap.
fn generic_category() -> u64 {
    static C: OnceLock<usize> = OnceLock::new();
    *C.get_or_init(|| {
        let trap = |m: &str| crate::com::trap(format!("std::error_category::{m}"));
        let vt: &'static [usize] = Box::leak(Box::new([
            0,
            trap("~error_category"),
            category_name as *const () as usize,
            trap("message"),
            trap("default_error_condition"),
            trap("equivalent"),
            trap("equivalent"),
        ]));
        // { vtable, _Addr }
        let obj: &'static [usize; 2] = Box::leak(Box::new([&vt[1] as *const usize as usize, 3]));
        obj.as_ptr() as usize
    }) as u64
}

extern "win64" fn category_name(_this: u64) -> *const u8 {
    c"generic".as_ptr().cast()
}

// ------------------------------------------------------------------ exception_ptr

/// What an `exception_ptr` holds: a copy of the thrown object and the
/// exception's parameters (pointing at the copy). `exception_ptr` itself is
/// two pointers; ours uses the first.
struct Captured {
    refs: AtomicUsize,
    params: [u64; 15],
    object: Vec<u64>,
}

impl Captured {
    unsafe fn new(params: &[u64; 15]) -> *mut Captured {
        let size = crate::cxx::thrown_size(params);
        let mut object = vec![0u64; size.div_ceil(8).max(1)];
        if size > 0 {
            crate::cxx::copy_thrown(params, object.as_mut_ptr() as u64);
        }
        let mut params = *params;
        params[1] = if size > 0 { object.as_ptr() as u64 } else { 0 };
        Box::into_raw(Box::new(Captured {
            refs: AtomicUsize::new(1),
            params,
            object,
        }))
    }
}

impl Drop for Captured {
    fn drop(&mut self) {
        if self.params[1] != 0 {
            unsafe { crate::cxx::destroy_thrown(&self.params, self.object.as_ptr() as u64) };
        }
    }
}

unsafe fn retain(p: u64) {
    if p != 0 {
        (*(p as *const Captured)).refs.fetch_add(1, Ordering::Relaxed);
    }
}

unsafe fn release(p: u64) {
    if p != 0 && (*(p as *const Captured)).refs.fetch_sub(1, Ordering::AcqRel) == 1 {
        drop(Box::from_raw(p as *mut Captured));
    }
}

unsafe extern "win64" fn exception_ptr_create(p: *mut [u64; 2]) {
    *p = [0, 0];
}

unsafe extern "win64" fn exception_ptr_destroy(p: *mut [u64; 2]) {
    release((*p)[0]);
    *p = [0, 0];
}

unsafe extern "win64" fn exception_ptr_copy(dst: *mut [u64; 2], src: *const [u64; 2]) {
    retain((*src)[0]);
    *dst = [(*src)[0], 0];
}

unsafe extern "win64" fn exception_ptr_assign(dst: *mut [u64; 2], src: *const [u64; 2]) {
    let old = (*dst)[0];
    retain((*src)[0]);
    *dst = [(*src)[0], 0];
    release(old);
}

unsafe extern "win64" fn exception_ptr_to_bool(p: *const [u64; 2]) -> bool {
    (*p)[0] != 0
}

unsafe extern "win64" fn exception_ptr_compare(a: *const [u64; 2], b: *const [u64; 2]) -> bool {
    (*a)[0] == (*b)[0]
}

unsafe extern "win64" fn exception_ptr_swap(a: *mut [u64; 2], b: *mut [u64; 2]) {
    std::ptr::swap(a, b);
}

/// `std::current_exception()`: a copy of the exception being handled.
unsafe extern "win64" fn exception_ptr_current(dst: *mut [u64; 2]) {
    *dst = match crate::cxx::current_exception_params() {
        Some(params) => [Captured::new(&params) as u64, 0],
        None => [0, 0],
    };
}

/// `std::make_exception_ptr(e)`: from an object and its `ThrowInfo`.
unsafe extern "win64" fn exception_ptr_copy_exception(dst: *mut [u64; 2], object: u64, info: u64) {
    let params = crate::cxx::throw_params(object, info);
    *dst = [Captured::new(&params) as u64, 0];
}

/// `std::rethrow_exception(p)` (via the capturing thunk): throw a fresh
/// copy of the held exception; a null pointer throws `std::bad_exception`.
pub(crate) unsafe extern "win64" fn rethrow_ptr(p: u64, _rdx: u64, _r8: u64, _r9: u64, ctx: *mut Context) -> ! {
    let held = if p == 0 { 0 } else { *(p as *const u64) };
    if held == 0 {
        throw_std(KIND_BAD_EXCEPTION as u64, 0, 0, 0, ctx)
    }
    let c = &*(held as *const Captured);
    // The copy lives in this frame while the exception is dispatched (which
    // never returns here); large objects are copied to the heap.
    let mut local = [0u64; 64];
    let size = crate::cxx::thrown_size(&c.params);
    let object = if size == 0 {
        0
    } else if size <= std::mem::size_of_val(&local) {
        local.as_mut_ptr() as u64
    } else {
        Box::leak(vec![0u64; size.div_ceil(8)].into_boxed_slice()).as_mut_ptr() as u64
    };
    if object != 0 {
        crate::cxx::copy_thrown(&c.params, object);
    }
    crate::cxx::raise_with_base(object, c.params[2], c.params[3], &mut *ctx)
}
