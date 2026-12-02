// SPDX-License-Identifier: GPL-3.0-or-later
//! Direct3D 11 on Vulkan: first steps.
//!
//! What exists so far:
//! - `D3D11CreateDevice` (feature level 11_0) on the Vulkan device from
//!   `vk.rs`, with its immediate context;
//! - 2D textures (one mip, one layer): GPU images for default/immutable
//!   usage, host-visible buffers for staging textures, with initial data;
//! - render-target views;
//! - `ClearRenderTargetView`, `CopyResource` (image/buffer in either
//!   direction), `Map`/`Unmap` of staging textures.
//!
//! Everything else is a trap that names the method, which is the to-do list.
//! Work runs synchronously: each call waits for the GPU.

#![allow(clippy::missing_safety_doc, clippy::too_many_arguments)]

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

use ash::vk;

use crate::com::{guid, Guid, HRESULT, S_OK};
use crate::unk::{self, UnkClass};
use crate::vk::{gpu, HostBuffer, Image};
use crate::ExportAddr;

const S_FALSE: HRESULT = 1;
const E_FAIL: HRESULT = 0x8000_4005u32 as i32;
const E_INVALIDARG: HRESULT = 0x8007_0057u32 as i32;
const E_OUTOFMEMORY: HRESULT = 0x8007_000Eu32 as i32;
const DXGI_ERROR_NOT_FOUND: HRESULT = 0x887A_0002u32 as i32;
const DXGI_ERROR_UNSUPPORTED: HRESULT = 0x887A_0004u32 as i32;

const FEATURE_LEVEL_11_0: u32 = 0xb000;

const IID_ID3D11DEVICE: Guid = guid(
    0xdb6f6ddb,
    0xac77,
    0x4e88,
    [0x82, 0x53, 0x81, 0x9d, 0xf9, 0xbb, 0xf1, 0x40],
);
const IID_ID3D11DEVICECONTEXT: Guid = guid(
    0xc0bfa96c,
    0xe089,
    0x44fb,
    [0x8e, 0xaf, 0x26, 0xf8, 0x79, 0x61, 0x90, 0xda],
);
const IID_ID3D11DEVICECHILD: Guid = guid(
    0x1841e5c8,
    0x16b0,
    0x489b,
    [0xbc, 0xc8, 0x44, 0xcf, 0xb0, 0xd5, 0xde, 0xae],
);
const IID_ID3D11RESOURCE: Guid = guid(
    0xdc8e63f3,
    0xd12b,
    0x4952,
    [0xb4, 0x7b, 0x5e, 0x45, 0x02, 0x6a, 0x86, 0x2d],
);
const IID_ID3D11TEXTURE2D: Guid = guid(
    0x6f15aaf2,
    0xd208,
    0x4e89,
    [0x9a, 0xb4, 0x48, 0x95, 0x35, 0xd3, 0x4f, 0x9c],
);
const IID_ID3D11VIEW: Guid = guid(
    0x839d1216,
    0xbb2e,
    0x412b,
    [0xb7, 0xf4, 0xa9, 0xdb, 0xeb, 0xe0, 0x8e, 0xd1],
);
const IID_ID3D11RENDERTARGETVIEW: Guid = guid(
    0xdfdba067,
    0x0b8d,
    0x4865,
    [0x87, 0x5b, 0xd7, 0xb4, 0x51, 0x6c, 0xc1, 0x64],
);

pub fn resolve(name: &str) -> Option<ExportAddr> {
    match name {
        "D3D11CreateDevice" => Some(d3d11_create_device as *const () as usize),
        _ => None,
    }
}

// ------------------------------------------------------------------ method tables

/// `names` in vtable order; those listed in `imps` are implemented.
fn table(names: &[&'static str], imps: &[(&'static str, usize)]) -> Vec<(&'static str, Option<usize>)> {
    names
        .iter()
        .map(|n| (*n, imps.iter().find(|(m, _)| m == n).map(|(_, f)| *f)))
        .collect()
}

macro_rules! p {
    ($f:expr) => {
        $f as *const () as usize
    };
}

const DEVICE_CHILD: [&str; 4] = [
    "GetDevice",
    "GetPrivateData",
    "SetPrivateData",
    "SetPrivateDataInterface",
];

