// SPDX-License-Identifier: GPL-3.0-or-later
//! Guest DLLs: libraries shipped inside a title's package (SDL2, zlib,
//! emulator cores...), loaded through the same mapper as the main image.
//!
//! - **Which DLLs:** an import whose DLL the host doesn't implement, and
//!   isn't a known system DLL, is looked up in the title's folder. System and
//!   Microsoft runtime DLL names (`kernel32`, `vcruntime140`, `d3d11`...) are
//!   never loaded from disk, even when a package bundles a copy: the host
//!   implementation answers for them (see CONTRIBUTING's clean-room policy).
//! - **Linking:** exports by name and ordinal, including forwarders
//!   (`OTHER.Func`, `OTHER.#12`), resolved recursively. Each DLL is registered
//!   before its own imports are linked, so import cycles terminate.
//! - **Initialization:** TLS callbacks and `DllMain(DLL_PROCESS_ATTACH)` run in
//!   dependency order on the guest thread, before the program's entry point;
//!   `DLL_THREAD_ATTACH` runs for every new guest thread.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use hematite_pe::{ImportName, PeFile};

/// How the host side plugs in (set once by the front end).
pub struct DllConfig {
    /// Host implementation of `dll!symbol`, if any.
    pub resolve: fn(&str, &ImportName) -> Option<usize>,
    /// True for DLL names the host owns (never loaded from disk).
    pub is_host_dll: fn(&str) -> bool,
    /// Folders searched for guest DLLs, in order (the title's folder first).
    pub search_dirs: Vec<PathBuf>,
}

static CONFIG: OnceLock<DllConfig> = OnceLock::new();

/// Enable guest DLL loading. Call before [`crate::load`].
pub fn configure_dlls(config: DllConfig) {
    let _ = CONFIG.set(config);
}

/// A loaded guest DLL.
struct Dll {
    /// Lower-case file name, e.g. `sdl2.dll`.
    name: String,
    path: PathBuf,
    base: usize,
    entry: usize,
    by_name: HashMap<String, Target>,
    by_ordinal: HashMap<u32, Target>,
    initialized: bool,
    /// Wants DLL_THREAD_ATTACH notifications.
    thread_calls: bool,
}

#[derive(Clone)]
enum Target {
    Address(usize),
    /// "OTHERDLL.Func" or "OTHERDLL.#12"
    Forward(String),
}

static DLLS: Mutex<Vec<Dll>> = Mutex::new(Vec::new());
/// Mapped but not yet initialized, in dependency order.
static PENDING: Mutex<Vec<usize>> = Mutex::new(Vec::new());

fn normalize(name: &str) -> String {
    let lower = name.to_ascii_lowercase().replace('/', "\\");
    let file = lower.rsplit('\\').next().unwrap_or(&lower).to_string();
    if file.contains('.') {
        file
    } else {
        format!("{file}.dll")
    }
}

/// The loader lock: one thread at a time finds, maps, links and initializes
/// DLLs, so no thread sees a DLL that's mapped but not yet linked or whose
/// DllMain hasn't run. Re-entrant, so DllMain can call LoadLibrary.
struct LoaderLock {
    state: Mutex<(i64, u32)>, // (owner tid, depth)
    cv: std::sync::Condvar,
}
static LOADER_LOCK: LoaderLock = LoaderLock {
    state: Mutex::new((0, 0)),
    cv: std::sync::Condvar::new(),
};
struct LoaderGuard;
impl Drop for LoaderGuard {
    fn drop(&mut self) {
        let mut s = LOADER_LOCK.state.lock().unwrap_or_else(|e| e.into_inner());
        s.1 -= 1;
        if s.1 == 0 {
            s.0 = 0;
            LOADER_LOCK.cv.notify_all();
        }
    }
}
fn loader_lock() -> LoaderGuard {
    let me = unsafe { crate::sys::syscall(crate::sys::SYS_GETTID) } as i64;
    let mut s = LOADER_LOCK.state.lock().unwrap_or_else(|e| e.into_inner());
    while s.0 != 0 && s.0 != me {
        s = LOADER_LOCK.cv.wait(s).unwrap_or_else(|e| e.into_inner());
    }
    s.0 = me;
    s.1 += 1;
    LoaderGuard
}

/// Resolve an import against guest DLLs, loading the DLL if needed.
pub(crate) fn resolve_guest(dll: &str, sym: &ImportName) -> Option<usize> {
    let _lock = loader_lock();
    let config = CONFIG.get()?;
    if (config.is_host_dll)(dll) {
        return None;
    }
    let name = normalize(dll);
    let base = match find_loaded(&name) {
        Some(b) => b,
        None => load_dll(&name).ok()?,
    };
    export(base, sym, 0)
}

fn find_loaded(name: &str) -> Option<usize> {
    DLLS.lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|d| d.name == name)
        .map(|d| d.base)
}

