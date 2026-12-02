// SPDX-License-Identifier: GPL-3.0-or-later
//! The C++/CX runtime (`vccorlib140_app.dll`): what code built with `/ZW`
//! calls for `ref new`, `Platform::Object`, `Platform::Exception^` and
//! activation.
//!
//! - **Objects** (`ref new`) come from `Heap::Allocate(offset, size)`: the
//!   object plus a 32-byte *control block* holding the strong and weak
//!   reference counts (it doubles as the object's `IWeakReference`). The
//!   object stores a pointer to its block at `offset`. Small objects share
//!   one allocation with their block.
//! - **Exceptions** are `Platform::Exception` objects (120 bytes) thrown *by
//!   pointer* through the C++ exception machinery, so `catch
//!   (Platform::Exception^ e)` works like any C++ catch. The `ThrowInfo`
//!   tables for the exceptions we raise live in a small executable block of
//!   our own whose address serves as their image base.
//! - **Activation** (`GetActivationFactoryByPCWSTR`, `RoGetActivationFactory`)
//!   reports the requested class; no WinRT classes are provided yet.
//!
//! Layouts follow Wine's vccorlib140 (LGPL-2.1+) as a behavioral reference;
//! no code is copied from it.

#![allow(clippy::missing_safety_doc, clippy::upper_case_acronyms)]

use std::collections::HashSet;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::seh::Context;
use crate::ExportAddr;

type HRESULT = i32;

const S_OK: HRESULT = 0;
const E_FAIL: HRESULT = 0x8000_4005u32 as i32;
const E_NOINTERFACE: HRESULT = 0x8000_4002u32 as i32;
const E_NOTIMPL: HRESULT = 0x8000_4001u32 as i32;
const E_OUTOFMEMORY: HRESULT = 0x8007_000Eu32 as i32;
const E_POINTER: HRESULT = 0x8000_4003u32 as i32;
const REGDB_E_CLASSNOTREG: HRESULT = 0x8004_0154u32 as i32;
const RPC_E_DISCONNECTED: HRESULT = 0x8001_0108u32 as i32;

mod libc {
    use std::ffi::c_void;
    extern "C" {
        pub fn calloc(n: usize, size: usize) -> *mut c_void;
        pub fn free(p: *mut c_void);
    }
}

unsafe fn calloc(n: usize, size: usize) -> *mut u8 {
    libc::calloc(n, size) as *mut u8
}

unsafe fn free(p: *mut u8) {
    libc::free(p as *mut _)
}

macro_rules! raise_stubs {
    ($($sym:ident = $hr:literal),* $(,)?) => {
        $(
            // `mov ecx, hr; jmp` keeps the guest's return address on top of
            // the stack, so the raise is captured at the guest call site.
            std::arch::global_asm!(
                ".text",
                concat!(".globl ", stringify!($sym)),
                ".p2align 4",
                concat!(stringify!($sym), ":"),
                concat!("mov ecx, ", stringify!($hr)),
                "jmp hematite_CxRaise",
            );
        )*
        extern "C" {
            $(fn $sym();)*
        }
    };
}

raise_stubs!(
    hematite_cx_access_denied = 0x80070005,
    hematite_cx_changed_state = 0x8000000C,
    hematite_cx_class_not_registered = 0x80040154,
    hematite_cx_disconnected = 0x80010108,
    hematite_cx_failure = 0x80004005,
    hematite_cx_invalid_argument = 0x80070057,
    hematite_cx_invalid_cast = 0x80004002,
    hematite_cx_not_implemented = 0x80004001,
    hematite_cx_null_reference = 0x80004003,
    hematite_cx_object_disposed = 0x80000013,
    hematite_cx_operation_canceled = 0x80004004,
    hematite_cx_out_of_bounds = 0x8000000B,
    hematite_cx_out_of_memory = 0x8007000E,
    hematite_cx_wrong_thread = 0x8001010E,
);

/// The named exception classes and the HRESULT each stands for; anything
/// else is a `COMException`.
const KINDS: [(&str, u32); 14] = [
    ("AccessDenied", 0x80070005),
    ("ChangedState", 0x8000000C),
    ("ClassNotRegistered", 0x80040154),
    ("Disconnected", 0x80010108),
    ("Failure", 0x80004005),
    ("InvalidArgument", 0x80070057),
    ("InvalidCast", 0x80004002),
    ("NotImplemented", 0x80004001),
    ("NullReference", 0x80004003),
    ("ObjectDisposed", 0x80000013),
    ("OperationCanceled", 0x80004004),
    ("OutOfBounds", 0x8000000B),
    ("OutOfMemory", 0x8007000E),
    ("WrongThread", 0x8001010E),
];

fn kind_index(hr: HRESULT) -> Option<usize> {
    KINDS.iter().position(|k| k.1 as i32 == hr)
}

