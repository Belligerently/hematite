// SPDX-License-Identifier: GPL-3.0-or-later
//! The immediate context: bound state, pipelines, draws, clears, copies and
//! `Map`.
//!
//! Draws are recorded into the current Vulkan recording inside a render
//! pass for the bound targets; anything else ends the pass. Pipelines are
//! built on first use for each combination of shaders, input layout,
//! target formats and blend/rasterizer state, with everything Vulkan 1.3
//! allows set dynamically. Shader resources are pushed as descriptors at
//! each draw.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use ash::vk;

use super::spirv::{BindKind, Compiled};
use super::*;
use crate::vk::{Gpu, RenderPass};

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

const CONTEXT1_METHODS: [&str; 19] = [
    "CopySubresourceRegion1",
    "UpdateSubresource1",
    "DiscardResource",
    "DiscardView",
    "VSSetConstantBuffers1",
    "HSSetConstantBuffers1",
    "DSSetConstantBuffers1",
    "GSSetConstantBuffers1",
    "PSSetConstantBuffers1",
    "CSSetConstantBuffers1",
    "VSGetConstantBuffers1",
    "HSGetConstantBuffers1",
    "DSGetConstantBuffers1",
    "GSGetConstantBuffers1",
    "PSGetConstantBuffers1",
    "CSGetConstantBuffers1",
    "SwapDeviceContextState",
    "ClearView",
    "DiscardView1",
];

const SRV_SLOTS: usize = 128;

// ------------------------------------------------------------------ state

/// What's bound. Every non-zero object here holds a reference.
pub(crate) struct State {
    layout: u64,
    vbs: [(u64, u32, u32); 32],
    ib: (u64, u32, u32),
    topology: u32,
    /// Vertex, pixel and geometry shaders.
    shaders: [u64; 3],
    cbs: [[u64; 14]; 3],
    srvs: [Vec<u64>; 3],
    samplers: [[u64; 16]; 3],
    rtvs: [u64; 8],
    dsv: u64,
    viewports: Vec<[f32; 6]>,
    scissors: Vec<[i32; 4]>,
    blend: u64,
    blend_factor: [f32; 4],
    depth: u64,
    stencil_ref: u32,
    raster: u64,
}

impl Default for State {
    fn default() -> Self {
        State {
            layout: 0,
            vbs: [(0, 0, 0); 32],
            ib: (0, 0, 0),
            topology: 0,
            shaders: [0; 3],
            cbs: [[0; 14]; 3],
            srvs: [vec![0; SRV_SLOTS], vec![0; SRV_SLOTS], vec![0; SRV_SLOTS]],
            samplers: [[0; 16]; 3],
            rtvs: [0; 8],
            dsv: 0,
            viewports: Vec::new(),
            scissors: Vec::new(),
            blend: 0,
            blend_factor: [1.0; 4],
            depth: 0,
            stencil_ref: 0,
            raster: 0,
        }
    }
}

impl State {
    /// Every bound object (to release them).
    fn objects(&self) -> Vec<u64> {
        let mut v = vec![self.layout, self.ib.0, self.dsv, self.blend, self.depth, self.raster];
        v.extend(self.vbs.iter().map(|b| b.0));
        v.extend(self.shaders);
        v.extend(self.cbs.iter().flatten());
        v.extend(self.srvs.iter().flatten());
        v.extend(self.samplers.iter().flatten());
        v.extend(self.rtvs);
        v.into_iter().filter(|&p| p != 0).collect()
    }
}

pub(crate) struct Context {
    pub device: u64,
    state: Mutex<State>,
}

impl Drop for Context {
    fn drop(&mut self) {
        let st = self.state.get_mut().unwrap_or_else(|e| e.into_inner());
        for p in st.objects() {
            unsafe { unk::release(p) };
        }
    }
}

/// Replace a bound object, keeping references balanced.
unsafe fn rebind(slot: &mut u64, new: u64) {
    if *slot != new {
        if new != 0 {
            unk::add_ref(new);
        }
        if *slot != 0 {
            unk::release(*slot);
        }
        *slot = new;
    }
}

class!(context_class, {
    let mut names: Vec<&'static str> = DEVICE_CHILD.to_vec();
    names.extend_from_slice(&CONTEXT_METHODS);
    names.extend_from_slice(&CONTEXT1_METHODS);
    let imps = vec![
        ("GetDevice", p!(context_get_device)),
        ("GetPrivateData", p!(get_private_data)),
        ("SetPrivateData", p!(set_private_data)),
        ("SetPrivateDataInterface", p!(set_private_data_interface)),
        ("VSSetConstantBuffers", p!(vs_set_cbs)),
        ("PSSetConstantBuffers", p!(ps_set_cbs)),
        ("VSSetConstantBuffers1", p!(vs_set_cbs1)),
        ("PSSetConstantBuffers1", p!(ps_set_cbs1)),
        ("VSSetShaderResources", p!(vs_set_srvs)),
        ("PSSetShaderResources", p!(ps_set_srvs)),
        ("VSSetSamplers", p!(vs_set_samplers)),
        ("PSSetSamplers", p!(ps_set_samplers)),
        ("VSSetShader", p!(vs_set_shader)),
        ("PSSetShader", p!(ps_set_shader)),
        ("VSGetShader", p!(vs_get_shader)),
        ("PSGetShader", p!(ps_get_shader)),
        ("VSGetConstantBuffers", p!(vs_get_cbs)),
        ("PSGetConstantBuffers", p!(ps_get_cbs)),
        ("VSGetShaderResources", p!(vs_get_srvs)),
        ("PSGetShaderResources", p!(ps_get_srvs)),
        ("VSGetSamplers", p!(vs_get_samplers)),
        ("PSGetSamplers", p!(ps_get_samplers)),
        ("GSSetShader", p!(gs_set_shader)),
        ("GSGetShader", p!(gs_get_shader)),
        ("GSSetConstantBuffers", p!(gs_set_cbs)),
        ("GSSetConstantBuffers1", p!(gs_set_cbs1)),
        ("GSSetShaderResources", p!(gs_set_srvs)),
        ("GSSetSamplers", p!(gs_set_samplers)),
        ("GSGetConstantBuffers", p!(gs_get_cbs)),
        ("GSGetShaderResources", p!(gs_get_srvs)),
        ("GSGetSamplers", p!(gs_get_samplers)),
        ("HSSetShader", p!(other_set_shader)),
        ("DSSetShader", p!(other_set_shader)),
        ("CSSetShader", p!(other_set_shader)),
        ("HSSetConstantBuffers", p!(ignore_bind)),
        ("DSSetConstantBuffers", p!(ignore_bind)),
        ("CSSetConstantBuffers", p!(ignore_bind)),
        ("HSSetShaderResources", p!(ignore_bind)),
        ("DSSetShaderResources", p!(ignore_bind)),
        ("CSSetShaderResources", p!(ignore_bind)),
        ("HSSetSamplers", p!(ignore_bind)),
        ("DSSetSamplers", p!(ignore_bind)),
        ("CSSetSamplers", p!(ignore_bind)),
        ("CSSetUnorderedAccessViews", p!(ignore_uavs)),
        ("HSGetShader", p!(null_get_shader)),
        ("DSGetShader", p!(null_get_shader)),
        ("CSGetShader", p!(null_get_shader)),
        ("SOSetTargets", p!(ignore_bind)),
        ("SetPredication", p!(set_predication)),
        ("IASetInputLayout", p!(ia_set_input_layout)),
        ("IAGetInputLayout", p!(ia_get_input_layout)),
        ("IASetVertexBuffers", p!(ia_set_vertex_buffers)),
        ("IAGetVertexBuffers", p!(ia_get_vertex_buffers)),
        ("IASetIndexBuffer", p!(ia_set_index_buffer)),
        ("IAGetIndexBuffer", p!(ia_get_index_buffer)),
        ("IASetPrimitiveTopology", p!(ia_set_topology)),
        ("IAGetPrimitiveTopology", p!(ia_get_topology)),
        ("OMSetRenderTargets", p!(om_set_render_targets)),
        ("OMSetRenderTargetsAndUnorderedAccessViews", p!(om_set_rt_uav)),
        ("OMGetRenderTargets", p!(om_get_render_targets)),
        ("OMSetBlendState", p!(om_set_blend_state)),
        ("OMGetBlendState", p!(om_get_blend_state)),
        ("OMSetDepthStencilState", p!(om_set_depth_state)),
        ("OMGetDepthStencilState", p!(om_get_depth_state)),
        ("RSSetState", p!(rs_set_state)),
        ("RSGetState", p!(rs_get_state)),
        ("RSSetViewports", p!(rs_set_viewports)),
        ("RSGetViewports", p!(rs_get_viewports)),
        ("RSSetScissorRects", p!(rs_set_scissors)),
        ("RSGetScissorRects", p!(rs_get_scissors)),
        ("Draw", p!(draw)),
        ("DrawIndexed", p!(draw_indexed)),
        ("DrawInstanced", p!(draw_instanced)),
        ("DrawIndexedInstanced", p!(draw_indexed_instanced)),
        ("Map", p!(map)),
        ("Unmap", p!(unmap)),
        ("CopyResource", p!(copy_resource)),
        ("CopySubresourceRegion", p!(copy_subresource_region)),
        ("CopySubresourceRegion1", p!(copy_subresource_region)),
        ("UpdateSubresource", p!(update_subresource)),
        ("UpdateSubresource1", p!(update_subresource)),
        ("ClearRenderTargetView", p!(clear_rtv)),
        ("ClearDepthStencilView", p!(clear_dsv)),
        ("GenerateMips", p!(generate_mips)),
        ("ClearState", p!(clear_state)),
        ("Flush", p!(flush)),
        ("GetType", p!(context_get_type)),
        ("GetContextFlags", p!(context_get_flags)),
        ("DiscardResource", p!(discard)),
        ("DiscardView", p!(discard)),
        ("DiscardView1", p!(discard_view1)),
    ];
    UnkClass::new(
        "ID3D11DeviceContext",
        vec![IID_CHILD, IID_CONTEXT, IID_CONTEXT1],
        table(&names, &imps),
    )
});

