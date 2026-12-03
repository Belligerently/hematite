// SPDX-License-Identifier: GPL-3.0-or-later
//! Direct3D 11 on Vulkan.
//!
//! - `mod.rs`: `D3D11CreateDevice`, the device and what it creates
//!   (buffers, 2D textures, views, state objects, shaders, input layouts);
//! - `context.rs`: the immediate context (state, draws, clears, copies,
//!   `Map`);
//! - `dxgi.rs`: the DXGI side (adapter, `IDXGIDevice`, swap chains);
//! - `dxbc.rs` and `spirv.rs`: shader translation.
//!
//! Objects are classic COM objects (`unk.rs`); unwritten methods are named
//! traps. The Vulkan side is in `vk.rs`.

#![allow(clippy::missing_safety_doc, clippy::too_many_arguments)]

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use ash::vk;

use crate::com::{guid, Guid, HRESULT, S_OK};
use crate::unk::{self, UnkClass};
use crate::vk::{gpu, Buffer, Image, ImageDesc, View};
use crate::ExportAddr;

const S_FALSE: HRESULT = 1;
const E_FAIL: HRESULT = 0x8000_4005u32 as i32;
const E_INVALIDARG: HRESULT = 0x8007_0057u32 as i32;
const E_OUTOFMEMORY: HRESULT = 0x8007_000Eu32 as i32;
const DXGI_ERROR_NOT_FOUND: HRESULT = 0x887A_0002u32 as i32;
const DXGI_ERROR_UNSUPPORTED: HRESULT = 0x887A_0004u32 as i32;

const FEATURE_LEVEL_11_0: u32 = 0xb000;

const fn iid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> Guid {
    guid(d1, d2, d3, d4)
}

const IID_DEVICE: Guid = iid(
    0xdb6f6ddb,
    0xac77,
    0x4e88,
    [0x82, 0x53, 0x81, 0x9d, 0xf9, 0xbb, 0xf1, 0x40],
);
const IID_DEVICE1: Guid = iid(
    0xa04bfb29,
    0x08ef,
    0x43d6,
    [0xa4, 0x9c, 0xa9, 0xbd, 0xbd, 0xcb, 0xe6, 0x86],
);
const IID_CONTEXT: Guid = iid(
    0xc0bfa96c,
    0xe089,
    0x44fb,
    [0x8e, 0xaf, 0x26, 0xf8, 0x79, 0x61, 0x90, 0xda],
);
const IID_CONTEXT1: Guid = iid(
    0xbb2c6faa,
    0xb5fb,
    0x4082,
    [0x8e, 0x6b, 0x38, 0x8b, 0x8c, 0xfa, 0x90, 0xe1],
);
const IID_CHILD: Guid = iid(
    0x1841e5c8,
    0x16b0,
    0x489b,
    [0xbc, 0xc8, 0x44, 0xcf, 0xb0, 0xd5, 0xde, 0xae],
);
const IID_RESOURCE: Guid = iid(
    0xdc8e63f3,
    0xd12b,
    0x4952,
    [0xb4, 0x7b, 0x5e, 0x45, 0x02, 0x6a, 0x86, 0x2d],
);
const IID_BUFFER: Guid = iid(
    0x48570b85,
    0xd1ee,
    0x4fcd,
    [0xa2, 0x50, 0xeb, 0x35, 0x07, 0x22, 0xb0, 0x37],
);
const IID_TEXTURE2D: Guid = iid(
    0x6f15aaf2,
    0xd208,
    0x4e89,
    [0x9a, 0xb4, 0x48, 0x95, 0x35, 0xd3, 0x4f, 0x9c],
);
const IID_VIEW: Guid = iid(
    0x839d1216,
    0xbb2e,
    0x412b,
    [0xb7, 0xf4, 0xa9, 0xdb, 0xeb, 0xe0, 0x8e, 0xd1],
);
const IID_RTV: Guid = iid(
    0xdfdba067,
    0x0b8d,
    0x4865,
    [0x87, 0x5b, 0xd7, 0xb4, 0x51, 0x6c, 0xc1, 0x64],
);
const IID_SRV: Guid = iid(
    0xb0e06fe0,
    0x8192,
    0x4e1a,
    [0xb1, 0xca, 0x36, 0xd7, 0x41, 0x47, 0x10, 0xb2],
);
const IID_DSV: Guid = iid(
    0x9fdac92a,
    0x1876,
    0x48c3,
    [0xaf, 0xad, 0x25, 0xb9, 0x4f, 0x84, 0xa9, 0xb6],
);
const IID_INPUT_LAYOUT: Guid = iid(
    0xe4819ddc,
    0x4cf0,
    0x4025,
    [0xbd, 0x26, 0x5d, 0xe8, 0x2a, 0x3e, 0x07, 0xb7],
);
const IID_VS: Guid = iid(
    0x3b301d64,
    0xd678,
    0x4289,
    [0x88, 0x97, 0x22, 0xf8, 0x92, 0x8b, 0x72, 0xf3],
);
const IID_GS: Guid = iid(
    0x38325b96,
    0xeffb,
    0x4022,
    [0xba, 0x02, 0x2e, 0x79, 0x5b, 0x70, 0x27, 0x5c],
);
const IID_PS: Guid = iid(
    0xea82e40d,
    0x51dc,
    0x4f33,
    [0x93, 0xd4, 0xdb, 0x7c, 0x91, 0x25, 0xae, 0x8c],
);
const IID_BLEND: Guid = iid(
    0x75b68faa,
    0x347d,
    0x4159,
    [0x8f, 0x45, 0xa0, 0x64, 0x0f, 0x01, 0xcd, 0x9a],
);
const IID_DEPTH: Guid = iid(
    0x03823efb,
    0x8d8f,
    0x4e1c,
    [0x9a, 0xa2, 0xf6, 0x4b, 0xb2, 0xcb, 0xfd, 0xf1],
);
const IID_RASTER: Guid = iid(
    0x9bb4ab81,
    0xab1a,
    0x4d8f,
    [0xb5, 0x06, 0xfc, 0x04, 0x20, 0x0b, 0x6e, 0xe7],
);
const IID_SAMPLER: Guid = iid(
    0xda6fea51,
    0x564c,
    0x4487,
    [0x98, 0x10, 0xf0, 0xd0, 0xf9, 0xb4, 0xe3, 0xa5],
);

pub fn resolve(name: &str) -> Option<ExportAddr> {
    match name {
        "D3D11CreateDevice" => Some(d3d11_create_device as *const () as usize),
        _ => None,
    }
}

/// Direct3D 11 is on when there's a Vulkan 1.3 GPU; `HEMATITE_D3D11=0`
/// turns it off (titles then fall back as on a PC without Direct3D).
pub(crate) fn enabled() -> bool {
    std::env::var_os("HEMATITE_D3D11").is_none_or(|v| v != "0") && gpu().is_some()
}

macro_rules! p {
    ($f:expr) => {
        $f as *const () as usize
    };
}