fn class_name(hr: HRESULT) -> String {
    match kind_index(hr) {
        Some(i) => format!("Platform.{}Exception", KINDS[i].0),
        None => "Platform.COMException".into(),
    }
}

pub fn resolve(name: &str) -> Option<ExportAddr> {
    let f: usize = match name {
        "?Allocate@Heap@Details@Platform@@SAPEAX_K0@Z" => heap_allocate as *const () as usize,
        "?Allocate@Heap@Details@Platform@@SAPEAX_K@Z" => heap_allocate_plain as *const () as usize,
        "?AllocateException@Heap@Details@Platform@@SAPEAX_K0@Z" => heap_allocate_exception as *const () as usize,
        "?AllocateException@Heap@Details@Platform@@SAPEAX_K@Z" => heap_allocate_exception_plain as *const () as usize,
        "?Free@Heap@Details@Platform@@SAXPEAX@Z" | "?AlignedFree@Heap@Details@Platform@@SAXPEAX@Z" => {
            heap_free as *const () as usize
        }
        "?FreeException@Heap@Details@Platform@@SAXPEAX@Z" => heap_free_exception as *const () as usize,
        "?ReleaseTarget@ControlBlock@Details@Platform@@AEAAXXZ" => release_target as *const () as usize,
        "??0Object@Platform@@QE$AAA@XZ" => object_ctor as *const () as usize,
        "??0Delegate@Platform@@QE$AAA@XZ" => delegate_ctor as *const () as usize,
        "??0DisconnectedException@Platform@@QE$AAA@XZ" => disconnected_ctor as *const () as usize,
        "?ReCreateException@Exception@Platform@@SAPE$AAV12@H@Z" => recreate_exception as *const () as usize,
        "?__abi_translateCurrentException@@YAJ_N@Z" => translate_current_exception as *const () as usize,
        "?__abi_cast_Object_to_String@__abi_details@@YAPE$AAVString@Platform@@_NPE$AAVObject@3@@Z" => {
            cast_object_to_string as *const () as usize
        }
        "?GetIBoxArrayVtable@Details@Platform@@YAPEAXPEAX@Z" => get_ibox_array_vtable as *const () as usize,
        "?GetActivationFactoryByPCWSTR@@YAJPEAXAEAVGuid@Platform@@PEAPEAX@Z" => {
            get_activation_factory_by_pcwstr as *const () as usize
        }
        "?GetIidsFn@@YAJHPEAKPEBU__s_GUID@@PEAPEAVGuid@Platform@@@Z" => get_iids_fn as *const () as usize,
        "?get@Right@Rect@Foundation@Windows@@QEAAMXZ" => rect_right as *const () as usize,
        "?get@Bottom@Rect@Foundation@Windows@@QEAAMXZ" => rect_bottom as *const () as usize,
        "?__abi_WinRTraiseCOMException@@YAXJ@Z" => crate::seh::cx_raise_export(),
        "?__abi_WinRTraiseAccessDeniedException@@YAXXZ" => hematite_cx_access_denied as *const () as usize,
        "?__abi_WinRTraiseChangedStateException@@YAXXZ" => hematite_cx_changed_state as *const () as usize,
        "?__abi_WinRTraiseClassNotRegisteredException@@YAXXZ" => hematite_cx_class_not_registered as *const () as usize,
        "?__abi_WinRTraiseDisconnectedException@@YAXXZ" => hematite_cx_disconnected as *const () as usize,
        "?__abi_WinRTraiseFailureException@@YAXXZ" => hematite_cx_failure as *const () as usize,
        "?__abi_WinRTraiseInvalidArgumentException@@YAXXZ" => hematite_cx_invalid_argument as *const () as usize,
        "?__abi_WinRTraiseInvalidCastException@@YAXXZ" => hematite_cx_invalid_cast as *const () as usize,
        "?__abi_WinRTraiseNotImplementedException@@YAXXZ" => hematite_cx_not_implemented as *const () as usize,
        "?__abi_WinRTraiseNullReferenceException@@YAXXZ" => hematite_cx_null_reference as *const () as usize,
        "?__abi_WinRTraiseObjectDisposedException@@YAXXZ" => hematite_cx_object_disposed as *const () as usize,
        "?__abi_WinRTraiseOperationCanceledException@@YAXXZ" => hematite_cx_operation_canceled as *const () as usize,
        "?__abi_WinRTraiseOutOfBoundsException@@YAXXZ" => hematite_cx_out_of_bounds as *const () as usize,
        "?__abi_WinRTraiseOutOfMemoryException@@YAXXZ" => hematite_cx_out_of_memory as *const () as usize,
        "?__abi_WinRTraiseWrongThreadException@@YAXXZ" => hematite_cx_wrong_thread as *const () as usize,
        _ => return None,
    };
    Some(f)
}

/// Print `what` once per process (for "not provided yet" diagnostics).
fn note_once(what: String) {
    static SEEN: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if seen.get_or_insert_with(HashSet::new).insert(what.clone()) {
        eprintln!("hematite: {what}");
    }
}

