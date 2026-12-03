// SPDX-License-Identifier: GPL-3.0-or-later
//! Native PE32+ loader for Linux.
//!
//! Xbox One code is plain x86-64, so there is no CPU emulation: the image is
//! mapped into this process, relocated, its imports pointed at host
//! implementations (see `hematite-kernel`), and its entry point called directly on
//! a thread whose GS segment points at a Windows-style TEB.

mod dll;
mod modules;
mod sys;
mod thread;
mod thunks;

use std::fmt;

use hematite_pe::{ImportName, PeFile, RelocKind};

pub use dll::{
    configure_dlls, default_search_dirs, disable_thread_calls, dll_export, dll_handle, dll_path, load_library,
    load_library_path, DllConfig,
};
pub use modules::{module_containing, Module};
pub use thread::{exit_guest_thread, image_base, run, spawn_guest_thread};

const PAGE: usize = 0x1000;

fn page_up(n: usize) -> usize {
    (n + PAGE - 1) & !(PAGE - 1)
}

#[derive(Debug)]
pub enum LoadError {
    Pe(hematite_pe::Error),
    Map(String),
    Layout(String),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Pe(e) => write!(f, "{e}"),
            LoadError::Map(m) => write!(f, "mapping failed: {m}"),
            LoadError::Layout(m) => write!(f, "bad image layout: {m}"),
        }
    }
}

impl std::error::Error for LoadError {}

impl From<hematite_pe::Error> for LoadError {
    fn from(e: hematite_pe::Error) -> Self {
        LoadError::Pe(e)
    }
}

/// Resolves `dll!symbol` to a host address. Returning `None` makes the loader
/// install a trap that reports the import by name if the guest ever calls it.
pub type Resolver<'r> = &'r dyn Fn(&str, &ImportName) -> Option<usize>;

/// Per-thread TLS template taken from the image's TLS directory.
#[derive(Debug, Clone)]
pub struct TlsTemplate {
    pub data: Vec<u8>,
    pub zero_fill: usize,
    /// Address of the image's `_tls_index` variable.
    pub index_addr: usize,
    pub callbacks: Vec<usize>,
}

/// A mapped, relocated, import-resolved image ready to run.
#[derive(Debug)]
pub struct Image {
    pub base: usize,
    pub size: usize,
    pub preferred_base: u64,
    pub entry: usize,
    pub stack_reserve: u64,
    pub tls: Option<TlsTemplate>,
    /// `dll!name` of every import that had no host implementation.
    pub unresolved: Vec<String>,
}

impl Image {
    pub fn relocated(&self) -> bool {
        self.base as u64 != self.preferred_base
    }
}

/// Map, relocate and link the main image. Imports the host doesn't
/// implement are looked up in guest DLLs (see [`configure_dlls`]).
pub fn load(pe: &PeFile, resolve: Resolver) -> Result<Image, LoadError> {
    load_image(pe, resolve, None)
}

