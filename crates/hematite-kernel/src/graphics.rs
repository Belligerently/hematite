// SPDX-License-Identifier: GPL-3.0-or-later
//! Direct3D entry points before Direct3D exists.
//!
//! Hematite has no Direct3D yet (GL ES titles render through `gles.rs`).
//! DXGI hands out a factory that lists **no adapters**, and creating a
//! D3D11 device or a swap chain reports "unsupported": what Windows says on
//! a machine without a usable GPU, which titles are written to handle.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;

use crate::com::{guid, read_guid, Guid};
use crate::ExportAddr;

const S_OK: i32 = 0;
const E_NOINTERFACE: i32 = 0x8000_4002u32 as i32;
const E_NOTIMPL: i32 = 0x8000_4001u32 as i32;
const E_POINTER: i32 = 0x8000_4003u32 as i32;
const DXGI_ERROR_NOT_FOUND: i32 = 0x887A_0002u32 as i32;
const DXGI_ERROR_UNSUPPORTED: i32 = 0x887A_0004u32 as i32;

const IID_IUNKNOWN: Guid = guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_IDXGIOBJECT: Guid = guid(
    0xaec22fb8,
    0x76f3,
    0x4639,
    [0x9b, 0xe0, 0x28, 0xeb, 0x43, 0xa6, 0x7a, 0x2e],
);
const IID_IDXGIFACTORY: Guid = guid(
    0x7b7166ec,
    0x21c7,
    0x44ae,
    [0xb2, 0x1a, 0xc9, 0xae, 0x32, 0x1a, 0xe3, 0x69],
);
const IID_IDXGIFACTORY1: Guid = guid(
    0x770aae78,
    0xf26f,
    0x4dba,
    [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87],
);
const IID_IDXGIFACTORY2: Guid = guid(
    0x50c83a1c,
    0xe072,
    0x4c48,
    [0x87, 0xb0, 0x36, 0x30, 0xfa, 0x36, 0xa6, 0xd0],
);

/// The factory interfaces we answer (all share one vtable, as in DXGI).
const FACTORY_IIDS: [Guid; 5] = [
    IID_IUNKNOWN,
    IID_IDXGIOBJECT,
    IID_IDXGIFACTORY,
    IID_IDXGIFACTORY1,
    IID_IDXGIFACTORY2,
];

pub fn resolve(name: &str) -> Option<ExportAddr> {
    let f: usize = match name {
        "CreateDXGIFactory" | "CreateDXGIFactory1" => create_dxgi_factory as *const () as usize,
        "CreateDXGIFactory2" => create_dxgi_factory2 as *const () as usize,
        "D3D11CreateDevice" => d3d11_create_device as *const () as usize,
        _ => return None,
    };
    Some(f)
}

fn note() {
    crate::com::note_once(
        "Direct3D isn't available yet: DXGI lists no adapters and D3D11 devices are unsupported".into(),
    );
}

// ------------------------------------------------------------------ DXGI factory

#[repr(C)]
struct Factory {
    vtbl: *const usize,
    refs: AtomicU32,
}

/// IUnknown, IDXGIObject, IDXGIFactory, IDXGIFactory1, IDXGIFactory2, in order.
fn factory_vtable() -> *const usize {
    static VTBL: OnceLock<Vec<usize>> = OnceLock::new();
    VTBL.get_or_init(|| {
        let p = |f: usize| f;
        vec![
            p(f_query_interface as *const () as usize),
            p(f_add_ref as *const () as usize),
            p(f_release as *const () as usize),
            // IDXGIObject
            p(f_set_private_data as *const () as usize),
            p(f_set_private_data_interface as *const () as usize),
            p(f_get_private_data as *const () as usize),
            p(f_get_parent as *const () as usize),
            // IDXGIFactory
            p(f_enum_adapters as *const () as usize),
            p(f_make_window_association as *const () as usize),
            p(f_get_window_association as *const () as usize),
            p(f_unsupported3 as *const () as usize), // CreateSwapChain
            p(f_unsupported2 as *const () as usize), // CreateSoftwareAdapter
            // IDXGIFactory1
            p(f_enum_adapters as *const () as usize), // EnumAdapters1
            p(f_true as *const () as usize),          // IsCurrent
            // IDXGIFactory2
            p(f_false as *const () as usize),        // IsWindowedStereoEnabled
            p(f_unsupported6 as *const () as usize), // CreateSwapChainForHwnd
            p(f_unsupported5 as *const () as usize), // CreateSwapChainForCoreWindow
            p(f_not_impl2 as *const () as usize),    // GetSharedResourceAdapterLuid
            p(f_not_impl3 as *const () as usize),    // RegisterStereoStatusWindow
            p(f_not_impl2 as *const () as usize),    // RegisterStereoStatusEvent
            p(f_void1 as *const () as usize),        // UnregisterStereoStatus
            p(f_not_impl3 as *const () as usize),    // RegisterOcclusionStatusWindow
            p(f_not_impl2 as *const () as usize),    // RegisterOcclusionStatusEvent
            p(f_void1 as *const () as usize),        // UnregisterOcclusionStatus
            p(f_unsupported4 as *const () as usize), // CreateSwapChainForComposition
        ]
    })
    .as_ptr()
}

unsafe extern "win64" fn f_query_interface(this: *mut Factory, iid: *const u8, out: *mut usize) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    if FACTORY_IIDS.contains(&read_guid(iid)) {
        f_add_ref(this);
        *out = this as usize;
        S_OK
    } else {
        *out = 0;
        E_NOINTERFACE
    }
}

