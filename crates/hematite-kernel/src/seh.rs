// SPDX-License-Identifier: GPL-3.0-or-later
//! Windows x64 structured exception handling (SEH).
//!
//! x64 SEH is table-based: every non-leaf function has a RUNTIME_FUNCTION
//! entry in the image's exception directory (`.pdata`) pointing at
//! UNWIND_INFO that describes its prologue, so the stack can be unwound
//! without frame pointers. Language handlers (`__C_specific_handler` for C
//! `__try`, `__CxxFrameHandler*` for MSVC C++, `__gxx_personality_seh0` for
//! GCC C++) are found through the same tables. The format is documented by
//! Microsoft ("x64 exception handling").
//!
//! Dispatch works in two phases, like Windows:
//! 1. **Search:** walk frames from the raise point outward, calling each
//!    frame's exception handler until one accepts the exception.
//! 2. **Unwind:** the accepting handler calls `RtlUnwindEx`, which walks the
//!    same frames again calling unwind handlers (destructors, `__finally`)
//!    up to the target frame, then resumes there.
//!
//! On Windows the dispatcher itself lives in ntdll and has unwind tables, so
//! unwinding from inside a handler naturally continues through it back to
//! the raising frame. Our dispatcher is Rust code without Windows tables, so
//! when a walk reaches host code during an active dispatch it continues from
//! that dispatch's original exception context instead (see [`Walker`]).
//!
//! Not implemented yet: hardware exceptions (access violations etc. arrive as
//! Linux signals) and epilogue detection for asynchronous exceptions.

#![allow(non_snake_case, clippy::missing_safety_doc)]

use std::cell::RefCell;
use std::sync::Mutex;

use crate::kernel32::set_error;
use crate::ExportAddr;

pub fn resolve(name: &str) -> Option<ExportAddr> {
    macro_rules! table {
        ($($f:ident),* $(,)?) => {
            match name {
                $(stringify!($f) => return Some($f as *const () as usize),)*
                _ => {}
            }
        };
    }
    table!(
        RtlLookupFunctionEntry,
        RtlVirtualUnwind,
        RtlUnwind,
        SetUnhandledExceptionFilter,
        UnhandledExceptionFilter,
        AddVectoredExceptionHandler,
        RemoveVectoredExceptionHandler,
    );
    match name {
        "RtlCaptureContext" => Some(hematite_RtlCaptureContext as *const () as usize),
        "RtlRestoreContext" => Some(hematite_RtlRestoreContext as *const () as usize),
        "RaiseException" => Some(hematite_RaiseException as *const () as usize),
        "RtlUnwindEx" => Some(hematite_RtlUnwindEx as *const () as usize),
        _ => None,
    }
}

// ------------------------------------------------------------------ structures

/// x64 CONTEXT (0x4d0 bytes, 16-byte aligned).
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct Context {
    pub p_home: [u64; 6],
    pub context_flags: u32,
    pub mx_csr: u32,
    pub seg: [u16; 6], // cs, ds, es, fs, gs, ss
    pub eflags: u32,
    pub dr: [u64; 6],
    /// rax, rcx, rdx, rbx, rsp, rbp, rsi, rdi, r8-r15 (unwind-code register order).
    pub gpr: [u64; 16],
    pub rip: u64,
    /// XMM_SAVE_AREA32; xmm0-15 live at +0xa0.
    pub flt_save: [u8; 512],
    pub vector_register: [u128; 26],
    pub vector_control: u64,
    pub debug: [u64; 5],
}

const _: () = assert!(std::mem::size_of::<Context>() == 0x4d0);

const RSP: usize = 4;
const RAX: usize = 0;

impl Context {
    pub fn zeroed() -> Context {
        // Safety: plain old data.
        unsafe { std::mem::zeroed() }
    }
    fn rsp(&self) -> u64 {
        self.gpr[RSP]
    }
    fn set_xmm(&mut self, i: usize, v: u128) {
        let off = 0xa0 + i * 16;
        self.flt_save[off..off + 16].copy_from_slice(&v.to_le_bytes());
    }
}

#[repr(C)]
pub struct ExceptionRecord {
    pub code: u32,
    pub flags: u32,
    pub record: *mut ExceptionRecord,
    pub address: u64,
    pub nparams: u32,
    pub info: [u64; 15],
}

#[repr(C)]
pub struct ExceptionPointers {
    pub record: *mut ExceptionRecord,
    pub context: *mut Context,
}

/// RUNTIME_FUNCTION: RVAs of the function's start, end and UNWIND_INFO.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RuntimeFunction {
    pub begin: u32,
    pub end: u32,
    pub unwind: u32,
}

#[repr(C)]
pub struct DispatcherContext {
    pub control_pc: u64,
    pub image_base: u64,
    pub function_entry: *const RuntimeFunction,
    pub establisher_frame: u64,
    pub target_ip: u64,
    pub context_record: *mut Context,
    pub language_handler: u64,
    pub handler_data: *const u8,
    pub history_table: u64,
    pub scope_index: u32,
    pub fill0: u32,
}

type Handler = unsafe extern "win64" fn(*mut ExceptionRecord, u64, *mut Context, *mut DispatcherContext) -> u32;

