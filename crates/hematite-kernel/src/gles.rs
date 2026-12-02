// SPDX-License-Identifier: GPL-3.0-or-later
//! OpenGL ES and EGL on the host's drivers: Hematite's answer for ANGLE.
//!
//! UWP ports of open-source games and emulators ship ANGLE (`libEGL.dll`,
//! `libGLESv2.dll`), which implements GL ES on top of Direct3D 11. Hematite
//! doesn't load those DLLs: it answers for their names itself and forwards
//! to the host's EGL and GL ES (Mesa or a vendor driver).
//!
//! - **GL ES:** every GL ES 2.0-3.2 command (and the extensions titles ask
//!   for) has a generated wrapper (`gles_gen.rs`, from Khronos' `gl.xml`)
//!   with the Windows x64 calling convention, which calls the host function
//!   with the System V one. Host functions are looked up on first use.
//! - **EGL:** translated by hand. ANGLE's native window is the title's
//!   `CoreWindow`; here it becomes our host window (a `wl_egl_window` on
//!   Wayland, the X11 window otherwise). ANGLE-only attributes (platform
//!   type, D3D settings) are dropped before they reach the host.
//! - Debug-message callbacks are ignored: a guest callback can't be called
//!   with the host's calling convention.

#![allow(non_snake_case, clippy::too_many_arguments, clippy::missing_safety_doc)]

use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::window;
use crate::ExportAddr;

// ------------------------------------------------------------------ host libraries

extern "C" {
    fn dlopen(name: *const c_char, flags: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
}

const RTLD_NOW: i32 = 2;

struct Host {
    egl: usize,
    gles: usize,
    wayland_egl: usize,
}

fn host() -> &'static Host {
    static HOST: OnceLock<Host> = OnceLock::new();
    HOST.get_or_init(|| {
        let open = |names: &[&str]| -> usize {
            for n in names {
                let c = CString::new(*n).unwrap();
                let h = unsafe { dlopen(c.as_ptr(), RTLD_NOW) };
                if !h.is_null() {
                    return h as usize;
                }
            }
            0
        };
        let host = Host {
            egl: open(&["libEGL.so.1", "libEGL.so"]),
            gles: open(&["libGLESv2.so.2", "libGLESv2.so"]),
            wayland_egl: open(&["libwayland-egl.so.1", "libwayland-egl.so"]),
        };
        if host.egl == 0 || host.gles == 0 {
            eprintln!("hematite: the host's EGL/GL ES libraries (libEGL.so.1, libGLESv2.so.2) aren't available");
        }
        host
    })
}

fn sym(lib: usize, name: &CStr) -> usize {
    if lib == 0 {
        return 0;
    }
    unsafe { dlsym(lib as *mut c_void, name.as_ptr()) as usize }
}

/// A host EGL function.
fn egl_sym(name: &CStr) -> usize {
    sym(host().egl, name)
}

/// A host GL ES function: the library's export, or `eglGetProcAddress` for
/// extensions.
fn gl_sym(name: &CStr) -> usize {
    let p = sym(host().gles, name);
    if p != 0 {
        return p;
    }
    let get = egl_sym(c"eglGetProcAddress");
    if get == 0 {
        return 0;
    }
    let get: unsafe extern "C" fn(*const c_char) -> usize = unsafe { std::mem::transmute(get) };
    unsafe { get(name.as_ptr()) }
}

/// Resolve and cache a host GL function; a missing one ends the process
/// with a clear message rather than jumping to null.
fn host_gl(cache: &AtomicUsize, name: &'static [u8]) -> usize {
    let p = cache.load(Ordering::Relaxed);
    if p != 0 {
        return p;
    }
    let cname = CStr::from_bytes_with_nul(name).expect("NUL-terminated name");
    let p = gl_sym(cname);
    if p == 0 {
        eprintln!("hematite: the host GL ES driver has no {}", cname.to_string_lossy());
        crate::crt::stdio::flush_all();
        std::process::exit(70)
    }
    cache.store(p, Ordering::Relaxed);
    p
}

// ------------------------------------------------------------------ GL ES

