// SPDX-License-Identifier: GPL-3.0-or-later
//! The DXGI side of Direct3D 11: the adapter (the Vulkan GPU),
//! `IDXGIDevice` (what a D3D11 device answers to), and swap chains.
//!
//! A swap chain has one back buffer, a 2D texture the title renders into.
//! `Present` scales it into the window through a Vulkan swapchain on the
//! title's `CoreWindow`. Swap chains made for composition (no window) keep
//! rendering off screen. `HEMATITE_SCREENSHOT=frame.ppm` saves a presented
//! frame, as for GL titles.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use super::*;

const IID_DXGI_OBJECT: Guid = iid(
    0xaec22fb8,
    0x76f3,
    0x4639,
    [0x9b, 0xe0, 0x28, 0xeb, 0x43, 0xa6, 0x7a, 0x2e],
);
const IID_DXGI_DEVICE: Guid = iid(
    0x54ec77fa,
    0x1377,
    0x44e6,
    [0x8c, 0x32, 0x88, 0xfd, 0x5f, 0x44, 0xc8, 0x4c],
);
const IID_DXGI_DEVICE1: Guid = iid(
    0x77db970f,
    0x6276,
    0x48ba,
    [0xba, 0x28, 0x07, 0x01, 0x43, 0xb4, 0x39, 0x2c],
);
const IID_DXGI_DEVICE2: Guid = iid(
    0x05008617,
    0xfbfd,
    0x4051,
    [0xa7, 0x90, 0x14, 0x48, 0x84, 0xb4, 0xf6, 0xa9],
);
const IID_DXGI_DEVICE3: Guid = iid(
    0x6007896c,
    0x3244,
    0x4afd,
    [0xbf, 0x18, 0xa6, 0xd3, 0xbe, 0xda, 0x50, 0x23],
);
const IID_DXGI_ADAPTER: Guid = iid(
    0x2411e7e1,
    0x12ac,
    0x4ccf,
    [0xbd, 0x14, 0x97, 0x98, 0xe8, 0x53, 0x4d, 0xc0],
);
const IID_DXGI_ADAPTER1: Guid = iid(
    0x29038f61,
    0x3839,
    0x4626,
    [0x91, 0xfd, 0x08, 0x68, 0x79, 0x01, 0x1a, 0x05],
);
const IID_DXGI_ADAPTER2: Guid = iid(
    0x0aa1ae0a,
    0xfa0e,
    0x4b84,
    [0x86, 0x44, 0xe0, 0x5f, 0xf8, 0xe5, 0xac, 0xb5],
);
const IID_DXGI_SUBOBJECT: Guid = iid(
    0x3d3e0379,
    0xf9de,
    0x4d58,
    [0xbb, 0x6c, 0x18, 0xd6, 0x29, 0x92, 0xf1, 0xa6],
);
const IID_SWAP_CHAIN: Guid = iid(
    0x310d36a0,
    0xd2e7,
    0x4c0a,
    [0xaa, 0x04, 0x6a, 0x9d, 0x23, 0xb8, 0x88, 0x6a],
);
const IID_SWAP_CHAIN1: Guid = iid(
    0x790a45f7,
    0x0d42,
    0x4876,
    [0x98, 0x3a, 0x0a, 0x55, 0xcf, 0xe6, 0xf4, 0xaa],
);
const IID_SWAP_CHAIN2: Guid = iid(
    0xa8be2ac4,
    0x199f,
    0x4946,
    [0xb3, 0x31, 0x79, 0x59, 0x9f, 0xb9, 0x8d, 0xe7],
);
const IID_SWAP_CHAIN4: Guid = iid(
    0x3d585d5a,
    0xbd4a,
    0x489e,
    [0xb1, 0xf4, 0x3d, 0xbc, 0xb6, 0x45, 0x2f, 0xfb],
);
const IID_SWAP_CHAIN3: Guid = iid(
    0x94d99bdb,
    0xf1f8,
    0x4ab0,
    [0xb2, 0x36, 0x7d, 0xa0, 0xf1, 0x70, 0xed, 0xab],
);
const IID_DXGI_SURFACE: Guid = iid(
    0xcafcb56c,
    0x6ac3,
    0x4889,
    [0xbf, 0x47, 0x9e, 0x23, 0xbb, 0xd2, 0x60, 0xec],
);
const IID_DXGI_RESOURCE: Guid = iid(
    0x035f3ab4,
    0x482e,
    0x4e50,
    [0xb4, 0x1f, 0x8a, 0x7f, 0x8b, 0xd8, 0x96, 0x0b],
);

const DXGI_OBJECT: [&str; 4] = [
    "SetPrivateData",
    "SetPrivateDataInterface",
    "GetPrivateData",
    "GetParent",
];

fn dxgi_object_imps(get_parent: usize) -> Vec<(&'static str, usize)> {
    vec![
        ("SetPrivateData", p!(set_private_data)),
        ("SetPrivateDataInterface", p!(set_private_data_interface)),
        ("GetPrivateData", p!(dxgi_get_private_data)),
        ("GetParent", get_parent),
    ]
}

unsafe extern "win64" fn dxgi_get_private_data(_this: u64, _guid: u64, size: *mut u32, _data: u64) -> HRESULT {
    if !size.is_null() {
        *size = 0;
    }
    DXGI_ERROR_NOT_FOUND
}

