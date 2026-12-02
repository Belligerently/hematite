// SPDX-License-Identifier: GPL-3.0-or-later
//! Guest threads: host threads whose GS base points at a Windows x64 TEB.
//!
//! Windows x64 code reaches its thread state through GS (`gs:[0x30]` = TEB
//! self pointer, `gs:[0x58]` = TLS array, `gs:[0x60]` = PEB). Linux/glibc only
//! uses FS on x86-64, so GS is free for us to point at a fake TEB.

use std::cell::Cell;
use std::sync::OnceLock;

use crate::{sys, Image, LoadError, TlsTemplate};

// TEB field offsets (x64).
const TEB_STACK_BASE: usize = 0x08;
const TEB_STACK_LIMIT: usize = 0x10;
const TEB_SELF: usize = 0x30;
const TEB_PROCESS_ID: usize = 0x40;
const TEB_THREAD_ID: usize = 0x48;
const TEB_TLS_POINTER: usize = 0x58;
const TEB_PEB: usize = 0x60;
const TEB_SIZE: usize = 0x2000;

// PEB field offsets (x64).
const PEB_IMAGE_BASE: usize = 0x10;
const PEB_SIZE: usize = 0x1000;

const DLL_PROCESS_ATTACH: u32 = 1;
const DLL_THREAD_ATTACH: u32 = 2;
const MIN_STACK: usize = 1 << 20;
const MAX_STACK: usize = 256 << 20;

/// Process-wide state every guest thread needs.
struct Process {
    peb: usize,
    image_base: usize,
    default_stack: usize,
    tls: Option<TlsTemplate>,
}

static PROCESS: OnceLock<Process> = OnceLock::new();

/// Host state saved when a guest thread starts, so `ExitThread` can leave
/// guest code from any depth and return to the Rust side of the thread.
/// Layout: 0x08 rbx, 0x10 rsp, 0x18 rbp, 0x20 rsi, 0x28 rdi, 0x30-0x48 r12-r15,
/// 0x50 return address, 0x58 MXCSR, 0x60-0xf0 xmm6-xmm15.
#[repr(C, align(16))]
struct ExitBuf([u8; 0x100]);

thread_local! {
    static EXIT_BUF: Cell<*mut ExitBuf> = const { Cell::new(std::ptr::null_mut()) };
}

std::arch::global_asm!(
    ".text",
    // u64 hematite_guest_call(fn, arg, buf): call fn(arg) with the Windows
    // x64 convention after saving the callee-saved state into buf.
    ".globl hematite_guest_call",
    ".p2align 4",
    "hematite_guest_call:",
    "mov [r8+0x08], rbx",
    "mov [r8+0x18], rbp",
    "mov [r8+0x20], rsi",
    "mov [r8+0x28], rdi",
    "mov [r8+0x30], r12",
    "mov [r8+0x38], r13",
    "mov [r8+0x40], r14",
    "mov [r8+0x48], r15",
    "lea rax, [rsp+8]",
    "mov [r8+0x10], rax",
    "mov rax, [rsp]",
    "mov [r8+0x50], rax",
    "stmxcsr [r8+0x58]",
    "movdqu [r8+0x60], xmm6",
    "movdqu [r8+0x70], xmm7",
    "movdqu [r8+0x80], xmm8",
    "movdqu [r8+0x90], xmm9",
    "movdqu [r8+0xa0], xmm10",
    "movdqu [r8+0xb0], xmm11",
    "movdqu [r8+0xc0], xmm12",
    "movdqu [r8+0xd0], xmm13",
    "movdqu [r8+0xe0], xmm14",
    "movdqu [r8+0xf0], xmm15",
    "sub rsp, 40",
    "mov rax, rcx",
    "mov rcx, rdx",
    "call rax",
    "add rsp, 40",
    "ret",
    // ! hematite_guest_exit(buf, code): return `code` from the matching
    // hematite_guest_call, abandoning every guest frame in between.
    ".globl hematite_guest_exit",
    ".p2align 4",
    "hematite_guest_exit:",
    "mov rbx, [rcx+0x08]",
    "mov rbp, [rcx+0x18]",
    "mov rsi, [rcx+0x20]",
    "mov rdi, [rcx+0x28]",
    "mov r12, [rcx+0x30]",
    "mov r13, [rcx+0x38]",
    "mov r14, [rcx+0x40]",
    "mov r15, [rcx+0x48]",
    "ldmxcsr [rcx+0x58]",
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
    "mov rax, rdx",
    "mov rsp, [rcx+0x10]",
    "jmp qword ptr [rcx+0x50]",
);

extern "win64" {
    fn hematite_guest_call(func: usize, arg: usize, buf: *mut ExitBuf) -> u64;
    fn hematite_guest_exit(buf: *mut ExitBuf, code: u64) -> !;
}

/// Call a guest function `func(arg)` on this (already entered) guest thread.
/// `ExitThread` anywhere inside it returns here with the exit code.
fn call_guest(func: usize, arg: usize) -> u32 {
    let mut buf = ExitBuf([0; 0x100]);
    let prev = EXIT_BUF.with(|b| b.replace(&mut buf));
    let code = unsafe { hematite_guest_call(func, arg, &mut buf) } as u32;
    EXIT_BUF.with(|b| b.set(prev));
    code
}