/// `names` in vtable order; those listed in `imps` are implemented.
pub(crate) fn table(names: &[&'static str], imps: &[(&'static str, usize)]) -> Vec<(&'static str, Option<usize>)> {
    names
        .iter()
        .map(|n| (*n, imps.iter().find(|(m, _)| m == n).map(|(_, f)| *f)))
        .collect()
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// A process-unique id for cache keys (pointers are reused after frees).
pub(crate) fn new_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

pub(crate) unsafe fn rd<T: Copy>(p: u64, off: u64) -> T {
    ((p + off) as *const T).read_unaligned()
}

// ------------------------------------------------------------------ formats

#[derive(Clone, Copy, Debug)]
pub(crate) struct Fmt {
    pub vk: vk::Format,
    /// Block width/height in texels and bytes per block.
    pub block: (u32, u32, u32),
    pub aspect: vk::ImageAspectFlags,
}

impl Fmt {
    fn row_bytes(&self, width: u32) -> u32 {
        width.div_ceil(self.block.0) * self.block.2
    }
    fn rows(&self, height: u32) -> u32 {
        height.div_ceil(self.block.1)
    }
}

/// A DXGI format as Vulkan sees it. Typeless formats map to their UNORM
/// (or float) form; `depth` picks the depth format for typeless depth
/// textures.
pub(crate) fn format(dxgi: u32, depth: bool) -> Option<Fmt> {
    use vk::Format as F;
    let c = vk::ImageAspectFlags::COLOR;
    let d = vk::ImageAspectFlags::DEPTH;
    let ds = vk::ImageAspectFlags::DEPTH | vk::ImageAspectFlags::STENCIL;
    let plain = |vk, bytes| Fmt {
        vk,
        block: (1, 1, bytes),
        aspect: c,
    };
    let bc = |vk, bytes| Fmt {
        vk,
        block: (4, 4, bytes),
        aspect: c,
    };
    let d24 = || {
        let g = gpu();
        let f = if g
            .is_none_or(|g| g.format_supported(F::D24_UNORM_S8_UINT, vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT))
        {
            F::D24_UNORM_S8_UINT
        } else {
            F::D32_SFLOAT_S8_UINT
        };
        Fmt {
            vk: f,
            block: (1, 1, 4),
            aspect: ds,
        }
    };
    Some(match dxgi {
        1 | 2 => plain(F::R32G32B32A32_SFLOAT, 16),
        3 => plain(F::R32G32B32A32_UINT, 16),
        4 => plain(F::R32G32B32A32_SINT, 16),
        5 | 6 => plain(F::R32G32B32_SFLOAT, 12),
        7 => plain(F::R32G32B32_UINT, 12),
        8 => plain(F::R32G32B32_SINT, 12),
        9 | 10 => plain(F::R16G16B16A16_SFLOAT, 8),
        11 => plain(F::R16G16B16A16_UNORM, 8),
        12 => plain(F::R16G16B16A16_UINT, 8),
        13 => plain(F::R16G16B16A16_SNORM, 8),
        14 => plain(F::R16G16B16A16_SINT, 8),
        15 | 16 => plain(F::R32G32_SFLOAT, 8),
        17 => plain(F::R32G32_UINT, 8),
        18 => plain(F::R32G32_SINT, 8),
        19..=22 => Fmt {
            vk: F::D32_SFLOAT_S8_UINT,
            block: (1, 1, 8),
            aspect: ds,
        },
        23 | 24 => plain(F::A2B10G10R10_UNORM_PACK32, 4),
        25 => plain(F::A2B10G10R10_UINT_PACK32, 4),
        26 => plain(F::B10G11R11_UFLOAT_PACK32, 4),
        27 | 28 => plain(F::R8G8B8A8_UNORM, 4),
        29 => plain(F::R8G8B8A8_SRGB, 4),
        30 => plain(F::R8G8B8A8_UINT, 4),
        31 => plain(F::R8G8B8A8_SNORM, 4),
        32 => plain(F::R8G8B8A8_SINT, 4),
        33 | 34 => plain(F::R16G16_SFLOAT, 4),
        35 => plain(F::R16G16_UNORM, 4),
        36 => plain(F::R16G16_UINT, 4),
        37 => plain(F::R16G16_SNORM, 4),
        38 => plain(F::R16G16_SINT, 4),
        39 if depth => Fmt {
            vk: F::D32_SFLOAT,
            block: (1, 1, 4),
            aspect: d,
        },
        40 => Fmt {
            vk: F::D32_SFLOAT,
            block: (1, 1, 4),
            aspect: d,
        },
        39 | 41 => plain(F::R32_SFLOAT, 4),
        42 => plain(F::R32_UINT, 4),
        43 => plain(F::R32_SINT, 4),
        44..=47 => d24(),
        48 | 49 => plain(F::R8G8_UNORM, 2),
        50 => plain(F::R8G8_UINT, 2),
        51 => plain(F::R8G8_SNORM, 2),
        52 => plain(F::R8G8_SINT, 2),
        53 if depth => Fmt {
            vk: F::D16_UNORM,
            block: (1, 1, 2),
            aspect: d,
        },
        55 => Fmt {
            vk: F::D16_UNORM,
            block: (1, 1, 2),
            aspect: d,
        },
        54 => plain(F::R16_SFLOAT, 2),
        53 | 56 => plain(F::R16_UNORM, 2),
        57 => plain(F::R16_UINT, 2),
        58 => plain(F::R16_SNORM, 2),
        59 => plain(F::R16_SINT, 2),
        60 | 61 | 65 => plain(F::R8_UNORM, 1),
        62 => plain(F::R8_UINT, 1),
        63 => plain(F::R8_SNORM, 1),
        64 => plain(F::R8_SINT, 1),
        70 | 71 => bc(F::BC1_RGBA_UNORM_BLOCK, 8),
        72 => bc(F::BC1_RGBA_SRGB_BLOCK, 8),
        73 | 74 => bc(F::BC2_UNORM_BLOCK, 16),
        75 => bc(F::BC2_SRGB_BLOCK, 16),
        76 | 77 => bc(F::BC3_UNORM_BLOCK, 16),
        78 => bc(F::BC3_SRGB_BLOCK, 16),
        79 | 80 => bc(F::BC4_UNORM_BLOCK, 8),
        81 => bc(F::BC4_SNORM_BLOCK, 8),
        82 | 83 => bc(F::BC5_UNORM_BLOCK, 16),
        84 => bc(F::BC5_SNORM_BLOCK, 16),
        85 => plain(F::R5G6B5_UNORM_PACK16, 2),
        86 => plain(F::A1R5G5B5_UNORM_PACK16, 2),
        87 | 88 | 90 | 92 => plain(F::B8G8R8A8_UNORM, 4),
        91 | 93 => plain(F::B8G8R8A8_SRGB, 4),
        94 | 95 => bc(F::BC6H_UFLOAT_BLOCK, 16),
        96 => bc(F::BC6H_SFLOAT_BLOCK, 16),
        97 | 98 => bc(F::BC7_UNORM_BLOCK, 16),
        99 => bc(F::BC7_SRGB_BLOCK, 16),
        // DXGI's B4G4R4A4 has blue in the low bits, alpha in the high ones:
        // Vulkan's A4R4G4B4 (its B4G4R4A4 is the reverse).
        115 => plain(F::A4R4G4B4_UNORM_PACK16, 2),
        _ => return None,
    })
}

/// Formats as vertex attributes.
pub(crate) fn vertex_format(dxgi: u32) -> Option<vk::Format> {
    format(dxgi, false).map(|f| f.vk)
}

// ------------------------------------------------------------------ method tables

pub(crate) const DEVICE_CHILD: [&str; 4] = [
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

const DEVICE1_METHODS: [&str; 7] = [
    "GetImmediateContext1",
    "CreateDeferredContext1",
    "CreateBlendState1",
    "CreateRasterizerState1",
    "CreateDeviceContextState",
    "OpenSharedResource1",
    "OpenSharedResourceByName",
];

// ------------------------------------------------------------------ objects

pub(crate) struct Device {
    pub context: AtomicU64,
    pub flags: u32,
    pub cache: context::Caches,
}

impl Drop for Device {
    fn drop(&mut self) {
        let c = self.context.load(Ordering::Acquire);
        if c != 0 {
            unsafe { unk::release(c) };
        }
    }
}

/// `D3D11_BUFFER_DESC`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BufferDesc {
    pub size: u32,
    pub usage: u32,
    pub bind: u32,
    pub cpu: u32,
    pub misc: u32,
    pub stride: u32,
}

/// `D3D11_TEXTURE2D_DESC`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Tex2DDesc {
    pub width: u32,
    pub height: u32,
    pub mips: u32,
    pub array: u32,
    pub format: u32,
    pub samples: u32,
    pub quality: u32,
    pub usage: u32,
    pub bind: u32,
    pub cpu: u32,
    pub misc: u32,
}

