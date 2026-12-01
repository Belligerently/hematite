// SPDX-License-Identifier: GPL-3.0-or-later
//! Trap stubs for imports with no host implementation.
//!
//! Each stub is:
//!     mov rcx, <index>        ; 48 B9 imm64
//!     mov rax, <handler>      ; 48 B8 imm64
//!     jmp rax                 ; FF E0
//! Jumping (not calling) keeps the guest's stack frame, so the handler runs as
//! if the guest had called it directly, with the import index as first arg.

use std::sync::Mutex;

use crate::{sys, LoadError};

const STUB_SIZE: usize = 32;

static NAMES: Mutex<Vec<String>> = Mutex::new(Vec::new());

extern "win64" fn unimplemented_import(index: usize) -> ! {
    let name = NAMES
        .lock()
        .ok()
        .and_then(|n| n.get(index).cloned())
        .unwrap_or_else(|| format!("<import #{index}>"));
    eprintln!("hematite: guest called unimplemented import {name}");
    std::process::exit(70);
}

/// Build one trap stub per name, returning their addresses in order.
pub fn make_traps(names: &[String]) -> Result<Vec<usize>, LoadError> {
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let mut table = NAMES.lock().unwrap();
    let first = table.len();
    table.extend(names.iter().cloned());

    let len = crate::page_up(names.len() * STUB_SIZE);
    let mem = sys::map_anon(0, len, false).ok_or_else(|| LoadError::Map("trap stubs".into()))?;
    let code = unsafe { std::slice::from_raw_parts_mut(mem, len) };
    code.fill(0xcc); // int3 padding
    let handler = unimplemented_import as *const () as usize as u64;

    let mut out = Vec::with_capacity(names.len());
    for i in 0..names.len() {
        let s = &mut code[i * STUB_SIZE..];
        s[0..2].copy_from_slice(&[0x48, 0xb9]);
        s[2..10].copy_from_slice(&((first + i) as u64).to_le_bytes());
        s[10..12].copy_from_slice(&[0x48, 0xb8]);
        s[12..20].copy_from_slice(&handler.to_le_bytes());
        s[20..22].copy_from_slice(&[0xff, 0xe0]);
        out.push(mem as usize + i * STUB_SIZE);
    }
    unsafe { sys::mprotect(mem as _, len, sys::PROT_READ | sys::PROT_EXEC) };
    Ok(out)
}