/// `IUnknown::AddRef`/`Release` through the object's own vtable (for
/// objects that aren't ours, like the title's `CoreWindow`).
unsafe fn com_call(obj: u64, slot: usize) -> u32 {
    let f: unsafe extern "win64" fn(u64) -> u32 = std::mem::transmute(*(*(obj as *const *const u64)).add(slot));
    f(obj)
}

/// A reference to `obj` answering `riid` (through its own QueryInterface).
unsafe fn query(obj: u64, riid: *const u8, out: *mut u64) -> HRESULT {
    let qi: unsafe extern "win64" fn(u64, *const u8, *mut u64) -> HRESULT =
        std::mem::transmute(*(*(obj as *const *const u64)));
    qi(obj, riid, out)
}

// ------------------------------------------------------------------ adapter

struct Adapter;

fn adapter_class() -> &'static UnkClass {
    static C: OnceLock<UnkClass> = OnceLock::new();
    C.get_or_init(|| {
        let mut names = DXGI_OBJECT.to_vec();
        names.extend([
            "EnumOutputs",
            "GetDesc",
            "CheckInterfaceSupport",
            "GetDesc1",
            "GetDesc2",
        ]);
        let mut imps = dxgi_object_imps(p!(adapter_get_parent));
        imps.extend([
            ("EnumOutputs", p!(adapter_enum_outputs)),
            ("GetDesc", p!(adapter_get_desc)),
            ("CheckInterfaceSupport", p!(adapter_check_interface)),
            ("GetDesc1", p!(adapter_get_desc1)),
            ("GetDesc2", p!(adapter_get_desc2)),
        ]);
        UnkClass::new(
            "IDXGIAdapter",
            vec![IID_DXGI_OBJECT, IID_DXGI_ADAPTER, IID_DXGI_ADAPTER1, IID_DXGI_ADAPTER2],
            table(&names, &imps),
        )
    })
}

pub(crate) unsafe fn new_adapter() -> u64 {
    unk::create(adapter_class(), Adapter)
}

/// `IDXGIFactory::EnumAdapters[1]`: the Vulkan GPU, when Direct3D is on.
pub(crate) unsafe fn enum_adapter(index: u32, out: *mut u64) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    if index == 0 && enabled() {
        *out = new_adapter();
        S_OK
    } else {
        *out = 0;
        DXGI_ERROR_NOT_FOUND
    }
}

unsafe extern "win64" fn adapter_get_parent(_this: u64, riid: *const u8, out: *mut u64) -> HRESULT {
    crate::graphics::create_factory(riid, out as *mut usize)
}

unsafe extern "win64" fn adapter_enum_outputs(_this: u64, index: u32, out: *mut u64) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    if index == 0 {
        *out = unk::create(output_class(), Output);
        S_OK
    } else {
        *out = 0;
        DXGI_ERROR_NOT_FOUND
    }
}

// ------------------------------------------------------------------ the output

/// The one display: the size of the title's window (at least 1080p), at
/// 60 Hz, standard dynamic range.
struct Output;

const IID_OUTPUTS: [Guid; 7] = [
    iid(
        0xae02eedb,
        0xc735,
        0x4690,
        [0x8d, 0x52, 0x5a, 0x8d, 0xc2, 0x02, 0x13, 0xaa],
    ),
    iid(
        0x00cddea8,
        0x939b,
        0x4b83,
        [0xa3, 0x40, 0xa6, 0x85, 0x22, 0x66, 0x66, 0xcc],
    ),
    iid(
        0x595e39d1,
        0x2724,
        0x4663,
        [0x99, 0xb1, 0xda, 0x96, 0x9d, 0xe2, 0x83, 0x64],
    ),
    iid(
        0x8a6bb301,
        0x7e7e,
        0x41f4,
        [0xa8, 0xe0, 0x5b, 0x32, 0xf7, 0xf9, 0x9b, 0x18],
    ),
    iid(
        0xdc7dca35,
        0x2196,
        0x414d,
        [0x9f, 0x53, 0x61, 0x78, 0x84, 0x03, 0x2a, 0x60],
    ),
    iid(
        0x80a07424,
        0xab52,
        0x42eb,
        [0x83, 0x3c, 0x0c, 0x42, 0xfd, 0x28, 0x2d, 0x98],
    ),
    iid(
        0x068346e8,
        0xaaec,
        0x4b84,
        [0xad, 0xd7, 0x13, 0x7f, 0x51, 0x3f, 0x77, 0xa1],
    ),
];

fn output_class() -> &'static UnkClass {
    static C: OnceLock<UnkClass> = OnceLock::new();
    C.get_or_init(|| {
        let mut names = DXGI_OBJECT.to_vec();
        names.extend([
            "GetDesc",
            "GetDisplayModeList",
            "FindClosestMatchingMode",
            "WaitForVBlank",
            "TakeOwnership",
            "ReleaseOwnership",
            "GetGammaControlCapabilities",
            "SetGammaControl",
            "GetGammaControl",
            "SetDisplaySurface",
            "GetDisplaySurfaceData",
            "GetFrameStatistics",
            "GetDisplayModeList1",
            "FindClosestMatchingMode1",
            "GetDisplaySurfaceData1",
            "DuplicateOutput",
            "SupportsOverlays",
            "CheckOverlaySupport",
            "CheckOverlayColorSpaceSupport",
            "DuplicateOutput1",
            "GetDesc1",
            "CheckHardwareCompositionSupport",
        ]);
        let mut imps = dxgi_object_imps(p!(output_get_parent));
        imps.extend([
            ("GetDesc", p!(output_get_desc)),
            ("GetDisplayModeList", p!(output_mode_list)),
            ("FindClosestMatchingMode", p!(output_closest_mode)),
            ("WaitForVBlank", p!(output_wait_vblank)),
            ("GetDisplayModeList1", p!(output_mode_list1)),
            ("FindClosestMatchingMode1", p!(output_closest_mode1)),
            ("SupportsOverlays", p!(sc_false)),
            ("CheckOverlaySupport", p!(output_no_flags)),
            ("CheckOverlayColorSpaceSupport", p!(output_no_flags4)),
            ("GetDesc1", p!(output_get_desc1)),
            ("CheckHardwareCompositionSupport", p!(output_no_flags_only)),
        ]);
        let mut iids = vec![IID_DXGI_OBJECT];
        iids.extend(IID_OUTPUTS);
        UnkClass::new("IDXGIOutput", iids, table(&names, &imps))
    })
}