const DEVICE_METHODS: [&str; 40] = [
    "CreateBuffer",
    "CreateTexture1D",
    "CreateTexture2D",
    "CreateTexture3D",
    "CreateShaderResourceView",
    "CreateUnorderedAccessView",
    "CreateRenderTargetView",
    "CreateDepthStencilView",
    "CreateInputLayout",
    "CreateVertexShader",
    "CreateGeometryShader",
    "CreateGeometryShaderWithStreamOutput",
    "CreatePixelShader",
    "CreateHullShader",
    "CreateDomainShader",
    "CreateComputeShader",
    "CreateClassLinkage",
    "CreateBlendState",
    "CreateDepthStencilState",
    "CreateRasterizerState",
    "CreateSamplerState",
    "CreateQuery",
    "CreatePredicate",
    "CreateCounter",
    "CreateDeferredContext",
    "OpenSharedResource",
    "CheckFormatSupport",
    "CheckMultisampleQualityLevels",
    "CheckCounterInfo",
    "CheckCounter",
    "CheckFeatureSupport",
    "GetPrivateData",
    "SetPrivateData",
    "SetPrivateDataInterface",
    "GetFeatureLevel",
    "GetCreationFlags",
    "GetDeviceRemovedReason",
    "GetImmediateContext",
    "SetExceptionMode",
    "GetExceptionMode",
];

const CONTEXT_METHODS: [&str; 108] = [
    "VSSetConstantBuffers",
    "PSSetShaderResources",
    "PSSetShader",
    "PSSetSamplers",
    "VSSetShader",
    "DrawIndexed",
    "Draw",
    "Map",
    "Unmap",
    "PSSetConstantBuffers",
    "IASetInputLayout",
    "IASetVertexBuffers",
    "IASetIndexBuffer",
    "DrawIndexedInstanced",
    "DrawInstanced",
    "GSSetConstantBuffers",
    "GSSetShader",
    "IASetPrimitiveTopology",
    "VSSetShaderResources",
    "VSSetSamplers",
    "Begin",
    "End",
    "GetData",
    "SetPredication",
    "GSSetShaderResources",
    "GSSetSamplers",
    "OMSetRenderTargets",
    "OMSetRenderTargetsAndUnorderedAccessViews",
    "OMSetBlendState",
    "OMSetDepthStencilState",
    "SOSetTargets",
    "DrawAuto",
    "DrawIndexedInstancedIndirect",
    "DrawInstancedIndirect",
    "Dispatch",
    "DispatchIndirect",
    "RSSetState",
    "RSSetViewports",
    "RSSetScissorRects",
    "CopySubresourceRegion",
    "CopyResource",
    "UpdateSubresource",
    "CopyStructureCount",
    "ClearRenderTargetView",
    "ClearUnorderedAccessViewUint",
    "ClearUnorderedAccessViewFloat",
    "ClearDepthStencilView",
    "GenerateMips",
    "SetResourceMinLOD",
    "GetResourceMinLOD",
    "ResolveSubresource",
    "ExecuteCommandList",
    "HSSetShaderResources",
    "HSSetShader",
    "HSSetSamplers",
    "HSSetConstantBuffers",
    "DSSetShaderResources",
    "DSSetShader",
    "DSSetSamplers",
    "DSSetConstantBuffers",
    "CSSetShaderResources",
    "CSSetUnorderedAccessViews",
    "CSSetShader",
    "CSSetSamplers",
    "CSSetConstantBuffers",
    "VSGetConstantBuffers",
    "PSGetShaderResources",
    "PSGetShader",
    "PSGetSamplers",
    "VSGetShader",
    "PSGetConstantBuffers",
    "IAGetInputLayout",
    "IAGetVertexBuffers",
    "IAGetIndexBuffer",
    "GSGetConstantBuffers",
    "GSGetShader",
    "IAGetPrimitiveTopology",
    "VSGetShaderResources",
    "VSGetSamplers",
    "GetPredication",
    "GSGetShaderResources",
    "GSGetSamplers",
    "OMGetRenderTargets",
    "OMGetRenderTargetsAndUnorderedAccessViews",
    "OMGetBlendState",
    "OMGetDepthStencilState",
    "SOGetTargets",
    "RSGetState",
    "RSGetViewports",
    "RSGetScissorRects",
    "HSGetShaderResources",
    "HSGetShader",
    "HSGetSamplers",
    "HSGetConstantBuffers",
    "DSGetShaderResources",
    "DSGetShader",
    "DSGetSamplers",
    "DSGetConstantBuffers",
    "CSGetShaderResources",
    "CSGetUnorderedAccessViews",
    "CSGetShader",
    "CSGetSamplers",
    "CSGetConstantBuffers",
    "ClearState",
    "Flush",
    "GetType",
    "GetContextFlags",
    "FinishCommandList",
];