pub(crate) unsafe fn new_context(device: u64) -> u64 {
    unk::create(
        context_class(),
        Context {
            device,
            state: Mutex::new(State::default()),
        },
    )
}

unsafe fn ctx(this: u64) -> &'static Context {
    unk::data::<Context>(this)
}

unsafe fn state(this: u64) -> std::sync::MutexGuard<'static, State> {
    ctx(this).state.lock().unwrap_or_else(|e| e.into_inner())
}

unsafe extern "win64" fn context_get_device(this: u64, out: *mut u64) {
    if !out.is_null() {
        let d = ctx(this).device;
        unk::add_ref(d);
        *out = d;
    }
}

extern "win64" fn context_get_type(_this: u64) -> u32 {
    0 // D3D11_DEVICE_CONTEXT_IMMEDIATE
}

extern "win64" fn context_get_flags(_this: u64) -> u32 {
    0
}

extern "win64" fn discard(_this: u64, _p: u64) {}
extern "win64" fn discard_view1(_this: u64, _p: u64, _rects: u64, _n: u32) {}
extern "win64" fn set_predication(_this: u64, _p: u64, _v: i32) {}

/// Compute/geometry/tessellation stages aren't supported; unbinding is fine.
unsafe extern "win64" fn other_set_shader(_this: u64, shader: u64, _instances: u64, _n: u32) {
    if shader != 0 {
        crate::com::note_once("D3D11: geometry, tessellation and compute shaders aren't supported yet".into());
    }
}

extern "win64" fn ignore_bind(_this: u64, _start: u32, _n: u32, _p: u64) {}
extern "win64" fn ignore_uavs(_this: u64, _start: u32, _n: u32, _p: u64, _counts: u64) {}

unsafe extern "win64" fn null_get_shader(_this: u64, out: *mut u64, _inst: *mut u64, n: *mut u32) {
    if !out.is_null() {
        *out = 0;
    }
    if !n.is_null() {
        *n = 0;
    }
}

// ------------------------------------------------------------------ binding

unsafe fn set_many(slots: &mut [u64], start: u32, n: u32, list: *const u64) {
    for i in 0..n as usize {
        let at = start as usize + i;
        if at < slots.len() {
            rebind(&mut slots[at], if list.is_null() { 0 } else { *list.add(i) });
        }
    }
}

unsafe fn get_many(slots: &[u64], start: u32, n: u32, out: *mut u64) {
    if out.is_null() {
        return;
    }
    for i in 0..n as usize {
        let p = slots.get(start as usize + i).copied().unwrap_or(0);
        if p != 0 {
            unk::add_ref(p);
        }
        *out.add(i) = p;
    }
}

macro_rules! stage_binders {
    ($stage:expr, $cbs:ident, $cbs1:ident, $srvs:ident, $samplers:ident, $get_cbs:ident, $get_srvs:ident, $get_samplers:ident) => {
        unsafe extern "win64" fn $cbs(this: u64, start: u32, n: u32, list: *const u64) {
            set_many(&mut state(this).cbs[$stage], start, n, list);
        }
        unsafe extern "win64" fn $cbs1(
            this: u64,
            start: u32,
            n: u32,
            list: *const u64,
            first: *const u32,
            _num: *const u32,
        ) {
            if !first.is_null() && (0..n as usize).any(|i| *first.add(i) != 0) {
                crate::com::note_once(
                    "D3D11: constant buffer offsets (SetConstantBuffers1) aren't supported yet".into(),
                );
            }
            set_many(&mut state(this).cbs[$stage], start, n, list);
        }
        unsafe extern "win64" fn $srvs(this: u64, start: u32, n: u32, list: *const u64) {
            set_many(&mut state(this).srvs[$stage], start, n, list);
        }
        unsafe extern "win64" fn $samplers(this: u64, start: u32, n: u32, list: *const u64) {
            set_many(&mut state(this).samplers[$stage], start, n, list);
        }
        unsafe extern "win64" fn $get_cbs(this: u64, start: u32, n: u32, out: *mut u64) {
            get_many(&state(this).cbs[$stage], start, n, out);
        }
        unsafe extern "win64" fn $get_srvs(this: u64, start: u32, n: u32, out: *mut u64) {
            get_many(&state(this).srvs[$stage], start, n, out);
        }
        unsafe extern "win64" fn $get_samplers(this: u64, start: u32, n: u32, out: *mut u64) {
            get_many(&state(this).samplers[$stage], start, n, out);
        }
    };
}
stage_binders!(
    0,
    vs_set_cbs,
    vs_set_cbs1,
    vs_set_srvs,
    vs_set_samplers,
    vs_get_cbs,
    vs_get_srvs,
    vs_get_samplers
);
stage_binders!(
    1,
    ps_set_cbs,
    ps_set_cbs1,
    ps_set_srvs,
    ps_set_samplers,
    ps_get_cbs,
    ps_get_srvs,
    ps_get_samplers
);

stage_binders!(
    2,
    gs_set_cbs,
    gs_set_cbs1,
    gs_set_srvs,
    gs_set_samplers,
    gs_get_cbs,
    gs_get_srvs,
    gs_get_samplers
);

unsafe extern "win64" fn gs_set_shader(this: u64, shader: u64, _inst: u64, _n: u32) {
    rebind(&mut state(this).shaders[2], shader);
}

unsafe extern "win64" fn gs_get_shader(this: u64, out: *mut u64, _inst: *mut u64, n: *mut u32) {
    get_one(state(this).shaders[2], out);
    if !n.is_null() {
        *n = 0;
    }
}

unsafe extern "win64" fn vs_set_shader(this: u64, shader: u64, _inst: u64, _n: u32) {
    rebind(&mut state(this).shaders[0], shader);
}
unsafe extern "win64" fn ps_set_shader(this: u64, shader: u64, _inst: u64, _n: u32) {
    rebind(&mut state(this).shaders[1], shader);
}

unsafe fn get_one(p: u64, out: *mut u64) {
    if !out.is_null() {
        if p != 0 {
            unk::add_ref(p);
        }
        *out = p;
    }
}

unsafe extern "win64" fn vs_get_shader(this: u64, out: *mut u64, _inst: *mut u64, n: *mut u32) {
    get_one(state(this).shaders[0], out);
    if !n.is_null() {
        *n = 0;
    }
}
unsafe extern "win64" fn ps_get_shader(this: u64, out: *mut u64, _inst: *mut u64, n: *mut u32) {
    get_one(state(this).shaders[1], out);
    if !n.is_null() {
        *n = 0;
    }
}

unsafe extern "win64" fn ia_set_input_layout(this: u64, layout: u64) {
    rebind(&mut state(this).layout, layout);
}
unsafe extern "win64" fn ia_get_input_layout(this: u64, out: *mut u64) {
    get_one(state(this).layout, out);
}

unsafe extern "win64" fn ia_set_vertex_buffers(
    this: u64,
    start: u32,
    n: u32,
    buffers: *const u64,
    strides: *const u32,
    offsets: *const u32,
) {
    let mut st = state(this);
    for i in 0..n as usize {
        let at = start as usize + i;
        if at >= 32 {
            break;
        }
        let b = if buffers.is_null() { 0 } else { *buffers.add(i) };
        rebind(&mut st.vbs[at].0, b);
        st.vbs[at].1 = if strides.is_null() { 0 } else { *strides.add(i) };
        st.vbs[at].2 = if offsets.is_null() { 0 } else { *offsets.add(i) };
    }
}

unsafe extern "win64" fn ia_get_vertex_buffers(
    this: u64,
    start: u32,
    n: u32,
    buffers: *mut u64,
    strides: *mut u32,
    offsets: *mut u32,
) {
    let st = state(this);
    for i in 0..n as usize {
        let (b, s, o) = st.vbs.get(start as usize + i).copied().unwrap_or((0, 0, 0));
        if !buffers.is_null() {
            get_one(b, buffers.add(i));
        }
        if !strides.is_null() {
            *strides.add(i) = s;
        }
        if !offsets.is_null() {
            *offsets.add(i) = o;
        }
    }
}

unsafe extern "win64" fn ia_set_index_buffer(this: u64, buffer: u64, format: u32, offset: u32) {
    let mut st = state(this);
    rebind(&mut st.ib.0, buffer);
    st.ib.1 = format;
    st.ib.2 = offset;
}

unsafe extern "win64" fn ia_get_index_buffer(this: u64, out: *mut u64, format: *mut u32, offset: *mut u32) {
    let st = state(this);
    get_one(st.ib.0, out);
    if !format.is_null() {
        *format = st.ib.1;
    }
    if !offset.is_null() {
        *offset = st.ib.2;
    }
}

unsafe extern "win64" fn ia_set_topology(this: u64, t: u32) {
    state(this).topology = t;
}
unsafe extern "win64" fn ia_get_topology(this: u64, out: *mut u32) {
    if !out.is_null() {
        *out = state(this).topology;
    }
}