/// Shared mapper for the main image and guest DLLs. `on_mapped` runs once the
/// image is at its final address, before its imports are linked.
pub(crate) fn load_image(
    pe: &PeFile,
    resolve: Resolver,
    on_mapped: Option<&dyn Fn(usize)>,
) -> Result<Image, LoadError> {
    let opt = &pe.optional;
    let size = page_up(opt.size_of_image as usize);
    if size == 0 {
        return Err(LoadError::Layout("SizeOfImage is zero".into()));
    }
    let relocs = pe.relocations()?;

    // Prefer the linked base; fall back to anywhere if the image is relocatable.
    // HEMATITE_FORCE_RELOCATE=1 skips the preferred base to exercise relocation.
    let force = std::env::var_os("HEMATITE_FORCE_RELOCATE").is_some_and(|v| v == "1");
    let preferred = if force {
        None
    } else {
        sys::map_anon(opt.image_base as usize, size, true)
    };
    let base = match preferred {
        Some(p) => p,
        None if relocatable(pe, relocs.len()) => {
            sys::map_anon(0, size, false).ok_or_else(|| LoadError::Map(format!("could not reserve {size:#x} bytes")))?
        }
        None => {
            return Err(LoadError::Map(format!(
                "preferred base {:#x} is taken and the image has no relocations",
                opt.image_base
            )))
        }
    } as usize;

    let image = unsafe { std::slice::from_raw_parts_mut(base as *mut u8, size) };
    let file = pe.data();

    // Headers and section contents.
    let hdr = (opt.size_of_headers as usize).min(file.len()).min(size);
    image[..hdr].copy_from_slice(&file[..hdr]);
    for s in &pe.sections {
        let va = s.virtual_address as usize;
        let mapped = s.mapped_size() as usize;
        if va.checked_add(mapped).is_none_or(|end| end > size) {
            return Err(LoadError::Layout(format!("section {} lies outside the image", s.name)));
        }
        let mut n = s.raw_size as usize;
        if s.virtual_size != 0 {
            n = n.min(s.virtual_size as usize);
        }
        let off = s.raw_offset as usize;
        let n = n.min(file.len().saturating_sub(off));
        if n > 0 {
            image[va..va + n].copy_from_slice(&file[off..off + n]);
        }
    }

    // Base relocations.
    let delta = (base as u64).wrapping_sub(opt.image_base);
    if delta != 0 {
        for r in &relocs {
            let at = r.rva as usize;
            match r.kind {
                RelocKind::Absolute => {}
                RelocKind::Dir64 => {
                    let slot = image.get_mut(at..at + 8).ok_or_else(|| reloc_oob(r.rva))?;
                    let v = u64::from_le_bytes(slot.try_into().unwrap()).wrapping_add(delta);
                    slot.copy_from_slice(&v.to_le_bytes());
                }
                RelocKind::HighLow => {
                    let slot = image.get_mut(at..at + 4).ok_or_else(|| reloc_oob(r.rva))?;
                    let v = u32::from_le_bytes(slot.try_into().unwrap()).wrapping_add(delta as u32);
                    slot.copy_from_slice(&v.to_le_bytes());
                }
                RelocKind::Other(k) => return Err(LoadError::Layout(format!("unsupported relocation type {k}"))),
            }
        }
    }

    // Register the image (for exception lookup) before linking, so a DLL that
    // imports from one that imports it back doesn't recurse forever.
    let pdata = pe.directory(hematite_pe::dir::EXCEPTION);
    modules::register(Module {
        base,
        size,
        pdata_rva: pdata.rva,
        pdata_size: pdata.size,
    });
    if let Some(f) = on_mapped {
        f(base);
    }

    // Imports: fill every IAT slot, trapping the ones we don't implement.
    let mut unresolved = Vec::new();
    let mut fills = Vec::new();
    for dll in pe.imports()? {
        for sym in &dll.symbols {
            let at = sym.iat_rva as usize;
            if at + 8 > size {
                return Err(LoadError::Layout(format!("IAT slot {:#x} outside image", sym.iat_rva)));
            }
            match resolve(&dll.dll, &sym.name).or_else(|| dll::resolve_guest(&dll.dll, &sym.name)) {
                Some(addr) => fills.push((at, Ok(addr))),
                None => {
                    fills.push((at, Err(unresolved.len())));
                    unresolved.push(format!("{}!{}", dll.dll, sym.name));
                }
            }
        }
    }
    let traps = thunks::make_traps(&unresolved)?;
    for (at, target) in fills {
        let addr = target.unwrap_or_else(|trap| traps[trap]);
        image[at..at + 8].copy_from_slice(&(addr as u64).to_le_bytes());
    }

    // TLS template (read after relocation so the VAs are already fixed up).
    let tls = match pe.tls()? {
        None => None,
        Some(t) => {
            let rebase = |va: u64| va.wrapping_add(delta) as usize;
            let start = rebase(t.raw_data_start);
            let end = rebase(t.raw_data_end);
            let in_image = |a: usize| a >= base && a <= base + size;
            if !in_image(start) || !in_image(end) || end < start {
                return Err(LoadError::Layout("TLS template outside image".into()));
            }
            let data = image[start - base..end - base].to_vec();
            let mut callbacks = Vec::new();
            if t.callbacks_address != 0 {
                let mut p = rebase(t.callbacks_address);
                while in_image(p + 8) {
                    let cb = u64::from_le_bytes(image[p - base..p - base + 8].try_into().unwrap()) as usize;
                    if cb == 0 {
                        break;
                    }
                    callbacks.push(cb);
                    p += 8;
                }
            }
            let template = TlsTemplate {
                data,
                zero_fill: t.zero_fill_size as usize,
                index_addr: rebase(t.index_address),
                callbacks,
            };
            // Each module with TLS gets its own slot in the TEB's TLS array.
            let slot = thread::register_tls(base, template.clone());
            if in_image(template.index_addr + 4) {
                unsafe { (template.index_addr as *mut u32).write_unaligned(slot) };
            }
            Some(template)
        }
    };

    protect(pe, base, size);

    Ok(Image {
        base,
        size,
        preferred_base: opt.image_base,
        entry: base + opt.entry_point as usize,
        stack_reserve: opt.stack_reserve,
        tls,
        unresolved,
    })
}

/// An image can move if it carries relocations, or if it is marked
/// DYNAMIC_BASE without RELOCS_STRIPPED (fully RIP-relative code needs none).
fn relocatable(pe: &PeFile, nrelocs: usize) -> bool {
    const RELOCS_STRIPPED: u16 = 0x0001;
    const DYNAMIC_BASE: u16 = 0x0040;
    nrelocs > 0 || (pe.optional.dll_characteristics & DYNAMIC_BASE != 0 && pe.characteristics & RELOCS_STRIPPED == 0)
}

fn reloc_oob(rva: u32) -> LoadError {
    LoadError::Layout(format!("relocation at {rva:#x} outside image"))
}

/// Apply per-section page protections. Images with sub-page section alignment
/// are left read/write/execute since their sections share pages.
fn protect(pe: &PeFile, base: usize, size: usize) {
    use hematite_pe::scn;
    if (pe.optional.section_alignment as usize) < PAGE {
        unsafe { sys::mprotect(base as _, size, sys::PROT_READ | sys::PROT_WRITE | sys::PROT_EXEC) };
        return;
    }
    let hdr = page_up(pe.optional.size_of_headers as usize).min(size);
    unsafe { sys::mprotect(base as _, hdr, sys::PROT_READ) };
    for s in &pe.sections {
        let c = s.characteristics;
        let mut prot = sys::PROT_NONE;
        if c & scn::MEM_READ != 0 {
            prot |= sys::PROT_READ;
        }
        if c & scn::MEM_WRITE != 0 {
            prot |= sys::PROT_WRITE;
        }
        if c & scn::MEM_EXECUTE != 0 {
            prot |= sys::PROT_EXEC;
        }
        let start = s.virtual_address as usize;
        let len = page_up(s.mapped_size() as usize).min(size - start);
        unsafe { sys::mprotect((base + start) as _, len, prot) };
    }
}