fn output_size() -> (u32, u32) {
    let (w, h) = crate::window::physical_size();
    (w.max(1920), h.max(1080))
}

unsafe extern "win64" fn output_get_parent(_this: u64, riid: *const u8, out: *mut u64) -> HRESULT {
    let a = new_adapter();
    let hr = query(a, riid, out);
    unk::release(a);
    hr
}

/// `DXGI_OUTPUT_DESC`: device name (32 wide chars), desktop rectangle,
/// attached, rotation, monitor handle.
unsafe fn write_output_desc(out: *mut u8) {
    std::ptr::write_bytes(out, 0, 96);
    for (i, c) in "\\\\.\\DISPLAY1".encode_utf16().enumerate() {
        (out.add(2 * i) as *mut u16).write_unaligned(c);
    }
    let (w, h) = output_size();
    let r = [0i32, 0, w as i32, h as i32];
    std::ptr::copy_nonoverlapping(r.as_ptr() as *const u8, out.add(64), 16);
    (out.add(80) as *mut u32).write_unaligned(1); // attached
    (out.add(84) as *mut u32).write_unaligned(1); // DXGI_MODE_ROTATION_IDENTITY
    (out.add(88) as *mut u64).write_unaligned(1); // a monitor handle
}

unsafe extern "win64" fn output_get_desc(_this: u64, out: *mut u8) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    write_output_desc(out);
    S_OK
}

/// `DXGI_OUTPUT_DESC1`: the above, then bits per color, color space,
/// primaries, white point and luminance (sRGB, standard dynamic range).
unsafe extern "win64" fn output_get_desc1(_this: u64, out: *mut u8) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    std::ptr::write_bytes(out, 0, 152);
    write_output_desc(out);
    (out.add(96) as *mut u32).write_unaligned(8);
    (out.add(100) as *mut u32).write_unaligned(0); // DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709
    let f = [0.64f32, 0.33, 0.30, 0.60, 0.15, 0.06, 0.3127, 0.3290, 0.5, 270.0, 270.0];
    std::ptr::copy_nonoverlapping(f.as_ptr() as *const u8, out.add(104), 44);
    S_OK
}

fn displayable(format: u32) -> bool {
    matches!(format, 28 | 29 | 87 | 91 | 24 | 10 | 0)
}

/// `DXGI_MODE_DESC[1]`: size, refresh (60/1), format, scanline order,
/// scaling (and stereo for the `1` form).
unsafe fn write_mode(out: *mut u32, format: u32, wide: bool) {
    let (w, h) = output_size();
    let v = [w, h, 60, 1, format, 0, 0, 0];
    std::ptr::copy_nonoverlapping(v.as_ptr(), out, if wide { 8 } else { 7 });
}

unsafe fn mode_list(format: u32, count: *mut u32, out: *mut u32, wide: bool) -> HRESULT {
    if count.is_null() {
        return E_INVALIDARG;
    }
    let n = u32::from(displayable(format) && format != 0);
    if !out.is_null() && *count >= 1 && n == 1 {
        write_mode(out, format, wide);
    }
    *count = n;
    S_OK
}

unsafe extern "win64" fn output_mode_list(
    _this: u64,
    format: u32,
    _flags: u32,
    count: *mut u32,
    out: *mut u32,
) -> HRESULT {
    mode_list(format, count, out, false)
}

unsafe extern "win64" fn output_mode_list1(
    _this: u64,
    format: u32,
    _flags: u32,
    count: *mut u32,
    out: *mut u32,
) -> HRESULT {
    mode_list(format, count, out, true)
}

unsafe extern "win64" fn output_closest_mode(_this: u64, want: *const u32, out: *mut u32, _device: u64) -> HRESULT {
    if want.is_null() || out.is_null() {
        return E_INVALIDARG;
    }
    let f = *want.add(4);
    write_mode(out, if f == 0 { 87 } else { f }, false);
    S_OK
}

unsafe extern "win64" fn output_closest_mode1(_this: u64, want: *const u32, out: *mut u32, _device: u64) -> HRESULT {
    if want.is_null() || out.is_null() {
        return E_INVALIDARG;
    }
    let f = *want.add(4);
    write_mode(out, if f == 0 { 87 } else { f }, true);
    S_OK
}

extern "win64" fn output_wait_vblank(_this: u64) -> HRESULT {
    std::thread::sleep(std::time::Duration::from_micros(16_667));
    S_OK
}

unsafe extern "win64" fn output_no_flags(_this: u64, _format: u32, _device: u64, flags: *mut u32) -> HRESULT {
    if !flags.is_null() {
        *flags = 0;
    }
    S_OK
}