// ------------------------------------------------------------------ formats

/// A DXGI format's Vulkan format, bytes per pixel and aspect.
fn format(dxgi: u32) -> Option<(vk::Format, u32, vk::ImageAspectFlags)> {
    use vk::Format as F;
    let color = vk::ImageAspectFlags::COLOR;
    Some(match dxgi {
        2 => (F::R32G32B32A32_SFLOAT, 16, color),
        10 => (F::R16G16B16A16_SFLOAT, 8, color),
        11 => (F::R16G16B16A16_UNORM, 8, color),
        24 => (F::A2B10G10R10_UNORM_PACK32, 4, color),
        28 => (F::R8G8B8A8_UNORM, 4, color),
        29 => (F::R8G8B8A8_SRGB, 4, color),
        34 => (F::R16G16_SFLOAT, 4, color),
        41 => (F::R32_SFLOAT, 4, color),
        49 => (F::R8G8_UNORM, 2, color),
        54 => (F::R16_SFLOAT, 2, color),
        56 => (F::R16_UNORM, 2, color),
        61 => (F::R8_UNORM, 1, color),
        85 => (F::R5G6B5_UNORM_PACK16, 2, color),
        87 => (F::B8G8R8A8_UNORM, 4, color),
        91 => (F::B8G8R8A8_SRGB, 4, color),
        40 => (F::D32_SFLOAT, 4, vk::ImageAspectFlags::DEPTH),
        45 => (
            F::D24_UNORM_S8_UINT,
            4,
            vk::ImageAspectFlags::DEPTH | vk::ImageAspectFlags::STENCIL,
        ),
        _ => return None,
    })
}

// ------------------------------------------------------------------ structures

/// `D3D11_TEXTURE2D_DESC`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Tex2DDesc {
    width: u32,
    height: u32,
    mip_levels: u32,
    array_size: u32,
    format: u32,
    sample_count: u32,
    sample_quality: u32,
    usage: u32,
    bind_flags: u32,
    cpu_access: u32,
    misc: u32,
}

const USAGE_STAGING: u32 = 3;
const BIND_SHADER_RESOURCE: u32 = 0x8;
const BIND_RENDER_TARGET: u32 = 0x20;
const BIND_DEPTH_STENCIL: u32 = 0x40;
const BIND_UNORDERED_ACCESS: u32 = 0x80;

/// `D3D11_SUBRESOURCE_DATA`.
#[repr(C)]
struct SubresourceData {
    sys_mem: *const u8,
    pitch: u32,
    slice_pitch: u32,
}

/// `D3D11_MAPPED_SUBRESOURCE`.
#[repr(C)]
struct Mapped {
    data: *mut u8,
    row_pitch: u32,
    depth_pitch: u32,
}

// ------------------------------------------------------------------ objects

struct Device {
    context: AtomicU64,
    flags: u32,
}

impl Drop for Device {
    fn drop(&mut self) {
        let c = self.context.load(Ordering::Acquire);
        if c != 0 {
            unsafe { unk::release(c) };
        }
    }
}

struct Context {
    /// The device (not a reference: the device holds the context).
    device: u64,
}

enum Storage {
    Image(Image, vk::ImageAspectFlags),
    Host(HostBuffer),
}

struct Texture {
    desc: Tex2DDesc,
    storage: Storage,
    device: u64,
    bytes_per_pixel: u32,
}

struct RenderTargetView {
    /// Holds a reference.
    texture: u64,
    desc: [u32; 5],
    device: u64,
}

impl Drop for RenderTargetView {
    fn drop(&mut self) {
        unsafe { unk::release(self.texture) };
    }
}

