// SPDX-License-Identifier: GPL-3.0-or-later
//! Registry of loaded guest images.
//!
//! Exception dispatch needs to map a code address to the image containing it
//! and that image's function table (`.pdata`, the exception directory), and
//! to tell guest code apart from host (Rust) code while walking the stack.

use std::sync::RwLock;

/// A mapped guest image.
#[derive(Debug, Clone, Copy)]
pub struct Module {
    pub base: usize,
    pub size: usize,
    /// RVA and size of the RUNTIME_FUNCTION table (0 if the image has none).
    pub pdata_rva: u32,
    pub pdata_size: u32,
}

static MODULES: RwLock<Vec<Module>> = RwLock::new(Vec::new());

pub(crate) fn register(m: Module) {
    MODULES.write().unwrap_or_else(|e| e.into_inner()).push(m);
}

/// The guest image containing `addr`, if any.
pub fn module_containing(addr: usize) -> Option<Module> {
    MODULES
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|m| addr >= m.base && addr < m.base + m.size)
        .copied()
}