pub(crate) const USAGE_DYNAMIC: u32 = 2;
pub(crate) const USAGE_STAGING: u32 = 3;
const BIND_VERTEX: u32 = 0x1;
const BIND_INDEX: u32 = 0x2;
const BIND_CONSTANT: u32 = 0x4;
const BIND_SHADER_RESOURCE: u32 = 0x8;
const BIND_RENDER_TARGET: u32 = 0x20;
const BIND_DEPTH_STENCIL: u32 = 0x40;
const BIND_UNORDERED_ACCESS: u32 = 0x80;
const MISC_TEXTURECUBE: u32 = 0x4;

/// `D3D11_SUBRESOURCE_DATA`.
#[repr(C)]
pub(crate) struct SubresourceData {
    sys_mem: *const u8,
    pitch: u32,
    slice_pitch: u32,
}

/// A buffer: its current Vulkan buffer (renamed by `Map(WRITE_DISCARD)`).
pub(crate) struct BufferRes {
    pub desc: BufferDesc,
    pub host: bool,
    pub current: Mutex<Arc<Buffer>>,
    /// Earlier versions of a renamed buffer, with the submission count at
    /// which they were replaced: reusable once that has completed.
    pub spare: Mutex<Vec<(u64, Arc<Buffer>)>>,
}

/// A 2D texture (with mips and array layers): a GPU image, or for
/// staging textures a host buffer holding every subresource.
pub(crate) struct TextureRes {
    pub desc: Tex2DDesc,
    pub fmt: Fmt,
    pub image: Option<Image>,
    pub host: Option<Buffer>,
    /// Dynamic textures: the subresource being written by `Map`.
    pub upload: Mutex<Option<(u32, Buffer)>>,
}

pub(crate) enum Resource {
    Buffer(BufferRes),
    Texture(TextureRes),
}

pub(crate) struct Child<T> {
    pub device: u64,
    pub id: u64,
    pub inner: T,
}

impl TextureRes {
    /// Where subresource `sub` lives in a staging buffer: offset, row pitch,
    /// slice pitch, and its size in texels.
    pub fn layout(&self, sub: u32) -> (u64, u32, u32, u32, u32) {
        let mips = self.desc.mips.max(1);
        let mut offset = 0u64;
        for s in 0..=sub {
            let mip = s % mips;
            let w = (self.desc.width >> mip).max(1);
            let h = (self.desc.height >> mip).max(1);
            let row = self.fmt.row_bytes(w);
            let size = row as u64 * self.fmt.rows(h) as u64;
            if s == sub {
                return (offset, row, size as u32, w, h);
            }
            offset += size.next_multiple_of(16);
        }
        unreachable!()
    }
    /// Where texel (x, y) of subresource `sub` sits in host memory (x and y
    /// are rounded down to whole blocks for compressed formats).
    pub fn texel_offset(&self, sub: u32, x: u32, y: u32) -> u64 {
        let (off, row, ..) = self.layout(sub);
        off + (y / self.fmt.block.1) as u64 * row as u64 + (x / self.fmt.block.0) as u64 * self.fmt.block.2 as u64
    }
    pub fn total_size(&self) -> u64 {
        let n = self.desc.mips.max(1) * self.desc.array.max(1);
        let (off, _, size, _, _) = self.layout(n - 1);
        off + size as u64
    }
    pub fn subresources(&self) -> u32 {
        self.desc.mips.max(1) * self.desc.array.max(1)
    }
    pub fn copy_aspect(&self) -> vk::ImageAspectFlags {
        if self.fmt.aspect.contains(vk::ImageAspectFlags::DEPTH) {
            vk::ImageAspectFlags::DEPTH
        } else {
            self.fmt.aspect
        }
    }
    /// A buffer ↔ image copy of one subresource.
    pub fn region(&self, sub: u32, buffer_offset: u64) -> vk::BufferImageCopy {
        let mips = self.desc.mips.max(1);
        let (_, row, _, w, h) = self.layout(sub);
        vk::BufferImageCopy::default()
            .buffer_offset(buffer_offset)
            .buffer_row_length(row / self.fmt.block.2 * self.fmt.block.0)
            .image_subresource(vk::ImageSubresourceLayers {
                aspect_mask: self.copy_aspect(),
                mip_level: sub % mips,
                base_array_layer: sub / mips,
                layer_count: 1,
            })
            .image_extent(vk::Extent3D {
                width: w,
                height: h,
                depth: 1,
            })
    }
}

pub(crate) struct RtvData {
    pub resource: u64,
    pub desc: [u32; 5],
    pub view: View,
    pub format: vk::Format,
    pub extent: vk::Extent2D,
    pub range: vk::ImageSubresourceRange,
}

pub(crate) struct SrvData {
    pub resource: u64,
    pub desc: [u32; 6],
    pub view: View,
}

pub(crate) struct DsvData {
    pub resource: u64,
    pub desc: [u32; 6],
    pub view: View,
    pub format: vk::Format,
    pub stencil: bool,
    pub extent: vk::Extent2D,
    pub range: vk::ImageSubresourceRange,
}

impl Drop for RtvData {
    fn drop(&mut self) {
        unsafe { unk::release(self.resource) };
    }
}
impl Drop for SrvData {
    fn drop(&mut self) {
        unsafe { unk::release(self.resource) };
    }
}
impl Drop for DsvData {
    fn drop(&mut self) {
        unsafe { unk::release(self.resource) };
    }
}

/// A shader: its translation (or why it couldn't be translated).
pub(crate) struct ShaderData {
    pub compiled: Result<spirv::Compiled, String>,
    pub module: vk::ShaderModule,
}

impl Drop for ShaderData {
    fn drop(&mut self) {
        if let (Some(g), false) = (gpu(), self.module == vk::ShaderModule::null()) {
            unsafe {
                let _ = g.flush();
                g.device.destroy_shader_module(self.module, None);
            }
        }
    }
}

/// `D3D11_INPUT_ELEMENT_DESC`, kept.
#[derive(Clone, Debug)]
pub(crate) struct InputElement {
    pub name: String,
    pub index: u32,
    pub format: u32,
    pub slot: u32,
    pub offset: u32,
    pub per_instance: bool,
}

pub(crate) struct SamplerData {
    pub desc: [u32; 13],
    pub sampler: vk::Sampler,
}

impl Drop for SamplerData {
    fn drop(&mut self) {
        if let Some(g) = gpu() {
            unsafe {
                let _ = g.flush();
                g.device.destroy_sampler(self.sampler, None);
            }
        }
    }
}

// ------------------------------------------------------------------ classes