/// Locate `name` in the search folders (case-insensitively, like Windows).
fn locate(name: &str) -> Option<PathBuf> {
    let config = CONFIG.get()?;
    for dir in &config.search_dirs {
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        for e in entries.flatten() {
            if e.file_name().to_string_lossy().eq_ignore_ascii_case(name) {
                return Some(e.path());
            }
        }
    }
    None
}

fn load_dll(name: &str) -> Result<usize, String> {
    let path = locate(name).ok_or_else(|| format!("{name} not found"))?;
    load_dll_from(name, &path)
}

/// Map, link and register the DLL at `path`, known by file name `name`.
fn load_dll_from(name: &str, path: &Path) -> Result<usize, String> {
    let path = path.to_path_buf();
    let data = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let pe = PeFile::parse(&data).map_err(|e| format!("{}: {e}", path.display()))?;

    // Exports first, so the DLL can be registered before its imports are linked.
    let mut by_name = HashMap::new();
    let mut by_ordinal = HashMap::new();
    for e in pe.exports().map_err(|e| e.to_string())? {
        let target = match e.forwarder {
            Some(f) => Target::Forward(f),
            None => Target::Address(e.rva as usize), // made absolute once mapped
        };
        if let Some(n) = &e.name {
            by_name.insert(n.clone(), target.clone());
        }
        by_ordinal.insert(e.ordinal, target);
    }

    let config = CONFIG.get().ok_or("DLL loading not configured")?;
    let resolver = |dll: &str, sym: &ImportName| (config.resolve)(dll, sym);
    let image = crate::load_image(
        &pe,
        &resolver,
        Some(&|base: usize| {
            let rebase = |t: &mut Target| {
                if let Target::Address(rva) = t {
                    *rva += base;
                }
            };
            let mut by_name = by_name.clone();
            let mut by_ordinal = by_ordinal.clone();
            by_name.values_mut().for_each(rebase);
            by_ordinal.values_mut().for_each(rebase);
            DLLS.lock().unwrap_or_else(|e| e.into_inner()).push(Dll {
                name: name.to_string(),
                path: path.clone(),
                base,
                entry: if pe.optional.entry_point != 0 {
                    base + pe.optional.entry_point as usize
                } else {
                    0
                },
                by_name,
                by_ordinal,
                initialized: false,
                thread_calls: true,
            });
        }),
    )
    .map_err(|e| format!("{}: {e}", path.display()))?;
    if !image.unresolved.is_empty() {
        eprintln!(
            "hematite: {name}: {} imports have no implementation (first: {})",
            image.unresolved.len(),
            image.unresolved[0]
        );
    }
    // Dependencies were queued while linking, so this comes after them.
    PENDING.lock().unwrap_or_else(|e| e.into_inner()).push(image.base);
    Ok(image.base)
}

/// Look up an export of the guest DLL at `base` (by name or ordinal).
fn export(base: usize, sym: &ImportName, depth: u32) -> Option<usize> {
    if depth > 16 {
        return None; // forwarder loop
    }
    let target = {
        let dlls = DLLS.lock().unwrap_or_else(|e| e.into_inner());
        let d = dlls.iter().find(|d| d.base == base)?;
        match sym {
            ImportName::Name { name, .. } => d.by_name.get(name).cloned(),
            ImportName::Ordinal(o) => d.by_ordinal.get(&(*o as u32)).cloned(),
        }
    }?;
    match target {
        Target::Address(a) => Some(a),
        Target::Forward(f) => {
            let (dll, func) = f.split_once('.')?;
            let sym = match func.strip_prefix('#') {
                Some(n) => ImportName::Ordinal(n.parse().ok()?),
                None => ImportName::Name {
                    hint: 0,
                    name: func.to_string(),
                },
            };
            let dll = format!("{dll}.dll");
            if let Some(a) = CONFIG.get().and_then(|c| (c.resolve)(&dll, &sym)) {
                return Some(a);
            }
            let name = normalize(&dll);
            let next = match find_loaded(&name) {
                Some(b) => b,
                None => load_dll(&name).ok()?,
            };
            export(next, &sym, depth + 1)
        }
    }
}

const DLL_PROCESS_ATTACH: u32 = 1;
const DLL_THREAD_ATTACH: u32 = 2;

/// Run TLS callbacks and DllMain for every DLL mapped since the last call.
/// Must run on a guest thread. `static_load` sets DllMain's lpReserved.
pub(crate) fn run_pending_inits(static_load: bool) {
    loop {
        let next = {
            let mut p = PENDING.lock().unwrap_or_else(|e| e.into_inner());
            if p.is_empty() {
                break;
            }
            p.remove(0)
        };
        crate::thread::attach_module_tls(next);
        crate::thread::run_tls_callbacks(next, DLL_PROCESS_ATTACH);
        let entry = {
            let dlls = DLLS.lock().unwrap_or_else(|e| e.into_inner());
            dlls.iter().find(|d| d.base == next).map(|d| d.entry).unwrap_or(0)
        };
        let ok = if entry != 0 {
            let main: extern "win64" fn(usize, u32, usize) -> i32 = unsafe { std::mem::transmute(entry) };
            main(next, DLL_PROCESS_ATTACH, usize::from(static_load))
        } else {
            1
        };
        if ok == 0 {
            eprintln!("hematite: DllMain of the DLL at {next:#x} reported failure");
        }
        let mut dlls = DLLS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(d) = dlls.iter_mut().find(|d| d.base == next) {
            d.initialized = true;
        }
    }
}