macro_rules! gl_wrappers {
    ($($kind:ident $name:ident ( $($arg:ident : $ty:ty),* ) $(-> $ret:ty)? ;)*) => {
        $( gl_wrappers!(@one $kind $name ( $($arg : $ty),* ) $(-> $ret)?); )*

        /// The wrapper for a GL ES command, by name.
        pub(crate) fn gl_lookup(name: &str) -> Option<ExportAddr> {
            match name {
                $(stringify!($name) => Some($name as *const () as usize),)*
                _ => None,
            }
        }
    };
    (@one fn $name:ident ( $($arg:ident : $ty:ty),* ) $(-> $ret:ty)?) => {
        unsafe extern "win64" fn $name($($arg: $ty),*) $(-> $ret)? {
            static HOST: AtomicUsize = AtomicUsize::new(0);
            let f: unsafe extern "C" fn($($ty),*) $(-> $ret)? =
                std::mem::transmute(host_gl(&HOST, concat!(stringify!($name), "\0").as_bytes()));
            f($($arg),*)
        }
    };
    (@one ignore $name:ident ( $($arg:ident : $ty:ty),* )) => {
        unsafe extern "win64" fn $name($(_: $ty),*) {}
    };
}

include!("gles_gen.rs");

// ------------------------------------------------------------------ EGL

type EGLDisplay = usize;
type EGLConfig = usize;
type EGLSurface = usize;
type EGLContext = usize;
type EGLBoolean = u32;

const EGL_NONE: i32 = 0x3038;
const EGL_ALPHA_SIZE: i32 = 0x3021;
const EGL_NATIVE_VISUAL_ID: i32 = 0x302E;
const EGL_EXTENSIONS: i32 = 0x3055;
const EGL_PLATFORM_X11_KHR: u32 = 0x31D5;
const EGL_PLATFORM_WAYLAND_KHR: u32 = 0x31D8;
const EGL_RENDER_BUFFER: i32 = 0x3086;
const EGL_GL_COLORSPACE: i32 = 0x309D;
const EGL_CONTEXT_CLIENT_VERSION: i32 = 0x3098;
const EGL_CONTEXT_MINOR_VERSION: i32 = 0x30FB;
const EGL_CONTEXT_FLAGS_KHR: i32 = 0x30FC;

/// Extensions titles check for before using ANGLE's platform display.
const ANGLE_EXTENSIONS: &str = "EGL_EXT_platform_base EGL_ANGLE_platform_angle EGL_ANGLE_platform_angle_d3d";

macro_rules! egl {
    ($name:literal : fn($($ty:ty),*) -> $ret:ty) => {{
        let p = egl_sym($name);
        if p == 0 {
            None
        } else {
            let f: unsafe extern "C" fn($($ty),*) -> $ret = unsafe { std::mem::transmute(p) };
            Some(f)
        }
    }};
}

/// Report a failed host EGL call with its error (failures are rare and
/// always worth knowing about).
fn egl_failed(what: &str) {
    let code = egl!(c"eglGetError": fn() -> i32).map_or(0, |f| unsafe { f() });
    eprintln!("hematite: {what} failed (EGL error {code:#x})");
}

/// The host display, created once on the window's connection.
fn host_display() -> EGLDisplay {
    static DISPLAY: OnceLock<EGLDisplay> = OnceLock::new();
    *DISPLAY.get_or_init(|| {
        let platform = egl!(c"eglGetPlatformDisplay": fn(u32, usize, *const isize) -> EGLDisplay);
        let legacy = egl!(c"eglGetDisplay": fn(usize) -> EGLDisplay);
        // Safety: host EGL entry points with their documented signatures.
        unsafe {
            match (window::native(), platform) {
                (Some(window::Native::Wayland { display, .. }), Some(f)) => {
                    f(EGL_PLATFORM_WAYLAND_KHR, display, std::ptr::null())
                }
                (Some(window::Native::Xlib { display, .. }), Some(f)) => {
                    f(EGL_PLATFORM_X11_KHR, display, std::ptr::null())
                }
                _ => legacy.map_or(0, |f| f(0)),
            }
        }
    })
}

/// Keep only attribute pairs the host understands (`EGL_NONE`-terminated).
unsafe fn filter_attribs(list: *const i32, keep: &[i32]) -> Vec<i32> {
    let mut out = Vec::new();
    if !list.is_null() {
        let mut p = list;
        while *p != EGL_NONE {
            let (k, v) = (*p, *p.add(1));
            if keep.contains(&k) {
                out.extend_from_slice(&[k, v]);
            } else {
                crate::com::note_once(format!(
                    "EGL attribute {k:#x} isn't passed to the host (ANGLE-specific)"
                ));
            }
            p = p.add(2);
        }
    }
    out.push(EGL_NONE);
    out
}