fn child_class(
    name: &'static str,
    iids: Vec<Guid>,
    extra: &[&'static str],
    imps: Vec<(&'static str, usize)>,
) -> UnkClass {
    let mut names: Vec<&'static str> = DEVICE_CHILD.to_vec();
    names.extend_from_slice(extra);
    let mut all = vec![
        ("GetDevice", p!(child_get_device)),
        ("GetPrivateData", p!(get_private_data)),
        ("SetPrivateData", p!(set_private_data)),
        ("SetPrivateDataInterface", p!(set_private_data_interface)),
    ];
    all.extend(imps);
    let mut ids = vec![IID_CHILD];
    ids.extend(iids);
    UnkClass::new(name, ids, table(&names, &all))
}

macro_rules! class {
    ($fn:ident, $build:expr) => {
        pub(crate) fn $fn() -> &'static UnkClass {
            static C: OnceLock<UnkClass> = OnceLock::new();
            C.get_or_init(|| $build)
        }
    };
}

pub(crate) mod compiler;
mod context;
mod dxbc;
pub(crate) mod dxgi;
pub(crate) mod spirv;

class!(device_class, {
    let mut names: Vec<&'static str> = DEVICE_METHODS.to_vec();
    names.extend_from_slice(&DEVICE1_METHODS);
    UnkClass::new(
        "ID3D11Device",
        vec![IID_DEVICE, IID_DEVICE1],
        table(
            &names,
            &[
                ("CreateBuffer", p!(create_buffer)),
                ("CreateTexture2D", p!(create_texture_2d)),
                ("CreateShaderResourceView", p!(create_srv)),
                ("CreateRenderTargetView", p!(create_rtv)),
                ("CreateDepthStencilView", p!(create_dsv)),
                ("CreateInputLayout", p!(create_input_layout)),
                ("CreateVertexShader", p!(create_vertex_shader)),
                ("CreatePixelShader", p!(create_pixel_shader)),
                ("CreateGeometryShader", p!(create_geometry_shader)),
                ("CreateGeometryShaderWithStreamOutput", p!(create_so_shader)),
                ("CreateHullShader", p!(create_unsupported_shader)),
                ("CreateDomainShader", p!(create_unsupported_shader)),
                ("CreateComputeShader", p!(create_unsupported_shader)),
                ("CreateBlendState", p!(create_blend_state)),
                ("CreateBlendState1", p!(create_blend_state1)),
                ("CreateDepthStencilState", p!(create_depth_state)),
                ("CreateRasterizerState", p!(create_raster_state)),
                ("CreateRasterizerState1", p!(create_raster_state)),
                ("CreateSamplerState", p!(create_sampler_state)),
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
                ("GetImmediateContext1", p!(get_immediate_context)),
                ("SetExceptionMode", p!(set_exception_mode)),
                ("GetExceptionMode", p!(get_exception_mode)),
            ],
        ),
    )
    .with_extra(dxgi::device_extra_qi)
});

class!(buffer_class, {
    child_class(
        "ID3D11Buffer",
        vec![IID_RESOURCE, IID_BUFFER],
        &["GetType", "SetEvictionPriority", "GetEvictionPriority", "GetDesc"],
        vec![
            ("GetType", p!(buffer_get_type)),
            ("SetEvictionPriority", p!(set_eviction_priority)),
            ("GetEvictionPriority", p!(get_eviction_priority)),
            ("GetDesc", p!(buffer_get_desc)),
        ],
    )
});

class!(texture_class, {
    child_class(
        "ID3D11Texture2D",
        vec![IID_RESOURCE, IID_TEXTURE2D],
        &["GetType", "SetEvictionPriority", "GetEvictionPriority", "GetDesc"],
        vec![
            ("GetType", p!(texture_get_type)),
            ("SetEvictionPriority", p!(set_eviction_priority)),
            ("GetEvictionPriority", p!(get_eviction_priority)),
            ("GetDesc", p!(texture_get_desc)),
        ],
    )
    .with_extra(dxgi::texture_extra_qi)
});

class!(rtv_class, {
    child_class(
        "ID3D11RenderTargetView",
        vec![IID_VIEW, IID_RTV],
        &["GetResource", "GetDesc"],
        vec![("GetResource", p!(rtv_get_resource)), ("GetDesc", p!(rtv_get_desc))],
    )
});

class!(srv_class, {
    child_class(
        "ID3D11ShaderResourceView",
        vec![IID_VIEW, IID_SRV],
        &["GetResource", "GetDesc"],
        vec![("GetResource", p!(srv_get_resource)), ("GetDesc", p!(srv_get_desc))],
    )
});

class!(dsv_class, {
    child_class(
        "ID3D11DepthStencilView",
        vec![IID_VIEW, IID_DSV],
        &["GetResource", "GetDesc"],
        vec![("GetResource", p!(dsv_get_resource)), ("GetDesc", p!(dsv_get_desc))],
    )
});

class!(input_layout_class, {
    child_class("ID3D11InputLayout", vec![IID_INPUT_LAYOUT], &[], vec![])
});
class!(vs_class, {
    child_class("ID3D11VertexShader", vec![IID_VS], &[], vec![])
});
class!(gs_class, {
    child_class("ID3D11GeometryShader", vec![IID_GS], &[], vec![])
});
class!(ps_class, {
    child_class("ID3D11PixelShader", vec![IID_PS], &[], vec![])
});
class!(blend_class, {
    child_class(
        "ID3D11BlendState",
        vec![IID_BLEND],
        &["GetDesc", "GetDesc1"],
        vec![("GetDesc", p!(blend_get_desc)), ("GetDesc1", p!(blend_get_desc1))],
    )
});
class!(depth_class, {
    child_class(
        "ID3D11DepthStencilState",
        vec![IID_DEPTH],
        &["GetDesc"],
        vec![("GetDesc", p!(depth_get_desc))],
    )
});
class!(raster_class, {
    child_class(
        "ID3D11RasterizerState",
        vec![IID_RASTER],
        &["GetDesc", "GetDesc1"],
        vec![("GetDesc", p!(raster_get_desc)), ("GetDesc1", p!(raster_get_desc))],
    )
});
class!(sampler_class, {
    child_class(
        "ID3D11SamplerState",
        vec![IID_SAMPLER],
        &["GetDesc"],
        vec![("GetDesc", p!(sampler_get_desc))],
    )
});

/// The device a child object belongs to (any of our device children).
unsafe extern "win64" fn child_get_device(this: u64, out: *mut u64) {
    if out.is_null() {
        return;
    }
    let dev = child_device(this);
    unk::add_ref(dev);
    *out = dev;
}

/// Every device child's data starts with `Child` or is a `Resource` with
/// the device recorded; this finds it.
pub(crate) unsafe fn child_device(this: u64) -> u64 {
    if unk::is(this, buffer_class()) || unk::is(this, texture_class()) {
        return unk::data::<Child<Resource>>(this).device;
    }
    macro_rules! try_type {
        ($($t:ty),*) => {
            $(if let Some(c) = unk::try_data::<Child<$t>>(this) {
                return c.device;
            })*
        };
    }
    try_type!(
        RtvData,
        SrvData,
        DsvData,
        ShaderData,
        Vec<InputElement>,
        [u32; 66],
        [u32; 13],
        [u32; 10],
        SamplerData
    );
    if let Some(c) = unk::try_data::<context::Context>(this) {
        return c.device;
    }
    0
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
    if !enabled() {
        crate::com::note_once("D3D11: unavailable (no Vulkan 1.3 GPU, or HEMATITE_D3D11=0)".into());
        return DXGI_ERROR_UNSUPPORTED;
    }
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
    let dev = new_device(flags);
    if !context.is_null() {
        let ctx = unk::data::<Device>(dev).context.load(Ordering::Acquire);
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

pub(crate) unsafe fn new_device(flags: u32) -> u64 {
    let dev = unk::create(
        device_class(),
        Device {
            context: AtomicU64::new(0),
            flags,
            cache: context::Caches::default(),
        },
    );
    let ctx = context::new_context(dev);
    unk::data::<Device>(dev).context.store(ctx, Ordering::Release);
    dev
}

// ------------------------------------------------------------------ resources

unsafe extern "win64" fn create_buffer(
    this: u64,
    desc: *const BufferDesc,
    initial: *const SubresourceData,
    out: *mut u64,
) -> HRESULT {
    if desc.is_null() || (*desc).size == 0 {
        return E_INVALIDARG;
    }
    if out.is_null() {
        return S_FALSE;
    }
    let desc = *desc;
    let Some(g) = gpu() else { return E_FAIL };
    let mut usage = vk::BufferUsageFlags::empty();
    if desc.bind & BIND_VERTEX != 0 {
        usage |= vk::BufferUsageFlags::VERTEX_BUFFER;
    }
    if desc.bind & BIND_INDEX != 0 {
        usage |= vk::BufferUsageFlags::INDEX_BUFFER;
    }
    if desc.bind & BIND_CONSTANT != 0 {
        usage |= vk::BufferUsageFlags::UNIFORM_BUFFER;
    }
    if desc.bind & (BIND_SHADER_RESOURCE | BIND_UNORDERED_ACCESS) != 0 {
        usage |= vk::BufferUsageFlags::STORAGE_BUFFER;
        crate::com::note_once("D3D11: shader-resource and UAV buffers aren't readable by shaders yet".into());
    }
    let host = matches!(desc.usage, USAGE_DYNAMIC | USAGE_STAGING);
    // Constant buffers are read 16 bytes at a time.
    let size = (desc.size as u64).next_multiple_of(16);
    let buffer = match g.create_buffer(size, usage, host) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("hematite: D3D11 buffer: {e}");
            return E_OUTOFMEMORY;
        }
    };
    if !initial.is_null() && !(*initial).sys_mem.is_null() {
        let src = std::slice::from_raw_parts((*initial).sys_mem, desc.size as usize);
        if host {
            std::ptr::copy_nonoverlapping(src.as_ptr(), buffer.ptr as *mut u8, src.len());
        } else if let Err(e) = context::upload_buffer(g, &buffer, 0, src) {
            eprintln!("hematite: D3D11 buffer upload: {e}");
            return E_FAIL;
        }
    }
    *out = unk::create(
        buffer_class(),
        Child {
            device: this,
            id: new_id(),
            inner: Resource::Buffer(BufferRes {
                desc,
                host,
                current: Mutex::new(Arc::new(buffer)),
                spare: Mutex::new(Vec::new()),
            }),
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

pub(crate) unsafe fn new_texture(
    device: u64,
    desc: Tex2DDesc,
    initial: *const SubresourceData,
) -> Result<u64, HRESULT> {
    let depth_bind = desc.bind & BIND_DEPTH_STENCIL != 0;
    let Some(fmt) = format(desc.format, depth_bind) else {
        crate::com::note_once(format!("D3D11: texture format {} isn't supported yet", desc.format));
        return Err(E_INVALIDARG);
    };
    if desc.width == 0 || desc.height == 0 {
        return Err(E_INVALIDARG);
    }
    let mut desc = desc;
    if desc.mips == 0 {
        desc.mips = 32 - desc.width.max(desc.height).leading_zeros();
    }
    desc.array = desc.array.max(1);
    if desc.samples > 1 {
        crate::com::note_once("D3D11: multisampled textures are created single-sampled for now".into());
    }
    let g = gpu().ok_or(E_FAIL)?;
    let mut tex = TextureRes {
        desc,
        fmt,
        image: None,
        host: None,
        upload: Mutex::new(None),
    };
    if desc.usage == USAGE_STAGING {
        let host = g.create_host_buffer(tex.total_size()).map_err(|_| E_OUTOFMEMORY)?;
        tex.host = Some(host);
    } else {
        let mut usage =
            vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::SAMPLED;
        if desc.bind & BIND_RENDER_TARGET != 0 {
            usage |= vk::ImageUsageFlags::COLOR_ATTACHMENT;
        }
        if depth_bind {
            usage |= vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT;
        }
        if desc.bind & BIND_UNORDERED_ACCESS != 0 {
            usage |= vk::ImageUsageFlags::STORAGE;
        }
        let image = g
            .create_image(&ImageDesc {
                width: desc.width,
                height: desc.height,
                depth: 1,
                mips: desc.mips,
                layers: desc.array,
                format: fmt.vk,
                usage,
                aspect: fmt.aspect,
                cube: desc.misc & MISC_TEXTURECUBE != 0,
            })
            .map_err(|e| {
                eprintln!("hematite: D3D11 texture: {e}");
                E_OUTOFMEMORY
            })?;
        tex.image = Some(image);
    }
    if !initial.is_null() {
        // One D3D11_SUBRESOURCE_DATA per subresource, mip-major per layer.
        let staging = match &tex.host {
            Some(_) => None,
            None => Some(g.create_host_buffer(tex.total_size()).map_err(|_| E_OUTOFMEMORY)?),
        };
        let dst_buf = tex.host.as_ref().or(staging.as_ref()).unwrap();
        for sub in 0..tex.subresources() {
            let data = &*initial.add(sub as usize);
            if data.sys_mem.is_null() {
                continue;
            }
            let (off, row, _, _, h) = tex.layout(sub);
            copy_rows(
                data.sys_mem,
                data.pitch,
                (dst_buf.ptr as *mut u8).add(off as usize),
                row,
                row,
                fmt.rows(h),
            );
        }
        if let (Some(staging), Some(image)) = (staging.as_ref(), tex.image.as_ref()) {
            let regions: Vec<_> = (0..tex.subresources())
                .map(|s| tex.region(s, tex.layout(s).0))
                .collect();
            g.outside(|cb| {
                g.device
                    .cmd_copy_buffer_to_image(cb, staging.buffer, image.image, vk::ImageLayout::GENERAL, &regions)
            });
            // The staging buffer goes once the copy has run.
        }
        drop(staging);
    }
    Ok(unk::create(
        texture_class(),
        Child {
            device,
            id: new_id(),
            inner: Resource::Texture(tex),
        },
    ))
}

unsafe extern "win64" fn create_texture_2d(
    this: u64,
    desc: *const Tex2DDesc,
    initial: *const SubresourceData,
    out: *mut u64,
) -> HRESULT {
    if desc.is_null() {
        return E_INVALIDARG;
    }
    if out.is_null() {
        return S_FALSE;
    }
    match new_texture(this, *desc, initial) {
        Ok(t) => {
            *out = t;
            S_OK
        }
        Err(hr) => hr,
    }
}

pub(crate) unsafe fn texture_of(p: u64) -> Option<&'static TextureRes> {
    if !unk::is(p, texture_class()) {
        return None;
    }
    match &unk::data::<Child<Resource>>(p).inner {
        Resource::Texture(t) => Some(t),
        _ => None,
    }
}

pub(crate) unsafe fn buffer_of(p: u64) -> Option<&'static BufferRes> {
    if !unk::is(p, buffer_class()) {
        return None;
    }
    match &unk::data::<Child<Resource>>(p).inner {
        Resource::Buffer(b) => Some(b),
        _ => None,
    }
}

unsafe extern "win64" fn buffer_get_type(_this: u64, out: *mut u32) {
    if !out.is_null() {
        *out = 1; // D3D11_RESOURCE_DIMENSION_BUFFER
    }
}

unsafe extern "win64" fn texture_get_type(_this: u64, out: *mut u32) {
    if !out.is_null() {
        *out = 3;
    }
}

extern "win64" fn set_eviction_priority(_this: u64, _priority: u32) {}

extern "win64" fn get_eviction_priority(_this: u64) -> u32 {
    0x5000_0000
}

unsafe extern "win64" fn buffer_get_desc(this: u64, out: *mut BufferDesc) {
    if let (false, Some(b)) = (out.is_null(), buffer_of(this)) {
        *out = b.desc;
    }
}

unsafe extern "win64" fn texture_get_desc(this: u64, out: *mut Tex2DDesc) {
    if let (false, Some(t)) = (out.is_null(), texture_of(this)) {
        *out = t.desc;
    }
}

// ------------------------------------------------------------------ views

/// The subresource range a view description selects: for 2D textures
/// (`[format, dimension, a, b, c, d]`, as `D3D11_*_VIEW_DESC`).
fn view_range(
    tex: &TextureRes,
    dim: u32,
    d: &[u32],
    aspect: vk::ImageAspectFlags,
    srv: bool,
) -> vk::ImageSubresourceRange {
    let mips = tex.desc.mips.max(1);
    let layers = tex.desc.array.max(1);
    let (base_mip, mip_count, base_layer, layer_count) = if srv {
        // SRV: Texture2D {MostDetailedMip, MipLevels}, arrays add {First, Size}
        match dim {
            5 | 7 | 10 => (d[0], d[1], d[2], d[3]),
            9 => (d[0], d[1], 0, 6),
            _ => (d[0], d[1], 0, 1),
        }
    } else {
        // RTV/DSV: Texture2D {MipSlice}, arrays {MipSlice, First, Size}
        match dim {
            4..=6 => (d[0], 1, d[1], d[2]),
            _ => (d[0], 1, 0, 1),
        }
    };
    let base_mip = base_mip.min(mips - 1);
    let base_layer = base_layer.min(layers - 1);
    vk::ImageSubresourceRange {
        aspect_mask: aspect,
        base_mip_level: base_mip,
        level_count: if mip_count == u32::MAX || mip_count == 0 {
            mips - base_mip
        } else {
            mip_count.min(mips - base_mip)
        },
        base_array_layer: base_layer,
        layer_count: if layer_count == u32::MAX || layer_count == 0 {
            layers - base_layer
        } else {
            layer_count.min(layers - base_layer)
        },
    }
}

unsafe extern "win64" fn create_rtv(this: u64, resource: u64, desc: *const [u32; 5], out: *mut u64) -> HRESULT {
    let Some(tex) = texture_of(resource) else {
        crate::com::note_once("D3D11: render-target views of buffers aren't supported".into());
        return E_INVALIDARG;
    };
    let Some(image) = tex.image.as_ref() else {
        return E_INVALIDARG;
    };
    if out.is_null() {
        return S_FALSE;
    }
    let desc = if desc.is_null() {
        [tex.desc.format, 4, 0, 0, tex.desc.array]
    } else {
        *desc
    };
    // D3D11_RTV_DIMENSION: 4 TEXTURE2D, 5 TEXTURE2DARRAY.
    let dim = if desc[1] == 5 { 4 } else { 1 };
    let fmt = format(if desc[0] == 0 { tex.desc.format } else { desc[0] }, false).unwrap_or(tex.fmt);
    let range = view_range(tex, dim, &desc[2..], vk::ImageAspectFlags::COLOR, false);
    let range = vk::ImageSubresourceRange {
        layer_count: 1,
        ..range
    };
    let Some(g) = gpu() else { return E_FAIL };
    let view = match g.create_view(image.image, vk::ImageViewType::TYPE_2D, fmt.vk, range) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("hematite: D3D11 RTV: {e}");
            return E_INVALIDARG;
        }
    };
    unk::add_ref(resource);
    *out = unk::create(
        rtv_class(),
        Child {
            device: this,
            id: new_id(),
            inner: RtvData {
                resource,
                desc,
                view,
                format: fmt.vk,
                extent: vk::Extent2D {
                    width: (tex.desc.width >> range.base_mip_level).max(1),
                    height: (tex.desc.height >> range.base_mip_level).max(1),
                },
                range,
            },
        },
    );
    S_OK
}