fn device_class() -> &'static UnkClass {
    static C: OnceLock<UnkClass> = OnceLock::new();
    C.get_or_init(|| {
        UnkClass::new(
            "ID3D11Device",
            vec![IID_ID3D11DEVICE],
            table(
                &DEVICE_METHODS,
                &[
                    ("CreateTexture2D", p!(create_texture_2d)),
                    ("CreateRenderTargetView", p!(create_render_target_view)),
                    ("CheckFormatSupport", p!(check_format_support)),
                    ("CheckMultisampleQualityLevels", p!(check_multisample_quality_levels)),
                    ("CheckFeatureSupport", p!(check_feature_support)),
                    ("GetPrivateData", p!(get_private_data)),
                    ("SetPrivateData", p!(set_private_data)),
                    ("SetPrivateDataInterface", p!(set_private_data_interface)),
                    ("GetFeatureLevel", p!(get_feature_level)),
                    ("GetCreationFlags", p!(get_creation_flags)),
                    ("GetDeviceRemovedReason", p!(get_device_removed_reason)),
                    ("GetImmediateContext", p!(get_immediate_context)),
                    ("SetExceptionMode", p!(set_exception_mode)),
                    ("GetExceptionMode", p!(get_exception_mode)),
                ],
            ),
        )
    })
}

/// The `ID3D11DeviceChild` methods every child object implements.
fn child_imps(get_device: usize) -> Vec<(&'static str, usize)> {
    vec![
        ("GetDevice", get_device),
        ("GetPrivateData", p!(get_private_data)),
        ("SetPrivateData", p!(set_private_data)),
        ("SetPrivateDataInterface", p!(set_private_data_interface)),
    ]
}

fn context_class() -> &'static UnkClass {
    static C: OnceLock<UnkClass> = OnceLock::new();
    C.get_or_init(|| {
        let names: Vec<&'static str> = DEVICE_CHILD.iter().chain(CONTEXT_METHODS.iter()).copied().collect();
        let mut imps = child_imps(p!(context_get_device));
        imps.extend([
            ("Map", p!(map)),
            ("Unmap", p!(unmap)),
            ("OMSetRenderTargets", p!(om_set_render_targets)),
            ("RSSetViewports", p!(rs_set_viewports)),
            ("CopyResource", p!(copy_resource)),
            ("ClearRenderTargetView", p!(clear_render_target_view)),
            ("ClearState", p!(clear_state)),
            ("Flush", p!(flush)),
            ("GetType", p!(context_get_type)),
            ("GetContextFlags", p!(context_get_flags)),
        ]);
        UnkClass::new(
            "ID3D11DeviceContext",
            vec![IID_ID3D11DEVICECHILD, IID_ID3D11DEVICECONTEXT],
            table(&names, &imps),
        )
    })
}

fn texture_class() -> &'static UnkClass {
    static C: OnceLock<UnkClass> = OnceLock::new();
    C.get_or_init(|| {
        let names: Vec<&'static str> = DEVICE_CHILD
            .iter()
            .chain(["GetType", "SetEvictionPriority", "GetEvictionPriority", "GetDesc"].iter())
            .copied()
            .collect();
        let mut imps = child_imps(p!(texture_get_device));
        imps.extend([
            ("GetType", p!(texture_get_type)),
            ("SetEvictionPriority", p!(set_eviction_priority)),
            ("GetEvictionPriority", p!(get_eviction_priority)),
            ("GetDesc", p!(texture_get_desc)),
        ]);
        UnkClass::new(
            "ID3D11Texture2D",
            vec![IID_ID3D11DEVICECHILD, IID_ID3D11RESOURCE, IID_ID3D11TEXTURE2D],
            table(&names, &imps),
        )
    })
}

fn rtv_class() -> &'static UnkClass {
    static C: OnceLock<UnkClass> = OnceLock::new();
    C.get_or_init(|| {
        let names: Vec<&'static str> = DEVICE_CHILD
            .iter()
            .chain(["GetResource", "GetDesc"].iter())
            .copied()
            .collect();
        let mut imps = child_imps(p!(rtv_get_device));
        imps.extend([("GetResource", p!(rtv_get_resource)), ("GetDesc", p!(rtv_get_desc))]);
        UnkClass::new(
            "ID3D11RenderTargetView",
            vec![IID_ID3D11DEVICECHILD, IID_ID3D11VIEW, IID_ID3D11RENDERTARGETVIEW],
            table(&names, &imps),
        )
    })
}

// ------------------------------------------------------------------ D3D11CreateDevice