// ------------------------------------------------------------------ GUIDs

type Guid = [u8; 16];

const fn guid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> Guid {
    let a = d1.to_le_bytes();
    let b = d2.to_le_bytes();
    let c = d3.to_le_bytes();
    [
        a[0], a[1], a[2], a[3], b[0], b[1], c[0], c[1], d4[0], d4[1], d4[2], d4[3], d4[4], d4[5], d4[6], d4[7],
    ]
}

const IID_IUNKNOWN: Guid = guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_IINSPECTABLE: Guid = guid(
    0xaf86e2e0,
    0xb12d,
    0x4c6a,
    [0x9c, 0x5a, 0xd7, 0xaa, 0x65, 0x10, 0x1e, 0x90],
);
const IID_IAGILEOBJECT: Guid = guid(
    0x94ea2b94,
    0xe9cc,
    0x49e0,
    [0xc0, 0xff, 0xee, 0x64, 0xca, 0x8f, 0x5b, 0x90],
);
const IID_IWEAKREFERENCE: Guid = guid(0x00000037, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_ISTRINGABLE: Guid = guid(
    0x96369f54,
    0x8eb6,
    0x48f0,
    [0xab, 0xce, 0xc1, 0xb2, 0x11, 0xe6, 0x27, 0xc3],
);
const IID_IPRINTABLE: Guid = guid(
    0xde0cbaeb,
    0x8065,
    0x4a45,
    [0x96, 0xb1, 0xc9, 0xd4, 0x43, 0xf9, 0xba, 0xb3],
);
const IID_ICLOSABLE: Guid = guid(
    0x30d5a829,
    0x7fa4,
    0x4026,
    [0x83, 0xbb, 0xd7, 0x5b, 0xae, 0x4e, 0xa9, 0x9e],
);
const IID_IPROPERTYVALUE: Guid = guid(
    0x4bd682dd,
    0x7554,
    0x40e9,
    [0x9a, 0x9b, 0x82, 0x65, 0x4e, 0xde, 0x7e, 0x62],
);

unsafe fn read_guid(p: *const u8) -> Guid {
    let mut g = [0u8; 16];
    std::ptr::copy_nonoverlapping(p, g.as_mut_ptr(), 16);
    g
}

fn format_guid(g: &Guid) -> String {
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

/// Call method `index` of the COM interface `p`.
unsafe fn method(p: u64, index: usize) -> usize {
    *((*(p as *const u64)) as *const usize).add(index)
}

unsafe fn com_release(p: u64) {
    let release: unsafe extern "win64" fn(u64) -> u32 = std::mem::transmute(method(p, 2));
    release(p);
}

/// A vtable built at run time; `slots[0]` is the RTTI locator slot, the
/// vtable pointer is `&slots[1]`.
fn vtable(locator: usize, methods: &[usize]) -> usize {
    let mut v = Vec::with_capacity(methods.len() + 1);
    v.push(locator);
    v.extend_from_slice(methods);
    Box::leak(v.into_boxed_slice()).as_ptr() as usize + 8
}

// ------------------------------------------------------------------ control block / heap

/// `Platform::Details::ControlBlock` (32 bytes): reference counts of a
/// `ref class` object, and its `IWeakReference`.
#[repr(C)]
struct ControlBlock {
    vtbl: usize,
    weak: AtomicI32,
    strong: AtomicI32,
    object: AtomicU64,
    is_inline: bool,
    unknown: bool,
    is_exception: bool,
    _pad: [u8; 5],
}

const _: () = assert!(std::mem::size_of::<ControlBlock>() == 32);

/// Objects up to this size share one allocation with their control block.
const INLINE_MAX: usize = 128;

fn weak_reference_vtable() -> usize {
    static V: OnceLock<usize> = OnceLock::new();
    *V.get_or_init(|| {
        vtable(
            0,
            &[
                weak_query_interface as *const () as usize,
                weak_add_ref as *const () as usize,
                weak_release as *const () as usize,
                weak_resolve as *const () as usize,
            ],
        )
    })
}

unsafe fn init_block(block: *mut ControlBlock, object: u64, is_inline: bool, is_exception: bool) {
    block.write(ControlBlock {
        vtbl: weak_reference_vtable(),
        weak: AtomicI32::new(1),
        strong: AtomicI32::new(1),
        object: AtomicU64::new(object),
        is_inline,
        unknown: false,
        is_exception,
        _pad: [0; 5],
    });
}

fn out_of_memory() -> ! {
    eprintln!("hematite: C++/CX allocation failed");
    crate::crt::stdio::flush_all();
    std::process::exit(3)
}

/// `Heap::Allocate(offset, size)`: a `ref class` object with its control
/// block pointer stored at `offset`.
unsafe extern "win64" fn heap_allocate(offset: usize, size: usize) -> u64 {
    let (block, object, is_inline) = if size <= INLINE_MAX {
        let base = calloc(1, 32 + size);
        if base.is_null() {
            out_of_memory();
        }
        (base as *mut ControlBlock, base.add(32), true)
    } else {
        let block = calloc(1, 32);
        let object = calloc(1, size);
        if block.is_null() || object.is_null() {
            out_of_memory();
        }
        (block as *mut ControlBlock, object, false)
    };
    init_block(block, object as u64, is_inline, false);
    *(object.add(offset) as *mut u64) = block as u64;
    object as u64
}

unsafe extern "win64" fn heap_allocate_plain(size: usize) -> u64 {
    let p = calloc(1, size.max(1));
    if p.is_null() {
        out_of_memory();
    }
    p as u64
}

/// Exceptions carry a 16-byte prefix: an unused word, then a pointer to the
/// exception's inner data.
unsafe extern "win64" fn heap_allocate_exception_plain(size: usize) -> u64 {
    let base = calloc(1, 16 + size);
    if base.is_null() {
        out_of_memory();
    }
    base as u64 + 16
}

unsafe extern "win64" fn heap_allocate_exception(offset: usize, size: usize) -> u64 {
    let block = calloc(1, 32) as *mut ControlBlock;
    if block.is_null() {
        out_of_memory();
    }
    let object = heap_allocate_exception_plain(size);
    init_block(block, object, false, true);
    *((object + offset as u64) as *mut u64) = block as u64;
    object
}

unsafe extern "win64" fn heap_free(p: *mut u8) {
    free(p)
}

unsafe extern "win64" fn heap_free_exception(p: *mut u8) {
    if !p.is_null() {
        free(p.sub(16))
    }
}

/// `ControlBlock::ReleaseTarget`: called once the strong count is gone;
/// frees a separately allocated object (inline ones go with the block).
unsafe extern "win64" fn release_target(block: *mut ControlBlock) {
    let b = &*block;
    if b.is_inline || b.strong.load(Ordering::Acquire) >= 0 {
        return;
    }
    let object = b.object.swap(0, Ordering::AcqRel);
    if object != 0 {
        if b.is_exception {
            heap_free_exception(object as *mut u8);
        } else {
            free(object as *mut u8);
        }
    }
}

unsafe extern "win64" fn weak_query_interface(this: *mut ControlBlock, iid: *const u8, out: *mut u64) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    let g = read_guid(iid);
    if g == IID_IUNKNOWN || g == IID_IWEAKREFERENCE {
        weak_add_ref(this);
        *out = this as u64;
        S_OK
    } else {
        *out = 0;
        E_NOINTERFACE
    }
}

unsafe extern "win64" fn weak_add_ref(this: *mut ControlBlock) -> u32 {
    ((*this).weak.fetch_add(1, Ordering::AcqRel) + 1) as u32
}

unsafe extern "win64" fn weak_release(this: *mut ControlBlock) -> u32 {
    let n = (*this).weak.fetch_sub(1, Ordering::AcqRel) - 1;
    if n == 0 {
        free(this as *mut u8);
    }
    n.max(0) as u32
}

/// `IWeakReference::Resolve`: a strong reference if the object is alive.
unsafe extern "win64" fn weak_resolve(this: *mut ControlBlock, iid: *const u8, out: *mut u64) -> HRESULT {
    let b = &*this;
    let mut n = b.strong.load(Ordering::Acquire);
    loop {
        if n <= 0 {
            if !out.is_null() {
                *out = 0;
            }
            return S_OK;
        }
        match b.strong.compare_exchange(n, n + 1, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => break,
            Err(now) => n = now,
        }
    }
    let object = b.object.load(Ordering::Acquire);
    let qi: unsafe extern "win64" fn(u64, *const u8, *mut u64) -> HRESULT = std::mem::transmute(method(object, 0));
    let hr = qi(object, iid, out);
    com_release(object);
    hr
}

// ------------------------------------------------------------------ Object / Delegate

unsafe extern "win64" fn pure_call() -> ! {
    eprintln!("hematite: guest called a pure virtual method of Platform::Object");
    crate::crt::stdio::flush_all();
    std::process::exit(3)
}

fn pure_vtable() -> usize {
    let p = pure_call as *const () as usize;
    vtable(0, &[p; 6])
}

/// `Platform::Object::Object()`: the base constructor of every ref class
/// (derived constructors then install their own vtables).
unsafe extern "win64" fn object_ctor(this: *mut u64) -> *mut u64 {
    static V: OnceLock<usize> = OnceLock::new();
    *this = *V.get_or_init(pure_vtable) as u64;
    this
}

unsafe extern "win64" fn delegate_ctor(this: *mut u64) -> *mut u64 {
    static V: OnceLock<usize> = OnceLock::new();
    *this = *V.get_or_init(pure_vtable) as u64;
    this
}

// ------------------------------------------------------------------ Platform::Exception

/// Offsets in a `Platform::Exception` (120 bytes): four interface vtables,
/// the inner data, then the control block and marshaler.
mod exc {
    pub const PRINTABLE: u64 = 8;
    pub const EQUATABLE: u64 = 16;
    pub const CLOSABLE: u64 = 24;
    pub const INNER: u64 = 32;
    pub const HRESULT: u64 = 64;
    pub const EXCEPTION_TYPE: u64 = 80;
    pub const UNKNOWN3: u64 = 88;
    pub const SET_INFO: u64 = 96;
    pub const CONTROL_BLOCK: u64 = 104;
    pub const MARSHAL: u64 = 112;
    pub const SIZE: usize = 120;
}

struct ExceptionVtables {
    inspectable: usize,
    printable: usize,
    closable: usize,
}

fn exception_vtables() -> &'static ExceptionVtables {
    static V: OnceLock<ExceptionVtables> = OnceLock::new();
    V.get_or_init(|| {
        macro_rules! iinspectable {
            ($off:literal) => {
                [
                    ex_qi::<$off> as *const () as usize,
                    ex_add_ref::<$off> as *const () as usize,
                    ex_release::<$off> as *const () as usize,
                    ex_get_iids::<$off> as *const () as usize,
                    ex_class_name::<$off> as *const () as usize,
                    ex_trust_level as *const () as usize,
                ]
            };
        }
        let common = |off: u64| -> [usize; 6] {
            match off {
                0 => iinspectable!(0),
                exc::PRINTABLE => iinspectable!(8),
                _ => iinspectable!(24),
            }
        };
        let mut printable = common(exc::PRINTABLE).to_vec();
        printable.push(ex_to_string as *const () as usize);
        let mut closable = common(exc::CLOSABLE).to_vec();
        closable.push(ex_close as *const () as usize);
        ExceptionVtables {
            inspectable: vtable(0, &common(0)),
            printable: vtable(0, &printable),
            closable: vtable(0, &closable),
        }
    })
}