unsafe extern "win64" fn create_dsv(this: u64, resource: u64, desc: *const [u32; 6], out: *mut u64) -> HRESULT {
    let Some(tex) = texture_of(resource) else {
        return E_INVALIDARG;
    };
    let Some(image) = tex.image.as_ref() else {
        return E_INVALIDARG;
    };
    if !tex.fmt.aspect.contains(vk::ImageAspectFlags::DEPTH) {
        return E_INVALIDARG;
    }
    if out.is_null() {
        return S_FALSE;
    }
    // D3D11_DEPTH_STENCIL_VIEW_DESC: format, dimension, flags, then the union.
    let desc = if desc.is_null() {
        [tex.desc.format, 3, 0, 0, 0, 0]
    } else {
        *desc
    };
    let dim = if desc[1] == 4 { 4 } else { 1 };
    let range = view_range(tex, dim, &desc[3..], tex.fmt.aspect, false);
    let range = vk::ImageSubresourceRange {
        layer_count: 1,
        ..range
    };
    let Some(g) = gpu() else { return E_FAIL };
    let view = match g.create_view(image.image, vk::ImageViewType::TYPE_2D, tex.fmt.vk, range) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("hematite: D3D11 DSV: {e}");
            return E_INVALIDARG;
        }
    };
    unk::add_ref(resource);
    *out = unk::create(
        dsv_class(),
        Child {
            device: this,
            id: new_id(),
            inner: DsvData {
                resource,
                desc,
                view,
                format: tex.fmt.vk,
                stencil: tex.fmt.aspect.contains(vk::ImageAspectFlags::STENCIL),
                extent: vk::Extent2D {
                    width: (tex.desc.width >> range.base_mip_level).max(1),
                    height: (tex.desc.height >> range.base_mip_level).max(1),
                },
                range,
            },
        },
    );
    S_OK
}