/// `D3D11CreateDevice(adapter, driverType, software, flags, levels, count,
/// sdkVersion, &device, &level, &context)`.
unsafe extern "win64" fn d3d11_create_device(
    _adapter: u64,
    _driver: u32,
    _software: u64,
    flags: u32,
    levels: *const u32,
    count: u32,
    _sdk: u32,
    device: *mut u64,
    level: *mut u32,
    context: *mut u64,
) -> HRESULT {
    for p in [device, context] {
        if !p.is_null() {
            *p = 0;
        }
    }
    // Without swap chains a device can't show anything, and titles that get
    // one stop falling back to other renderers, so it's opt-in for now.
    if std::env::var_os("HEMATITE_D3D11").is_none_or(|v| v != "1") {
        crate::com::note_once(
            "D3D11: devices are experimental (no swap chains yet); set HEMATITE_D3D11=1 to try them".into(),
        );
        return DXGI_ERROR_UNSUPPORTED;
    }
    if gpu().is_none() {
        crate::com::note_once("D3D11: no Vulkan device, so Direct3D 11 is unavailable".into());
        return DXGI_ERROR_UNSUPPORTED;
    }
    // The first requested level we support (11_0 and below map to 11_0's
    // features, which is what we implement).
    let chosen = if levels.is_null() || count == 0 {
        FEATURE_LEVEL_11_0
    } else {
        match (0..count as usize)
            .map(|i| *levels.add(i))
            .find(|&l| l <= FEATURE_LEVEL_11_0)
        {
            Some(l) => l,
            None => return E_INVALIDARG,
        }
    };
    if !level.is_null() {
        *level = chosen;
    }
    if device.is_null() && context.is_null() {
        return S_OK;
    }
    let dev = unk::create(
        device_class(),
        Device {
            context: AtomicU64::new(0),
            flags,
        },
    );
    let ctx = unk::create(context_class(), Context { device: dev });
    unk::data::<Device>(dev).context.store(ctx, Ordering::Release);
    if !context.is_null() {
        unk::add_ref(ctx);
        *context = ctx;
    }
    if device.is_null() {
        unk::release(dev);
    } else {
        *device = dev;
    }
    S_OK
}

// ------------------------------------------------------------------ the device

unsafe extern "win64" fn create_texture_2d(
    this: u64,
    desc: *const Tex2DDesc,
    initial: *const SubresourceData,
    out: *mut u64,
) -> HRESULT {
    if desc.is_null() {
        return E_INVALIDARG;
    }
    let desc = *desc;
    let Some((vkf, bpp, aspect)) = format(desc.format) else {
        crate::com::note_once(format!("D3D11: texture format {} isn't supported yet", desc.format));
        return E_INVALIDARG;
    };
    if desc.width == 0 || desc.height == 0 {
        return E_INVALIDARG;
    }
    if desc.mip_levels > 1 || desc.array_size > 1 || desc.sample_count > 1 {
        crate::com::note_once(
            "D3D11: textures with mips, arrays or MSAA aren't supported yet (using one level)".into(),
        );
    }
    if out.is_null() {
        return S_FALSE; // parameter validation only
    }
    let Some(g) = gpu() else { return E_FAIL };
    let row = desc.width * bpp;
    let size = row as u64 * desc.height as u64;
    let storage = if desc.usage == USAGE_STAGING {
        match g.create_host_buffer(size) {
            Ok(b) => {
                if !initial.is_null() && !(*initial).sys_mem.is_null() {
                    copy_rows(
                        (*initial).sys_mem,
                        (*initial).pitch,
                        b.ptr as *mut u8,
                        row,
                        row,
                        desc.height,
                    );
                }
                Storage::Host(b)
            }
            Err(e) => {
                eprintln!("hematite: D3D11 staging texture: {e}");
                return E_OUTOFMEMORY;
            }
        }
    } else {
        let mut usage = vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::TRANSFER_DST;
        if desc.bind_flags & BIND_RENDER_TARGET != 0 {
            usage |= vk::ImageUsageFlags::COLOR_ATTACHMENT;
        }
        if desc.bind_flags & BIND_SHADER_RESOURCE != 0 {
            usage |= vk::ImageUsageFlags::SAMPLED;
        }
        if desc.bind_flags & BIND_DEPTH_STENCIL != 0 {
            usage |= vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT;
        }
        if desc.bind_flags & BIND_UNORDERED_ACCESS != 0 {
            usage |= vk::ImageUsageFlags::STORAGE;
        }
        let image = match g.create_image(desc.width, desc.height, vkf, usage) {
            Ok(i) => i,
            Err(e) => {
                eprintln!("hematite: D3D11 texture: {e}");
                return E_OUTOFMEMORY;
            }
        };
        if !initial.is_null() && !(*initial).sys_mem.is_null() {
            let Ok(staging) = g.create_host_buffer(size) else {
                return E_OUTOFMEMORY;
            };
            copy_rows(
                (*initial).sys_mem,
                (*initial).pitch,
                staging.ptr as *mut u8,
                row,
                row,
                desc.height,
            );
            let r = g.submit(|cb| {
                g.transition(cb, &image, aspect, vk::ImageLayout::TRANSFER_DST_OPTIMAL);
                g.device.cmd_copy_buffer_to_image(
                    cb,
                    staging.buffer,
                    image.image,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &[buffer_image_copy(&desc, aspect)],
                );
            });
            if let Err(e) = r {
                eprintln!("hematite: D3D11 texture upload: {e}");
                return E_FAIL;
            }
        }
        Storage::Image(image, aspect)
    };
    *out = unk::create(
        texture_class(),
        Texture {
            desc,
            storage,
            device: this,
            bytes_per_pixel: bpp,
        },
    );
    S_OK
}