unsafe extern "win64" fn output_no_flags4(
    _this: u64,
    _format: u32,
    _space: u32,
    _device: u64,
    flags: *mut u32,
) -> HRESULT {
    if !flags.is_null() {
        *flags = 0;
    }
    S_OK
}

unsafe extern "win64" fn output_no_flags_only(_this: u64, flags: *mut u32) -> HRESULT {
    if !flags.is_null() {
        *flags = 0;
    }
    S_OK
}

/// `DXGI_ADAPTER_DESC[1|2]`: description (128 wide chars), vendor, device,
/// subsystem, revision, three memory sizes, LUID, then flags.
unsafe extern "win64" fn adapter_get_desc(_this: u64, out: *mut u8) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    let Some(g) = gpu() else { return E_FAIL };
    std::ptr::write_bytes(out, 0, 304);
    for (i, c) in g.name.encode_utf16().take(127).enumerate() {
        (out.add(2 * i) as *mut u16).write_unaligned(c);
    }
    let w = |off: usize, v: u64, n: usize| std::ptr::copy_nonoverlapping(v.to_le_bytes().as_ptr(), out.add(off), n);
    w(256, g.vendor as u64, 4);
    w(260, g.device_id as u64, 4);
    w(272, g.vram, 8);
    w(296, 1, 4); // LUID low part
    S_OK
}

/// `DXGI_ADAPTER_DESC1` adds flags (0: a hardware adapter).
unsafe extern "win64" fn adapter_get_desc1(this: u64, out: *mut u8) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    std::ptr::write_bytes(out, 0, 312);
    adapter_get_desc(this, out)
}

/// `DXGI_ADAPTER_DESC2` adds preemption granularities.
unsafe extern "win64" fn adapter_get_desc2(this: u64, out: *mut u8) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    std::ptr::write_bytes(out, 0, 320);
    adapter_get_desc(this, out)
}

unsafe extern "win64" fn adapter_check_interface(_this: u64, _iid: *const u8, version: *mut i64) -> HRESULT {
    if !version.is_null() {
        *version = 0x000b_0000_0000_0000;
    }
    S_OK
}

// ------------------------------------------------------------------ IDXGIDevice

struct DxgiDevice {
    device: u64,
}

impl Drop for DxgiDevice {
    fn drop(&mut self) {
        unsafe { unk::release(self.device) };
    }
}

fn dxgi_device_class() -> &'static UnkClass {
    static C: OnceLock<UnkClass> = OnceLock::new();
    C.get_or_init(|| {
        let mut names = DXGI_OBJECT.to_vec();
        names.extend([
            "GetAdapter",
            "CreateSurface",
            "QueryResourceResidency",
            "SetGPUThreadPriority",
            "GetGPUThreadPriority",
            "SetMaximumFrameLatency",
            "GetMaximumFrameLatency",
            "OfferResources",
            "ReclaimResources",
            "EnqueueSetEvent",
            "Trim",
        ]);
        let mut imps = dxgi_object_imps(p!(dxgi_device_get_parent));
        imps.extend([
            ("GetAdapter", p!(dxgi_device_get_adapter)),
            ("SetGPUThreadPriority", p!(ok1)),
            ("GetGPUThreadPriority", p!(get_zero)),
            ("SetMaximumFrameLatency", p!(ok1)),
            ("GetMaximumFrameLatency", p!(get_three)),
            ("Trim", p!(nothing)),
        ]);
        UnkClass::new(
            "IDXGIDevice",
            vec![
                IID_DXGI_OBJECT,
                IID_DXGI_DEVICE,
                IID_DXGI_DEVICE1,
                IID_DXGI_DEVICE2,
                IID_DXGI_DEVICE3,
            ],
            table(&names, &imps),
        )
        .with_extra(dxgi_device_extra_qi)
    })
}

extern "win64" fn ok1(_this: u64, _a: u64) -> HRESULT {
    S_OK
}
unsafe extern "win64" fn get_zero(_this: u64, out: *mut u32) -> HRESULT {
    if !out.is_null() {
        *out = 0;
    }
    S_OK
}
unsafe extern "win64" fn get_three(_this: u64, out: *mut u32) -> HRESULT {
    if !out.is_null() {
        *out = 3;
    }
    S_OK
}
extern "win64" fn nothing(_this: u64) {}

/// `ID3D11Device` → `IDXGIDevice*`.
pub(crate) unsafe fn device_extra_qi(this: u64, iid: &Guid) -> Option<u64> {
    if [
        IID_DXGI_OBJECT,
        IID_DXGI_DEVICE,
        IID_DXGI_DEVICE1,
        IID_DXGI_DEVICE2,
        IID_DXGI_DEVICE3,
    ]
    .contains(iid)
    {
        unk::add_ref(this);
        Some(unk::create(dxgi_device_class(), DxgiDevice { device: this }))
    } else {
        None
    }
}

/// `IDXGIDevice` → back to the `ID3D11Device`.
unsafe fn dxgi_device_extra_qi(this: u64, iid: &Guid) -> Option<u64> {
    if [IID_DEVICE, IID_DEVICE1].contains(iid) {
        let d = unk::data::<DxgiDevice>(this).device;
        unk::add_ref(d);
        Some(d)
    } else {
        None
    }
}

unsafe extern "win64" fn dxgi_device_get_adapter(_this: u64, out: *mut u64) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    *out = new_adapter();
    S_OK
}