unsafe extern "win64" fn create_srv(this: u64, resource: u64, desc: *const [u32; 6], out: *mut u64) -> HRESULT {
    let Some(tex) = texture_of(resource) else {
        crate::com::note_once("D3D11: shader-resource views of buffers aren't supported yet".into());
        return E_INVALIDARG;
    };
    let Some(image) = tex.image.as_ref() else {
        return E_INVALIDARG;
    };
    if out.is_null() {
        return S_FALSE;
    }
    let cube = tex.desc.misc & MISC_TEXTURECUBE != 0;
    // D3D11_SRV_DIMENSION: 4 TEXTURE2D, 5 TEXTURE2DARRAY, 9 TEXTURECUBE, 10 TEXTURECUBEARRAY
    let desc = if desc.is_null() {
        let dim = if cube {
            9
        } else if tex.desc.array > 1 {
            5
        } else {
            4
        };
        [tex.desc.format, dim, 0, u32::MAX, 0, tex.desc.array]
    } else {
        *desc
    };
    let (kind, d) = match desc[1] {
        5 => (vk::ImageViewType::TYPE_2D_ARRAY, 5),
        9 => (vk::ImageViewType::CUBE, 9),
        10 => (vk::ImageViewType::CUBE_ARRAY, 10),
        _ => (vk::ImageViewType::TYPE_2D, 4),
    };
    let depth = tex.fmt.aspect.contains(vk::ImageAspectFlags::DEPTH);
    let vkf = if depth {
        tex.fmt.vk
    } else {
        format(if desc[0] == 0 { tex.desc.format } else { desc[0] }, false).map_or(tex.fmt.vk, |f| f.vk)
    };
    let aspect = if depth {
        vk::ImageAspectFlags::DEPTH
    } else {
        vk::ImageAspectFlags::COLOR
    };
    let mut range = view_range(tex, d, &desc[2..], aspect, true);
    if d == 10 {
        // TextureCubeArray: {MostDetailedMip, MipLevels, First2DArrayFace, NumCubes}
        range.base_array_layer = desc[4];
        range.layer_count = desc[5]
            .saturating_mul(6)
            .min(tex.desc.array - desc[4].min(tex.desc.array));
    }
    let Some(g) = gpu() else { return E_FAIL };
    // DXGI_FORMAT_A8_UNORM lives in the red channel: read it as alpha.
    let view_format = if desc[0] == 0 { tex.desc.format } else { desc[0] };
    let components = if view_format == 65 {
        vk::ComponentMapping {
            r: vk::ComponentSwizzle::ZERO,
            g: vk::ComponentSwizzle::ZERO,
            b: vk::ComponentSwizzle::ZERO,
            a: vk::ComponentSwizzle::R,
        }
    } else {
        vk::ComponentMapping::default()
    };
    let view = match g.create_view_mapped(image.image, kind, vkf, range, components) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("hematite: D3D11 SRV: {e}");
            return E_INVALIDARG;
        }
    };
    unk::add_ref(resource);
    *out = unk::create(
        srv_class(),
        Child {
            device: this,
            id: new_id(),
            inner: SrvData { resource, desc, view },
        },
    );
    S_OK
}