pub(crate) const EXCEPTION_NONCONTINUABLE: u32 = 0x1;
pub(crate) const EXCEPTION_UNWINDING: u32 = 0x2;
pub(crate) const EXCEPTION_EXIT_UNWIND: u32 = 0x4;
pub(crate) const EXCEPTION_TARGET_UNWIND: u32 = 0x20;
/// An unwind whose record carries a callback (`info[0]`) to run once the
/// target frame is reached, before resuming at the address it returns. MSVC
/// C++ uses it to run catch blocks while the thrown object is still alive.
pub(crate) const STATUS_UNWIND_CONSOLIDATE: u32 = 0x8000_0029;

const UNW_FLAG_EHANDLER: u32 = 1;
const UNW_FLAG_UHANDLER: u32 = 2;
const UNW_FLAG_CHAININFO: u8 = 4;

const DISPOSITION_CONTINUE_EXECUTION: u32 = 0;
pub(crate) const DISPOSITION_CONTINUE_SEARCH: u32 = 1;

const EXCEPTION_CONTINUE_EXECUTION: i32 = -1;

// ------------------------------------------------------------------ context capture / restore

/// Stores the caller-visible register state into the CONTEXT at r11, as it
/// will be after the current function returns. Expects the thunk frame
/// layout below: 0x508 bytes reserved, CONTEXT at rsp+0x30, return address
/// at rsp+0x508.
macro_rules! capture_into_r11 {
    () => {
        concat!(
            "mov [rsp+0x30+0xd0], r11\n",
            "lea r11, [rsp+0x30]\n",
            "mov [r11+0x78], rax\n",
            "mov [r11+0x80], rcx\n",
            "mov [r11+0x88], rdx\n",
            "mov [r11+0x90], rbx\n",
            "lea rax, [rsp+0x510]\n",
            "mov [r11+0x98], rax\n",
            "mov [r11+0xa0], rbp\n",
            "mov [r11+0xa8], rsi\n",
            "mov [r11+0xb0], rdi\n",
            "mov [r11+0xb8], r8\n",
            "mov [r11+0xc0], r9\n",
            "mov [r11+0xc8], r10\n",
            "mov [r11+0xd8], r12\n",
            "mov [r11+0xe0], r13\n",
            "mov [r11+0xe8], r14\n",
            "mov [r11+0xf0], r15\n",
            "mov rax, [rsp+0x508]\n",
            "mov [r11+0xf8], rax\n",
            "pushfq\n",
            "pop rax\n",
            "mov [r11+0x44], eax\n",
            "mov word ptr [r11+0x38], cs\n",
            "mov word ptr [r11+0x3a], ds\n",
            "mov word ptr [r11+0x3c], es\n",
            "mov word ptr [r11+0x3e], fs\n",
            "mov word ptr [r11+0x40], gs\n",
            "mov word ptr [r11+0x42], ss\n",
            "stmxcsr [r11+0x34]\n",
            "stmxcsr [r11+0x118]\n",
            "fnstcw [r11+0x100]\n",
            "movdqu [r11+0x1a0], xmm0\n",
            "movdqu [r11+0x1b0], xmm1\n",
            "movdqu [r11+0x1c0], xmm2\n",
            "movdqu [r11+0x1d0], xmm3\n",
            "movdqu [r11+0x1e0], xmm4\n",
            "movdqu [r11+0x1f0], xmm5\n",
            "movdqu [r11+0x200], xmm6\n",
            "movdqu [r11+0x210], xmm7\n",
            "movdqu [r11+0x220], xmm8\n",
            "movdqu [r11+0x230], xmm9\n",
            "movdqu [r11+0x240], xmm10\n",
            "movdqu [r11+0x250], xmm11\n",
            "movdqu [r11+0x260], xmm12\n",
            "movdqu [r11+0x270], xmm13\n",
            "movdqu [r11+0x280], xmm14\n",
            "movdqu [r11+0x290], xmm15\n",
            "mov dword ptr [r11+0x30], 0x10000f\n",
            "mov rax, [r11+0x78]\n",
        )
    };
}

/// A thunk that captures its caller's context and calls `imp(rcx, rdx, r8, r9, &context)`.
/// The implementation never returns (it resumes some context instead).
macro_rules! capturing_thunk {
    ($thunk:ident => $imp:path) => {
        std::arch::global_asm!(
            ".text",
            concat!(".globl ", stringify!($thunk)),
            ".p2align 4",
            concat!(stringify!($thunk), ":"),
            "sub rsp, 0x508",
            capture_into_r11!(),
            "mov [rsp+0x20], r11",
            "call {imp}",
            "int3",
            imp = sym $imp,
        );
        extern "C" {
            fn $thunk();
        }
    };
}