unsafe fn exception_block(this: u64) -> *mut ControlBlock {
    *((this + exc::CONTROL_BLOCK) as *const u64) as *mut ControlBlock
}

extern "win64" fn set_exception_info(_inner: usize) {}

/// Construct a `Platform::Exception` for `hr` at `this` (allocated by
/// `AllocateException` with its control block at `CONTROL_BLOCK`).
unsafe fn exception_init(this: u64, hr: HRESULT) {
    let v = exception_vtables();
    let w = |off: u64, val: u64| *((this + off) as *mut u64) = val;
    w(0, v.inspectable as u64);
    w(exc::PRINTABLE, v.printable as u64);
    w(exc::EQUATABLE, 0);
    w(exc::CLOSABLE, v.closable as u64);
    std::ptr::write_bytes(
        (this + exc::INNER) as *mut u8,
        0,
        (exc::CONTROL_BLOCK - exc::INNER) as usize,
    );
    *((this + exc::HRESULT) as *mut i32) = hr;
    w(exc::EXCEPTION_TYPE, throw_info(hr).0);
    *((this + exc::UNKNOWN3) as *mut u32) = 64;
    w(exc::SET_INFO, set_exception_info as *const () as u64);
    w(exc::MARSHAL, u64::MAX);
    // The allocation prefix points at the inner data.
    *((this - 8) as *mut u64) = this + exc::INNER;
}