unsafe extern "win64" fn om_set_render_targets(this: u64, n: u32, rtvs: *const u64, dsv: u64) {
    let mut st = state(this);
    for (i, slot) in st.rtvs.iter_mut().enumerate() {
        let v = if (i as u32) < n && !rtvs.is_null() {
            *rtvs.add(i)
        } else {
            0
        };
        rebind(slot, v);
    }
    rebind(&mut st.dsv, dsv);
}

unsafe extern "win64" fn om_set_rt_uav(
    this: u64,
    n: u32,
    rtvs: *const u64,
    dsv: u64,
    _a: u32,
    uavs: u32,
    _p: u64,
    _c: u64,
) {
    if n != 0xffff_ffff {
        om_set_render_targets(this, n, rtvs, dsv);
    }
    if uavs != 0 && uavs != 0xffff_ffff {
        crate::com::note_once("D3D11: unordered access views aren't supported yet".into());
    }
}

unsafe extern "win64" fn om_get_render_targets(this: u64, n: u32, rtvs: *mut u64, dsv: *mut u64) {
    let st = state(this);
    if !rtvs.is_null() {
        for (i, &r) in st.rtvs.iter().take(n as usize).enumerate() {
            get_one(r, rtvs.add(i));
        }
    }
    get_one(st.dsv, dsv);
}

unsafe extern "win64" fn om_set_blend_state(this: u64, blend: u64, factor: *const [f32; 4], _mask: u32) {
    let mut st = state(this);
    rebind(&mut st.blend, blend);
    st.blend_factor = if factor.is_null() { [1.0; 4] } else { *factor };
}

unsafe extern "win64" fn om_get_blend_state(this: u64, out: *mut u64, factor: *mut [f32; 4], mask: *mut u32) {
    let st = state(this);
    get_one(st.blend, out);
    if !factor.is_null() {
        *factor = st.blend_factor;
    }
    if !mask.is_null() {
        *mask = u32::MAX;
    }
}

unsafe extern "win64" fn om_set_depth_state(this: u64, depth: u64, stencil_ref: u32) {
    let mut st = state(this);
    rebind(&mut st.depth, depth);
    st.stencil_ref = stencil_ref;
}

unsafe extern "win64" fn om_get_depth_state(this: u64, out: *mut u64, stencil_ref: *mut u32) {
    let st = state(this);
    get_one(st.depth, out);
    if !stencil_ref.is_null() {
        *stencil_ref = st.stencil_ref;
    }
}

unsafe extern "win64" fn rs_set_state(this: u64, raster: u64) {
    rebind(&mut state(this).raster, raster);
}
unsafe extern "win64" fn rs_get_state(this: u64, out: *mut u64) {
    get_one(state(this).raster, out);
}

unsafe extern "win64" fn rs_set_viewports(this: u64, n: u32, list: *const [f32; 6]) {
    let mut st = state(this);
    st.viewports = (0..n as usize)
        .filter(|_| !list.is_null())
        .map(|i| *list.add(i))
        .collect();
}

unsafe extern "win64" fn rs_get_viewports(this: u64, n: *mut u32, out: *mut [f32; 6]) {
    let st = state(this);
    if n.is_null() {
        return;
    }
    if !out.is_null() {
        for (i, v) in st.viewports.iter().take(*n as usize).enumerate() {
            *out.add(i) = *v;
        }
    }
    *n = st.viewports.len() as u32;
}

unsafe extern "win64" fn rs_set_scissors(this: u64, n: u32, list: *const [i32; 4]) {
    let mut st = state(this);
    st.scissors = (0..n as usize)
        .filter(|_| !list.is_null())
        .map(|i| *list.add(i))
        .collect();
}

unsafe extern "win64" fn rs_get_scissors(this: u64, n: *mut u32, out: *mut [i32; 4]) {
    let st = state(this);
    if n.is_null() {
        return;
    }
    if !out.is_null() {
        for (i, v) in st.scissors.iter().take(*n as usize).enumerate() {
            *out.add(i) = *v;
        }
    }
    *n = st.scissors.len() as u32;
}

unsafe extern "win64" fn clear_state(this: u64) {
    let mut st = state(this);
    for p in st.objects() {
        unk::release(p);
    }
    *st = State::default();
}

unsafe extern "win64" fn flush(_this: u64) {
    if let Some(g) = gpu() {
        if let Err(e) = g.flush() {
            eprintln!("hematite: D3D11 Flush: {e}");
        }
    }
}

// ------------------------------------------------------------------ caches

#[derive(Clone, PartialEq, Eq, Hash)]
struct PipelineKey {
    vs: u64,
    ps: u64,
    gs: u64,
    layout: u64,
    topology_class: u32,
    colors: Vec<vk::Format>,
    depth: vk::Format,
    blend: [u32; 66],
    raster: [u32; 3],
}

struct Layout {
    set: vk::DescriptorSetLayout,
    /// The set is pushed (VK_KHR_push_descriptor); otherwise each draw
    /// allocates one, when the shaders use more resources than a push set
    /// may hold.
    push: bool,
    layout: vk::PipelineLayout,
    /// (binding, kind, slot, stage index, texture dimension)
    bindings: Vec<(u32, BindKind, u32, usize, u32)>,
}

#[derive(Default)]
pub(crate) struct Caches {
    pipelines: Mutex<HashMap<PipelineKey, vk::Pipeline>>,
    layouts: Mutex<HashMap<(u64, u64, u64), Arc<Layout>>>,
}

/// Placeholders for unbound slots (Vulkan needs valid descriptors).
struct Dummies {
    _image: crate::vk::Image,
    _cube: crate::vk::Image,
    views: HashMap<u32, crate::vk::View>,
    sampler: vk::Sampler,
    buffer: crate::vk::Buffer,
}

unsafe impl Send for Dummies {}
unsafe impl Sync for Dummies {}

fn dummies(g: &Gpu) -> &'static Dummies {
    static D: OnceLock<Dummies> = OnceLock::new();
    D.get_or_init(|| unsafe {
        let desc = |layers, cube| ImageDesc {
            width: 1,
            height: 1,
            depth: 1,
            mips: 1,
            layers,
            format: vk::Format::R8G8B8A8_UNORM,
            usage: vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST,
            aspect: vk::ImageAspectFlags::COLOR,
            cube,
        };
        let image = g.create_image(&desc(1, false)).expect("dummy image");
        let cube = g.create_image(&desc(6, true)).expect("dummy cube");
        let range = |n| vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: n,
        };
        let mut views = HashMap::new();
        for (dim, img, kind, n) in [
            (3, image.image, vk::ImageViewType::TYPE_2D, 1),
            (8, image.image, vk::ImageViewType::TYPE_2D_ARRAY, 1),
            (6, cube.image, vk::ImageViewType::CUBE, 6),
        ] {
            views.insert(
                dim,
                g.create_view(img, kind, vk::Format::R8G8B8A8_UNORM, range(n))
                    .expect("dummy view"),
            );
        }
        g.outside(|cb| {
            for img in [image.image, cube.image] {
                g.device.cmd_clear_color_image(
                    cb,
                    img,
                    vk::ImageLayout::GENERAL,
                    &vk::ClearColorValue { float32: [0.0; 4] },
                    &[range(vk::REMAINING_ARRAY_LAYERS)],
                );
            }
        });
        let sampler =
            make_sampler(g, &[0x15, 3, 3, 3, 0, 1, 1, 0, 0, 0, 0, 0, f32::MAX.to_bits()]).expect("dummy sampler");
        let buffer = g
            .create_buffer(
                65536,
                vk::BufferUsageFlags::UNIFORM_BUFFER | vk::BufferUsageFlags::VERTEX_BUFFER,
                true,
            )
            .expect("dummy buffer");
        std::ptr::write_bytes(buffer.ptr as *mut u8, 0, 65536);
        Dummies {
            _image: image,
            _cube: cube,
            views,
            sampler,
            buffer,
        }
    })
}

/// A Vulkan sampler for a `D3D11_SAMPLER_DESC`.
pub(crate) unsafe fn make_sampler(g: &Gpu, d: &[u32; 13]) -> Result<vk::Sampler, String> {
    let filter = d[0];
    let linear = |bit: u32| {
        if filter & bit != 0 {
            vk::Filter::LINEAR
        } else {
            vk::Filter::NEAREST
        }
    };
    let address = |m: u32| match m {
        1 => vk::SamplerAddressMode::REPEAT,
        2 => vk::SamplerAddressMode::MIRRORED_REPEAT,
        4 => vk::SamplerAddressMode::CLAMP_TO_BORDER,
        _ => vk::SamplerAddressMode::CLAMP_TO_EDGE,
    };
    let f = |i: usize| f32::from_bits(d[i]);
    let anisotropic = filter & 0x40 != 0 && g.features.sampler_anisotropy == vk::TRUE;
    let compare = filter & 0x80 != 0;
    let border = if f(10) == 0.0 {
        vk::BorderColor::FLOAT_TRANSPARENT_BLACK
    } else if f(7) == 0.0 {
        vk::BorderColor::FLOAT_OPAQUE_BLACK
    } else {
        vk::BorderColor::FLOAT_OPAQUE_WHITE
    };
    let info = vk::SamplerCreateInfo::default()
        .mag_filter(linear(0x4))
        .min_filter(linear(0x10))
        .mipmap_mode(if filter & 0x1 != 0 {
            vk::SamplerMipmapMode::LINEAR
        } else {
            vk::SamplerMipmapMode::NEAREST
        })
        .address_mode_u(address(d[1]))
        .address_mode_v(address(d[2]))
        .address_mode_w(address(d[3]))
        .mip_lod_bias(f(4).clamp(-15.0, 15.0))
        .anisotropy_enable(anisotropic)
        .max_anisotropy((d[5].max(1) as f32).min(g.limits.max_sampler_anisotropy))
        .compare_enable(compare)
        .compare_op(vk::CompareOp::from_raw(d[6].saturating_sub(1) as i32))
        .min_lod(f(11))
        .max_lod(f(12).min(1000.0))
        .border_color(border);
    g.device.create_sampler(&info, None).map_err(|e| e.to_string())
}