std::arch::global_asm!(
    ".text",
    // void RtlCaptureContext(CONTEXT *rcx)
    ".globl hematite_RtlCaptureContext",
    ".p2align 4",
    "hematite_RtlCaptureContext:",
    "pushfq",
    "mov [rcx+0x78], rax",
    "mov [rcx+0x80], rcx",
    "mov [rcx+0x88], rdx",
    "mov [rcx+0x90], rbx",
    "lea rax, [rsp+16]",
    "mov [rcx+0x98], rax",
    "mov [rcx+0xa0], rbp",
    "mov [rcx+0xa8], rsi",
    "mov [rcx+0xb0], rdi",
    "mov [rcx+0xb8], r8",
    "mov [rcx+0xc0], r9",
    "mov [rcx+0xc8], r10",
    "mov [rcx+0xd0], r11",
    "mov [rcx+0xd8], r12",
    "mov [rcx+0xe0], r13",
    "mov [rcx+0xe8], r14",
    "mov [rcx+0xf0], r15",
    "mov rax, [rsp+8]",
    "mov [rcx+0xf8], rax",
    "mov eax, [rsp]",
    "mov [rcx+0x44], eax",
    "mov word ptr [rcx+0x38], cs",
    "mov word ptr [rcx+0x3a], ds",
    "mov word ptr [rcx+0x3c], es",
    "mov word ptr [rcx+0x3e], fs",
    "mov word ptr [rcx+0x40], gs",
    "mov word ptr [rcx+0x42], ss",
    "stmxcsr [rcx+0x34]",
    "stmxcsr [rcx+0x118]",
    "fnstcw [rcx+0x100]",
    "movdqu [rcx+0x1a0], xmm0",
    "movdqu [rcx+0x1b0], xmm1",
    "movdqu [rcx+0x1c0], xmm2",
    "movdqu [rcx+0x1d0], xmm3",
    "movdqu [rcx+0x1e0], xmm4",
    "movdqu [rcx+0x1f0], xmm5",
    "movdqu [rcx+0x200], xmm6",
    "movdqu [rcx+0x210], xmm7",
    "movdqu [rcx+0x220], xmm8",
    "movdqu [rcx+0x230], xmm9",
    "movdqu [rcx+0x240], xmm10",
    "movdqu [rcx+0x250], xmm11",
    "movdqu [rcx+0x260], xmm12",
    "movdqu [rcx+0x270], xmm13",
    "movdqu [rcx+0x280], xmm14",
    "movdqu [rcx+0x290], xmm15",
    "mov dword ptr [rcx+0x30], 0x10000f",
    "mov rax, [rcx+0x78]",
    "popfq",
    "ret",
    // void RtlRestoreContext(CONTEXT *rcx, EXCEPTION_RECORD *rdx): resume at context->Rip.
    ".globl hematite_RtlRestoreContext",
    ".p2align 4",
    "hematite_RtlRestoreContext:",
    // Build [rcx value, eflags, rip] just below the target stack pointer.
    "mov r10, [rcx+0x98]",
    "sub r10, 24",
    "mov r11, [rcx+0xf8]",
    "mov [r10+16], r11",
    "mov r11d, [rcx+0x44]",
    "mov [r10+8], r11",
    "mov r11, [rcx+0x80]",
    "mov [r10], r11",
    "ldmxcsr [rcx+0x34]",
    "fldcw [rcx+0x100]",
    "movdqu xmm0, [rcx+0x1a0]",
    "movdqu xmm1, [rcx+0x1b0]",
    "movdqu xmm2, [rcx+0x1c0]",
    "movdqu xmm3, [rcx+0x1d0]",
    "movdqu xmm4, [rcx+0x1e0]",
    "movdqu xmm5, [rcx+0x1f0]",
    "movdqu xmm6, [rcx+0x200]",
    "movdqu xmm7, [rcx+0x210]",
    "movdqu xmm8, [rcx+0x220]",
    "movdqu xmm9, [rcx+0x230]",
    "movdqu xmm10, [rcx+0x240]",
    "movdqu xmm11, [rcx+0x250]",
    "movdqu xmm12, [rcx+0x260]",
    "movdqu xmm13, [rcx+0x270]",
    "movdqu xmm14, [rcx+0x280]",
    "movdqu xmm15, [rcx+0x290]",
    "mov rax, [rcx+0x78]",
    "mov rdx, [rcx+0x88]",
    "mov rbx, [rcx+0x90]",
    "mov rbp, [rcx+0xa0]",
    "mov rsi, [rcx+0xa8]",
    "mov rdi, [rcx+0xb0]",
    "mov r8, [rcx+0xb8]",
    "mov r9, [rcx+0xc0]",
    "mov r12, [rcx+0xd8]",
    "mov r13, [rcx+0xe0]",
    "mov r14, [rcx+0xe8]",
    "mov r15, [rcx+0xf0]",
    "mov rsp, r10",
    "mov r10, [rcx+0xc8]",
    "mov r11, [rcx+0xd0]",
    "pop rcx",
    "popfq",
    "ret",
);

extern "C" {
    fn hematite_RtlCaptureContext();
    fn hematite_RtlRestoreContext();
}

/// Resume execution at `ctx`.
fn restore(ctx: &Context) -> ! {
    let f: unsafe extern "win64" fn(*const Context, usize) -> ! =
        unsafe { std::mem::transmute(hematite_RtlRestoreContext as *const ()) };
    unsafe { f(ctx, 0) }
}

capturing_thunk!(hematite_RaiseException => raise_exception);
capturing_thunk!(hematite_abort => abort_with_backtrace);

/// Address of the `abort` export (prints a guest backtrace, then exits with 3).
pub(crate) fn abort_export() -> usize {
    hematite_abort as *const () as usize
}

unsafe extern "win64" fn abort_with_backtrace(_a: u64, _b: u64, _c: u64, _d: u64, ctx: *mut Context) -> ! {
    eprintln!("hematite: guest called abort()");
    print_backtrace(*ctx);
    crate::crt::stdio::flush_all();
    std::process::exit(3)
}