/// A new `Platform::Exception^` for `hr` holding one reference.
pub(crate) fn create_exception(hr: HRESULT) -> u64 {
    unsafe {
        let this = heap_allocate_exception(exc::CONTROL_BLOCK as usize, exc::SIZE);
        exception_init(this, hr);
        this
    }
}

unsafe extern "win64" fn ex_qi<const OFF: u64>(iface: u64, iid: *const u8, out: *mut u64) -> HRESULT {
    let this = iface - OFF;
    if out.is_null() {
        return E_POINTER;
    }
    let g = read_guid(iid);
    let result = if g == IID_IUNKNOWN || g == IID_IINSPECTABLE || g == IID_IAGILEOBJECT {
        this
    } else if g == IID_IPRINTABLE || g == IID_ISTRINGABLE {
        this + exc::PRINTABLE
    } else if g == IID_ICLOSABLE {
        this + exc::CLOSABLE
    } else {
        *out = 0;
        return E_NOINTERFACE;
    };
    ex_add_ref::<0>(this);
    *out = result;
    S_OK
}

unsafe extern "win64" fn ex_add_ref<const OFF: u64>(iface: u64) -> u32 {
    let b = &*exception_block(iface - OFF);
    (b.strong.fetch_add(1, Ordering::AcqRel) + 1) as u32
}