unsafe extern "win64" fn dxgi_device_get_parent(_this: u64, riid: *const u8, out: *mut u64) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    let a = new_adapter();
    let hr = query(a, riid, out);
    unk::release(a);
    hr
}

/// Textures answer for `IDXGISurface`/`IDXGIResource` with themselves
/// (enough for titles that only pass them around).
pub(crate) unsafe fn texture_extra_qi(this: u64, iid: &Guid) -> Option<u64> {
    if [IID_DXGI_SURFACE, IID_DXGI_RESOURCE, IID_DXGI_OBJECT].contains(iid) {
        crate::com::note_once("D3D11: textures as DXGI surfaces only support being passed around".into());
        unk::add_ref(this);
        Some(this)
    } else {
        None
    }
}

/// The D3D11 device behind a device pointer (a D3D11 or DXGI device).
unsafe fn d3d_device(p: u64) -> Option<u64> {
    if unk::is(p, device_class()) {
        Some(p)
    } else if unk::is(p, dxgi_device_class()) {
        Some(unk::data::<DxgiDevice>(p).device)
    } else {
        None
    }
}

// ------------------------------------------------------------------ swap chains

/// `DXGI_SWAP_CHAIN_DESC1`.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Desc1 {
    width: u32,
    height: u32,
    format: u32,
    stereo: u32,
    samples: u32,
    quality: u32,
    usage: u32,
    count: u32,
    scaling: u32,
    effect: u32,
    alpha: u32,
    flags: u32,
}

struct SwapChain {
    device: u64,
    window: u64,
    desc: Mutex<Desc1>,
    back: Mutex<u64>,
    surface: Mutex<Option<crate::vk::Surface>>,
    onscreen: bool,
    /// The swap chain opened the window itself (a desktop-style title with
    /// no `CoreWindow`), so it also handles the window's events.
    owns_window: std::sync::atomic::AtomicBool,
    presents: AtomicU32,
}

impl Drop for SwapChain {
    fn drop(&mut self) {
        unsafe {
            if let (Some(g), Some(mut s)) = (gpu(), self.surface.get_mut().unwrap_or_else(|e| e.into_inner()).take()) {
                g.destroy_surface(&mut s);
            }
            let back = *self.back.get_mut().unwrap_or_else(|e| e.into_inner());
            if back != 0 {
                unk::release(back);
            }
            if self.window != 0 {
                com_call(self.window, 2);
            }
            unk::release(self.device);
        }
    }
}

fn swap_chain_class() -> &'static UnkClass {
    static C: OnceLock<UnkClass> = OnceLock::new();
    C.get_or_init(|| {
        let mut names = DXGI_OBJECT.to_vec();
        names.extend([
            "GetDevice",
            // IDXGISwapChain
            "Present",
            "GetBuffer",
            "SetFullscreenState",
            "GetFullscreenState",
            "GetDesc",
            "ResizeBuffers",
            "ResizeTarget",
            "GetContainingOutput",
            "GetFrameStatistics",
            "GetLastPresentCount",
            // IDXGISwapChain1
            "GetDesc1",
            "GetFullscreenDesc",
            "GetHwnd",
            "GetCoreWindow",
            "Present1",
            "IsTemporaryMonoSupported",
            "GetRestrictToOutput",
            "SetBackgroundColor",
            "GetBackgroundColor",
            "SetRotation",
            "GetRotation",
            // IDXGISwapChain2
            "SetSourceSize",
            "GetSourceSize",
            "SetMaximumFrameLatency",
            "GetMaximumFrameLatency",
            "GetFrameLatencyWaitableObject",
            "SetMatrixTransform",
            "GetMatrixTransform",
            // IDXGISwapChain3
            "GetCurrentBackBufferIndex",
            "CheckColorSpaceSupport",
            "SetColorSpace1",
            "ResizeBuffers1",
            // IDXGISwapChain4
            "SetHDRMetaData",
        ]);
        let mut imps = dxgi_object_imps(p!(sc_get_parent));
        imps.extend([
            ("GetDevice", p!(sc_get_device)),
            ("Present", p!(sc_present)),
            ("GetBuffer", p!(sc_get_buffer)),
            ("SetFullscreenState", p!(sc_ok2)),
            ("GetFullscreenState", p!(sc_get_fullscreen)),
            ("GetDesc", p!(sc_get_desc)),
            ("ResizeBuffers", p!(sc_resize_buffers)),
            ("ResizeTarget", p!(sc_ok1)),
            ("GetContainingOutput", p!(sc_no_output)),
            ("GetLastPresentCount", p!(sc_present_count)),
            ("GetDesc1", p!(sc_get_desc1)),
            ("GetFullscreenDesc", p!(sc_get_fullscreen_desc)),
            ("GetCoreWindow", p!(sc_get_core_window)),
            ("Present1", p!(sc_present1)),
            ("IsTemporaryMonoSupported", p!(sc_false)),
            ("GetRestrictToOutput", p!(sc_no_output)),
            ("SetBackgroundColor", p!(sc_ok1)),
            ("GetBackgroundColor", p!(sc_get_background)),
            ("SetRotation", p!(sc_ok1)),
            ("GetRotation", p!(sc_get_rotation)),
            ("SetSourceSize", p!(sc_ok2)),
            ("GetSourceSize", p!(sc_get_source_size)),
            ("SetMaximumFrameLatency", p!(sc_ok1)),
            ("GetMaximumFrameLatency", p!(get_three)),
            ("GetFrameLatencyWaitableObject", p!(sc_waitable)),
            ("SetMatrixTransform", p!(sc_ok1)),
            ("GetCurrentBackBufferIndex", p!(sc_zero)),
            ("CheckColorSpaceSupport", p!(sc_color_space_support)),
            ("SetColorSpace1", p!(sc_set_color_space)),
            ("ResizeBuffers1", p!(sc_resize_buffers1)),
            ("SetHDRMetaData", p!(sc_set_hdr_metadata)),
        ]);
        UnkClass::new(
            "IDXGISwapChain",
            vec![
                IID_DXGI_OBJECT,
                IID_DXGI_SUBOBJECT,
                IID_SWAP_CHAIN,
                IID_SWAP_CHAIN1,
                IID_SWAP_CHAIN2,
                IID_SWAP_CHAIN3,
                IID_SWAP_CHAIN4,
            ],
            table(&names, &imps),
        )
    })
}