/// Print the guest call stack starting at `ctx` (image-relative addresses).
pub(crate) fn print_backtrace(ctx: Context) {
    let mut walker = Walker::new(ctx, false);
    let mut n = 0;
    while let Some(frame) = walker.next(0) {
        let pc = frame.control_pc;
        match hematite_loader::module_containing(pc as usize) {
            Some(m) => eprintln!("  #{n:<2} {pc:#x} (image+{:#x})", pc as usize - m.base),
            None => eprintln!("  #{n:<2} {pc:#x}"),
        }
        n += 1;
        if n >= 64 {
            break;
        }
    }
}
capturing_thunk!(hematite_RtlUnwindEx => rtl_unwind_ex);
capturing_thunk!(hematite_CxxThrowException => crate::cxx::throw_exception);
capturing_thunk!(hematite_CxRaise => crate::cx::raise_hresult);
/// The `std::_X*` throw stubs jump to `hematite_StlThrow` (see `stlexc.rs`).
#[allow(dead_code)]
mod stl_thunks {
    capturing_thunk!(hematite_StlThrow => crate::stlexc::throw_std);
}
capturing_thunk!(hematite_StlRethrow => crate::stlexc::rethrow_ptr);

/// `rethrow_exception`'s `__ExceptionPtrRethrow(const exception_ptr*)`.
pub(crate) fn stl_rethrow_export() -> usize {
    hematite_StlRethrow as *const () as usize
}

/// Address of the `__abi_WinRTraiseCOMException(hr)` export.
pub(crate) fn cx_raise_export() -> usize {
    hematite_CxRaise as *const () as usize
}

/// Address of the `_CxxThrowException` export.
pub(crate) fn cxx_throw_export() -> usize {
    hematite_CxxThrowException as *const () as usize
}

// ------------------------------------------------------------------ function tables

/// RtlLookupFunctionEntry(ControlPc, &ImageBase, HistoryTable)
unsafe extern "win64" fn RtlLookupFunctionEntry(
    pc: u64,
    base_out: *mut u64,
    _history: usize,
) -> *const RuntimeFunction {
    match lookup(pc) {
        Some((base, f)) => {
            if !base_out.is_null() {
                *base_out = base;
            }
            f
        }
        None => std::ptr::null(),
    }
}

/// The RUNTIME_FUNCTION covering `pc` (binary search of the sorted `.pdata`).
fn lookup(pc: u64) -> Option<(u64, *const RuntimeFunction)> {
    let m = hematite_loader::module_containing(pc as usize)?;
    if m.pdata_size == 0 {
        return None;
    }
    let base = m.base as u64;
    let rva = (pc - base) as u32;
    let table = (m.base + m.pdata_rva as usize) as *const RuntimeFunction;
    let n = m.pdata_size as usize / std::mem::size_of::<RuntimeFunction>();
    let (mut lo, mut hi) = (0usize, n);
    while lo < hi {
        let mid = (lo + hi) / 2;
        let f = unsafe { &*table.add(mid) };
        if rva < f.begin {
            hi = mid;
        } else if rva >= f.end {
            lo = mid + 1;
        } else {
            return Some((base, f as *const RuntimeFunction));
        }
    }
    None
}

fn is_guest(pc: u64) -> bool {
    hematite_loader::module_containing(pc as usize).is_some()
}

// ------------------------------------------------------------------ virtual unwind

