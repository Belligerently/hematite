// SPDX-License-Identifier: GPL-3.0-or-later
//! Host-implemented COM/WinRT objects.
//!
//! An [`Object`] carries one vtable pointer per interface it implements.
//! Each interface slot is two words: the vtable, then a pointer back to the
//! object, so any method can find its object from the interface pointer it
//! was called on. `IUnknown`/`IInspectable` are shared; ref counting is
//! atomic, and the object is freed when the count reaches zero.
//!
//! Interfaces declare all their methods in order. Methods we haven't
//! written yet get a **trap**: calling one prints
//! `guest called unimplemented WinRT method Class!Interface.Method` and
//! ends the process with code 70, exactly like a missing import. Unknown
//! `QueryInterface` requests are reported once each.

#![allow(clippy::missing_safety_doc, clippy::upper_case_acronyms)]

use std::any::Any;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

pub(crate) type HRESULT = i32;
pub(crate) type Guid = [u8; 16];

pub(crate) const S_OK: HRESULT = 0;
pub(crate) const E_NOINTERFACE: HRESULT = 0x8000_4002u32 as i32;
pub(crate) const E_POINTER: HRESULT = 0x8000_4003u32 as i32;
pub(crate) const E_NOTIMPL: HRESULT = 0x8000_4001u32 as i32;

pub(crate) const fn guid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> Guid {
    let a = d1.to_le_bytes();
    let b = d2.to_le_bytes();
    let c = d3.to_le_bytes();
    [
        a[0], a[1], a[2], a[3], b[0], b[1], c[0], c[1], d4[0], d4[1], d4[2], d4[3], d4[4], d4[5], d4[6], d4[7],
    ]
}

pub(crate) const IID_IUNKNOWN: Guid = guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
pub(crate) const IID_IINSPECTABLE: Guid = guid(
    0xaf86e2e0,
    0xb12d,
    0x4c6a,
    [0x9c, 0x5a, 0xd7, 0xaa, 0x65, 0x10, 0x1e, 0x90],
);
pub(crate) const IID_IAGILEOBJECT: Guid = guid(
    0x94ea2b94,
    0xe9cc,
    0x49e0,
    [0xc0, 0xff, 0xee, 0x64, 0xca, 0x8f, 0x5b, 0x90],
);
pub(crate) const IID_IACTIVATIONFACTORY: Guid = guid(0x00000035, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);

pub(crate) unsafe fn read_guid(p: *const u8) -> Guid {
    let mut g = [0u8; 16];
    std::ptr::copy_nonoverlapping(p, g.as_mut_ptr(), 16);
    g
}

pub(crate) fn format_guid(g: &Guid) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{}",
        u32::from_le_bytes([g[0], g[1], g[2], g[3]]),
        u16::from_le_bytes([g[4], g[5]]),
        u16::from_le_bytes([g[6], g[7]]),
        g[8],
        g[9],
        g[10..].iter().map(|b| format!("{b:02x}")).collect::<String>()
    )
}

/// `HEMATITE_TRACE_WINRT=1`: log activations, interface queries and async
/// completions.
pub(crate) fn tracing() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("HEMATITE_TRACE_WINRT").is_ok_and(|v| v == "1"))
}

macro_rules! trace {
    ($($t:tt)*) => {
        if $crate::com::tracing() {
            eprintln!("winrt: {}", format!($($t)*));
        }
    };
}
pub(crate) use trace;

/// Print `what` once per process.
pub(crate) fn note_once(what: String) {
    static SEEN: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if seen.get_or_insert_with(HashSet::new).insert(what.clone()) {
        eprintln!("hematite: {what}");
    }
}

// ------------------------------------------------------------------ declarations

