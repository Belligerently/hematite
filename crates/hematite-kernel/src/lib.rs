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

mod appmodel;
mod asyncop;
mod audio;
mod collections;
mod com;
mod compat;
pub mod crt;
mod cx;
mod cxx;
mod d3d11;
mod files;
mod gamepad;
mod gles;
mod graphics;
mod handles;
mod input;
mod iostream;
mod iphlp;
mod kernel32;
mod keys;
mod net;
mod ppl;
mod process;
mod security;
pub mod seh;
mod stl;
mod stlexc;
mod storage;
mod sync;
mod sys;
mod sysinfo;
pub mod system;
mod unk;
mod vk;
mod window;
mod winrt;

pub use crt::set_args;

/// Address of a host function a guest can call.
pub type ExportAddr = usize;

/// Collapse the many names the same implementation is imported under
/// (`KERNELX.dll`, `kernel32.dll`, `api-ms-win-core-synch-l1-2-0.dll`, ...)
/// into a family key.
pub fn dll_family(dll: &str) -> String {
    // "C:\Windows\System32\xinput1_4.dll" is the same DLL as "xinput1_4.dll".
    let file = dll.rsplit(['\\', '/']).next().unwrap_or(dll);
    let lower = file.to_ascii_lowercase();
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
    if stem.starts_with("xinput") {
        return "xinput".into();
    }
    if stem.starts_with("xaudio2") {
        return "xaudio".into();
    }
    // ANGLE: answered with the host's GL ES (see gles.rs).
    if stem == "libegl" {
        return "egl".into();
    }
    if stem == "libglesv2" {
        return "gles".into();
    }
    if stem.starts_with("api-ms-win-crt-") {
        return "crt".into();
    }
    if let Some(set) = stem.strip_prefix("api-ms-win-") {
        if set.starts_with("core-") {
            return "kernel".into();
        }
        if set.starts_with("security-") {
            return "advapi32".into();
        }
    }
    stem.to_string()
}

/// True for DLLs the host answers for: the families implemented here, plus
/// system and Microsoft runtime DLLs. These are never loaded from a title's
/// folder, even when a package bundles a copy (clean-room policy); anything
/// else is a guest DLL the loader maps from disk.
pub fn is_host_dll(dll: &str) -> bool {
    let family = dll_family(dll);
    if matches!(
        family.as_str(),
        "kernel" | "crt" | "vccorlib" | "msvcp" | "egl" | "gles"
    ) {
        return true;
    }
    let f = family.as_str();
    const SYSTEM: &[&str] = &[
        "dxgi",
        "user32",
        "gdi32",
        "ole32",
        "oleaut32",
        "combase",
        "winmm",
        "glu32",
        "opengl32",
        "shell32",
        "advapi32",
        "iphlpapi",
        "ws2_32",
        "wsock32",
        "mswsock",
        "dnsapi",
        "bcrypt",
        "crypt32",
        "secur32",
        "shlwapi",
        "version",
        "winhttp",
        "wininet",
        "dbghelp",
        "dwmapi",
        "imm32",
        "comctl32",
        "comdlg32",
        "setupapi",
        "hid",
        "mfplat",
        "mfreadwrite",
        "mf",
        "mmdevapi",
        "avrt",
        "dinput8",
        "dsound",
        "uxtheme",
        "windowscodecs",
        "dwrite",
        "d2d1",
        "concrt140",
        "msvcr120",
        "msvcp120",
        "msvcr110",
        "msvcp110",
        "toolhelp",
        "acs",
    ];
    SYSTEM.contains(&f)
        || [
            "d3d", "xaudio", "xinput", "x3daudio", "xapofx", "api-ms-", "ext-ms-", "xg", "xbox", "xsapi",
        ]
        .iter()
        .any(|p| f.starts_with(p))
}

pub use storage::{default_usb_drive, set_package, usb_drive};

/// Let titles load the DLLs they ship (SDL2, zlib, emulator cores...) from
/// the executable's folder. Call before `hematite_loader::load`.
pub fn enable_guest_dlls(exe: &std::path::Path) {
    hematite_loader::configure_dlls(hematite_loader::DllConfig {
        resolve: resolve_import,
        is_host_dll,
        search_dirs: hematite_loader::default_search_dirs(exe),
    });
}

/// Look up a host implementation for `dll!name`.
pub fn resolve(dll: &str, name: &str) -> Option<ExportAddr> {
    match dll_family(dll).as_str() {
        "kernel" => kernel32::resolve(name),
        "crt" => crt::resolve(name),
        "vccorlib" => winrt::resolve_vccorlib(name),
        "msvcp" => stl::resolve(name)
            .or_else(|| stlexc::resolve(name))
            .or_else(|| ppl::resolve(name))
            .or_else(|| iostream::resolve(name)),
        "xinput" => input::resolve(name),
        "egl" => gles::resolve_egl(name),
        "dxgi" => graphics::resolve(name),
        "d3d11" => d3d11::resolve(name),
        f if f.starts_with("d3dcompiler") => d3d11::compiler::resolve(name),
        "xaudio" => audio::resolve(name),
        "ws2_32" | "wsock32" => net::resolve(name).or_else(|| compat::resolve_net(name)),
        "iphlpapi" => iphlp::resolve(name),
        "winmm" => compat::resolve_winmm(name),
        "user32" => compat::resolve_user32(name),
        "shell32" => compat::resolve_shell32(name),
        "shlwapi" => compat::resolve_shlwapi(name),
        "advapi32" => security::resolve(name).or_else(|| compat::resolve_advapi(name)),
        // COM's memory and marshaling functions (also in api-ms-win-core-com).
        "ole32" | "combase" => kernel32::resolve(name).filter(|_| name.starts_with("Co")),
        "gles" => gles::gl_lookup(name),
        _ => None,
    }
}

/// Look up an export imported by ordinal.
pub fn resolve_ordinal(dll: &str, ordinal: u16) -> Option<ExportAddr> {
    match dll_family(dll).as_str() {
        "xaudio" => audio::resolve_ordinal(ordinal),
        "ws2_32" | "wsock32" => net::resolve_ordinal(ordinal),
        _ => None,
    }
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
        assert!(is_host_dll("VCRUNTIME140_APP.dll"));
        assert!(is_host_dll("d3d11_x.dll"));
        assert!(is_host_dll("api-ms-win-crt-heap-l1-1-0.dll"));
        assert!(!is_host_dll("SDL2.dll"));
        assert!(!is_host_dll("zlib1.dll"));
        assert!(resolve("kernelx.dll", "ExitProcess").is_some());
        assert!(resolve("kernelx.dll", "NoSuchThing").is_none());
        assert_eq!(dll_family("C:\\Windows\\System32\\KERNEL32.dll"), "kernel");
        assert!(is_host_dll("C:\\Windows\\System32\\xinput1_4.dll"));
    }
}