pub(crate) fn resolve_egl(name: &str) -> Option<ExportAddr> {
    macro_rules! table {
        ($($f:ident),* $(,)?) => {
            match name {
                $(stringify!($f) => Some($f as *const () as usize),)*
                _ => None,
            }
        };
    }
    table!(
        eglGetDisplay,
        eglGetPlatformDisplay,
        eglGetPlatformDisplayEXT,
        eglInitialize,
        eglTerminate,
        eglQueryString,
        eglGetConfigs,
        eglChooseConfig,
        eglGetConfigAttrib,
        eglCreateWindowSurface,
        eglCreatePbufferSurface,
        eglDestroySurface,
        eglQuerySurface,
        eglSurfaceAttrib,
        eglBindAPI,
        eglQueryAPI,
        eglCreateContext,
        eglDestroyContext,
        eglMakeCurrent,
        eglGetCurrentContext,
        eglGetCurrentSurface,
        eglGetCurrentDisplay,
        eglQueryContext,
        eglSwapBuffers,
        eglSwapInterval,
        eglGetError,
        eglWaitClient,
        eglWaitGL,
        eglWaitNative,
        eglReleaseThread,
        eglGetProcAddress,
    )
}

/// `eglGetDisplay(native)`: there is one display, the host window's.
extern "win64" fn eglGetDisplay(_native: usize) -> EGLDisplay {
    host_display()
}

/// `eglGetPlatformDisplay[EXT](platform, native, attribs)`: titles ask for
/// ANGLE's D3D11 platform; they get the host display.
extern "win64" fn eglGetPlatformDisplay(_platform: u32, _native: usize, _attribs: usize) -> EGLDisplay {
    host_display()
}

extern "win64" fn eglGetPlatformDisplayEXT(_platform: u32, _native: usize, _attribs: usize) -> EGLDisplay {
    host_display()
}

unsafe extern "win64" fn eglInitialize(dpy: EGLDisplay, major: *mut i32, minor: *mut i32) -> EGLBoolean {
    let r =
        egl!(c"eglInitialize": fn(EGLDisplay, *mut i32, *mut i32) -> EGLBoolean).map_or(0, |f| f(dpy, major, minor));
    if r == 0 {
        egl_failed(&format!(
            "eglInitialize (display {dpy:#x}, window {:?})",
            window::native()
        ));
    }
    r
}

unsafe extern "win64" fn eglTerminate(dpy: EGLDisplay) -> EGLBoolean {
    egl!(c"eglTerminate": fn(EGLDisplay) -> EGLBoolean).map_or(0, |f| f(dpy))
}

/// `eglQueryString`: the host's answer, with ANGLE's platform extensions
/// added to the extension lists.
unsafe extern "win64" fn eglQueryString(dpy: EGLDisplay, name: i32) -> *const c_char {
    static EXTENDED: Mutex<Vec<(usize, CString)>> = Mutex::new(Vec::new());
    let host = egl!(c"eglQueryString": fn(EGLDisplay, i32) -> *const c_char).map_or(std::ptr::null(), |f| f(dpy, name));
    if name != EGL_EXTENSIONS {
        return host;
    }
    let mut cache = EXTENDED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, s)) = cache.iter().find(|(d, _)| *d == dpy) {
        return s.as_ptr();
    }
    let base = if host.is_null() {
        String::new()
    } else {
        CStr::from_ptr(host).to_string_lossy().into_owned()
    };
    let s = CString::new(format!("{base} {ANGLE_EXTENSIONS}").trim().to_string()).unwrap_or_default();
    let p = s.as_ptr();
    cache.push((dpy, s));
    p
}

unsafe extern "win64" fn eglGetConfigs(
    dpy: EGLDisplay,
    configs: *mut EGLConfig,
    size: i32,
    num: *mut i32,
) -> EGLBoolean {
    egl!(c"eglGetConfigs": fn(EGLDisplay, *mut EGLConfig, i32, *mut i32) -> EGLBoolean)
        .map_or(0, |f| f(dpy, configs, size, num))
}