fn stage_flags(stage: usize) -> vk::ShaderStageFlags {
    match stage {
        0 => vk::ShaderStageFlags::VERTEX,
        1 => vk::ShaderStageFlags::FRAGMENT,
        _ => vk::ShaderStageFlags::GEOMETRY,
    }
}

unsafe fn pipeline_layout(
    g: &Gpu,
    dev: &Device,
    ids: (u64, u64, u64),
    shaders: &[&Compiled],
) -> Result<Arc<Layout>, String> {
    let mut cache = dev.cache.layouts.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(l) = cache.get(&ids) {
        return Ok(l.clone());
    }
    let mut bindings = Vec::new();
    let mut vk_bindings = Vec::new();
    for (stage, c) in shaders.iter().enumerate() {
        for b in &c.bindings {
            bindings.push((b.binding, b.kind, b.slot, stage, b.dim));
            vk_bindings.push(
                vk::DescriptorSetLayoutBinding::default()
                    .binding(b.binding)
                    .descriptor_type(match b.kind {
                        BindKind::Constants => vk::DescriptorType::UNIFORM_BUFFER,
                        BindKind::Texture => vk::DescriptorType::SAMPLED_IMAGE,
                        BindKind::Sampler => vk::DescriptorType::SAMPLER,
                    })
                    .descriptor_count(1)
                    .stage_flags(stage_flags(stage)),
            );
        }
    }
    let push = vk_bindings.len() as u32 <= g.max_push_descriptors;
    let set = g
        .device
        .create_descriptor_set_layout(
            &vk::DescriptorSetLayoutCreateInfo::default()
                .flags(if push {
                    vk::DescriptorSetLayoutCreateFlags::PUSH_DESCRIPTOR_KHR
                } else {
                    vk::DescriptorSetLayoutCreateFlags::empty()
                })
                .bindings(&vk_bindings),
            None,
        )
        .map_err(|e| format!("vkCreateDescriptorSetLayout: {e}"))?;
    let sets = [set];
    let layout = g
        .device
        .create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&sets), None)
        .map_err(|e| format!("vkCreatePipelineLayout: {e}"))?;
    let l = Arc::new(Layout {
        set,
        push,
        layout,
        bindings,
    });
    cache.insert(ids, l.clone());
    Ok(l)
}

fn blend_factor(f: u32) -> vk::BlendFactor {
    use vk::BlendFactor as B;
    match f {
        1 => B::ZERO,
        3 => B::SRC_COLOR,
        4 => B::ONE_MINUS_SRC_COLOR,
        5 => B::SRC_ALPHA,
        6 => B::ONE_MINUS_SRC_ALPHA,
        7 => B::DST_ALPHA,
        8 => B::ONE_MINUS_DST_ALPHA,
        9 => B::DST_COLOR,
        10 => B::ONE_MINUS_DST_COLOR,
        11 => B::SRC_ALPHA_SATURATE,
        14 => B::CONSTANT_COLOR,
        15 => B::ONE_MINUS_CONSTANT_COLOR,
        16 => B::SRC1_COLOR,
        17 => B::ONE_MINUS_SRC1_COLOR,
        18 => B::SRC1_ALPHA,
        19 => B::ONE_MINUS_SRC1_ALPHA,
        _ => B::ONE,
    }
}

fn blend_op(o: u32) -> vk::BlendOp {
    match o {
        2 => vk::BlendOp::SUBTRACT,
        3 => vk::BlendOp::REVERSE_SUBTRACT,
        4 => vk::BlendOp::MIN,
        5 => vk::BlendOp::MAX,
        _ => vk::BlendOp::ADD,
    }
}

/// The default blend description: blending off, all channels written.
fn default_blend() -> [u32; 66] {
    let mut d = [0u32; 66];
    for rt in 0..8 {
        let b = 2 + rt * 8;
        d[b + 1] = 2; // ONE
        d[b + 2] = 1; // ZERO
        d[b + 3] = 1; // ADD
        d[b + 4] = 2;
        d[b + 5] = 1;
        d[b + 6] = 1;
        d[b + 7] = 0xf;
    }
    d
}

const DEFAULT_RASTER: [u32; 10] = [3, 3, 0, 0, 0, 0, 1, 0, 0, 0];
const DEFAULT_DEPTH: [u32; 13] = [1, 1, 2, 0, 0xffff, 1, 1, 1, 8, 1, 1, 1, 8];

unsafe fn build_pipeline(
    g: &Gpu,
    key: &PipelineKey,
    layout: &Layout,
    shaders: &[&ShaderData],
    elements: &[InputElement],
) -> Result<vk::Pipeline, String> {
    let vs = shaders[0].compiled.as_ref().map_err(|e| e.clone())?;
    let stages: Vec<_> = shaders
        .iter()
        .enumerate()
        .map(|(i, s)| {
            vk::PipelineShaderStageCreateInfo::default()
                .stage(stage_flags(i))
                .module(s.module)
                .name(c"main")
        })
        .collect();
    // Vertex inputs: match the shader's input semantics to layout elements.
    let mut attributes = Vec::new();
    let mut bindings: Vec<vk::VertexInputBindingDescription> = Vec::new();
    for sig in vs.inputs.iter().filter(|s| s.sv == 0) {
        if attributes
            .iter()
            .any(|a: &vk::VertexInputAttributeDescription| a.location == sig.reg)
        {
            continue;
        }
        let Some(e) = elements
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(&sig.name) && e.index == sig.index)
        else {
            crate::com::note_once(format!("D3D11: no input layout element for {}{}", sig.name, sig.index));
            continue;
        };
        let Some(format) = vertex_format(e.format) else {
            return Err(format!("vertex format {} isn't supported", e.format));
        };
        attributes.push(
            vk::VertexInputAttributeDescription::default()
                .location(sig.reg)
                .binding(e.slot)
                .format(format)
                .offset(e.offset),
        );
        if !bindings.iter().any(|b| b.binding == e.slot) {
            bindings.push(
                vk::VertexInputBindingDescription::default()
                    .binding(e.slot)
                    .stride(0)
                    .input_rate(if e.per_instance {
                        vk::VertexInputRate::INSTANCE
                    } else {
                        vk::VertexInputRate::VERTEX
                    }),
            );
        }
    }
    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default()
        .vertex_binding_descriptions(&bindings)
        .vertex_attribute_descriptions(&attributes);
    let topology = match key.topology_class {
        0 => vk::PrimitiveTopology::POINT_LIST,
        1 => vk::PrimitiveTopology::LINE_LIST,
        _ => vk::PrimitiveTopology::TRIANGLE_LIST,
    };
    let input_assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(topology);
    let viewport = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(1)
        .scissor_count(1);
    let r = key.raster;
    let raster = vk::PipelineRasterizationStateCreateInfo::default()
        .polygon_mode(if r[0] == 2 && g.features.fill_mode_non_solid == vk::TRUE {
            vk::PolygonMode::LINE
        } else {
            vk::PolygonMode::FILL
        })
        .depth_clamp_enable(r[1] == 0 && g.features.depth_clamp == vk::TRUE)
        .line_width(1.0);
    let multisample =
        vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
    let b = &key.blend;
    let independent = b[1] != 0;
    let attachments: Vec<_> = (0..key.colors.len())
        .map(|i| {
            let rt = 2 + 8 * if independent { i } else { 0 };
            vk::PipelineColorBlendAttachmentState::default()
                .blend_enable(b[rt] != 0)
                .src_color_blend_factor(blend_factor(b[rt + 1]))
                .dst_color_blend_factor(blend_factor(b[rt + 2]))
                .color_blend_op(blend_op(b[rt + 3]))
                .src_alpha_blend_factor(blend_factor(b[rt + 4]))
                .dst_alpha_blend_factor(blend_factor(b[rt + 5]))
                .alpha_blend_op(blend_op(b[rt + 6]))
                .color_write_mask(vk::ColorComponentFlags::from_raw(b[rt + 7] & 0xf))
        })
        .collect();
    let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&attachments);
    let depth = vk::PipelineDepthStencilStateCreateInfo::default();
    let dynamic = [
        vk::DynamicState::VIEWPORT,
        vk::DynamicState::SCISSOR,
        vk::DynamicState::BLEND_CONSTANTS,
        vk::DynamicState::STENCIL_REFERENCE,
        vk::DynamicState::STENCIL_COMPARE_MASK,
        vk::DynamicState::STENCIL_WRITE_MASK,
        vk::DynamicState::DEPTH_BIAS,
        vk::DynamicState::CULL_MODE,
        vk::DynamicState::FRONT_FACE,
        vk::DynamicState::PRIMITIVE_TOPOLOGY,
        vk::DynamicState::DEPTH_TEST_ENABLE,
        vk::DynamicState::DEPTH_WRITE_ENABLE,
        vk::DynamicState::DEPTH_COMPARE_OP,
        vk::DynamicState::STENCIL_TEST_ENABLE,
        vk::DynamicState::STENCIL_OP,
        vk::DynamicState::VERTEX_INPUT_BINDING_STRIDE,
        vk::DynamicState::PRIMITIVE_RESTART_ENABLE,
        vk::DynamicState::DEPTH_BIAS_ENABLE,
    ];
    let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic);
    let stencil_format = if matches!(
        key.depth,
        vk::Format::D24_UNORM_S8_UINT | vk::Format::D32_SFLOAT_S8_UINT
    ) {
        key.depth
    } else {
        vk::Format::UNDEFINED
    };
    let mut rendering = vk::PipelineRenderingCreateInfo::default()
        .color_attachment_formats(&key.colors)
        .depth_attachment_format(key.depth)
        .stencil_attachment_format(stencil_format);
    let info = vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertex_input)
        .input_assembly_state(&input_assembly)
        .viewport_state(&viewport)
        .rasterization_state(&raster)
        .multisample_state(&multisample)
        .depth_stencil_state(&depth)
        .color_blend_state(&blend)
        .dynamic_state(&dynamic)
        .layout(layout.layout)
        .push_next(&mut rendering);
    g.device
        .create_graphics_pipelines(vk::PipelineCache::null(), &[info], None)
        .map(|p| p[0])
        .map_err(|(_, e)| format!("vkCreateGraphicsPipelines: {e}"))
}