/// DLL_THREAD_ATTACH for a new guest thread (after its TLS is set up).
pub(crate) fn thread_attach() {
    let targets: Vec<(usize, usize)> = DLLS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|d| d.initialized && d.thread_calls && d.entry != 0)
        .map(|d| (d.base, d.entry))
        .collect();
    for (base, entry) in targets {
        crate::thread::run_tls_callbacks(base, DLL_THREAD_ATTACH);
        let main: extern "win64" fn(usize, u32, usize) -> i32 = unsafe { std::mem::transmute(entry) };
        main(base, DLL_THREAD_ATTACH, 0);
    }
}

// ------------------------------------------------------------------ runtime API (LoadLibrary & co.)

/// `LoadLibrary`: load (and initialize) a guest DLL; returns its HMODULE.
pub fn load_library(name: &str) -> Option<usize> {
    let _lock = loader_lock();
    let config = CONFIG.get()?;
    if (config.is_host_dll)(name) {
        return None;
    }
    let name = normalize(name);
    let base = match find_loaded(&name) {
        Some(b) => b,
        None => load_dll(&name)
            .map_err(|e| eprintln!("hematite: LoadLibrary: {e}"))
            .ok()?,
    };
    run_pending_inits(false);
    Some(base)
}

/// `LoadLibrary` with a path (already a host path): Windows loads that
/// file rather than searching. A relative path is tried against the current
/// directory, then each search folder (so `cores\\x.dll` finds the
/// package's `cores` folder).
pub fn load_library_path(path: &str) -> Option<usize> {
    let _lock = loader_lock();
    let config = CONFIG.get()?;
    let name = normalize(path);
    if (config.is_host_dll)(&name) {
        return None;
    }
    if let Some(b) = find_loaded(&name) {
        run_pending_inits(false);
        return Some(b);
    }
    let p = Path::new(path);
    let mut candidates = vec![p.to_path_buf()];
    if p.is_relative() {
        candidates.extend(config.search_dirs.iter().map(|d| d.join(p)));
    }
    let found = candidates.into_iter().find(|c| c.is_file()).or_else(|| locate(&name))?;
    let base = load_dll_from(&name, &found)
        .map_err(|e| eprintln!("hematite: LoadLibrary: {e}"))
        .ok()?;
    run_pending_inits(false);
    Some(base)
}

/// `GetModuleHandle` for an already-loaded guest DLL.
pub fn dll_handle(name: &str) -> Option<usize> {
    find_loaded(&normalize(name))
}

/// `GetProcAddress` on a guest DLL handle.
pub fn dll_export(base: usize, sym: &ImportName) -> Option<usize> {
    export(base, sym, 0)
}

/// `GetModuleFileName` / `DisableThreadLibraryCalls` support.
pub fn dll_path(base: usize) -> Option<PathBuf> {
    DLLS.lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|d| d.base == base)
        .map(|d| d.path.clone())
}

pub fn disable_thread_calls(base: usize) -> bool {
    let mut dlls = DLLS.lock().unwrap_or_else(|e| e.into_inner());
    match dlls.iter_mut().find(|d| d.base == base) {
        Some(d) => {
            d.thread_calls = false;
            true
        }
        None => false,
    }
}

/// Search folders for guest DLLs: the main executable's folder, then
/// `HEMATITE_DLL_PATH` (colon-separated), then the `dlls` folder next to
/// Hematite's own binaries (release archives ship vkd3d there), then
/// mingw-w64's runtime folder when installed (open-source Windows builds of
/// libraries such as vkd3d, which Hematite can use for parts of Windows it
/// doesn't implement itself).
pub fn default_search_dirs(exe: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = exe.parent().map(|p| vec![p.to_path_buf()]).unwrap_or_default();
    if let Some(extra) = std::env::var_os("HEMATITE_DLL_PATH") {
        dirs.extend(std::env::split_paths(&extra));
    }
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|e| e.canonicalize().ok())
        .and_then(|e| e.parent().map(|d| d.join("dlls")));
    if let Some(d) = bundled.filter(|d| d.is_dir()) {
        dirs.push(d);
    }
    let mingw = Path::new("/usr/x86_64-w64-mingw32/sys-root/mingw/bin");
    if mingw.is_dir() {
        dirs.push(mingw.to_path_buf());
    }
    dirs
}