/// `eglChooseConfig`. On X11 a window surface only works with a config
/// whose native visual is the window's, and our window has the screen's
/// usual 24-bit visual. So configs on that visual come first, found with
/// the alpha requirement dropped (a window's alpha isn't displayed, and
/// alpha visuals would make the window translucent); the title's own
/// matches follow. Wayland has no such restriction.
unsafe extern "win64" fn eglChooseConfig(
    dpy: EGLDisplay,
    attribs: *const i32,
    configs: *mut EGLConfig,
    size: i32,
    num: *mut i32,
) -> EGLBoolean {
    let Some(choose) =
        egl!(c"eglChooseConfig": fn(EGLDisplay, *const i32, *mut EGLConfig, i32, *mut i32) -> EGLBoolean)
    else {
        return 0;
    };
    let visual = match window::native() {
        Some(window::Native::Xlib { visual, .. }) if visual != 0 => visual,
        _ => return choose(dpy, attribs, configs, size, num),
    };
    let query = |list: *const i32| -> Option<Vec<EGLConfig>> {
        let mut all = vec![0usize; 512];
        let mut n = 0;
        if choose(dpy, list, all.as_mut_ptr(), all.len() as i32, &mut n) == 0 {
            return None;
        }
        all.truncate(n.max(0) as usize);
        Some(all)
    };
    let Some(requested) = query(attribs) else { return 0 };
    // The same request without the alpha size.
    let mut relaxed = Vec::new();
    if !attribs.is_null() {
        let mut p = attribs;
        while *p != EGL_NONE {
            let (k, v) = (*p, *p.add(1));
            relaxed.extend_from_slice(&[k, if k == EGL_ALPHA_SIZE { 0 } else { v }]);
            p = p.add(2);
        }
    }
    relaxed.push(EGL_NONE);
    let on_visual = |c: &EGLConfig| {
        let mut v = 0;
        eglGetConfigAttrib(dpy, *c, EGL_NATIVE_VISUAL_ID, &mut v);
        v as u64 == visual
    };
    let mut ordered: Vec<EGLConfig> = query(relaxed.as_ptr())
        .unwrap_or_default()
        .into_iter()
        .filter(on_visual)
        .collect();
    if ordered.is_empty() {
        crate::com::note_once(format!("no EGL config matches the X11 window's visual {visual:#x}"));
    }
    for c in requested {
        if !ordered.contains(&c) {
            ordered.push(c);
        }
    }
    if !configs.is_null() {
        let k = ordered.len().min(size.max(0) as usize);
        std::ptr::copy_nonoverlapping(ordered.as_ptr(), configs, k);
        if !num.is_null() {
            *num = k as i32;
        }
    } else if !num.is_null() {
        *num = ordered.len() as i32;
    }
    1
}

unsafe extern "win64" fn eglGetConfigAttrib(
    dpy: EGLDisplay,
    config: EGLConfig,
    attr: i32,
    value: *mut i32,
) -> EGLBoolean {
    egl!(c"eglGetConfigAttrib": fn(EGLDisplay, EGLConfig, i32, *mut i32) -> EGLBoolean)
        .map_or(0, |f| f(dpy, config, attr, value))
}

/// Window surfaces and their Wayland EGL windows (resized to follow the
/// host window before each swap).
struct WindowSurface {
    surface: EGLSurface,
    wl_egl_window: usize,
    size: (u32, u32),
}

static SURFACES: Mutex<Vec<WindowSurface>> = Mutex::new(Vec::new());