unsafe fn copy_rows(src: *const u8, src_pitch: u32, dst: *mut u8, dst_pitch: u32, row: u32, rows: u32) {
    let src_pitch = if src_pitch == 0 { row } else { src_pitch };
    for y in 0..rows as usize {
        std::ptr::copy_nonoverlapping(
            src.add(y * src_pitch as usize),
            dst.add(y * dst_pitch as usize),
            row as usize,
        );
    }
}

/// A tightly packed buffer <-> whole-image copy.
fn buffer_image_copy(desc: &Tex2DDesc, aspect: vk::ImageAspectFlags) -> vk::BufferImageCopy {
    // Copies of combined depth/stencil go through the depth aspect.
    let aspect = if aspect.contains(vk::ImageAspectFlags::DEPTH) {
        vk::ImageAspectFlags::DEPTH
    } else {
        aspect
    };
    vk::BufferImageCopy::default()
        .image_subresource(crate::vk::layers(aspect))
        .image_extent(vk::Extent3D {
            width: desc.width,
            height: desc.height,
            depth: 1,
        })
}

/// `CreateRenderTargetView(resource, desc, &view)`.
unsafe extern "win64" fn create_render_target_view(
    this: u64,
    resource: u64,
    desc: *const [u32; 5],
    out: *mut u64,
) -> HRESULT {
    if !unk::is(resource, texture_class()) {
        crate::com::note_once("D3D11: render-target views of non-2D-texture resources aren't supported yet".into());
        return E_INVALIDARG;
    }
    let tex = unk::data::<Texture>(resource);
    if !matches!(tex.storage, Storage::Image(..)) {
        return E_INVALIDARG;
    }
    if out.is_null() {
        return S_FALSE;
    }
    // D3D11_RENDER_TARGET_VIEW_DESC: format, dimension (4 = TEXTURE2D), mip slice...
    let desc = if desc.is_null() {
        [tex.desc.format, 4, 0, 0, 0]
    } else {
        *desc
    };
    unk::add_ref(resource);
    *out = unk::create(
        rtv_class(),
        RenderTargetView {
            texture: resource,
            desc,
            device: this,
        },
    );
    S_OK
}

/// `D3D11_FORMAT_SUPPORT` bits for a format.
unsafe extern "win64" fn check_format_support(_this: u64, fmt: u32, out: *mut u32) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    let (Some((vkf, _, aspect)), Some(g)) = (format(fmt), gpu()) else {
        *out = 0;
        return E_FAIL;
    };
    // TEXTURE2D | SHADER_LOAD | SHADER_SAMPLE | MIP | CPU_LOCKABLE
    let mut bits = 0x20 | 0x100 | 0x200 | 0x1000 | 0x20000;
    if aspect == vk::ImageAspectFlags::COLOR {
        if g.format_supported(vkf, vk::FormatFeatureFlags::COLOR_ATTACHMENT) {
            bits |= 0x4000; // RENDER_TARGET
        }
        if g.format_supported(vkf, vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND) {
            bits |= 0x8000; // BLENDABLE
        }
        if matches!(fmt, 28 | 29 | 87 | 91 | 24 | 10) {
            bits |= 0x80000; // DISPLAY
        }
    } else if g.format_supported(vkf, vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT) {
        bits = 0x20 | 0x10000; // TEXTURE2D | DEPTH_STENCIL
    }
    *out = bits;
    S_OK
}

