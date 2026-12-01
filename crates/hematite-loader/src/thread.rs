// SPDX-License-Identifier: GPL-3.0-or-later
//! Guest threads: a host thread whose GS base points at a Windows x64 TEB.
//!
//! Windows x64 code reaches its thread state through GS (`gs:[0x30]` = TEB
//! self pointer, `gs:[0x58]` = TLS array, `gs:[0x60]` = PEB). Linux/glibc only
//! uses FS on x86-64, so GS is free for us to point at a fake TEB.

use crate::{sys, Image, LoadError};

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
const MIN_STACK: usize = 1 << 20;
const MAX_STACK: usize = 256 << 20;

unsafe fn put(base: *mut u8, off: usize, v: u64) {
    (base.add(off) as *mut u64).write_unaligned(v);
}

/// Run the image's entry point on a fresh guest thread and return its exit code.
/// (Guest `ExitProcess` calls end the process directly instead.)
pub fn run(image: &Image) -> Result<u32, LoadError> {
    let peb = sys::map_anon(0, PEB_SIZE, false).ok_or_else(|| LoadError::Map("PEB".into()))?;
    unsafe { put(peb, PEB_IMAGE_BASE, image.base as u64) };

    let stack = (image.stack_reserve as usize).clamp(MIN_STACK, MAX_STACK);
    let base = image.base;
    let entry = image.entry;
    let tls = image.tls.clone();
    let peb = peb as usize;

    let handle = std::thread::Builder::new()
        .name("guest-main".into())
        .stack_size(stack)
        .spawn(move || -> Result<u32, LoadError> {
            let teb = sys::map_anon(0, TEB_SIZE, false).ok_or_else(|| LoadError::Map("TEB".into()))?;
            let here = &teb as *const _ as usize;
            unsafe {
                put(teb, TEB_STACK_BASE, (here + 0x1000) as u64);
                put(teb, TEB_STACK_LIMIT, (here.saturating_sub(stack) + 0x1000) as u64);
                put(teb, TEB_SELF, teb as u64);
                put(teb, TEB_PROCESS_ID, sys::getpid() as u64);
                put(teb, TEB_THREAD_ID, sys::syscall(sys::SYS_GETTID) as u64);
                put(teb, TEB_PEB, peb as u64);
            }

            if let Some(t) = &tls {
                // Slot 0 of the TLS array holds this module's block.
                let mut block = t.data.clone();
                block.resize(t.data.len() + t.zero_fill, 0);
                let block = Box::leak(block.into_boxed_slice()).as_mut_ptr();
                let array = Box::leak(vec![0u64; 64].into_boxed_slice());
                array[0] = block as u64;
                unsafe {
                    put(teb, TEB_TLS_POINTER, array.as_ptr() as u64);
                    (t.index_addr as *mut u32).write_unaligned(0);
                }
            }

            if unsafe { sys::syscall(sys::SYS_ARCH_PRCTL, sys::ARCH_SET_GS, teb as usize) } != 0 {
                return Err(LoadError::Map("arch_prctl(ARCH_SET_GS) failed".into()));
            }

            if let Some(t) = &tls {
                for &cb in &t.callbacks {
                    let f: extern "win64" fn(usize, u32, usize) = unsafe { std::mem::transmute(cb) };
                    f(base, DLL_PROCESS_ATTACH, 0);
                }
            }

            // Executable entry points take no meaningful arguments; RCX = PEB
            // matches what the Windows loader leaves behind.
            let f: extern "win64" fn(usize) -> u32 = unsafe { std::mem::transmute(entry) };
            Ok(f(peb))
        })
        .map_err(|e| LoadError::Map(format!("spawning guest thread: {e}")))?;

    handle.join().map_err(|_| LoadError::Map("guest thread panicked".into()))?
}