// ------------------------------------------------------------------ draws

enum DrawCall {
    Plain {
        count: u32,
        start: u32,
        instances: u32,
        first_instance: u32,
    },
    Indexed {
        count: u32,
        start: u32,
        base: i32,
        instances: u32,
        first_instance: u32,
    },
}

/// The render pass for the bound targets.
unsafe fn current_pass(st: &State) -> Option<(RenderPass, Vec<vk::Format>, vk::Format)> {
    let mut colors = Vec::new();
    let mut formats = Vec::new();
    let mut extent: Option<vk::Extent2D> = None;
    let mut fit = |e: vk::Extent2D| {
        extent = Some(match extent {
            Some(x) => vk::Extent2D {
                width: x.width.min(e.width),
                height: x.height.min(e.height),
            },
            None => e,
        })
    };
    let last = st.rtvs.iter().rposition(|&r| r != 0).map_or(0, |i| i + 1);
    for &r in &st.rtvs[..last] {
        if r == 0 {
            colors.push(vk::ImageView::null());
            formats.push(vk::Format::UNDEFINED);
        } else {
            let v = &unk::data::<Child<RtvData>>(r).inner;
            colors.push(v.view.view);
            formats.push(v.format);
            fit(v.extent);
        }
    }
    let mut depth = None;
    let mut depth_format = vk::Format::UNDEFINED;
    if st.dsv != 0 {
        let v = &unk::data::<Child<DsvData>>(st.dsv).inner;
        depth = Some((v.view.view, v.stencil));
        depth_format = v.format;
        fit(v.extent);
    }
    Some((
        RenderPass {
            colors,
            depth,
            extent: extent?,
        },
        formats,
        depth_format,
    ))
}

fn topology(t: u32) -> Option<(vk::PrimitiveTopology, u32, bool)> {
    use vk::PrimitiveTopology as P;
    Some(match t {
        1 => (P::POINT_LIST, 0, false),
        2 => (P::LINE_LIST, 1, false),
        3 => (P::LINE_STRIP, 1, true),
        4 => (P::TRIANGLE_LIST, 2, false),
        5 => (P::TRIANGLE_STRIP, 2, true),
        _ => return None,
    })
}

unsafe fn shader_data(p: u64) -> Option<&'static ShaderData> {
    unk::try_data::<Child<ShaderData>>(p).map(|c| &c.inner)
}