unsafe fn sc(this: u64) -> &'static SwapChain {
    unk::data::<SwapChain>(this)
}

unsafe fn back_buffer(device: u64, d: &Desc1) -> Result<u64, HRESULT> {
    new_texture(
        device,
        Tex2DDesc {
            width: d.width,
            height: d.height,
            mips: 1,
            array: 1,
            format: d.format,
            samples: 1,
            quality: 0,
            usage: 0,
            bind: BIND_RENDER_TARGET | BIND_SHADER_RESOURCE,
            cpu: 0,
            misc: 0,
        },
        std::ptr::null(),
    )
}

unsafe fn create(device: u64, desc: Desc1, window: u64, onscreen: bool, out: *mut u64) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    *out = 0;
    let Some(device) = d3d_device(device) else {
        crate::com::note_once("DXGI: swap chains need a Hematite Direct3D 11 device".into());
        return E_INVALIDARG;
    };
    let mut desc = desc;
    if desc.width == 0 || desc.height == 0 {
        let (w, h) = crate::window::physical_size();
        desc.width = w;
        desc.height = h;
    }
    let back = match back_buffer(device, &desc) {
        Ok(b) => b,
        Err(hr) => return hr,
    };
    unk::add_ref(device);
    if window != 0 {
        com_call(window, 1);
    }
    *out = unk::create(
        swap_chain_class(),
        SwapChain {
            device,
            window,
            desc: Mutex::new(desc),
            back: Mutex::new(back),
            surface: Mutex::new(None),
            onscreen,
            owns_window: std::sync::atomic::AtomicBool::new(false),
            presents: AtomicU32::new(0),
        },
    );
    S_OK
}

/// `CreateSwapChainForCoreWindow(device, window, desc1, output, &chain)`.
pub(crate) unsafe extern "win64" fn create_for_core_window(
    _factory: u64,
    device: u64,
    window: u64,
    desc: *const Desc1,
    _output: u64,
    out: *mut u64,
) -> HRESULT {
    if desc.is_null() {
        return E_INVALIDARG;
    }
    create(device, *desc, window, true, out)
}

/// `CreateSwapChainForHwnd(device, hwnd, desc1, fullscreen, output, &chain)`:
/// the title's window is the one Hematite opened.
pub(crate) unsafe extern "win64" fn create_for_hwnd(
    _factory: u64,
    device: u64,
    _hwnd: u64,
    desc: *const Desc1,
    _fullscreen: u64,
    _output: u64,
    out: *mut u64,
) -> HRESULT {
    if desc.is_null() {
        return E_INVALIDARG;
    }
    create(device, *desc, 0, true, out)
}

/// `CreateSwapChainForComposition(device, desc1, output, &chain)`: off screen.
pub(crate) unsafe extern "win64" fn create_for_composition(
    _factory: u64,
    device: u64,
    desc: *const Desc1,
    _output: u64,
    out: *mut u64,
) -> HRESULT {
    if desc.is_null() {
        return E_INVALIDARG;
    }
    create(device, *desc, 0, false, out)
}

/// `CreateSwapChain(device, DXGI_SWAP_CHAIN_DESC*, &chain)` (the old form).
pub(crate) unsafe extern "win64" fn create_swap_chain(
    _factory: u64,
    device: u64,
    desc: *const u32,
    out: *mut u64,
) -> HRESULT {
    if desc.is_null() {
        return E_INVALIDARG;
    }
    let d = |i: usize| *desc.add(i);
    let d1 = Desc1 {
        width: d(0),
        height: d(1),
        format: d(4),
        samples: d(7),
        quality: d(8),
        usage: d(9),
        count: d(10),
        effect: d(15),
        flags: d(16),
        ..Default::default()
    };
    create(device, d1, 0, true, out)
}

unsafe extern "win64" fn sc_get_parent(_this: u64, riid: *const u8, out: *mut u64) -> HRESULT {
    crate::graphics::create_factory(riid, out as *mut usize)
}

unsafe extern "win64" fn sc_get_device(this: u64, riid: *const u8, out: *mut u64) -> HRESULT {
    query(sc(this).device, riid, out)
}

unsafe extern "win64" fn sc_get_buffer(this: u64, index: u32, riid: *const u8, out: *mut u64) -> HRESULT {
    if index != 0 && index >= sc(this).desc.lock().unwrap().count.max(1) {
        return E_INVALIDARG;
    }
    let back = *sc(this).back.lock().unwrap_or_else(|e| e.into_inner());
    query(back, riid, out)
}

