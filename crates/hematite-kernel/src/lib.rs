// SPDX-License-Identifier: GPL-3.0-or-later
//! High-level emulation (HLE) of the system DLLs Xbox One titles import.
//!
//! On the console, titles link against `kernelx.dll` (the Xbox flavour of
//! kernel32/kernelbase), `api-ms-win-*` API sets, `d3d11_x.dll`/`d3d12_x.dll`
//! and friends. Here each export is a native Rust function using the Windows
//! x64 calling convention (`extern "win64"`), so guest code calls straight into
//! it with no translation layer.
//!
//! Anything not listed in [`resolve`] is reported by the loader as an
//! unimplemented import the first time the guest calls it.

pub mod crt;
mod files;
mod handles;
mod kernel32;
mod process;
pub mod seh;
mod stl;
mod sync;
mod sys;
pub mod system;
mod winrt;

pub use crt::set_args;

/// Address of a host function a guest can call.
pub type ExportAddr = usize;

/// Collapse the many names the same implementation is imported under
/// (`KERNELX.dll`, `kernel32.dll`, `api-ms-win-core-synch-l1-2-0.dll`, ...)
/// into a family key.
pub fn dll_family(dll: &str) -> String {
    let lower = dll.to_ascii_lowercase();
    let stem = lower.strip_suffix(".dll").unwrap_or(&lower);
    if stem == "kernelx" || stem == "kernel32" || stem == "kernelbase" || stem == "ntdll" {
        return "kernel".into();
    }
    if stem == "msvcrt" || stem == "ucrtbase" || stem == "ucrtbased" || stem.starts_with("vcruntime140") {
        return "crt".into();
    }
    if stem.starts_with("msvcp140") {
        return "msvcp".into();
    }
    if stem.starts_with("vccorlib140") {
        return "vccorlib".into();
    }
    if stem.starts_with("api-ms-win-crt-") {
        return "crt".into();
    }
    if let Some(set) = stem.strip_prefix("api-ms-win-") {
        if set.starts_with("core-") {
            return "kernel".into();
        }
    }
    stem.to_string()
}

/// Look up a host implementation for `dll!name`.
pub fn resolve(dll: &str, name: &str) -> Option<ExportAddr> {
    match dll_family(dll).as_str() {
        "kernel" => kernel32::resolve(name),
        "crt" => crt::resolve(name),
        "vccorlib" => winrt::resolve_vccorlib(name),
        "msvcp" => stl::resolve(name),
        _ => None,
    }
}

/// Look up an export imported by ordinal. None are implemented yet.
pub fn resolve_ordinal(_dll: &str, _ordinal: u16) -> Option<ExportAddr> {
    None
}

/// Resolve a PE import entry; this is the resolver the loader is given.
pub fn resolve_import(dll: &str, name: &hematite_pe::ImportName) -> Option<ExportAddr> {
    match name {
        hematite_pe::ImportName::Name { name, .. } => resolve(dll, name),
        hematite_pe::ImportName::Ordinal(o) => resolve_ordinal(dll, *o),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families() {
        assert_eq!(dll_family("KERNELX.dll"), "kernel");
        assert_eq!(dll_family("api-ms-win-core-synch-l1-2-0.dll"), "kernel");
        assert_eq!(dll_family("d3d11_x.dll"), "d3d11_x");
        assert!(resolve("kernelx.dll", "ExitProcess").is_some());
        assert!(resolve("kernelx.dll", "NoSuchThing").is_none());
    }
}