/// `eglCreateWindowSurface(dpy, config, CoreWindow, attribs)`.
unsafe extern "win64" fn eglCreateWindowSurface(
    dpy: EGLDisplay,
    config: EGLConfig,
    _core_window: usize,
    attribs: *const i32,
) -> EGLSurface {
    let Some(create) = egl!(c"eglCreateWindowSurface": fn(EGLDisplay, EGLConfig, usize, *const i32) -> EGLSurface)
    else {
        return 0;
    };
    let size = window::physical_size();
    let (native, wl_egl_window) = match window::native() {
        Some(window::Native::Wayland { surface, .. }) => {
            let f = sym(host().wayland_egl, c"wl_egl_window_create");
            if f == 0 {
                eprintln!("hematite: libwayland-egl.so.1 is needed for GL on Wayland");
                return 0;
            }
            let f: unsafe extern "C" fn(usize, i32, i32) -> usize = std::mem::transmute(f);
            let w = f(surface, size.0 as i32, size.1 as i32);
            (w, w)
        }
        Some(window::Native::Xlib { window, .. }) => (window as usize, 0),
        None => {
            eprintln!("hematite: no window to create a GL surface on");
            return 0;
        }
    };
    let attribs = filter_attribs(attribs, &[EGL_RENDER_BUFFER, EGL_GL_COLORSPACE]);
    let surface = create(dpy, config, native, attribs.as_ptr());
    if surface == 0 {
        egl_failed(&format!("eglCreateWindowSurface (native window {native:#x})"));
        let attr = |a: i32| {
            let mut v = -1;
            eglGetConfigAttrib(dpy, config, a, &mut v);
            v
        };
        // RGBA sizes, depth, stencil, surface type, native visual, config id
        eprintln!(
            "hematite:   config rgba {}{}{}{} depth {} stencil {} surface {:#x} visual {:#x} id {}",
            attr(0x3024),
            attr(0x3023),
            attr(0x3022),
            attr(0x3021),
            attr(0x3025),
            attr(0x3026),
            attr(0x3033),
            attr(0x302E),
            attr(0x3028)
        );
    }
    if surface != 0 {
        SURFACES.lock().unwrap_or_else(|e| e.into_inner()).push(WindowSurface {
            surface,
            wl_egl_window,
            size,
        });
    }
    surface
}

unsafe extern "win64" fn eglCreatePbufferSurface(
    dpy: EGLDisplay,
    config: EGLConfig,
    attribs: *const i32,
) -> EGLSurface {
    egl!(c"eglCreatePbufferSurface": fn(EGLDisplay, EGLConfig, *const i32) -> EGLSurface)
        .map_or(0, |f| f(dpy, config, attribs))
}

unsafe extern "win64" fn eglDestroySurface(dpy: EGLDisplay, surface: EGLSurface) -> EGLBoolean {
    let r = egl!(c"eglDestroySurface": fn(EGLDisplay, EGLSurface) -> EGLBoolean).map_or(0, |f| f(dpy, surface));
    let removed = {
        let mut s = SURFACES.lock().unwrap_or_else(|e| e.into_inner());
        s.iter().position(|w| w.surface == surface).map(|i| s.remove(i))
    };
    if let Some(w) = removed.filter(|w| w.wl_egl_window != 0) {
        let f = sym(host().wayland_egl, c"wl_egl_window_destroy");
        if f != 0 {
            let f: unsafe extern "C" fn(usize) = std::mem::transmute(f);
            f(w.wl_egl_window);
        }
    }
    r
}

unsafe extern "win64" fn eglQuerySurface(
    dpy: EGLDisplay,
    surface: EGLSurface,
    attr: i32,
    value: *mut i32,
) -> EGLBoolean {
    egl!(c"eglQuerySurface": fn(EGLDisplay, EGLSurface, i32, *mut i32) -> EGLBoolean)
        .map_or(0, |f| f(dpy, surface, attr, value))
}

unsafe extern "win64" fn eglSurfaceAttrib(dpy: EGLDisplay, surface: EGLSurface, attr: i32, value: i32) -> EGLBoolean {
    egl!(c"eglSurfaceAttrib": fn(EGLDisplay, EGLSurface, i32, i32) -> EGLBoolean)
        .map_or(0, |f| f(dpy, surface, attr, value))
}

unsafe extern "win64" fn eglBindAPI(api: u32) -> EGLBoolean {
    egl!(c"eglBindAPI": fn(u32) -> EGLBoolean).map_or(0, |f| f(api))
}

unsafe extern "win64" fn eglQueryAPI() -> u32 {
    egl!(c"eglQueryAPI": fn() -> u32).map_or(0, |f| f())
}