/// One unwind step through the function described by `func`, updating `ctx`
/// to the caller's state. Returns the frame's language handler of the
/// requested `kind` (with its handler data), and the establisher frame.
///
/// # Safety
/// `func` must describe the function containing `pc` in the image at `base`.
unsafe fn virtual_unwind(
    kind: u32,
    base: u64,
    pc: u64,
    func: *const RuntimeFunction,
    ctx: &mut Context,
    ptrs: *mut u64,
) -> (Option<(u64, *const u8)>, u64) {
    let mut func = *func;
    let mut frame = ctx.rsp();
    let mut establisher = frame;
    let mut prolog_offset = u32::MAX;
    let mut first = true;
    let mut mach_frame = false;
    let mut handler = None;

    loop {
        let info = (base + func.unwind as u64) as *const u8;
        let flags = *info >> 3;
        let prolog_size = *info.add(1) as u32;
        let count = *info.add(2) as usize;
        let frame_reg = (*info.add(3) & 0x0f) as usize;
        let frame_off = (*info.add(3) >> 4) as u64 * 16;
        let codes = info.add(4);

        if frame_reg != 0 {
            frame = ctx.gpr[frame_reg].wrapping_sub(frame_off);
        }
        // Only the primary entry's prologue matters for "are we inside it?".
        if first {
            let begin = base + func.begin as u64;
            if pc >= begin && pc < begin + prolog_size as u64 {
                prolog_offset = (pc - begin) as u32;
            }
        }
        // The handler lives in the last info of a chain (the parent, without
        // UNW_FLAG_CHAININFO): chained fragments of a function share it.
        if flags as u32 & kind != 0 && flags & UNW_FLAG_CHAININFO == 0 {
            let after = codes.add(((count + 1) & !1) * 2);
            let rva = (after as *const u32).read_unaligned();
            handler = Some((base + rva as u64, after.add(4)));
        }

        let slot = |i: usize| -> (u8, u8, u8) {
            let p = codes.add(i * 2);
            (*p, *p.add(1) & 0x0f, *p.add(1) >> 4)
        };
        let u16_at = |i: usize| (codes.add(i * 2) as *const u16).read_unaligned() as u64;
        let u32_at = |i: usize| (codes.add(i * 2) as *const u32).read_unaligned() as u64;
        let load = |addr: u64| (addr as *const u64).read_unaligned();
        let set_gpr = |ctx: &mut Context, reg: usize, addr: u64| {
            ctx.gpr[reg] = load(addr);
            if !ptrs.is_null() {
                *ptrs.add(16 + reg) = addr;
            }
        };

        let mut i = 0;
        while i < count {
            let (offset, op, opinfo) = slot(i);
            let size = match op {
                1 => {
                    if opinfo == 0 {
                        2
                    } else {
                        3
                    }
                }
                4 | 6 | 8 => 2,
                5 | 9 => 3,
                _ => 1,
            };
            if prolog_offset != u32::MAX && (offset as u32) > prolog_offset {
                i += size;
                continue; // that prologue instruction hasn't run yet
            }
            match op {
                0 => {
                    // UWOP_PUSH_NONVOL
                    set_gpr(ctx, opinfo as usize, ctx.rsp());
                    ctx.gpr[RSP] += 8;
                }
                1 => {
                    // UWOP_ALLOC_LARGE
                    ctx.gpr[RSP] += if opinfo == 0 { u16_at(i + 1) * 8 } else { u32_at(i + 1) };
                }
                2 => ctx.gpr[RSP] += (opinfo as u64 + 1) * 8, // UWOP_ALLOC_SMALL
                3 => {
                    // UWOP_SET_FPREG
                    ctx.gpr[RSP] = frame;
                    establisher = frame;
                }
                4 => set_gpr(ctx, opinfo as usize, frame + u16_at(i + 1) * 8), // UWOP_SAVE_NONVOL
                5 => set_gpr(ctx, opinfo as usize, frame + u32_at(i + 1)),     // UWOP_SAVE_NONVOL_FAR
                8 => {
                    // UWOP_SAVE_XMM128
                    let a = frame + u16_at(i + 1) * 16;
                    ctx.set_xmm(opinfo as usize, (a as *const u128).read_unaligned());
                }
                9 => {
                    // UWOP_SAVE_XMM128_FAR
                    let a = frame + u32_at(i + 1);
                    ctx.set_xmm(opinfo as usize, (a as *const u128).read_unaligned());
                }
                10 => {
                    // UWOP_PUSH_MACHFRAME
                    let rsp = ctx.rsp() + if opinfo != 0 { 8 } else { 0 };
                    ctx.rip = load(rsp);
                    ctx.gpr[RSP] = load(rsp + 24);
                    mach_frame = true;
                }
                _ => {} // UWOP_EPILOG (version 2) and spares carry no state
            }
            i += size;
        }

        if *info >> 3 & UNW_FLAG_CHAININFO == 0 {
            break;
        }
        func = (codes.add(((count + 1) & !1) * 2) as *const RuntimeFunction).read_unaligned();
        first = false;
    }

    if !mach_frame {
        ctx.rip = (ctx.rsp() as *const u64).read_unaligned();
        ctx.gpr[RSP] += 8;
    }
    // Handlers only apply once the prologue has completed.
    let handler = if prolog_offset == u32::MAX { handler } else { None };
    if establisher == 0 {
        establisher = frame;
    }
    (handler, establisher)
}

/// RtlVirtualUnwind(HandlerType, ImageBase, ControlPc, FunctionEntry, ContextRecord,
///                  &HandlerData, &EstablisherFrame, ContextPointers)
unsafe extern "win64" fn RtlVirtualUnwind(
    kind: u32,
    base: u64,
    pc: u64,
    func: *const RuntimeFunction,
    ctx: *mut Context,
    data_out: *mut *const u8,
    frame_out: *mut u64,
    ptrs: *mut u64,
) -> u64 {
    let (handler, frame) = virtual_unwind(kind, base, pc, func, &mut *ctx, ptrs);
    if !frame_out.is_null() {
        *frame_out = frame;
    }
    match handler {
        Some((h, data)) => {
            if !data_out.is_null() {
                *data_out = data;
            }
            h
        }
        None => 0,
    }
}

// ------------------------------------------------------------------ tracing

/// `HEMATITE_TRACE_SEH=1` prints every frame exception dispatch visits.
fn tracing() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("HEMATITE_TRACE_SEH").is_ok_and(|v| v == "1"))
}

macro_rules! trace {
    ($($t:tt)*) => {
        if tracing() {
            eprintln!("seh: {}", format!($($t)*));
        }
    };
}

// ------------------------------------------------------------------ frame walking

thread_local! {
    /// Where a walk continues when it reaches host (dispatcher) code,
    /// innermost last: the raise point of each active dispatch, and the
    /// frame currently being unwound by each active unwind. This stands in
    /// for unwinding through ntdll's dispatcher frames on Windows, and makes
    /// "collided" unwinds work: an exception raised by an unwind handler
    /// continues from the frame being unwound, not from frames already
    /// unwound.
    static RESUME_POINTS: RefCell<Vec<Context>> = const { RefCell::new(Vec::new()) };
}

fn push_resume(ctx: &Context) {
    RESUME_POINTS.with(|d| d.borrow_mut().push(*ctx));
}