/// `HEMATITE_SCREENSHOT`, as for GL titles: save the back buffer once, the
/// given time after the first present, and report the frame rate.
unsafe fn maybe_screenshot(back: u64) {
    static FIRST: OnceLock<std::time::Instant> = OnceLock::new();
    static FRAMES: AtomicU32 = AtomicU32::new(0);
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let first = *FIRST.get_or_init(std::time::Instant::now);
    let frames = FRAMES.fetch_add(1, Ordering::Relaxed) + 1;
    if DONE.load(Ordering::Relaxed) {
        return;
    }
    let Ok(path) = std::env::var("HEMATITE_SCREENSHOT") else {
        DONE.store(true, Ordering::Relaxed);
        return;
    };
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
    let (Some(tex), Some(g)) = (texture_of(back), gpu()) else {
        return;
    };
    let Some(image) = tex.image.as_ref() else { return };
    let (w, h) = (tex.desc.width, tex.desc.height);
    let Ok(buf) = g.create_host_buffer(w as u64 * h as u64 * 4) else {
        return;
    };
    let region = tex.region(0, 0);
    let _ = g.submit(|cb| {
        g.device
            .cmd_copy_image_to_buffer(cb, image.image, vk::ImageLayout::GENERAL, buf.buffer, &[region])
    });
    let px = std::slice::from_raw_parts(buf.ptr as *const u8, (w * h * 4) as usize);
    let bgra = matches!(tex.desc.format, 87 | 88 | 90 | 91 | 93);
    let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
    for p in px.as_chunks::<4>().0 {
        if bgra {
            ppm.extend_from_slice(&[p[2], p[1], p[0]]);
        } else {
            ppm.extend_from_slice(&p[..3]);
        }
    }
    match std::fs::write(&path, ppm) {
        Ok(()) => eprintln!("hematite: saved a {w}x{h} screenshot to {path}"),
        Err(e) => eprintln!("hematite: screenshot {path}: {e}"),
    }
}

unsafe fn present(this: u64, sync: u32) -> HRESULT {
    let s = sc(this);
    let Some(g) = gpu() else { return E_FAIL };
    let n = s.presents.fetch_add(1, Ordering::Relaxed) + 1;
    if n.is_multiple_of(120) && std::env::var_os("HEMATITE_D3D11_STATS").is_some() {
        let v: Vec<u64> = crate::vk::STATS.iter().map(|c| c.swap(0, Ordering::Relaxed)).collect();
        static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
        let now = std::time::Instant::now();
        let fps = LAST
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replace(now)
            .map_or(0.0, |t| 120.0 / now.duration_since(t).as_secs_f64());
        eprintln!(
            "hematite: {fps:.0} fps; per frame: {:.1} submits, {:.1} passes, {:.1} other operations, {:.2} ms waiting",
            v[0] as f64 / 120.0,
            v[1] as f64 / 120.0,
            v[2] as f64 / 120.0,
            v[3] as f64 / 120.0 / 1000.0
        );
    }
    let back = *s.back.lock().unwrap_or_else(|e| e.into_inner());
    maybe_screenshot(back);
    if !s.onscreen {
        return match g.flush() {
            Ok(()) => S_OK,
            Err(e) => {
                eprintln!("hematite: Present: {e}");
                E_FAIL
            }
        };
    }
    if s.owns_window.load(Ordering::Relaxed) {
        for e in crate::window::pump(std::time::Duration::ZERO) {
            if matches!(e, crate::window::Event::Closed) {
                crate::crt::stdio::flush_all();
                std::process::exit(0);
            }
        }
    }
    let mut surface = s.surface.lock().unwrap_or_else(|e| e.into_inner());
    if surface.is_none() {
        if crate::window::native().is_none() && s.window == 0 && crate::window::open(&crate::storage::display_name()) {
            s.owns_window.store(true, Ordering::Relaxed);
            crate::window::pump(std::time::Duration::from_millis(50));
        }
        match crate::window::native() {
            Some(native) => match g.create_surface(native) {
                Ok(sf) => *surface = Some(sf),
                Err(e) => {
                    crate::com::note_once(format!("DXGI: can't present to the window: {e}"));
                }
            },
            None => crate::com::note_once("DXGI: no window to present to on this thread; rendering off screen".into()),
        }
    }
    let Some(sf) = surface.as_mut() else {
        let _ = g.flush();
        return S_OK;
    };
    let Some(tex) = texture_of(back) else { return E_FAIL };
    let Some(image) = tex.image.as_ref() else { return E_FAIL };
    match g.present(
        sf,
        image,
        (tex.desc.width, tex.desc.height),
        crate::window::physical_size(),
        sync > 0,
    ) {
        Ok(()) => S_OK,
        Err(e) => {
            crate::com::note_once(format!("DXGI: Present: {e}"));
            S_OK
        }
    }
}

unsafe extern "win64" fn sc_present(this: u64, sync: u32, flags: u32) -> HRESULT {
    if flags & 1 != 0 {
        return S_OK; // DXGI_PRESENT_TEST
    }
    present(this, sync)
}

unsafe extern "win64" fn sc_present1(this: u64, sync: u32, flags: u32, _params: u64) -> HRESULT {
    sc_present(this, sync, flags)
}