unsafe fn draw_common(this: u64, call: DrawCall) {
    let Some(g) = gpu() else { return };
    let st = state(this);
    let dev = unk::data::<Device>(ctx(this).device);
    let (Some(vs), Some(ps)) = (shader_data(st.shaders[0]), shader_data(st.shaders[1])) else {
        crate::com::note_once("D3D11: draws without a vertex and a pixel shader are skipped".into());
        return;
    };
    let (Ok(vsc), Ok(psc)) = (vs.compiled.as_ref(), ps.compiled.as_ref()) else {
        return; // already noted when the shader was created
    };
    if vs.module == vk::ShaderModule::null() || ps.module == vk::ShaderModule::null() {
        return;
    }
    let Some((t, class, restart)) = topology(st.topology) else {
        crate::com::note_once(format!("D3D11: primitive topology {} isn't supported", st.topology));
        return;
    };
    let Some((pass, formats, depth_format)) = current_pass(&st) else {
        return; // nothing to draw into
    };
    let gs = shader_data(st.shaders[2]);
    let gsc = match gs {
        Some(s) => match (&s.compiled, s.module == vk::ShaderModule::null()) {
            (Ok(c), false) => Some(c),
            _ => return,
        },
        None => None,
    };
    let ids = (
        unk::data::<Child<ShaderData>>(st.shaders[0]).id,
        unk::data::<Child<ShaderData>>(st.shaders[1]).id,
        if gs.is_some() {
            unk::data::<Child<ShaderData>>(st.shaders[2]).id
        } else {
            0
        },
    );
    let mut compiled = vec![vsc, psc];
    compiled.extend(gsc);
    let layout = match pipeline_layout(g, dev, ids, &compiled) {
        Ok(l) => l,
        Err(e) => {
            crate::com::note_once(format!("D3D11: {e}"));
            return;
        }
    };
    let blend = if st.blend != 0 {
        unk::data::<Child<[u32; 66]>>(st.blend).inner
    } else {
        default_blend()
    };
    let raster = if st.raster != 0 {
        unk::data::<Child<[u32; 10]>>(st.raster).inner
    } else {
        DEFAULT_RASTER
    };
    let depth = if st.depth != 0 {
        unk::data::<Child<[u32; 13]>>(st.depth).inner
    } else {
        DEFAULT_DEPTH
    };
    let (layout_id, elements): (u64, &[InputElement]) = if st.layout != 0 {
        let l = unk::data::<Child<Vec<InputElement>>>(st.layout);
        (l.id, &l.inner)
    } else {
        (0, &[])
    };
    let key = PipelineKey {
        vs: ids.0,
        ps: ids.1,
        gs: ids.2,
        layout: layout_id,
        topology_class: class,
        colors: formats,
        depth: depth_format,
        blend,
        raster: [raster[0], raster[6], 0],
    };
    let pipeline = {
        let mut cache = dev.cache.pipelines.lock().unwrap_or_else(|e| e.into_inner());
        match cache.get(&key) {
            Some(&p) => p,
            None => match build_pipeline(
                g,
                &key,
                &layout,
                &[vs, ps].into_iter().chain(gs).collect::<Vec<_>>(),
                elements,
            ) {
                Ok(p) => {
                    cache.insert(key.clone(), p);
                    p
                }
                Err(e) => {
                    crate::com::note_once(format!("D3D11: pipeline: {e}"));
                    return;
                }
            },
        }
    };
    let dummy = dummies(g);

    // Descriptors.
    let mut buffer_infos = Vec::new();
    let mut image_infos = Vec::new();
    for &(binding, kind, slot, stage, dim) in &layout.bindings {
        match kind {
            BindKind::Constants => {
                let b = st.cbs[stage].get(slot as usize).copied().unwrap_or(0);
                let (buffer, size) = match buffer_of(b) {
                    Some(r) => {
                        let cur = r.current.lock().unwrap_or_else(|e| e.into_inner());
                        (cur.buffer, cur.size.min(65536))
                    }
                    None => (dummy.buffer.buffer, 65536),
                };
                buffer_infos.push((
                    binding,
                    vk::DescriptorBufferInfo {
                        buffer,
                        offset: 0,
                        range: size,
                    },
                ));
            }
            BindKind::Texture => {
                let s = st.srvs[stage].get(slot as usize).copied().unwrap_or(0);
                let view = if s != 0 {
                    unk::data::<Child<SrvData>>(s).inner.view.view
                } else {
                    let d = if dummy.views.contains_key(&dim) { dim } else { 3 };
                    dummy.views[&d].view
                };
                image_infos.push((
                    binding,
                    vk::DescriptorType::SAMPLED_IMAGE,
                    vk::DescriptorImageInfo {
                        sampler: vk::Sampler::null(),
                        image_view: view,
                        image_layout: vk::ImageLayout::GENERAL,
                    },
                ));
            }
            BindKind::Sampler => {
                let s = st.samplers[stage].get(slot as usize).copied().unwrap_or(0);
                let sampler = if s != 0 {
                    unk::data::<Child<SamplerData>>(s).inner.sampler
                } else {
                    dummy.sampler
                };
                image_infos.push((
                    binding,
                    vk::DescriptorType::SAMPLER,
                    vk::DescriptorImageInfo {
                        sampler,
                        image_view: vk::ImageView::null(),
                        image_layout: vk::ImageLayout::UNDEFINED,
                    },
                ));
            }
        }
    }
    let mut writes = Vec::new();
    for (binding, info) in &buffer_infos {
        writes.push(
            vk::WriteDescriptorSet::default()
                .dst_binding(*binding)
                .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                .buffer_info(std::slice::from_ref(info)),
        );
    }
    for (binding, kind, info) in &image_infos {
        writes.push(
            vk::WriteDescriptorSet::default()
                .dst_binding(*binding)
                .descriptor_type(*kind)
                .image_info(std::slice::from_ref(info)),
        );
    }

    // Vertex buffers for every slot the pipeline reads.
    let max_slot = elements.iter().map(|e| e.slot + 1).max().unwrap_or(0);
    let mut vbs = Vec::new();
    let mut offsets = Vec::new();
    let mut strides = Vec::new();
    for &(b, stride, offset) in st.vbs.iter().take(max_slot as usize) {
        match buffer_of(b) {
            Some(r) => {
                vbs.push(r.current.lock().unwrap_or_else(|e| e.into_inner()).buffer);
                offsets.push(offset as u64);
                strides.push(stride as u64);
            }
            None => {
                vbs.push(dummy.buffer.buffer);
                offsets.push(0);
                strides.push(0);
            }
        }
    }
    let index = if let DrawCall::Indexed { .. } = call {
        match buffer_of(st.ib.0) {
            Some(r) => Some((
                r.current.lock().unwrap_or_else(|e| e.into_inner()).buffer,
                st.ib.2 as u64,
                if st.ib.1 == 57 {
                    vk::IndexType::UINT16
                } else {
                    vk::IndexType::UINT32
                },
            )),
            None => return,
        }
    } else {
        None
    };

    // Viewport (flipped: D3D's y points up in clip space) and scissor.
    let ext = pass.extent;
    let vp = st
        .viewports
        .first()
        .copied()
        .unwrap_or([0.0, 0.0, ext.width as f32, ext.height as f32, 0.0, 1.0]);
    let viewport = vk::Viewport {
        x: vp[0],
        y: vp[1] + vp[3],
        width: vp[2].max(1.0),
        height: -vp[3].max(1.0),
        min_depth: vp[4].clamp(0.0, 1.0),
        max_depth: vp[5].clamp(0.0, 1.0),
    };
    let scissor = if raster[7] != 0 {
        let s = st.scissors.first().copied().unwrap_or([0, 0, 0, 0]);
        vk::Rect2D {
            offset: vk::Offset2D {
                x: s[0].max(0),
                y: s[1].max(0),
            },
            extent: vk::Extent2D {
                width: (s[2] - s[0].max(0)).max(0) as u32,
                height: (s[3] - s[1].max(0)).max(0) as u32,
            },
        }
    } else {
        vk::Rect2D {
            offset: vk::Offset2D::default(),
            extent: ext,
        }
    };
    let cull = match raster[1] {
        1 => vk::CullModeFlags::NONE,
        2 => vk::CullModeFlags::FRONT,
        _ => vk::CullModeFlags::BACK,
    };
    let front = if raster[2] != 0 {
        vk::FrontFace::COUNTER_CLOCKWISE
    } else {
        vk::FrontFace::CLOCKWISE
    };
    let has_depth = depth_format != vk::Format::UNDEFINED;
    let compare = |f: u32| vk::CompareOp::from_raw(f.saturating_sub(1) as i32);
    let stencil_op = |s: u32| vk::StencilOp::from_raw(s.saturating_sub(1) as i32);
    let factor = st.blend_factor;
    let stencil_ref = st.stencil_ref;
    drop(st);

    // Over the push-descriptor limit: a set from a pool made for this draw,
    // freed once the recording has run.
    let pooled = if !layout.push && !writes.is_empty() {
        let count = |t: vk::DescriptorType| writes.iter().filter(|w| w.descriptor_type == t).count() as u32;
        let sizes: Vec<vk::DescriptorPoolSize> = [
            vk::DescriptorType::UNIFORM_BUFFER,
            vk::DescriptorType::SAMPLED_IMAGE,
            vk::DescriptorType::SAMPLER,
        ]
        .into_iter()
        .filter(|&t| count(t) > 0)
        .map(|t| vk::DescriptorPoolSize {
            ty: t,
            descriptor_count: count(t),
        })
        .collect();
        let Ok(pool) = g.device.create_descriptor_pool(
            &vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes),
            None,
        ) else {
            crate::com::note_once("D3D11: vkCreateDescriptorPool failed; draws are skipped".into());
            return;
        };
        let layouts = [layout.set];
        let Ok(sets) = g.device.allocate_descriptor_sets(
            &vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(pool)
                .set_layouts(&layouts),
        ) else {
            g.device.destroy_descriptor_pool(pool, None);
            crate::com::note_once("D3D11: vkAllocateDescriptorSets failed; draws are skipped".into());
            return;
        };
        let set = sets[0];
        let writes: Vec<_> = writes.iter().map(|w| w.dst_set(set)).collect();
        g.device.update_descriptor_sets(&writes, &[]);
        Some((pool, set))
    } else {
        None
    };

    g.inside(&pass, |cb| {
        let d = &g.device;
        d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, pipeline);
        d.cmd_set_viewport(cb, 0, &[viewport]);
        d.cmd_set_scissor(cb, 0, &[scissor]);
        d.cmd_set_blend_constants(cb, &factor);
        d.cmd_set_cull_mode(cb, cull);
        d.cmd_set_front_face(cb, front);
        d.cmd_set_primitive_topology(cb, t);
        d.cmd_set_primitive_restart_enable(cb, restart && index.is_some());
        d.cmd_set_depth_test_enable(cb, has_depth && depth[0] != 0);
        d.cmd_set_depth_write_enable(cb, has_depth && depth[0] != 0 && depth[1] != 0);
        d.cmd_set_depth_compare_op(cb, compare(depth[2]));
        let stencil = has_depth && depth[3] != 0;
        d.cmd_set_stencil_test_enable(cb, stencil);
        let (read_mask, write_mask) = (depth[4] & 0xff, (depth[4] >> 8) & 0xff);
        for (face, base) in [(vk::StencilFaceFlags::FRONT, 5), (vk::StencilFaceFlags::BACK, 9)] {
            d.cmd_set_stencil_op(
                cb,
                face,
                stencil_op(depth[base]),
                stencil_op(depth[base + 2]),
                stencil_op(depth[base + 1]),
                compare(depth[base + 3]),
            );
        }
        d.cmd_set_stencil_compare_mask(cb, vk::StencilFaceFlags::FRONT_AND_BACK, read_mask);
        d.cmd_set_stencil_write_mask(cb, vk::StencilFaceFlags::FRONT_AND_BACK, write_mask);
        d.cmd_set_stencil_reference(cb, vk::StencilFaceFlags::FRONT_AND_BACK, stencil_ref);
        let bias = raster[3] as i32 != 0 || f32::from_bits(raster[5]) != 0.0;
        d.cmd_set_depth_bias_enable(cb, bias);
        d.cmd_set_depth_bias(
            cb,
            raster[3] as i32 as f32,
            f32::from_bits(raster[4]),
            f32::from_bits(raster[5]),
        );
        if let Some((_, set)) = pooled {
            d.cmd_bind_descriptor_sets(cb, vk::PipelineBindPoint::GRAPHICS, layout.layout, 0, &[set], &[]);
        } else if !writes.is_empty() {
            g.push
                .cmd_push_descriptor_set(cb, vk::PipelineBindPoint::GRAPHICS, layout.layout, 0, &writes);
        }
        if !vbs.is_empty() {
            d.cmd_bind_vertex_buffers2(cb, 0, &vbs, &offsets, None, Some(&strides));
        }
        match call {
            DrawCall::Plain {
                count,
                start,
                instances,
                first_instance,
            } => d.cmd_draw(cb, count, instances, start, first_instance),
            DrawCall::Indexed {
                count,
                start,
                base,
                instances,
                first_instance,
            } => {
                let (buffer, offset, kind) = index.unwrap();
                d.cmd_bind_index_buffer(cb, buffer, offset, kind);
                d.cmd_draw_indexed(cb, count, instances, start, base, first_instance);
            }
        }
    });
    if let Some((pool, _)) = pooled {
        g.retire(crate::vk::Retired::Pool(pool)); // freed after the recording runs
    }
}

unsafe extern "win64" fn draw(this: u64, count: u32, start: u32) {
    draw_common(
        this,
        DrawCall::Plain {
            count,
            start,
            instances: 1,
            first_instance: 0,
        },
    );
}

unsafe extern "win64" fn draw_indexed(this: u64, count: u32, start: u32, base: i32) {
    draw_common(
        this,
        DrawCall::Indexed {
            count,
            start,
            base,
            instances: 1,
            first_instance: 0,
        },
    );
}

unsafe extern "win64" fn draw_instanced(this: u64, count: u32, instances: u32, start: u32, first_instance: u32) {
    draw_common(
        this,
        DrawCall::Plain {
            count,
            start,
            instances,
            first_instance,
        },
    );
}

unsafe extern "win64" fn draw_indexed_instanced(
    this: u64,
    count: u32,
    instances: u32,
    start: u32,
    base: i32,
    first_instance: u32,
) {
    draw_common(
        this,
        DrawCall::Indexed {
            count,
            start,
            base,
            instances,
            first_instance,
        },
    );
}

// ------------------------------------------------------------------ clears