/// One interface of a class: its IID, its methods after `IInspectable`'s
/// six, in vtable order, with an implementation or `None` (a trap).
pub(crate) struct Interface {
    pub name: &'static str,
    pub iid: Guid,
    pub methods: Vec<(&'static str, Option<usize>)>,
}

/// A runtime class: its name and interfaces. The first interface is the
/// default one (what `IInspectable` QIs return).
pub(crate) struct Class {
    pub name: &'static str,
    pub interfaces: Vec<Interface>,
}

/// A class with its vtables built.
pub(crate) struct ClassInfo {
    class: Class,
    vtables: Vec<usize>,
}

const MAX_INTERFACES: usize = 12;

impl ClassInfo {
    pub(crate) fn new(class: Class) -> ClassInfo {
        assert!(class.interfaces.len() <= MAX_INTERFACES);
        let vtables = class
            .interfaces
            .iter()
            .map(|iface| {
                let mut v: Vec<usize> = vec![
                    query_interface as *const () as usize,
                    add_ref as *const () as usize,
                    release as *const () as usize,
                    get_iids as *const () as usize,
                    get_runtime_class_name as *const () as usize,
                    get_trust_level as *const () as usize,
                ];
                for (method, imp) in &iface.methods {
                    v.push(imp.unwrap_or_else(|| trap(format!("{}!{}.{}", class.name, iface.name, method))));
                }
                Box::leak(v.into_boxed_slice()).as_ptr() as usize
            })
            .collect();
        ClassInfo { class, vtables }
    }
}

// ------------------------------------------------------------------ objects

#[repr(C)]
pub(crate) struct Object {
    /// Per interface: (vtable, back-pointer to this object).
    ifaces: [[usize; 2]; MAX_INTERFACES],
    refs: AtomicU32,
    class: &'static ClassInfo,
    data: Box<dyn Any + Send + Sync>,
}

/// Create an object holding `data`, with one reference; returns its
/// default interface pointer.
pub(crate) fn create(class: &'static ClassInfo, data: impl Any + Send + Sync) -> u64 {
    let mut obj = Box::new(Object {
        ifaces: [[0; 2]; MAX_INTERFACES],
        refs: AtomicU32::new(1),
        class,
        data: Box::new(data),
    });
    let base = &*obj as *const Object as usize;
    for (i, vt) in class.vtables.iter().enumerate() {
        obj.ifaces[i] = [*vt, base];
    }
    let p = Box::into_raw(obj);
    unsafe { (*p).ifaces.as_ptr() as u64 }
}

/// The object behind an interface pointer of ours.
pub(crate) unsafe fn object<'a>(iface: u64) -> &'a Object {
    &*(*((iface + 8) as *const usize) as *const Object)
}

/// The data of the object behind `iface` (panics on a type mismatch, which
/// would be a bug in a method table).
pub(crate) unsafe fn data<'a, T: 'static>(iface: u64) -> &'a T {
    object(iface).data.downcast_ref::<T>().expect("COM object data type")
}

impl Object {
    fn iface(&self, i: usize) -> u64 {
        self.ifaces[i].as_ptr() as u64
    }
}

unsafe extern "win64" fn query_interface(this: u64, iid: *const u8, out: *mut u64) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    let obj = object(this);
    let g = read_guid(iid);
    let slot = if g == IID_IUNKNOWN || g == IID_IINSPECTABLE || g == IID_IAGILEOBJECT {
        Some(0)
    } else {
        obj.class.class.interfaces.iter().position(|i| i.iid == g)
    };
    trace!(
        "QueryInterface {} {{{}}} -> {}",
        obj.class.class.name,
        format_guid(&g),
        slot.map_or("no".to_string(), |i| obj
            .class
            .class
            .interfaces
            .get(i)
            .map_or("IInspectable", |x| x.name)
            .to_string())
    );
    match slot {
        Some(i) => {
            obj.refs.fetch_add(1, Ordering::AcqRel);
            *out = obj.iface(i);
            S_OK
        }
        None => {
            note_once(format!(
                "{} doesn't implement interface {{{}}} yet",
                obj.class.class.name,
                format_guid(&g)
            ));
            *out = 0;
            E_NOINTERFACE
        }
    }
}

pub(crate) unsafe extern "win64" fn add_ref(this: u64) -> u32 {
    object(this).refs.fetch_add(1, Ordering::AcqRel) + 1
}

pub(crate) unsafe extern "win64" fn release(this: u64) -> u32 {
    let obj = object(this);
    let n = obj.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if n == 0 {
        drop(Box::from_raw(obj as *const Object as *mut Object));
    }
    n
}

unsafe extern "win64" fn get_iids(this: u64, count: *mut u32, iids: *mut *mut u8) -> HRESULT {
    let ifaces = &object(this).class.class.interfaces;
    let p = crate::system::co_task_mem_alloc(ifaces.len() * 16) as *mut u8;
    for (i, iface) in ifaces.iter().enumerate() {
        std::ptr::copy_nonoverlapping(iface.iid.as_ptr(), p.add(i * 16), 16);
    }
    if !count.is_null() {
        *count = ifaces.len() as u32;
    }
    if !iids.is_null() {
        *iids = p;
    }
    S_OK
}

unsafe extern "win64" fn get_runtime_class_name(this: u64, out: *mut usize) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = crate::winrt::new_hstring(object(this).class.class.name);
    S_OK
}

unsafe extern "win64" fn get_trust_level(_this: u64, out: *mut i32) -> HRESULT {
    if !out.is_null() {
        *out = 0; // BaseTrust
    }
    S_OK
}