/// `ExitThread`: leave the current guest thread's code immediately.
pub fn exit_guest_thread(code: u32) -> ! {
    let buf = EXIT_BUF.with(|b| b.get());
    if buf.is_null() {
        // Not inside guest code started by the loader; nothing to unwind to.
        std::process::exit(code as i32);
    }
    unsafe { hematite_guest_exit(buf, code as u64) }
}

unsafe fn put(base: *mut u8, off: usize, v: u64) {
    (base.add(off) as *mut u64).write_unaligned(v);
}

/// Build this host thread's TEB, point GS at it and run TLS callbacks.
/// Must be called on the thread that will run guest code.
fn enter_guest(p: &Process, stack: usize, reason: u32) -> Result<(), LoadError> {
    let teb = sys::map_anon(0, TEB_SIZE, false).ok_or_else(|| LoadError::Map("TEB".into()))?;
    let here = &teb as *const _ as usize;
    unsafe {
        put(teb, TEB_STACK_BASE, (here + 0x1000) as u64);
        put(teb, TEB_STACK_LIMIT, (here.saturating_sub(stack) + 0x1000) as u64);
        put(teb, TEB_SELF, teb as u64);
        put(teb, TEB_PROCESS_ID, sys::getpid() as u64);
        put(teb, TEB_THREAD_ID, sys::syscall(sys::SYS_GETTID) as u64);
        put(teb, TEB_PEB, p.peb as u64);
    }

    if let Some(t) = &p.tls {
        // Slot 0 of the TLS array holds this module's per-thread block.
        let mut block = t.data.clone();
        block.resize(t.data.len() + t.zero_fill, 0);
        let block = Box::leak(block.into_boxed_slice()).as_mut_ptr();
        let array = Box::leak(vec![0u64; 64].into_boxed_slice());
        array[0] = block as u64;
        unsafe { put(teb, TEB_TLS_POINTER, array.as_ptr() as u64) };
    }

    if unsafe { sys::syscall(sys::SYS_ARCH_PRCTL, sys::ARCH_SET_GS, teb as usize) } != 0 {
        return Err(LoadError::Map("arch_prctl(ARCH_SET_GS) failed".into()));
    }

    if let Some(t) = &p.tls {
        for &cb in &t.callbacks {
            let f: extern "win64" fn(usize, u32, usize) = unsafe { std::mem::transmute(cb) };
            f(p.image_base, reason, 0);
        }
    }
    Ok(())
}

/// Run the image's entry point on a fresh guest thread and return its exit code.
/// (Guest `ExitProcess` calls end the process directly instead.)
pub fn run(image: &Image) -> Result<u32, LoadError> {
    let peb = sys::map_anon(0, PEB_SIZE, false).ok_or_else(|| LoadError::Map("PEB".into()))?;
    unsafe { put(peb, PEB_IMAGE_BASE, image.base as u64) };
    if let Some(t) = &image.tls {
        unsafe { (t.index_addr as *mut u32).write_unaligned(0) };
    }
    let process = Process {
        peb: peb as usize,
        image_base: image.base,
        default_stack: (image.stack_reserve as usize).clamp(MIN_STACK, MAX_STACK),
        tls: image.tls.clone(),
    };
    if PROCESS.set(process).is_err() {
        return Err(LoadError::Map("a guest process is already running".into()));
    }

    let entry = image.entry;
    let p = PROCESS.get().unwrap();
    let handle = std::thread::Builder::new()
        .name("guest-main".into())
        .stack_size(p.default_stack)
        .spawn(move || -> Result<u32, LoadError> {
            let p = PROCESS.get().unwrap();
            enter_guest(p, p.default_stack, DLL_PROCESS_ATTACH)?;
            // Executable entry points take no meaningful arguments; RCX = PEB
            // matches what the Windows loader leaves behind.
            Ok(call_guest(entry, p.peb))
        })
        .map_err(|e| LoadError::Map(format!("spawning guest thread: {e}")))?;

    handle
        .join()
        .map_err(|_| LoadError::Map("guest thread panicked".into()))?
}

/// Start a new guest thread running `start(param)` (a Windows
/// `LPTHREAD_START_ROUTINE`). `before_start` runs on the new thread before
/// guest code (used for CREATE_SUSPENDED); `on_exit` receives the exit code.
pub fn spawn_guest_thread(
    start: usize,
    param: usize,
    stack_size: usize,
    before_start: Box<dyn FnOnce() + Send>,
    on_exit: Box<dyn FnOnce(u32) + Send>,
) -> Result<(), LoadError> {
    let p = PROCESS.get().ok_or_else(|| LoadError::Map("no guest process".into()))?;
    let stack = if stack_size == 0 {
        p.default_stack
    } else {
        stack_size.clamp(MIN_STACK, MAX_STACK)
    };
    std::thread::Builder::new()
        .name("guest".into())
        .stack_size(stack)
        .spawn(move || {
            let p = PROCESS.get().unwrap();
            if let Err(e) = enter_guest(p, stack, DLL_THREAD_ATTACH) {
                eprintln!("hematite: guest thread setup failed: {e}");
                on_exit(u32::MAX);
                return;
            }
            before_start();
            on_exit(call_guest(start, param));
        })
        .map(|_| ())
        .map_err(|e| LoadError::Map(format!("spawning guest thread: {e}")))
}

/// Base address of the running image (what `GetModuleHandle(NULL)` returns).
pub fn image_base() -> Option<usize> {
    PROCESS.get().map(|p| p.image_base)
}