/// One sample per pixel only, for now.
unsafe extern "win64" fn check_multisample_quality_levels(
    _this: u64,
    fmt: u32,
    samples: u32,
    out: *mut u32,
) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    *out = u32::from(samples == 1 && format(fmt).is_some());
    S_OK
}

unsafe extern "win64" fn check_feature_support(_this: u64, feature: u32, _data: u64, _size: u32) -> HRESULT {
    crate::com::note_once(format!("D3D11: CheckFeatureSupport({feature}) isn't answered yet"));
    E_INVALIDARG
}

unsafe extern "win64" fn get_private_data(_this: u64, _guid: u64, size: *mut u32, _data: u64) -> HRESULT {
    if !size.is_null() {
        *size = 0;
    }
    DXGI_ERROR_NOT_FOUND
}

extern "win64" fn set_private_data(_this: u64, _guid: u64, _size: u32, _data: u64) -> HRESULT {
    S_OK
}

extern "win64" fn set_private_data_interface(_this: u64, _guid: u64, _unknown: u64) -> HRESULT {
    S_OK
}

extern "win64" fn get_feature_level(_this: u64) -> u32 {
    FEATURE_LEVEL_11_0
}

unsafe extern "win64" fn get_creation_flags(this: u64) -> u32 {
    unk::data::<Device>(this).flags
}

extern "win64" fn get_device_removed_reason(_this: u64) -> HRESULT {
    S_OK
}

unsafe extern "win64" fn get_immediate_context(this: u64, out: *mut u64) {
    if out.is_null() {
        return;
    }
    let c = unk::data::<Device>(this).context.load(Ordering::Acquire);
    unk::add_ref(c);
    *out = c;
}

extern "win64" fn set_exception_mode(_this: u64, _flags: u32) -> HRESULT {
    S_OK
}

extern "win64" fn get_exception_mode(_this: u64) -> u32 {
    0
}

// ------------------------------------------------------------------ device children

unsafe fn device_out(device: u64, out: *mut u64) {
    if !out.is_null() {
        unk::add_ref(device);
        *out = device;
    }
}

unsafe extern "win64" fn context_get_device(this: u64, out: *mut u64) {
    device_out(unk::data::<Context>(this).device, out)
}

unsafe extern "win64" fn texture_get_device(this: u64, out: *mut u64) {
    device_out(unk::data::<Texture>(this).device, out)
}

unsafe extern "win64" fn rtv_get_device(this: u64, out: *mut u64) {
    device_out(unk::data::<RenderTargetView>(this).device, out)
}

/// `D3D11_RESOURCE_DIMENSION_TEXTURE2D`.
unsafe extern "win64" fn texture_get_type(_this: u64, out: *mut u32) {
    if !out.is_null() {
        *out = 3;
    }
}

extern "win64" fn set_eviction_priority(_this: u64, _priority: u32) {}

extern "win64" fn get_eviction_priority(_this: u64) -> u32 {
    0x5000_0000 // DXGI_RESOURCE_PRIORITY_NORMAL
}

unsafe extern "win64" fn texture_get_desc(this: u64, out: *mut Tex2DDesc) {
    if !out.is_null() {
        *out = unk::data::<Texture>(this).desc;
    }
}

unsafe extern "win64" fn rtv_get_resource(this: u64, out: *mut u64) {
    if !out.is_null() {
        let t = unk::data::<RenderTargetView>(this).texture;
        unk::add_ref(t);
        *out = t;
    }
}

unsafe extern "win64" fn rtv_get_desc(this: u64, out: *mut [u32; 5]) {
    if !out.is_null() {
        *out = unk::data::<RenderTargetView>(this).desc;
    }
}

// ------------------------------------------------------------------ the immediate context

/// `Map(resource, subresource, type, flags, &mapped)`: staging textures.
unsafe extern "win64" fn map(
    _this: u64,
    resource: u64,
    sub: u32,
    _kind: u32,
    _flags: u32,
    out: *mut Mapped,
) -> HRESULT {
    if !unk::is(resource, texture_class()) || sub != 0 {
        return E_INVALIDARG;
    }
    let t = unk::data::<Texture>(resource);
    let Storage::Host(buf) = &t.storage else {
        return E_INVALIDARG; // only staging (and, later, dynamic) resources map
    };
    if !out.is_null() {
        let row = t.desc.width * t.bytes_per_pixel;
        out.write(Mapped {
            data: buf.as_ptr() as *mut u8,
            row_pitch: row,
            depth_pitch: row * t.desc.height,
        });
    }
    S_OK
}