unsafe extern "win64" fn ex_release<const OFF: u64>(iface: u64) -> u32 {
    let this = iface - OFF;
    let block = exception_block(this);
    let n = (*block).strong.fetch_sub(1, Ordering::AcqRel) - 1;
    if n == 0 {
        (*block).strong.store(-1, Ordering::Release);
        (*block).object.store(0, Ordering::Release);
        weak_release(block);
        heap_free_exception(this as *mut u8);
    }
    n.max(0) as u32
}

unsafe extern "win64" fn ex_get_iids<const OFF: u64>(_iface: u64, count: *mut u32, iids: *mut u64) -> HRESULT {
    if !count.is_null() {
        *count = 0;
    }
    if !iids.is_null() {
        *iids = 0;
    }
    S_OK
}

unsafe extern "win64" fn ex_class_name<const OFF: u64>(iface: u64, out: *mut usize) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    let hr = *((iface - OFF + exc::HRESULT) as *const i32);
    *out = crate::winrt::new_hstring(&class_name(hr));
    S_OK
}

extern "win64" fn ex_trust_level(_iface: u64, _out: *mut i32) -> HRESULT {
    E_NOTIMPL
}

/// `IStringable::ToString` / `IPrintable`: the exception's message.
unsafe extern "win64" fn ex_to_string(iface: u64, out: *mut usize) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    let hr = *((iface - exc::PRINTABLE + exc::HRESULT) as *const i32);
    *out = crate::winrt::new_hstring(&format!("{} (HRESULT {:#010x})", class_name(hr), hr as u32));
    S_OK
}

extern "win64" fn ex_close(_iface: u64) -> HRESULT {
    S_OK
}

/// `Platform::DisconnectedException::DisconnectedException()`.
unsafe extern "win64" fn disconnected_ctor(this: u64) -> u64 {
    exception_init(this, RPC_E_DISCONNECTED);
    this
}

/// `Platform::Exception::ReCreateException(int)`.
extern "win64" fn recreate_exception(hr: HRESULT) -> u64 {
    create_exception(hr)
}

// ------------------------------------------------------------------ throwing

/// Our `ThrowInfo` tables live in one executable block whose address is
/// their "image base" (their fields are 32-bit offsets from it).
struct ThrowTables {
    base: u64,
    /// ThrowInfo address per `KINDS` entry, then COMException last.
    infos: Vec<u64>,
}

struct Blob {
    base: *mut u8,
    used: usize,
}

impl Blob {
    unsafe fn push(&mut self, bytes: &[u8], align: usize) -> u32 {
        self.used = self.used.next_multiple_of(align);
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.base.add(self.used), bytes.len());
        let rva = self.used as u32;
        self.used += bytes.len();
        rva
    }
    unsafe fn type_descriptor(&mut self, name: &str) -> u32 {
        let mut b = vec![0u8; 16];
        b.extend_from_slice(name.as_bytes());
        b.push(0);
        self.push(&b, 8)
    }
    /// A CatchableType for a pointer/handle at `offset` into the object.
    unsafe fn catchable(&mut self, type_rva: u32, offset: i32, handle: bool) -> u32 {
        let props: u32 = 1 | if handle { 8 } else { 0 }; // simple type (| WinRT handle)
        let mut b = Vec::new();
        for v in [props as i32, type_rva as i32, offset, -1, 0, 8, 0] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        self.push(&b, 4)
    }
}

/// The thrown value is a `Platform::Exception*`; destroying it drops the
/// reference the throw held.
unsafe extern "win64" fn release_thrown(slot: *const u64) {
    let p = *slot;
    if p != 0 {
        com_release(p);
    }
}