/// The innermost resume point: the raise point of the active dispatch.
pub(crate) fn innermost_resume() -> Option<Context> {
    RESUME_POINTS.with(|d| d.borrow().last().copied())
}

fn pop_resume() {
    RESUME_POINTS.with(|d| {
        d.borrow_mut().pop();
    });
}

/// Jump back into guest code at `ctx`. Every host frame between here and
/// that point is abandoned, so drop the resume points they pushed (those at
/// or below the target's stack pointer).
fn resume(ctx: &Context) -> ! {
    let target = ctx.rsp();
    RESUME_POINTS.with(|d| d.borrow_mut().retain(|c| c.rsp() > target));
    restore(ctx)
}

/// One frame as seen by a walk.
struct Frame {
    /// Context *inside* this frame (at its call site / fault point).
    ctx: Context,
    /// Context after unwinding this frame (its caller's state).
    caller: Context,
    control_pc: u64,
    image_base: u64,
    func: *const RuntimeFunction,
    establisher: u64,
    handler: Option<(u64, *const u8)>,
}

/// Walks guest frames outward, hopping over the host dispatcher.
struct Walker {
    ctx: Context,
    /// Index of the next dispatch context to fall back to (outermost is 0).
    next_dispatch: Option<usize>,
    steps: usize,
}

impl Walker {
    fn new(start: Context, can_hop: bool) -> Walker {
        let next = if can_hop {
            RESUME_POINTS.with(|d| d.borrow().len().checked_sub(1))
        } else {
            None
        };
        Walker {
            ctx: start,
            next_dispatch: next,
            steps: 0,
        }
    }

    fn next(&mut self, kind: u32) -> Option<Frame> {
        self.steps += 1;
        if self.steps > 100_000 {
            return None;
        }
        // Reached host code: continue from the innermost active dispatch's
        // raise point. Only hop outward (to a higher stack address): a resume
        // point deeper than here belongs to frames this walk already passed,
        // and none above means the walk reached the thread's entry.
        if !is_guest(self.ctx.rip) {
            let here = self.ctx.rsp();
            loop {
                let i = self.next_dispatch?;
                let c = RESUME_POINTS.with(|d| d.borrow().get(i).copied())?;
                self.next_dispatch = i.checked_sub(1);
                if c.rsp() > here {
                    self.ctx = c;
                    break;
                }
            }
            if !is_guest(self.ctx.rip) {
                return None;
            }
        }
        let here = self.ctx;
        let pc = here.rip;
        match lookup(pc) {
            None => {
                // Leaf function: the return address is at rsp.
                let mut caller = here;
                caller.rip = unsafe { (here.rsp() as *const u64).read_unaligned() };
                caller.gpr[RSP] += 8;
                self.ctx = caller;
                Some(Frame {
                    ctx: here,
                    caller,
                    control_pc: pc,
                    image_base: 0,
                    func: std::ptr::null(),
                    establisher: here.rsp(),
                    handler: None,
                })
            }
            Some((base, func)) => {
                let mut caller = here;
                let (handler, establisher) =
                    unsafe { virtual_unwind(kind, base, pc, func, &mut caller, std::ptr::null_mut()) };
                self.ctx = caller;
                Some(Frame {
                    ctx: here,
                    caller,
                    control_pc: pc,
                    image_base: base,
                    func,
                    establisher,
                    handler,
                })
            }
        }
    }
}

// ------------------------------------------------------------------ dispatch

static UNHANDLED_FILTER: Mutex<usize> = Mutex::new(0);
static VECTORED: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new()); // (id, handler)

/// Implementation behind the RaiseException thunk.
unsafe extern "win64" fn raise_exception(code: u32, flags: u32, nargs: u32, args: *const u64, ctx: *mut Context) -> ! {
    let mut rec = ExceptionRecord {
        code,
        flags: flags & EXCEPTION_NONCONTINUABLE,
        record: std::ptr::null_mut(),
        address: (*ctx).rip,
        nparams: nargs.min(15),
        info: [0; 15],
    };
    if !args.is_null() {
        for i in 0..rec.nparams as usize {
            rec.info[i] = *args.add(i);
        }
    }
    dispatch(&mut rec, &mut *ctx)
}