extern "win64" fn unmap(_this: u64, _resource: u64, _sub: u32) {}

/// Render targets aren't drawn to yet; binding them is accepted.
extern "win64" fn om_set_render_targets(_this: u64, _count: u32, _views: u64, _depth: u64) {}

extern "win64" fn rs_set_viewports(_this: u64, _count: u32, _viewports: u64) {}

extern "win64" fn clear_state(_this: u64) {}

/// Work already ran synchronously.
extern "win64" fn flush(_this: u64) {}

/// `D3D11_DEVICE_CONTEXT_IMMEDIATE`.
extern "win64" fn context_get_type(_this: u64) -> u32 {
    0
}

extern "win64" fn context_get_flags(_this: u64) -> u32 {
    0
}

/// `ClearRenderTargetView(view, color[4])`.
unsafe extern "win64" fn clear_render_target_view(_this: u64, view: u64, color: *const [f32; 4]) {
    if !unk::is(view, rtv_class()) || color.is_null() {
        return;
    }
    let tex = unk::data::<Texture>(unk::data::<RenderTargetView>(view).texture);
    let (Storage::Image(image, aspect), Some(g)) = (&tex.storage, gpu()) else {
        return;
    };
    let value = vk::ClearColorValue { float32: *color };
    let r = g.submit(|cb| {
        g.transition(cb, image, *aspect, vk::ImageLayout::TRANSFER_DST_OPTIMAL);
        g.device.cmd_clear_color_image(
            cb,
            image.image,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            &value,
            &[crate::vk::range(*aspect)],
        );
    });
    if let Err(e) = r {
        eprintln!("hematite: ClearRenderTargetView: {e}");
    }
}

/// `CopyResource(dst, src)`: same-sized textures, any mix of GPU images and
/// staging buffers.
unsafe extern "win64" fn copy_resource(_this: u64, dst: u64, src: u64) {
    if !unk::is(dst, texture_class()) || !unk::is(src, texture_class()) {
        crate::com::note_once("D3D11: CopyResource only handles 2D textures so far".into());
        return;
    }
    let (d, s) = (unk::data::<Texture>(dst), unk::data::<Texture>(src));
    let Some(g) = gpu() else { return };
    let r = match (&d.storage, &s.storage) {
        (Storage::Host(db), Storage::Image(si, aspect)) => g.submit(|cb| {
            g.transition(cb, si, *aspect, vk::ImageLayout::TRANSFER_SRC_OPTIMAL);
            g.device.cmd_copy_image_to_buffer(
                cb,
                si.image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                db.buffer,
                &[buffer_image_copy(&s.desc, *aspect)],
            );
        }),
        (Storage::Image(di, aspect), Storage::Host(sb)) => g.submit(|cb| {
            g.transition(cb, di, *aspect, vk::ImageLayout::TRANSFER_DST_OPTIMAL);
            g.device.cmd_copy_buffer_to_image(
                cb,
                sb.buffer,
                di.image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[buffer_image_copy(&d.desc, *aspect)],
            );
        }),
        (Storage::Image(di, da), Storage::Image(si, sa)) => g.submit(|cb| {
            g.transition(cb, si, *sa, vk::ImageLayout::TRANSFER_SRC_OPTIMAL);
            g.transition(cb, di, *da, vk::ImageLayout::TRANSFER_DST_OPTIMAL);
            let region = vk::ImageCopy::default()
                .src_subresource(crate::vk::layers(*sa))
                .dst_subresource(crate::vk::layers(*da))
                .extent(vk::Extent3D {
                    width: d.desc.width.min(s.desc.width),
                    height: d.desc.height.min(s.desc.height),
                    depth: 1,
                });
            g.device.cmd_copy_image(
                cb,
                si.image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                di.image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[region],
            );
        }),
        (Storage::Host(db), Storage::Host(sb)) => {
            std::ptr::copy_nonoverlapping(sb.ptr as *const u8, db.ptr as *mut u8, db.size.min(sb.size) as usize);
            Ok(())
        }
    };
    if let Err(e) = r {
        eprintln!("hematite: CopyResource: {e}");
    }
}