macro_rules! view_getters {
    ($res:ident, $desc:ident, $t:ty, $d:ty) => {
        unsafe extern "win64" fn $res(this: u64, out: *mut u64) {
            if !out.is_null() {
                let r = unk::data::<Child<$t>>(this).inner.resource;
                unk::add_ref(r);
                *out = r;
            }
        }
        unsafe extern "win64" fn $desc(this: u64, out: *mut $d) {
            if !out.is_null() {
                *out = unk::data::<Child<$t>>(this).inner.desc;
            }
        }
    };
}
view_getters!(rtv_get_resource, rtv_get_desc, RtvData, [u32; 5]);
view_getters!(srv_get_resource, srv_get_desc, SrvData, [u32; 6]);
view_getters!(dsv_get_resource, dsv_get_desc, DsvData, [u32; 6]);

// ------------------------------------------------------------------ shaders and layouts

unsafe fn create_shader(
    this: u64,
    code: *const u8,
    len: usize,
    out: *mut u64,
    want: dxbc::Stage,
    class: &'static UnkClass,
) -> HRESULT {
    if code.is_null() {
        return E_INVALIDARG;
    }
    if out.is_null() {
        return S_FALSE;
    }
    let bytes = std::slice::from_raw_parts(code, len);
    let compiled = dxbc::parse(bytes).and_then(|sh| {
        if sh.stage != want {
            return Err(format!("expected a {want:?} shader, got {:?}", sh.stage));
        }
        spirv::translate(&sh)
    });
    let mut module = vk::ShaderModule::null();
    match &compiled {
        Ok(c) => {
            let Some(g) = gpu() else { return E_FAIL };
            match g
                .device
                .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&c.spirv), None)
            {
                Ok(m) => module = m,
                Err(e) => eprintln!("hematite: D3D11 shader module: {e}"),
            }
            if std::env::var_os("HEMATITE_DUMP_SHADERS").is_some() {
                let id = NEXT_ID.load(Ordering::Relaxed);
                let _ = std::fs::write(format!("hematite-shader-{id}.dxbc"), bytes);
                let words: Vec<u8> = c.spirv.iter().flat_map(|w| w.to_le_bytes()).collect();
                let _ = std::fs::write(format!("hematite-shader-{id}.spv"), words);
            }
        }
        Err(e) => crate::com::note_once(format!("D3D11: a {want:?} shader can't be translated yet: {e}")),
    }
    *out = unk::create(
        class,
        Child {
            device: this,
            id: new_id(),
            inner: ShaderData { compiled, module },
        },
    );
    S_OK
}

unsafe extern "win64" fn create_vertex_shader(
    this: u64,
    code: *const u8,
    len: usize,
    _link: u64,
    out: *mut u64,
) -> HRESULT {
    create_shader(this, code, len, out, dxbc::Stage::Vertex, vs_class())
}

unsafe extern "win64" fn create_pixel_shader(
    this: u64,
    code: *const u8,
    len: usize,
    _link: u64,
    out: *mut u64,
) -> HRESULT {
    create_shader(this, code, len, out, dxbc::Stage::Pixel, ps_class())
}

/// Geometry, tessellation and compute shaders: not translated yet, so
/// creating one fails (titles usually fall back or report it).
unsafe extern "win64" fn create_unsupported_shader(
    _this: u64,
    code: *const u8,
    len: usize,
    _link: u64,
    out: *mut u64,
) -> HRESULT {
    crate::com::note_once("D3D11: geometry, tessellation and compute shaders aren't supported yet".into());
    if std::env::var_os("HEMATITE_DUMP_SHADERS").is_some() && !code.is_null() {
        let id = new_id();
        let _ = std::fs::write(
            format!("hematite-shader-{id}.dxbc"),
            std::slice::from_raw_parts(code, len),
        );
    }
    if !out.is_null() {
        *out = 0;
    }
    E_INVALIDARG
}

unsafe extern "win64" fn create_so_shader(
    this: u64,
    code: *const u8,
    len: usize,
    _decl: u64,
    n: u32,
    _strides: u64,
    _ns: u32,
    _rast: u32,
    link: u64,
    out: *mut u64,
) -> HRESULT {
    if n != 0 {
        crate::com::note_once("D3D11: stream output isn't supported yet".into());
        return create_unsupported_shader(this, code, len, link, out);
    }
    create_geometry_shader(this, code, len, link, out)
}

unsafe extern "win64" fn create_geometry_shader(
    this: u64,
    code: *const u8,
    len: usize,
    _link: u64,
    out: *mut u64,
) -> HRESULT {
    if gpu().is_none_or(|g| g.features.geometry_shader == vk::FALSE) {
        crate::com::note_once("D3D11: the GPU has no geometry shaders".into());
        return E_INVALIDARG;
    }
    create_shader(this, code, len, out, dxbc::Stage::Geometry, gs_class())
}

/// `CreateInputLayout(elements, count, vsBytecode, length, &layout)`;
/// `D3D11_INPUT_ELEMENT_DESC` is 32 bytes.
unsafe extern "win64" fn create_input_layout(
    this: u64,
    elems: *const u8,
    count: u32,
    _code: *const u8,
    _len: usize,
    out: *mut u64,
) -> HRESULT {
    if elems.is_null() && count > 0 {
        return E_INVALIDARG;
    }
    if out.is_null() {
        return S_FALSE;
    }
    let mut list = Vec::new();
    let mut next_offset = [0u32; 32];
    for i in 0..count as u64 {
        let e = elems as u64 + 32 * i;
        let name_ptr: *const std::ffi::c_char = rd(e, 0);
        let name = std::ffi::CStr::from_ptr(name_ptr).to_string_lossy().into_owned();
        let format: u32 = rd(e, 12);
        let slot: u32 = rd::<u32>(e, 16).min(31);
        let mut offset: u32 = rd(e, 20);
        if offset == u32::MAX {
            offset = next_offset[slot as usize]; // D3D11_APPEND_ALIGNED_ELEMENT
        }
        let size = self::format(format, false).map_or(4, |f| f.block.2);
        next_offset[slot as usize] = offset + size;
        list.push(InputElement {
            name,
            index: rd(e, 8),
            format,
            slot,
            offset,
            per_instance: rd::<u32>(e, 24) == 1,
        });
    }
    *out = unk::create(
        input_layout_class(),
        Child {
            device: this,
            id: new_id(),
            inner: list,
        },
    );
    S_OK
}

// ------------------------------------------------------------------ state objects

/// `D3D11_BLEND_DESC` (and `_DESC1`, whose extra logic-op fields we keep
/// but don't use): 2 + 8 × 8 dwords.
unsafe extern "win64" fn create_blend_state(this: u64, desc: *const u32, out: *mut u64) -> HRESULT {
    if desc.is_null() {
        return E_INVALIDARG;
    }
    if out.is_null() {
        return S_FALSE;
    }
    let mut d = [0u32; 66];
    std::ptr::copy_nonoverlapping(desc, d.as_mut_ptr(), 66);
    *out = unk::create(
        blend_class(),
        Child {
            device: this,
            id: new_id(),
            inner: d,
        },
    );
    S_OK
}