unsafe extern "win64" fn f_add_ref(this: *mut Factory) -> u32 {
    (*this).refs.fetch_add(1, Ordering::AcqRel) + 1
}

unsafe extern "win64" fn f_release(this: *mut Factory) -> u32 {
    let n = (*this).refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if n == 0 {
        drop(Box::from_raw(this));
    }
    n
}

unsafe extern "win64" fn f_set_private_data(_this: usize, _guid: usize, _size: u32, _data: usize) -> i32 {
    S_OK
}

unsafe extern "win64" fn f_set_private_data_interface(_this: usize, _guid: usize, _unk: usize) -> i32 {
    S_OK
}

unsafe extern "win64" fn f_get_private_data(_this: usize, _guid: usize, _size: usize, _data: usize) -> i32 {
    DXGI_ERROR_NOT_FOUND
}

unsafe extern "win64" fn f_get_parent(_this: usize, _riid: usize, out: *mut usize) -> i32 {
    if !out.is_null() {
        *out = 0;
    }
    E_NOINTERFACE
}

/// `EnumAdapters[1](index, &adapter)`: there are no adapters.
unsafe extern "win64" fn f_enum_adapters(_this: usize, _index: u32, out: *mut usize) -> i32 {
    if !out.is_null() {
        *out = 0;
    }
    DXGI_ERROR_NOT_FOUND
}

unsafe extern "win64" fn f_make_window_association(_this: usize, _hwnd: usize, _flags: u32) -> i32 {
    S_OK
}

unsafe extern "win64" fn f_get_window_association(_this: usize, out: *mut usize) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 0;
    S_OK
}

unsafe extern "win64" fn f_true(_this: usize) -> i32 {
    1
}

unsafe extern "win64" fn f_false(_this: usize) -> i32 {
    0
}

unsafe extern "win64" fn f_void1(_this: usize, _a: u32) {}

unsafe extern "win64" fn f_not_impl2(_this: usize, _a: usize, _b: usize) -> i32 {
    E_NOTIMPL
}

unsafe extern "win64" fn f_not_impl3(_this: usize, _a: usize, _b: usize, _c: usize) -> i32 {
    E_NOTIMPL
}

/// Swap-chain and adapter creation: no device exists to back them. The
/// last argument is always the `out` pointer, cleared here.
macro_rules! unsupported {
    ($name:ident, $($arg:ident),*; $out:ident) => {
        unsafe extern "win64" fn $name(_this: usize, $($arg: usize,)* $out: *mut usize) -> i32 {
            $(let _ = $arg;)*
            if !$out.is_null() {
                *$out = 0;
            }
            DXGI_ERROR_UNSUPPORTED
        }
    };
}

unsupported!(f_unsupported2, a; out);
unsupported!(f_unsupported3, a, b; out);
unsupported!(f_unsupported4, a, b, c; out);
unsupported!(f_unsupported5, a, b, c, d; out);
unsupported!(f_unsupported6, a, b, c, d, e; out);

/// `CreateDXGIFactory[1](riid, &factory)`: a factory with no adapters.
unsafe extern "win64" fn create_dxgi_factory(riid: *const u8, out: *mut usize) -> i32 {
    note();
    if out.is_null() {
        return E_POINTER;
    }
    let f = Box::into_raw(Box::new(Factory {
        vtbl: factory_vtable(),
        refs: AtomicU32::new(1),
    }));
    let hr = f_query_interface(f, riid, out);
    f_release(f);
    hr
}

/// `CreateDXGIFactory2(flags, riid, &factory)`.
unsafe extern "win64" fn create_dxgi_factory2(_flags: u32, riid: *const u8, out: *mut usize) -> i32 {
    create_dxgi_factory(riid, out)
}

/// `D3D11CreateDevice(adapter, driverType, software, flags, levels, count,
/// sdkVersion, &device, &level, &context)`.
unsafe extern "win64" fn d3d11_create_device(
    _adapter: usize,
    _driver: u32,
    _software: usize,
    _flags: u32,
    _levels: usize,
    _count: u32,
    _sdk: u32,
    device: *mut usize,
    level: *mut u32,
    context: *mut usize,
) -> i32 {
    note();
    for p in [device, context] {
        if !p.is_null() {
            *p = 0;
        }
    }
    if !level.is_null() {
        *level = 0;
    }
    DXGI_ERROR_UNSUPPORTED
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factory_has_no_adapters() {
        unsafe {
            let mut f = 0usize;
            assert_eq!(create_dxgi_factory(IID_IDXGIFACTORY1.as_ptr(), &mut f), S_OK);
            let vt = *(f as *const *const usize);
            let enum1: unsafe extern "win64" fn(usize, u32, *mut usize) -> i32 = std::mem::transmute(*vt.add(12));
            let is_current: unsafe extern "win64" fn(usize) -> i32 = std::mem::transmute(*vt.add(13));
            let mut adapter = 1usize;
            assert_eq!(enum1(f, 0, &mut adapter), DXGI_ERROR_NOT_FOUND);
            assert_eq!((adapter, is_current(f)), (0, 1));
            assert_eq!(f_release(f as *mut Factory), 0);
            let bogus = [0u8; 16];
            let mut g = 1usize;
            assert_eq!(create_dxgi_factory(bogus.as_ptr(), &mut g), E_NOINTERFACE);
            assert_eq!(g, 0);
        }
    }
}