/// Search phase: find a handler for `rec` raised at `ctx`.
pub(crate) fn dispatch(rec: &mut ExceptionRecord, ctx: &mut Context) -> ! {
    let mut ptrs = ExceptionPointers {
        record: rec,
        context: ctx,
    };

    // Vectored handlers run first.
    let vectored: Vec<usize> = VECTORED
        .lock()
        .map(|v| v.iter().map(|e| e.1).collect())
        .unwrap_or_default();
    for h in vectored {
        let f: unsafe extern "win64" fn(*mut ExceptionPointers) -> i32 = unsafe { std::mem::transmute(h) };
        if unsafe { f(&mut ptrs) } == EXCEPTION_CONTINUE_EXECUTION {
            resume(ctx);
        }
    }

    // The walker may hop to resume points of *enclosing* dispatches/unwinds
    // (an exception raised inside a handler); create it before pushing our own.
    let mut walker = Walker::new(*ctx, true);
    push_resume(ctx);
    trace!("dispatch {:#x} raised at {:#x}", rec.code, ctx.rip);
    while let Some(mut frame) = walker.next(UNW_FLAG_EHANDLER) {
        trace!(
            "  frame pc={:#x} func={} frame={:#x} handler={:x?} -> caller pc={:#x} rsp={:#x}",
            frame.control_pc,
            !frame.func.is_null(),
            frame.establisher,
            frame.handler.map(|h| h.0),
            frame.caller.rip,
            frame.caller.gpr[RSP]
        );
        let Some((handler, data)) = frame.handler else { continue };
        let mut disp = DispatcherContext {
            control_pc: frame.control_pc,
            image_base: frame.image_base,
            function_entry: frame.func,
            establisher_frame: frame.establisher,
            target_ip: 0,
            context_record: &mut frame.caller,
            language_handler: handler,
            handler_data: data,
            history_table: 0,
            scope_index: 0,
            fill0: 0,
        };
        let f: Handler = unsafe { std::mem::transmute(handler) };
        let r = unsafe { f(rec, frame.establisher, ctx, &mut disp) };
        trace!("  handler returned {r}");
        if r == DISPOSITION_CONTINUE_EXECUTION && rec.flags & EXCEPTION_NONCONTINUABLE == 0 {
            resume(ctx);
        }
        // DISPOSITION_CONTINUE_SEARCH (or anything else): keep looking.
    }
    pop_resume();
    unhandled(rec, ctx)
}

fn unhandled(rec: &mut ExceptionRecord, ctx: &mut Context) -> ! {
    let filter = UNHANDLED_FILTER.lock().map(|f| *f).unwrap_or(0);
    if filter != 0 {
        let mut ptrs = ExceptionPointers {
            record: rec,
            context: ctx,
        };
        let f: unsafe extern "win64" fn(*mut ExceptionPointers) -> i32 = unsafe { std::mem::transmute(filter) };
        if unsafe { f(&mut ptrs) } == EXCEPTION_CONTINUE_EXECUTION {
            resume(ctx);
        }
    }
    eprintln!(
        "hematite: unhandled guest exception {:#010x} at {:#x}{}",
        rec.code,
        rec.address,
        if rec.nparams > 0 {
            format!(" (first parameter {:#x})", rec.info[0])
        } else {
            String::new()
        }
    );
    crate::crt::stdio::flush_all();
    // Windows ends the process with the exception code as its exit status.
    std::process::exit(rec.code as i32)
}

/// Implementation behind the RtlUnwindEx thunk:
/// RtlUnwindEx(TargetFrame, TargetIp, ExceptionRecord, ReturnValue, ContextRecord, HistoryTable).
unsafe extern "win64" fn rtl_unwind_ex(
    target_frame: u64,
    target_ip: u64,
    rec: *mut ExceptionRecord,
    retval: u64,
    caller: *mut Context,
) -> ! {
    unwind_to(*caller, target_frame, target_ip, rec, retval)
}

/// RtlUnwind(TargetFrame, TargetIp, ExceptionRecord, ReturnValue): the older
/// entry point. Called from guest code it can't capture its caller here, so
/// it unwinds from the active dispatch (its normal use).
unsafe extern "win64" fn RtlUnwind(target_frame: u64, target_ip: u64, rec: *mut ExceptionRecord, retval: u64) -> ! {
    let start = RESUME_POINTS.with(|d| d.borrow().last().copied());
    match start {
        Some(ctx) => unwind_to(ctx, target_frame, target_ip, rec, retval),
        None => {
            eprintln!("hematite: RtlUnwind outside of exception dispatch is not supported yet");
            std::process::exit(3)
        }
    }
}

/// Unwind phase: walk from `start`, run unwind handlers up to and including
/// `target_frame`, then resume at `target_ip` with RAX = `retval`.
pub(crate) fn unwind_to(
    start: Context,
    target_frame: u64,
    target_ip: u64,
    rec: *mut ExceptionRecord,
    retval: u64,
) -> ! {
    let mut local = ExceptionRecord {
        code: 0xc000_0027, // STATUS_UNWIND
        flags: 0,
        record: std::ptr::null_mut(),
        address: start.rip,
        nparams: 0,
        info: [0; 15],
    };
    let rec: &mut ExceptionRecord = if rec.is_null() {
        &mut local
    } else {
        unsafe { &mut *rec }
    };
    rec.flags |= EXCEPTION_UNWINDING | if target_frame == 0 { EXCEPTION_EXIT_UNWIND } else { 0 };

    trace!(
        "unwind to frame {target_frame:#x} ip {target_ip:#x} from pc {:#x}",
        start.rip
    );
    let mut walker = Walker::new(start, true);
    while let Some(mut frame) = walker.next(UNW_FLAG_UHANDLER) {
        trace!(
            "  unwind frame pc={:#x} frame={:#x} handler={:x?}",
            frame.control_pc,
            frame.establisher,
            frame.handler.map(|h| h.0)
        );
        if target_frame != 0 && frame.establisher > target_frame {
            break; // went past the target: invalid unwind
        }
        let is_target = frame.establisher == target_frame;
        if is_target {
            rec.flags |= EXCEPTION_TARGET_UNWIND;
        }
        if let Some((handler, data)) = frame.handler {
            let mut disp = DispatcherContext {
                control_pc: frame.control_pc,
                image_base: frame.image_base,
                function_entry: frame.func,
                establisher_frame: frame.establisher,
                target_ip,
                context_record: &mut frame.ctx,
                language_handler: handler,
                handler_data: data,
                history_table: 0,
                scope_index: 0,
                fill0: 0,
            };
            let f: Handler = unsafe { std::mem::transmute(handler) };
            let ctx_ptr: *mut Context = &mut frame.ctx;
            // An exception raised by this handler continues from this frame.
            push_resume(&frame.ctx);
            unsafe { f(rec, frame.establisher, ctx_ptr, &mut disp) };
            pop_resume();
        }
        if is_target {
            // The target frame's context, as possibly adjusted by its handler.
            let mut ctx = frame.ctx;
            if rec.code == STATUS_UNWIND_CONSOLIDATE && rec.nparams >= 1 && rec.info[0] != 0 {
                // Run the callback (a catch block) on top of the current
                // stack; walks from inside it continue at the target frame,
                // like Windows' consolidation frame.
                push_resume(&ctx);
                let callback: unsafe extern "win64" fn(*mut ExceptionRecord) -> u64 =
                    unsafe { std::mem::transmute(rec.info[0]) };
                ctx.rip = unsafe { callback(rec) };
            } else {
                ctx.gpr[RAX] = retval;
                ctx.rip = target_ip;
            }
            resume(&ctx);
        }
    }
    eprintln!("hematite: exception unwind target {target_frame:#x} not found on the stack");
    crate::crt::stdio::flush_all();
    std::process::exit(rec.code as i32)
}