unsafe extern "win64" fn blend_get_desc(this: u64, out: *mut [u32; 66]) {
    if !out.is_null() {
        *out = unk::data::<Child<[u32; 66]>>(this).inner;
    }
}

/// `D3D11_BLEND_DESC1`: two BOOLs, then per render target 10 dwords
/// (BlendEnable, LogicOpEnable, the six blend fields, LogicOp, write mask)
/// against `D3D11_BLEND_DESC`'s 8. Logic ops aren't applied.
unsafe extern "win64" fn create_blend_state1(this: u64, desc: *const u32, out: *mut u64) -> HRESULT {
    if desc.is_null() {
        return E_INVALIDARG;
    }
    let mut d1 = [0u32; 82];
    std::ptr::copy_nonoverlapping(desc, d1.as_mut_ptr(), 82);
    let mut d = [0u32; 66];
    d[0] = d1[0];
    d[1] = d1[1];
    for rt in 0..8 {
        let s = &d1[2 + rt * 10..2 + rt * 10 + 10];
        let o = &mut d[2 + rt * 8..2 + rt * 8 + 8];
        o[0] = s[0]; // BlendEnable
        o[1..7].copy_from_slice(&s[2..8]); // Src, Dest, Op, SrcAlpha, DestAlpha, OpAlpha
        o[7] = s[9]; // RenderTargetWriteMask
    }
    create_blend_state(this, d.as_ptr(), out)
}

unsafe extern "win64" fn blend_get_desc1(this: u64, out: *mut [u32; 82]) {
    if out.is_null() {
        return;
    }
    let d = unk::data::<Child<[u32; 66]>>(this).inner;
    let mut d1 = [0u32; 82];
    d1[0] = d[0];
    d1[1] = d[1];
    for rt in 0..8 {
        let s = &d[2 + rt * 8..2 + rt * 8 + 8];
        let o = &mut d1[2 + rt * 10..2 + rt * 10 + 10];
        o[0] = s[0];
        o[2..8].copy_from_slice(&s[1..7]);
        o[8] = 4; // D3D11_LOGIC_OP_NOOP
        o[9] = s[7];
    }
    *out = d1;
}

/// `D3D11_DEPTH_STENCIL_DESC`: 13 dwords (the two masks share one).
unsafe extern "win64" fn create_depth_state(this: u64, desc: *const [u32; 13], out: *mut u64) -> HRESULT {
    if desc.is_null() {
        return E_INVALIDARG;
    }
    if out.is_null() {
        return S_FALSE;
    }
    *out = unk::create(
        depth_class(),
        Child {
            device: this,
            id: new_id(),
            inner: *desc,
        },
    );
    S_OK
}

unsafe extern "win64" fn depth_get_desc(this: u64, out: *mut [u32; 13]) {
    if !out.is_null() {
        *out = unk::data::<Child<[u32; 13]>>(this).inner;
    }
}

/// `D3D11_RASTERIZER_DESC`: 10 dwords.
unsafe extern "win64" fn create_raster_state(this: u64, desc: *const [u32; 10], out: *mut u64) -> HRESULT {
    if desc.is_null() {
        return E_INVALIDARG;
    }
    if out.is_null() {
        return S_FALSE;
    }
    *out = unk::create(
        raster_class(),
        Child {
            device: this,
            id: new_id(),
            inner: *desc,
        },
    );
    S_OK
}

unsafe extern "win64" fn raster_get_desc(this: u64, out: *mut [u32; 10]) {
    if !out.is_null() {
        *out = unk::data::<Child<[u32; 10]>>(this).inner;
    }
}

/// `D3D11_SAMPLER_DESC`: filter, three address modes, LOD bias, max
/// anisotropy, comparison, border color (4 floats), min/max LOD.
unsafe extern "win64" fn create_sampler_state(this: u64, desc: *const [u32; 13], out: *mut u64) -> HRESULT {
    if desc.is_null() {
        return E_INVALIDARG;
    }
    if out.is_null() {
        return S_FALSE;
    }
    let d = *desc;
    let Some(g) = gpu() else { return E_FAIL };
    let sampler = match context::make_sampler(g, &d) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("hematite: D3D11 sampler: {e}");
            return E_INVALIDARG;
        }
    };
    *out = unk::create(
        sampler_class(),
        Child {
            device: this,
            id: new_id(),
            inner: SamplerData { desc: d, sampler },
        },
    );
    S_OK
}

unsafe extern "win64" fn sampler_get_desc(this: u64, out: *mut [u32; 13]) {
    if !out.is_null() {
        *out = unk::data::<Child<SamplerData>>(this).inner.desc;
    }
}

// ------------------------------------------------------------------ device queries

/// `D3D11_FORMAT_SUPPORT` bits for a format.
unsafe extern "win64" fn check_format_support(_this: u64, fmt: u32, out: *mut u32) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    let (Some(f), Some(g)) = (format(fmt, false), gpu()) else {
        *out = 0;
        return E_FAIL;
    };
    let mut bits = 0;
    if f.aspect == vk::ImageAspectFlags::COLOR {
        if g.format_supported(f.vk, vk::FormatFeatureFlags::SAMPLED_IMAGE) {
            // TEXTURE2D | TEXTURE3D | TEXTURECUBE | SHADER_LOAD | SHADER_SAMPLE | MIP | CPU_LOCKABLE
            bits |= 0x20 | 0x40 | 0x80 | 0x100 | 0x200 | 0x1000 | 0x20000;
        }
        if g.format_supported(f.vk, vk::FormatFeatureFlags::COLOR_ATTACHMENT) {
            bits |= 0x4000 | 0x2000; // RENDER_TARGET | MIP_AUTOGEN
        }
        if g.format_supported(f.vk, vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND) {
            bits |= 0x8000; // BLENDABLE
        }
        if matches!(fmt, 28 | 29 | 87 | 91 | 24 | 10) {
            bits |= 0x80000; // DISPLAY
        }
        if g.buffer_format_supported(f.vk, vk::FormatFeatureFlags::VERTEX_BUFFER) {
            bits |= 0x8; // IA_VERTEX_BUFFER
        }
        if matches!(fmt, 42 | 57) {
            bits |= 0x10; // IA_INDEX_BUFFER
        }
    } else if g.format_supported(f.vk, vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT) {
        bits = 0x20 | 0x10000; // TEXTURE2D | DEPTH_STENCIL
    }
    *out = bits;
    if bits == 0 {
        E_FAIL
    } else {
        S_OK
    }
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
    *out = u32::from(samples == 1 && format(fmt, false).is_some());
    S_OK
}

/// `CheckFeatureSupport(feature, data, size)`: threading (0), doubles (1),
/// format support (2), D3D10.x hardware options (4), D3D11 options (5).
unsafe extern "win64" fn check_feature_support(this: u64, feature: u32, data: *mut u32, size: u32) -> HRESULT {
    if data.is_null() {
        return E_INVALIDARG;
    }
    // FORMAT_SUPPORT's first field is the format asked about: read it
    // before clearing the rest.
    let fmt = if size >= 4 { *data } else { 0 };
    std::ptr::write_bytes(data as *mut u8, 0, size as usize);
    match feature {
        0 | 1 | 4..=9 => S_OK,
        2 if size >= 8 => {
            let mut bits = 0;
            check_format_support(this, fmt, &mut bits);
            *data = fmt;
            *data.add(1) = bits;
            S_OK
        }
        _ => {
            crate::com::note_once(format!("D3D11: CheckFeatureSupport({feature}) isn't answered yet"));
            E_INVALIDARG
        }
    }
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