fn throw_tables() -> &'static ThrowTables {
    static T: OnceLock<ThrowTables> = OnceLock::new();
    T.get_or_init(|| unsafe {
        const SIZE: usize = 0x4000;
        let base = crate::sys::mmap(
            std::ptr::null_mut(),
            SIZE,
            crate::sys::PROT_READ | crate::sys::PROT_WRITE | crate::sys::PROT_EXEC,
            crate::sys::MAP_PRIVATE | crate::sys::MAP_ANONYMOUS,
            -1,
            0,
        );
        if base == crate::sys::MAP_FAILED {
            out_of_memory();
        }
        let mut blob = Blob {
            base: base as *mut u8,
            used: 0,
        };
        // Destructor trampoline: mov rax, imm64; jmp rax.
        let mut code = vec![0x48, 0xb8];
        code.extend_from_slice(&(release_thrown as *const () as u64).to_le_bytes());
        code.extend_from_slice(&[0xff, 0xe0]);
        let dtor = blob.push(&code, 16);

        // Bases every Platform exception can be caught as.
        let com = blob.type_descriptor(".PE$AAVCOMException@Platform@@");
        let exception = blob.type_descriptor(".PE$AAVException@Platform@@");
        let object = blob.type_descriptor(".PE$AAVObject@Platform@@");
        let printable = blob.type_descriptor(".PE$AAUIPrintable@Details@Platform@@");
        let disposable = blob.type_descriptor(".PE$AAUIDisposable@Platform@@");
        let void_ptr = blob.type_descriptor(".PEAX");
        let common = [
            blob.catchable(com, 0, true),
            blob.catchable(exception, 0, true),
            blob.catchable(object, 0, true),
            blob.catchable(printable, exc::PRINTABLE as i32, true),
            blob.catchable(disposable, exc::CLOSABLE as i32, true),
            blob.catchable(void_ptr, 0, false),
        ];

        let mut infos = Vec::new();
        let mut throw_info = |blob: &mut Blob, list: &[u32]| {
            let mut arr = (list.len() as u32).to_le_bytes().to_vec();
            for rva in list {
                arr.extend_from_slice(&rva.to_le_bytes());
            }
            let arr = blob.push(&arr, 4);
            let mut ti = Vec::new();
            for v in [crate::cxx::TI_WINRT, dtor, 0, arr] {
                ti.extend_from_slice(&v.to_le_bytes());
            }
            infos.push(base as u64 + blob.push(&ti, 4) as u64);
        };
        for (name, _) in KINDS {
            let own = blob.type_descriptor(&format!(".PE$AAV{name}Exception@Platform@@"));
            let own = blob.catchable(own, 0, true);
            let mut list = vec![own];
            list.extend_from_slice(&common);
            throw_info(&mut blob, &list);
        }
        throw_info(&mut blob, &common);
        assert!(blob.used <= SIZE);
        ThrowTables {
            base: base as u64,
            infos,
        }
    })
}

/// The ThrowInfo for `hr`'s exception class, and its base.
fn throw_info(hr: HRESULT) -> (u64, u64) {
    let t = throw_tables();
    let i = kind_index(hr).unwrap_or(KINDS.len());
    (t.infos[i], t.base)
}

/// Behind `__abi_WinRTraise*Exception` (via the capturing thunk): throw a
/// new `Platform::Exception^` for `hr`.
pub(crate) unsafe extern "win64" fn raise_hresult(hr: u64, _rdx: u64, _r8: u64, _r9: u64, ctx: *mut Context) -> ! {
    let hr = hr as u32 as i32;
    let slot: u64 = create_exception(hr);
    let (info, base) = throw_info(hr);
    crate::cxx::raise_with_base(std::ptr::addr_of!(slot) as u64, info, base, &mut *ctx)
}

/// `__abi_translateCurrentException(bool)`: the HRESULT of the exception
/// being handled (code generated for WinRT method boundaries).
unsafe extern "win64" fn translate_current_exception(_unused: bool) -> HRESULT {
    let Some(params) = crate::cxx::current_exception_params() else {
        return E_FAIL;
    };
    if crate::cxx::throw_attributes(&params) & crate::cxx::TI_WINRT == 0 || params[1] == 0 {
        return E_FAIL;
    }
    let exception = *(params[1] as *const u64);
    if exception == 0 {
        return E_FAIL;
    }
    *((exception + exc::HRESULT) as *const i32)
}

// ------------------------------------------------------------------ casts, activation, misc

/// `__abi_cast_Object_to_String(bool, Object^)`: unbox a string.
unsafe extern "win64" fn cast_object_to_string(_throw: bool, object: u64) -> usize {
    if object == 0 {
        return 0;
    }
    let qi: unsafe extern "win64" fn(u64, *const u8, *mut u64) -> HRESULT = std::mem::transmute(method(object, 0));
    let mut value = 0u64;
    if qi(object, IID_IPROPERTYVALUE.as_ptr(), &mut value) >= 0 && value != 0 {
        // IPropertyValue::GetString is method 19.
        let get_string: unsafe extern "win64" fn(u64, *mut usize) -> HRESULT = std::mem::transmute(method(value, 19));
        let mut s = 0usize;
        let hr = get_string(value, &mut s);
        com_release(value);
        if hr >= 0 {
            return s;
        }
    }
    note_once("Object-to-String cast of a non-string object (returning null)".into());
    0
}

unsafe extern "win64" fn get_ibox_array_vtable(_p: usize) -> usize {
    note_once("Platform::Details::GetIBoxArrayVtable is not implemented yet".into());
    0
}

/// Look up a WinRT activation factory. None are provided yet; each class a
/// title asks for is reported once.
unsafe fn activation_factory(name: &str, iid: *const u8, out: *mut u64) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 0;
    if let Some(factory) = crate::com::activation_factory(name) {
        let hr = if iid.is_null() {
            E_POINTER
        } else {
            crate::com::query(factory, &read_guid(iid), out)
        };
        crate::com::release(factory);
        return hr;
    }
    let iid = if iid.is_null() {
        String::new()
    } else {
        format_guid(&read_guid(iid))
    };
    note_once(format!("WinRT class not available yet: {name} (interface {{{iid}}})"));
    REGDB_E_CLASSNOTREG
}