/// QueryInterface on any COM pointer (ours or the guest's).
pub(crate) unsafe fn query(p: u64, iid: &Guid, out: *mut u64) -> HRESULT {
    let qi: unsafe extern "win64" fn(u64, *const u8, *mut u64) -> HRESULT =
        std::mem::transmute(*(*(p as *const *const usize)));
    qi(p, iid.as_ptr(), out)
}

// ------------------------------------------------------------------ traps

/// Small generated thunks: `mov rcx, info; mov rax, handler; jmp rax`.
struct Arena {
    base: usize,
    used: usize,
    size: usize,
}

static ARENA: Mutex<Arena> = Mutex::new(Arena {
    base: 0,
    used: 0,
    size: 0,
});

pub(crate) fn trap(what: String) -> usize {
    let info = Box::leak(what.into_boxed_str());
    let info = Box::leak(Box::new((info.as_ptr() as usize, info.len())));
    let mut code = vec![0x48, 0xb9];
    code.extend_from_slice(&(info as *const _ as u64).to_le_bytes());
    code.extend_from_slice(&[0x48, 0x8b, 0x14, 0x24]); // mov rdx, [rsp]: the caller
    code.extend_from_slice(&[0x48, 0xb8]);
    code.extend_from_slice(&(unimplemented_method as *const () as u64).to_le_bytes());
    code.extend_from_slice(&[0xff, 0xe0]);
    let mut a = ARENA.lock().unwrap_or_else(|e| e.into_inner());
    if a.used + 32 > a.size {
        const CHUNK: usize = 0x10000;
        let p = unsafe {
            crate::sys::mmap(
                std::ptr::null_mut(),
                CHUNK,
                crate::sys::PROT_READ | crate::sys::PROT_WRITE | crate::sys::PROT_EXEC,
                crate::sys::MAP_PRIVATE | crate::sys::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        assert!(p != crate::sys::MAP_FAILED, "mmap for COM traps failed");
        *a = Arena {
            base: p as usize,
            used: 0,
            size: CHUNK,
        };
    }
    let at = a.base + a.used;
    unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), at as *mut u8, code.len()) };
    a.used += 32;
    at
}

unsafe extern "win64" fn unimplemented_method(info: *const (usize, usize), caller: usize) -> ! {
    let (p, n) = *info;
    let what = std::str::from_utf8_unchecked(std::slice::from_raw_parts(p as *const u8, n));
    let at = match hematite_loader::module_containing(caller) {
        Some(m) => format!(" (called from image+{:#x})", caller - m.base),
        None => String::new(),
    };
    eprintln!("hematite: guest called unimplemented WinRT method {what}{at}");
    crate::crt::stdio::flush_all();
    std::process::exit(70)
}

/// The WinRT classes Hematite provides, by activation name: a new
/// reference to the class's activation factory.
pub(crate) fn activation_factory(name: &str) -> Option<u64> {
    trace!("activate {name}");
    match name {
        "Windows.Storage.ApplicationData" => Some(crate::storage::application_data_factory()),
        "Windows.ApplicationModel.Package" => Some(crate::storage::package_factory()),
        "Windows.System.Profile.AnalyticsInfo" => Some(crate::sysinfo::analytics_info_factory()),
        "Windows.ApplicationModel.Core.CoreApplication" => Some(crate::appmodel::core_application_factory()),
        "Windows.UI.Core.CoreWindow" => Some(crate::appmodel::core_window_factory()),
        "Windows.UI.Core.CoreCursor" => Some(crate::appmodel::core_cursor_factory()),
        "Windows.Graphics.Display.DisplayInformation" => Some(crate::appmodel::display_information_factory()),
        "Windows.UI.Core.SystemNavigationManager" => Some(crate::appmodel::system_navigation_manager_factory()),
        "Windows.ApplicationModel.PackageCatalog" => Some(crate::appmodel::package_catalog_factory()),
        "Windows.UI.ViewManagement.ApplicationView" => Some(crate::appmodel::application_view_factory()),
        "Windows.System.UserProfile.GlobalizationPreferences" => {
            Some(crate::sysinfo::globalization_preferences_factory())
        }
        "Windows.Graphics.Display.Core.HdmiDisplayInformation" => {
            Some(crate::appmodel::hdmi_display_information_factory())
        }
        _ => None,
    }
}

/// `IActivationFactory::ActivateInstance` for classes that only have statics.
pub(crate) unsafe extern "win64" fn not_activatable(_this: u64, out: *mut u64) -> HRESULT {
    if !out.is_null() {
        *out = 0;
    }
    E_NOTIMPL
}

/// Statics for a lazily built class.
pub(crate) fn class_info(cell: &'static OnceLock<ClassInfo>, build: impl FnOnce() -> Class) -> &'static ClassInfo {
    cell.get_or_init(|| ClassInfo::new(build()))
}