// ------------------------------------------------------------------ filters

extern "win64" fn SetUnhandledExceptionFilter(f: usize) -> usize {
    let mut g = UNHANDLED_FILTER.lock().unwrap_or_else(|e| e.into_inner());
    std::mem::replace(&mut *g, f)
}

/// Called by CRTs from their own top-level handlers; we report and continue the search.
extern "win64" fn UnhandledExceptionFilter(_ptrs: usize) -> i32 {
    0 // EXCEPTION_CONTINUE_SEARCH
}

extern "win64" fn AddVectoredExceptionHandler(first: u32, handler: usize) -> usize {
    let mut v = VECTORED.lock().unwrap_or_else(|e| e.into_inner());
    let id = handler ^ 0x5eed_0000_0000;
    if first != 0 {
        v.insert(0, (id, handler));
    } else {
        v.push((id, handler));
    }
    id
}

extern "win64" fn RemoveVectoredExceptionHandler(id: usize) -> u32 {
    let mut v = VECTORED.lock().unwrap_or_else(|e| e.into_inner());
    let before = v.len();
    v.retain(|e| e.0 != id);
    if v.len() == before {
        set_error(87);
        0
    } else {
        1
    }
}

// ------------------------------------------------------------------ __C_specific_handler

/// SCOPE_TABLE entry used by C `__try` blocks (RVAs).
#[repr(C)]
struct ScopeEntry {
    begin: u32,
    end: u32,
    handler: u32,
    jump_target: u32,
}

/// The personality routine for C `__try`/`__except`/`__finally`.
pub(crate) unsafe extern "win64" fn c_specific_handler(
    rec: *mut ExceptionRecord,
    frame: u64,
    ctx: *mut Context,
    disp: *mut DispatcherContext,
) -> u32 {
    let disp = &mut *disp;
    let base = disp.image_base;
    let pc = (disp.control_pc - base) as u32;
    let count = (disp.handler_data as *const u32).read_unaligned() as usize;
    let table = disp.handler_data.add(4) as *const ScopeEntry;

    if (*rec).flags & (EXCEPTION_UNWINDING | EXCEPTION_EXIT_UNWIND) == 0 {
        // Search phase: evaluate __except filters for scopes containing pc.
        for i in disp.scope_index as usize..count {
            let e = table.add(i).read_unaligned();
            if pc < e.begin || pc >= e.end || e.jump_target == 0 {
                continue;
            }
            let verdict = if e.handler == 1 {
                1 // EXCEPTION_EXECUTE_HANDLER constant filter
            } else {
                let mut ptrs = ExceptionPointers {
                    record: rec,
                    context: ctx,
                };
                let filter: unsafe extern "win64" fn(*mut ExceptionPointers, u64) -> i32 =
                    std::mem::transmute(base + e.handler as u64);
                filter(&mut ptrs, frame)
            };
            if verdict < 0 {
                return DISPOSITION_CONTINUE_EXECUTION;
            }
            if verdict > 0 {
                let start = RESUME_POINTS.with(|d| d.borrow().last().copied()).unwrap_or(*ctx);
                unwind_to(start, frame, base + e.jump_target as u64, rec, (*rec).code as u64);
            }
        }
    } else {
        // Unwind phase: run __finally blocks; stop at the target __except.
        for i in disp.scope_index as usize..count {
            let e = table.add(i).read_unaligned();
            if pc < e.begin || pc >= e.end {
                continue;
            }
            if e.jump_target == 0 {
                disp.scope_index = i as u32 + 1;
                let finally: unsafe extern "win64" fn(u8, u64) = std::mem::transmute(base + e.handler as u64);
                finally(1, frame);
            } else if (*rec).flags & EXCEPTION_TARGET_UNWIND != 0 && base + e.jump_target as u64 == disp.target_ip {
                break;
            }
        }
    }
    DISPOSITION_CONTINUE_SEARCH
}