/// `eglCreateContext`: GL ES version attributes only.
unsafe extern "win64" fn eglCreateContext(
    dpy: EGLDisplay,
    config: EGLConfig,
    share: EGLContext,
    attribs: *const i32,
) -> EGLContext {
    let attribs = filter_attribs(
        attribs,
        &[
            EGL_CONTEXT_CLIENT_VERSION,
            EGL_CONTEXT_MINOR_VERSION,
            EGL_CONTEXT_FLAGS_KHR,
        ],
    );
    let ctx = egl!(c"eglCreateContext": fn(EGLDisplay, EGLConfig, EGLContext, *const i32) -> EGLContext)
        .map_or(0, |f| f(dpy, config, share, attribs.as_ptr()));
    if ctx == 0 {
        egl_failed("eglCreateContext");
    }
    ctx
}

unsafe extern "win64" fn eglDestroyContext(dpy: EGLDisplay, ctx: EGLContext) -> EGLBoolean {
    egl!(c"eglDestroyContext": fn(EGLDisplay, EGLContext) -> EGLBoolean).map_or(0, |f| f(dpy, ctx))
}

unsafe extern "win64" fn eglMakeCurrent(
    dpy: EGLDisplay,
    draw: EGLSurface,
    read: EGLSurface,
    ctx: EGLContext,
) -> EGLBoolean {
    let r = egl!(c"eglMakeCurrent": fn(EGLDisplay, EGLSurface, EGLSurface, EGLContext) -> EGLBoolean)
        .map_or(0, |f| f(dpy, draw, read, ctx));
    if r == 0 {
        egl_failed("eglMakeCurrent");
    }
    r
}

unsafe extern "win64" fn eglGetCurrentContext() -> EGLContext {
    egl!(c"eglGetCurrentContext": fn() -> EGLContext).map_or(0, |f| f())
}

unsafe extern "win64" fn eglGetCurrentSurface(which: i32) -> EGLSurface {
    egl!(c"eglGetCurrentSurface": fn(i32) -> EGLSurface).map_or(0, |f| f(which))
}

unsafe extern "win64" fn eglGetCurrentDisplay() -> EGLDisplay {
    egl!(c"eglGetCurrentDisplay": fn() -> EGLDisplay).map_or(0, |f| f())
}

unsafe extern "win64" fn eglQueryContext(dpy: EGLDisplay, ctx: EGLContext, attr: i32, value: *mut i32) -> EGLBoolean {
    egl!(c"eglQueryContext": fn(EGLDisplay, EGLContext, i32, *mut i32) -> EGLBoolean)
        .map_or(0, |f| f(dpy, ctx, attr, value))
}

/// `HEMATITE_SCREENSHOT=path.ppm`: save the first frame presented 3 s (or
/// `HEMATITE_SCREENSHOT_MS`) after the first one, read back from GL, then
/// keep running. For checking what a title draws; it only captures the
/// title's own surface. Also reports the frame rate so far.
unsafe fn maybe_screenshot(dpy: EGLDisplay, surface: EGLSurface) {
    static FIRST: OnceLock<std::time::Instant> = OnceLock::new();
    static FRAMES: AtomicUsize = AtomicUsize::new(0);
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let first = *FIRST.get_or_init(std::time::Instant::now);
    let frames = FRAMES.fetch_add(1, Ordering::Relaxed) + 1;
    if DONE.load(Ordering::Relaxed) {
        return;
    }
    if std::env::var_os("HEMATITE_SCREENSHOT").is_none() {
        DONE.store(true, Ordering::Relaxed);
        return;
    }
    let after = std::env::var("HEMATITE_SCREENSHOT_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3000u64);
    let elapsed = first.elapsed();
    if elapsed < std::time::Duration::from_millis(after) {
        return;
    }
    DONE.store(true, Ordering::Relaxed);
    eprintln!(
        "hematite: {frames} frames in {:.1} s ({:.0} fps)",
        elapsed.as_secs_f64(),
        frames as f64 / elapsed.as_secs_f64()
    );
    let Ok(path) = std::env::var("HEMATITE_SCREENSHOT") else {
        return;
    };
    let (mut w, mut h) = (0i32, 0i32);
    eglQuerySurface(dpy, surface, 0x3057, &mut w); // EGL_WIDTH
    eglQuerySurface(dpy, surface, 0x3056, &mut h); // EGL_HEIGHT
    if w <= 0 || h <= 0 {
        return;
    }
    let read = gl_sym(c"glReadPixels");
    if read == 0 {
        return;
    }
    let read: unsafe extern "C" fn(i32, i32, i32, i32, u32, u32, *mut u8) = std::mem::transmute(read);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    read(0, 0, w, h, 0x1908, 0x1401, rgba.as_mut_ptr()); // GL_RGBA, GL_UNSIGNED_BYTE
    let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
    for y in (0..h).rev() {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            ppm.extend_from_slice(&rgba[i..i + 3]);
        }
    }
    match std::fs::write(&path, ppm) {
        Ok(()) => eprintln!("hematite: saved a {w}x{h} screenshot to {path}"),
        Err(e) => eprintln!("hematite: screenshot {path}: {e}"),
    }
}