unsafe extern "win64" fn clear_rtv(this: u64, view: u64, color: *const [f32; 4]) {
    if !unk::is(view, rtv_class()) || color.is_null() {
        return;
    }
    let Some(g) = gpu() else { return };
    let v = &unk::data::<Child<RtvData>>(view).inner;
    let value = vk::ClearColorValue { float32: *color };
    // Inside the open pass when the view is one of its targets.
    let st = state(this);
    if let Some((pass, _, _)) = current_pass(&st) {
        if let Some(index) = pass.colors.iter().position(|&c| c == v.view.view) {
            if g.in_pass(&pass) {
                drop(st);
                g.inside(&pass, |cb| {
                    g.device.cmd_clear_attachments(
                        cb,
                        &[vk::ClearAttachment {
                            aspect_mask: vk::ImageAspectFlags::COLOR,
                            color_attachment: index as u32,
                            clear_value: vk::ClearValue { color: value },
                        }],
                        &[vk::ClearRect {
                            rect: vk::Rect2D {
                                offset: vk::Offset2D::default(),
                                extent: v.extent,
                            },
                            base_array_layer: 0,
                            layer_count: 1,
                        }],
                    )
                });
                return;
            }
        }
    }
    drop(st);
    let Some(tex) = texture_of(v.resource) else { return };
    let Some(image) = tex.image.as_ref() else { return };
    g.outside(|cb| {
        g.device
            .cmd_clear_color_image(cb, image.image, vk::ImageLayout::GENERAL, &value, &[v.range])
    });
}

unsafe extern "win64" fn clear_dsv(this: u64, view: u64, flags: u32, depth: f32, stencil: u8) {
    if !unk::is(view, dsv_class()) {
        return;
    }
    let Some(g) = gpu() else { return };
    let v = &unk::data::<Child<DsvData>>(view).inner;
    let mut aspect = vk::ImageAspectFlags::empty();
    if flags & 1 != 0 {
        aspect |= vk::ImageAspectFlags::DEPTH;
    }
    if flags & 2 != 0 && v.stencil {
        aspect |= vk::ImageAspectFlags::STENCIL;
    }
    if aspect.is_empty() {
        return;
    }
    let value = vk::ClearDepthStencilValue {
        depth,
        stencil: stencil as u32,
    };
    let st = state(this);
    if let Some((pass, _, _)) = current_pass(&st) {
        if pass.depth.map(|d| d.0) == Some(v.view.view) && g.in_pass(&pass) {
            drop(st);
            g.inside(&pass, |cb| {
                g.device.cmd_clear_attachments(
                    cb,
                    &[vk::ClearAttachment {
                        aspect_mask: aspect,
                        color_attachment: 0,
                        clear_value: vk::ClearValue { depth_stencil: value },
                    }],
                    &[vk::ClearRect {
                        rect: vk::Rect2D {
                            offset: vk::Offset2D::default(),
                            extent: v.extent,
                        },
                        base_array_layer: 0,
                        layer_count: 1,
                    }],
                )
            });
            return;
        }
    }
    drop(st);
    let Some(tex) = texture_of(v.resource) else { return };
    let Some(image) = tex.image.as_ref() else { return };
    let range = vk::ImageSubresourceRange {
        aspect_mask: aspect,
        ..v.range
    };
    g.outside(|cb| {
        g.device
            .cmd_clear_depth_stencil_image(cb, image.image, vk::ImageLayout::GENERAL, &value, &[range])
    });
}

/// `GenerateMips(srv)`: blit each level from the one above.
unsafe extern "win64" fn generate_mips(_this: u64, view: u64) {
    if !unk::is(view, srv_class()) {
        return;
    }
    let Some(g) = gpu() else { return };
    let srv = &unk::data::<Child<SrvData>>(view).inner;
    let Some(tex) = texture_of(srv.resource) else { return };
    let Some(image) = tex.image.as_ref() else { return };
    let (w, h) = (tex.desc.width, tex.desc.height);
    g.outside(|cb| {
        for mip in 1..tex.desc.mips.max(1) {
            let size = |m: u32| vk::Offset3D {
                x: (w >> m).max(1) as i32,
                y: (h >> m).max(1) as i32,
                z: 1,
            };
            let layers = |m: u32| vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                mip_level: m,
                base_array_layer: 0,
                layer_count: tex.desc.array.max(1),
            };
            let blit = vk::ImageBlit::default()
                .src_subresource(layers(mip - 1))
                .src_offsets([vk::Offset3D::default(), size(mip - 1)])
                .dst_subresource(layers(mip))
                .dst_offsets([vk::Offset3D::default(), size(mip)]);
            g.device.cmd_blit_image(
                cb,
                image.image,
                vk::ImageLayout::GENERAL,
                image.image,
                vk::ImageLayout::GENERAL,
                &[blit],
                vk::Filter::LINEAR,
            );
            let barrier = vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::TRANSFER_READ);
            g.device.cmd_pipeline_barrier(
                cb,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[barrier],
                &[],
                &[],
            );
        }
    });
}

// ------------------------------------------------------------------ copies and uploads

/// Write `data` into a device buffer at `offset` (recorded).
pub(crate) unsafe fn upload_buffer(g: &Gpu, dst: &Buffer, offset: u64, data: &[u8]) -> Result<(), String> {
    if data.is_empty() {
        return Ok(());
    }
    if dst.ptr != 0 {
        std::ptr::copy_nonoverlapping(data.as_ptr(), (dst.ptr as *mut u8).add(offset as usize), data.len());
        return Ok(());
    }
    if data.len() <= 65536 && data.len().is_multiple_of(4) && offset.is_multiple_of(4) {
        g.outside(|cb| g.device.cmd_update_buffer(cb, dst.buffer, offset, data));
        return Ok(());
    }
    let staging = g.create_host_buffer(data.len() as u64)?;
    std::ptr::copy_nonoverlapping(data.as_ptr(), staging.ptr as *mut u8, data.len());
    g.outside(|cb| {
        g.device.cmd_copy_buffer(
            cb,
            staging.buffer,
            dst.buffer,
            &[vk::BufferCopy {
                src_offset: 0,
                dst_offset: offset,
                size: data.len() as u64,
            }],
        )
    });
    Ok(()) // the staging buffer is destroyed after the recording runs
}

/// `D3D11_BOX`: left, top, front, right, bottom, back.
type D3DBox = [u32; 6];

unsafe extern "win64" fn update_subresource(
    _this: u64,
    dst: u64,
    sub: u32,
    region: *const D3DBox,
    data: *const u8,
    row_pitch: u32,
    _depth_pitch: u32,
) {
    let Some(g) = gpu() else { return };
    if data.is_null() {
        return;
    }
    if let Some(b) = buffer_of(dst) {
        let (start, end) = if region.is_null() {
            (0, b.desc.size)
        } else {
            ((*region)[0], (*region)[3].min(b.desc.size))
        };
        if end <= start {
            return;
        }
        let src = std::slice::from_raw_parts(data, (end - start) as usize);
        let cur = b.current.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Err(e) = upload_buffer(g, &cur, start as u64, src) {
            eprintln!("hematite: UpdateSubresource: {e}");
        }
        return;
    }
    let Some(tex) = texture_of(dst) else { return };
    if sub >= tex.subresources() {
        return;
    }
    let (_, _, _, w, h) = tex.layout(sub);
    let (x, y, bw, bh) = if region.is_null() {
        (0, 0, w, h)
    } else {
        let r = *region;
        (r[0], r[1], r[3].saturating_sub(r[0]), r[4].saturating_sub(r[1]))
    };
    if bw == 0 || bh == 0 {
        return;
    }
    let row = tex.fmt.row_bytes(bw);
    let rows = tex.fmt.rows(bh);
    if let Some(host) = &tex.host {
        let (off, dst_row, _, _, _) = tex.layout(sub);
        let at = off + (y / tex.fmt.block.1) as u64 * dst_row as u64 + tex.fmt.row_bytes(x) as u64;
        copy_rows(
            data,
            row_pitch,
            (host.ptr as *mut u8).add(at as usize),
            dst_row,
            row,
            rows,
        );
        return;
    }
    let Some(image) = tex.image.as_ref() else { return };
    let Ok(staging) = g.create_host_buffer(row as u64 * rows as u64) else {
        return;
    };
    copy_rows(data, row_pitch, staging.ptr as *mut u8, row, row, rows);
    let mips = tex.desc.mips.max(1);
    let region = vk::BufferImageCopy::default()
        .image_subresource(vk::ImageSubresourceLayers {
            aspect_mask: tex.copy_aspect(),
            mip_level: sub % mips,
            base_array_layer: sub / mips,
            layer_count: 1,
        })
        .image_offset(vk::Offset3D {
            x: x as i32,
            y: y as i32,
            z: 0,
        })
        .image_extent(vk::Extent3D {
            width: bw,
            height: bh,
            depth: 1,
        });
    g.outside(|cb| {
        g.device
            .cmd_copy_buffer_to_image(cb, staging.buffer, image.image, vk::ImageLayout::GENERAL, &[region])
    });
}