unsafe extern "win64" fn sc_resize_buffers(
    this: u64,
    count: u32,
    width: u32,
    height: u32,
    format: u32,
    flags: u32,
) -> HRESULT {
    let s = sc(this);
    let mut desc = *s.desc.lock().unwrap_or_else(|e| e.into_inner());
    if count != 0 {
        desc.count = count;
    }
    let (ww, wh) = crate::window::physical_size();
    desc.width = if width == 0 { ww } else { width };
    desc.height = if height == 0 { wh } else { height };
    if format != 0 {
        desc.format = format;
    }
    desc.flags = flags;
    let back = match back_buffer(s.device, &desc) {
        Ok(b) => b,
        Err(hr) => return hr,
    };
    let old = std::mem::replace(&mut *s.back.lock().unwrap_or_else(|e| e.into_inner()), back);
    if old != 0 {
        unk::release(old);
    }
    *s.desc.lock().unwrap_or_else(|e| e.into_inner()) = desc;
    S_OK
}

unsafe extern "win64" fn sc_resize_buffers1(
    this: u64,
    count: u32,
    width: u32,
    height: u32,
    format: u32,
    flags: u32,
    _masks: u64,
    _queues: u64,
) -> HRESULT {
    sc_resize_buffers(this, count, width, height, format, flags)
}

unsafe extern "win64" fn sc_get_desc1(this: u64, out: *mut Desc1) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    *out = *sc(this).desc.lock().unwrap_or_else(|e| e.into_inner());
    S_OK
}

/// `DXGI_SWAP_CHAIN_DESC`: mode desc (7 dwords), sample desc, usage, count,
/// window (8 bytes at 48), windowed, effect, flags.
unsafe extern "win64" fn sc_get_desc(this: u64, out: *mut u32) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    let d = *sc(this).desc.lock().unwrap_or_else(|e| e.into_inner());
    std::ptr::write_bytes(out as *mut u8, 0, 72);
    let v = [
        d.width,
        d.height,
        60,
        1,
        d.format,
        0,
        0,
        d.samples.max(1),
        d.quality,
        d.usage,
        d.count,
    ];
    std::ptr::copy_nonoverlapping(v.as_ptr(), out, v.len());
    *out.add(14) = 1; // Windowed
    *out.add(15) = d.effect;
    *out.add(16) = d.flags;
    S_OK
}

unsafe extern "win64" fn sc_get_fullscreen(_this: u64, full: *mut i32, target: *mut u64) -> HRESULT {
    if !full.is_null() {
        *full = 0;
    }
    if !target.is_null() {
        *target = 0;
    }
    S_OK
}

unsafe extern "win64" fn sc_get_fullscreen_desc(_this: u64, out: *mut [u32; 5]) -> HRESULT {
    if !out.is_null() {
        *out = [60, 1, 0, 0, 1];
    }
    S_OK
}

unsafe extern "win64" fn sc_get_core_window(this: u64, riid: *const u8, out: *mut u64) -> HRESULT {
    let w = sc(this).window;
    if w == 0 {
        if !out.is_null() {
            *out = 0;
        }
        return DXGI_ERROR_NOT_FOUND;
    }
    query(w, riid, out)
}

unsafe extern "win64" fn sc_present_count(this: u64, out: *mut u32) -> HRESULT {
    if !out.is_null() {
        *out = sc(this).presents.load(Ordering::Relaxed);
    }
    S_OK
}

unsafe extern "win64" fn sc_no_output(_this: u64, out: *mut u64) -> HRESULT {
    if !out.is_null() {
        *out = 0;
    }
    DXGI_ERROR_UNSUPPORTED
}

extern "win64" fn sc_ok1(_this: u64, _a: u64) -> HRESULT {
    S_OK
}
extern "win64" fn sc_ok2(_this: u64, _a: u64, _b: u64) -> HRESULT {
    S_OK
}
extern "win64" fn sc_false(_this: u64) -> i32 {
    0
}
extern "win64" fn sc_zero(_this: u64) -> u32 {
    0
}

unsafe extern "win64" fn sc_get_background(_this: u64, out: *mut [f32; 4]) -> HRESULT {
    if !out.is_null() {
        *out = [0.0, 0.0, 0.0, 1.0];
    }
    S_OK
}

unsafe extern "win64" fn sc_get_rotation(_this: u64, out: *mut u32) -> HRESULT {
    if !out.is_null() {
        *out = 1; // DXGI_MODE_ROTATION_IDENTITY
    }
    S_OK
}

unsafe extern "win64" fn sc_get_source_size(this: u64, w: *mut u32, h: *mut u32) -> HRESULT {
    let d = *sc(this).desc.lock().unwrap_or_else(|e| e.into_inner());
    if !w.is_null() {
        *w = d.width;
    }
    if !h.is_null() {
        *h = d.height;
    }
    S_OK
}

/// Frames are presented synchronously, so the latency event is always set.
unsafe extern "win64" fn sc_waitable(_this: u64) -> u64 {
    crate::sync::new_event(true, true) as u64
}

/// Only standard sRGB output (`DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709`).
unsafe extern "win64" fn sc_color_space_support(_this: u64, space: u32, out: *mut u32) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    *out = u32::from(space == 0);
    S_OK
}

extern "win64" fn sc_set_color_space(_this: u64, space: u32) -> HRESULT {
    if space == 0 {
        S_OK
    } else {
        E_INVALIDARG
    }
}

/// HDR metadata: accepted (output is standard dynamic range).
extern "win64" fn sc_set_hdr_metadata(_this: u64, _kind: u32, _size: u32, _data: u64) -> HRESULT {
    S_OK
}