/// `eglSwapBuffers`: follow the host window's size first (Wayland EGL
/// windows don't resize themselves).
unsafe extern "win64" fn eglSwapBuffers(dpy: EGLDisplay, surface: EGLSurface) -> EGLBoolean {
    maybe_screenshot(dpy, surface);
    let size = window::physical_size();
    {
        let mut s = SURFACES.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(w) = s
            .iter_mut()
            .find(|w| w.surface == surface && w.wl_egl_window != 0 && w.size != size)
        {
            let f = sym(host().wayland_egl, c"wl_egl_window_resize");
            if f != 0 {
                let f: unsafe extern "C" fn(usize, i32, i32, i32, i32) = std::mem::transmute(f);
                f(w.wl_egl_window, size.0 as i32, size.1 as i32, 0, 0);
                w.size = size;
            }
        }
    }
    egl!(c"eglSwapBuffers": fn(EGLDisplay, EGLSurface) -> EGLBoolean).map_or(0, |f| f(dpy, surface))
}

unsafe extern "win64" fn eglSwapInterval(dpy: EGLDisplay, interval: i32) -> EGLBoolean {
    egl!(c"eglSwapInterval": fn(EGLDisplay, i32) -> EGLBoolean).map_or(0, |f| f(dpy, interval))
}

unsafe extern "win64" fn eglGetError() -> i32 {
    egl!(c"eglGetError": fn() -> i32).map_or(0x3001, |f| f()) // EGL_NOT_INITIALIZED
}

unsafe extern "win64" fn eglWaitClient() -> EGLBoolean {
    egl!(c"eglWaitClient": fn() -> EGLBoolean).map_or(0, |f| f())
}

unsafe extern "win64" fn eglWaitGL() -> EGLBoolean {
    egl!(c"eglWaitGL": fn() -> EGLBoolean).map_or(0, |f| f())
}

unsafe extern "win64" fn eglWaitNative(engine: i32) -> EGLBoolean {
    egl!(c"eglWaitNative": fn(i32) -> EGLBoolean).map_or(0, |f| f(engine))
}

unsafe extern "win64" fn eglReleaseThread() -> EGLBoolean {
    egl!(c"eglReleaseThread": fn() -> EGLBoolean).map_or(0, |f| f())
}

/// `eglGetProcAddress`: our wrapper for a GL ES or EGL function, or null.
unsafe extern "win64" fn eglGetProcAddress(name: *const c_char) -> usize {
    if name.is_null() {
        return 0;
    }
    let n = CStr::from_ptr(name).to_string_lossy();
    match gl_lookup(&n).or_else(|| resolve_egl(&n)) {
        Some(p) => p,
        None => {
            crate::com::note_once(format!("eglGetProcAddress({n}): not provided"));
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angle_attributes_are_filtered() {
        // EGL_PLATFORM_ANGLE_TYPE_ANGLE (0x3203) goes; the client version stays.
        let attribs = [0x3203, 0x3208, EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE];
        let kept = unsafe { filter_attribs(attribs.as_ptr(), &[EGL_CONTEXT_CLIENT_VERSION]) };
        assert_eq!(kept, [EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE]);
        assert_eq!(unsafe { filter_attribs(std::ptr::null(), &[]) }, [EGL_NONE]);
    }

    #[test]
    fn gl_and_egl_names_resolve() {
        assert!(gl_lookup("glClear").is_some());
        assert!(gl_lookup("glDrawArraysInstanced").is_some(), "GL ES 3.0");
        assert!(gl_lookup("glDispatchCompute").is_some(), "GL ES 3.1");
        assert!(gl_lookup("glNoSuchThing").is_none());
        assert!(resolve_egl("eglSwapBuffers").is_some());
    }
}