/// Copy one subresource (or the whole resource when `sub` is None).
unsafe fn copy_texture(
    g: &Gpu,
    d: &TextureRes,
    ds: Option<u32>,
    s: &TextureRes,
    ss: Option<u32>,
    at: (i32, i32),
    src_box: Option<D3DBox>,
) {
    let subs: Vec<(u32, u32)> = match (ds, ss) {
        (Some(a), Some(b)) => vec![(a, b)],
        _ => (0..d.subresources().min(s.subresources())).map(|i| (i, i)).collect(),
    };
    for (dsub, ssub) in subs {
        let (_, _, _, sw, sh) = s.layout(ssub);
        let (sx, sy, w, h) = match src_box {
            Some(b) => (b[0], b[1], b[3].saturating_sub(b[0]), b[4].saturating_sub(b[1])),
            None => (0, 0, sw, sh),
        };
        let layers = |t: &TextureRes, sub: u32| {
            let mips = t.desc.mips.max(1);
            vk::ImageSubresourceLayers {
                aspect_mask: t.copy_aspect(),
                mip_level: sub % mips,
                base_array_layer: sub / mips,
                layer_count: 1,
            }
        };
        match (&d.image, &d.host, &s.image, &s.host) {
            (Some(di), _, Some(si), _) => {
                let region = vk::ImageCopy::default()
                    .src_subresource(layers(s, ssub))
                    .src_offset(vk::Offset3D {
                        x: sx as i32,
                        y: sy as i32,
                        z: 0,
                    })
                    .dst_subresource(layers(d, dsub))
                    .dst_offset(vk::Offset3D { x: at.0, y: at.1, z: 0 })
                    .extent(vk::Extent3D {
                        width: w,
                        height: h,
                        depth: 1,
                    });
                g.outside(|cb| {
                    g.device.cmd_copy_image(
                        cb,
                        si.image,
                        vk::ImageLayout::GENERAL,
                        di.image,
                        vk::ImageLayout::GENERAL,
                        &[region],
                    )
                });
            }
            (_, Some(dh), Some(si), _) => {
                // Into the staging texture at (DstX, DstY).
                let at_d = d.texel_offset(dsub, at.0.max(0) as u32, at.1.max(0) as u32);
                let region = d.region(dsub, at_d);
                let region = region
                    .image_subresource(layers(s, ssub))
                    .image_offset(vk::Offset3D {
                        x: sx as i32,
                        y: sy as i32,
                        z: 0,
                    })
                    .image_extent(vk::Extent3D {
                        width: w,
                        height: h,
                        depth: 1,
                    });
                g.outside(|cb| {
                    g.device
                        .cmd_copy_image_to_buffer(cb, si.image, vk::ImageLayout::GENERAL, dh.buffer, &[region])
                });
            }
            (Some(di), _, _, Some(sh_)) => {
                // From the staging texture's source box only.
                let region = s
                    .region(ssub, s.texel_offset(ssub, sx, sy))
                    .image_subresource(layers(d, dsub))
                    .image_offset(vk::Offset3D { x: at.0, y: at.1, z: 0 })
                    .image_extent(vk::Extent3D {
                        width: w,
                        height: h,
                        depth: 1,
                    });
                g.outside(|cb| {
                    g.device
                        .cmd_copy_buffer_to_image(cb, sh_.buffer, di.image, vk::ImageLayout::GENERAL, &[region])
                });
            }
            (_, Some(dh), _, Some(sh_)) => {
                // Staging to staging: the box, row by row.
                let _ = g.flush();
                let (_, drow, _, dw, dh_) = d.layout(dsub);
                let (_, srow, ..) = s.layout(ssub);
                let (dx, dy) = (at.0.max(0) as u32, at.1.max(0) as u32);
                let w = w.min(dw.saturating_sub(dx));
                let h = h.min(dh_.saturating_sub(dy));
                let bytes = s.fmt.row_bytes(w) as usize;
                for r in 0..s.fmt.rows(h) {
                    let so = s.texel_offset(ssub, sx, sy) as usize + (r * srow) as usize;
                    let do_ = d.texel_offset(dsub, dx, dy) as usize + (r * drow) as usize;
                    std::ptr::copy_nonoverlapping((sh_.ptr as *const u8).add(so), (dh.ptr as *mut u8).add(do_), bytes);
                }
            }
            _ => {}
        }
    }
}

unsafe fn copy_buffer(g: &Gpu, d: &BufferRes, dst_off: u64, s: &BufferRes, src_off: u64, size: u64) {
    let (dc, sc) = (
        d.current.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        s.current.lock().unwrap_or_else(|e| e.into_inner()).clone(),
    );
    let size = size
        .min(dc.size.saturating_sub(dst_off))
        .min(sc.size.saturating_sub(src_off));
    if size == 0 {
        return;
    }
    g.outside(|cb| {
        g.device.cmd_copy_buffer(
            cb,
            sc.buffer,
            dc.buffer,
            &[vk::BufferCopy {
                src_offset: src_off,
                dst_offset: dst_off,
                size,
            }],
        )
    });
}

unsafe extern "win64" fn copy_resource(_this: u64, dst: u64, src: u64) {
    let Some(g) = gpu() else { return };
    if let (Some(d), Some(s)) = (texture_of(dst), texture_of(src)) {
        copy_texture(g, d, None, s, None, (0, 0), None);
    } else if let (Some(d), Some(s)) = (buffer_of(dst), buffer_of(src)) {
        copy_buffer(g, d, 0, s, 0, d.desc.size as u64);
    }
}

unsafe extern "win64" fn copy_subresource_region(
    _this: u64,
    dst: u64,
    dst_sub: u32,
    x: u32,
    y: u32,
    _z: u32,
    src: u64,
    src_sub: u32,
    region: *const D3DBox,
) {
    let Some(g) = gpu() else { return };
    let b = if region.is_null() { None } else { Some(*region) };
    if let (Some(d), Some(s)) = (texture_of(dst), texture_of(src)) {
        copy_texture(g, d, Some(dst_sub), s, Some(src_sub), (x as i32, y as i32), b);
    } else if let (Some(d), Some(s)) = (buffer_of(dst), buffer_of(src)) {
        let (start, end) = b.map_or((0, s.desc.size), |b| (b[0], b[3]));
        copy_buffer(g, d, x as u64, s, start as u64, end.saturating_sub(start) as u64);
    }
}

// ------------------------------------------------------------------ Map

/// `D3D11_MAPPED_SUBRESOURCE`.
#[repr(C)]
struct Mapped {
    data: *mut u8,
    row_pitch: u32,
    depth_pitch: u32,
}

/// `D3D11_MAP` is an enumeration: 1 read, 2 write, 3 read/write, 4 write
/// discard, 5 write without overwriting.
const MAP_READ: u32 = 1;
const MAP_READ_WRITE: u32 = 3;
const MAP_WRITE_DISCARD: u32 = 4;

unsafe extern "win64" fn map(_this: u64, resource: u64, sub: u32, kind: u32, _flags: u32, out: *mut Mapped) -> HRESULT {
    let Some(g) = gpu() else { return E_FAIL };
    if let Some(b) = buffer_of(resource) {
        if !b.host {
            return E_INVALIDARG;
        }
        let mut cur = b.current.lock().unwrap_or_else(|e| e.into_inner());
        if kind == MAP_WRITE_DISCARD {
            // Rename: draws already recorded keep the old buffer. A version
            // replaced before the last completed submission is free again.
            let epoch = g.epoch();
            let mut spare = b.spare.lock().unwrap_or_else(|e| e.into_inner());
            let reuse = spare.iter().position(|(at, _)| *at < epoch);
            let next = match reuse {
                Some(i) => spare.swap_remove(i).1,
                None => {
                    let usage = vk::BufferUsageFlags::VERTEX_BUFFER
                        | vk::BufferUsageFlags::INDEX_BUFFER
                        | vk::BufferUsageFlags::UNIFORM_BUFFER;
                    match g.create_buffer(cur.size, usage, true) {
                        Ok(nb) => Arc::new(nb),
                        Err(e) => {
                            eprintln!("hematite: Map: {e}");
                            return E_OUTOFMEMORY;
                        }
                    }
                }
            };
            let old = std::mem::replace(&mut *cur, next);
            if spare.len() < 16 {
                spare.push((epoch, old));
            }
        } else if kind == MAP_READ || kind == MAP_READ_WRITE || b.desc.usage == USAGE_STAGING {
            drop(cur);
            let _ = g.flush();
            cur = b.current.lock().unwrap_or_else(|e| e.into_inner());
        }
        if !out.is_null() {
            out.write(Mapped {
                data: cur.ptr as *mut u8,
                row_pitch: b.desc.size,
                depth_pitch: b.desc.size,
            });
        }
        return S_OK;
    }
    let Some(tex) = texture_of(resource) else {
        return E_INVALIDARG;
    };
    if sub >= tex.subresources() {
        return E_INVALIDARG;
    }
    let (off, row, slice, _, _) = tex.layout(sub);
    if let Some(host) = &tex.host {
        if let Err(e) = g.flush() {
            eprintln!("hematite: Map: {e}");
        }
        if !out.is_null() {
            out.write(Mapped {
                data: (host.ptr as *mut u8).add(off as usize),
                row_pitch: row,
                depth_pitch: slice,
            });
        }
        return S_OK;
    }
    if tex.desc.usage != USAGE_DYNAMIC {
        return E_INVALIDARG;
    }
    // Dynamic textures: write into an upload buffer, copied on Unmap.
    let Ok(buf) = g.create_host_buffer(slice as u64) else {
        return E_OUTOFMEMORY;
    };
    if !out.is_null() {
        out.write(Mapped {
            data: buf.ptr as *mut u8,
            row_pitch: row,
            depth_pitch: slice,
        });
    }
    *tex.upload.lock().unwrap_or_else(|e| e.into_inner()) = Some((sub, buf));
    S_OK
}

unsafe extern "win64" fn unmap(_this: u64, resource: u64, _sub: u32) {
    let Some(g) = gpu() else { return };
    let Some(tex) = texture_of(resource) else { return };
    let Some((sub, buf)) = tex.upload.lock().unwrap_or_else(|e| e.into_inner()).take() else {
        return;
    };
    let Some(image) = tex.image.as_ref() else { return };
    let region = tex.region(sub, 0);
    g.outside(|cb| {
        g.device
            .cmd_copy_buffer_to_image(cb, buf.buffer, image.image, vk::ImageLayout::GENERAL, &[region])
    });
}