/// `GetActivationFactoryByPCWSTR(const wchar_t*, Guid&, void**)`.
unsafe extern "win64" fn get_activation_factory_by_pcwstr(name: *const u16, iid: *const u8, out: *mut u64) -> HRESULT {
    let name = if name.is_null() {
        String::new()
    } else {
        crate::crt::stdio::wstr(name)
    };
    activation_factory(&name, iid, out)
}

/// `RoGetActivationFactory(HSTRING, REFIID, void**)`.
unsafe extern "win64" fn ro_get_activation_factory(name: usize, iid: *const u8, out: *mut u64) -> HRESULT {
    activation_factory(&crate::winrt::hstring_to_string(name), iid, out)
}

pub(crate) fn ro_get_activation_factory_export() -> usize {
    ro_get_activation_factory as *const () as usize
}

/// `GetIidsFn(count, &copied, src, &dest)`: copy an IID list into
/// CoTaskMem memory (for `IInspectable::GetIids`).
unsafe extern "win64" fn get_iids_fn(count: i32, copied: *mut u32, src: *const u8, dest: *mut *mut u8) -> HRESULT {
    let n = count.max(0) as usize;
    let p = crate::system::co_task_mem_alloc(n * 16) as *mut u8;
    if p.is_null() {
        if !copied.is_null() {
            *copied = 0;
        }
        return E_OUTOFMEMORY;
    }
    if n > 0 {
        std::ptr::copy_nonoverlapping(src, p, n * 16);
    }
    *dest = p;
    if !copied.is_null() {
        *copied = n as u32;
    }
    S_OK
}

/// `Windows::Foundation::Rect { X, Y, Width, Height }` edge getters.
unsafe extern "win64" fn rect_right(rect: *const f32) -> f32 {
    *rect + *rect.add(2)
}

unsafe extern "win64" fn rect_bottom(rect: *const f32) -> f32 {
    *rect.add(1) + *rect.add(3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocate_places_the_control_block() {
        unsafe {
            for size in [48usize, 4096] {
                let obj = heap_allocate(16, size);
                let block = *((obj + 16) as *const u64) as *mut ControlBlock;
                let b = &*block;
                assert_eq!(b.object.load(Ordering::Relaxed), obj);
                assert_eq!(
                    (b.strong.load(Ordering::Relaxed), b.weak.load(Ordering::Relaxed)),
                    (1, 1)
                );
                assert_eq!(b.is_inline, size <= INLINE_MAX);
                if b.is_inline {
                    assert_eq!(obj, block as u64 + 32, "small objects follow their block");
                }
                // Strong count gone: ReleaseTarget frees out-of-line objects.
                b.strong.store(-1, Ordering::Relaxed);
                release_target(block);
                assert_eq!(b.object.load(Ordering::Relaxed), if b.is_inline { obj } else { 0 });
                weak_release(block);
            }
        }
    }

    #[test]
    fn exceptions_report_class_and_hresult() {
        unsafe {
            let e = create_exception(0x80070057u32 as i32);
            assert_eq!(*((e + exc::HRESULT) as *const u32), 0x80070057);
            let mut name = 0usize;
            assert_eq!(ex_class_name::<0>(e, &mut name), S_OK);
            assert_eq!(
                crate::winrt::hstring_to_string(name),
                "Platform.InvalidArgumentException"
            );
            // QI for IStringable lands on the printable interface and adds a reference.
            let mut s = 0u64;
            assert_eq!(ex_qi::<0>(e, IID_ISTRINGABLE.as_ptr(), &mut s), S_OK);
            assert_eq!(s, e + exc::PRINTABLE);
            assert_eq!(ex_release::<8>(s), 1);
            let mut other = 0u64;
            assert_eq!(ex_qi::<0>(e, IID_IPROPERTYVALUE.as_ptr(), &mut other), E_NOINTERFACE);
            assert_eq!(ex_release::<0>(e), 0);
            assert_eq!(class_name(0x12345678), "Platform.COMException");
        }
    }

    #[test]
    fn rect_edges_and_iids() {
        unsafe {
            let r = [10.0f32, 20.0, 30.0, 40.0];
            assert_eq!(rect_right(r.as_ptr()), 40.0);
            assert_eq!(rect_bottom(r.as_ptr()), 60.0);
            let src = [IID_ICLOSABLE, IID_IINSPECTABLE];
            let (mut n, mut out) = (0u32, std::ptr::null_mut());
            assert_eq!(get_iids_fn(2, &mut n, src.as_ptr() as *const u8, &mut out), S_OK);
            assert_eq!(n, 2);
            assert_eq!(read_guid(out.add(16)), IID_IINSPECTABLE);
        }
        assert_eq!(format_guid(&IID_IINSPECTABLE), "af86e2e0-b12d-4c6a-9c5a-d7aa65101e90");
    }
}
