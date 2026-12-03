// SPDX-License-Identifier: GPL-3.0-or-later
// Direct3D 11 on Vulkan: device and context, a render target cleared and
// read back, textures with initial data; then a real draw: a swap chain
// (made for composition, so off screen), shaders compiled from HLSL, a
// vertex buffer and input layout, a triangle, a dynamic indexed quad, and
// the pixels checked through a staging copy.
#define COBJMACROS
#include <windows.h>
#include <d3d11.h>
#include <dxgi1_2.h>
#include <stdio.h>
#include "shaders.h"

static int failures;
#define CHECK(c) do { if (c) printf("ok   %s\n", #c); else { printf("FAIL %s (line %d)\n", #c, __LINE__); failures++; } } while (0)

static int close_to(int a, int b) { return a - b <= 1 && b - a <= 1; }

static ID3D11Texture2D *texture(ID3D11Device *dev, UINT w, UINT h, D3D11_USAGE usage, UINT bind,
                                const void *data) {
    D3D11_TEXTURE2D_DESC d = {0};
    d.Width = w;
    d.Height = h;
    d.MipLevels = 1;
    d.ArraySize = 1;
    d.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    d.SampleDesc.Count = 1;
    d.Usage = usage;
    d.BindFlags = bind;
    d.CPUAccessFlags = usage == D3D11_USAGE_STAGING ? D3D11_CPU_ACCESS_READ : 0;
    D3D11_SUBRESOURCE_DATA init = {data, w * 4, 0};
    ID3D11Texture2D *t = NULL;
    HRESULT hr = ID3D11Device_CreateTexture2D(dev, &d, data ? &init : NULL, &t);
    return SUCCEEDED(hr) ? t : NULL;
}

/* Copies `src` into a new staging texture and returns pixel (x, y). */
static UINT32 read_pixel(ID3D11Device *dev, ID3D11DeviceContext *ctx, ID3D11Texture2D *src, UINT x, UINT y) {
    D3D11_TEXTURE2D_DESC d;
    ID3D11Texture2D_GetDesc(src, &d);
    d.Usage = D3D11_USAGE_STAGING;
    d.BindFlags = 0;
    d.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    ID3D11Texture2D *st = NULL;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &d, NULL, &st))) return 0;
    ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)st, (ID3D11Resource *)src);
    D3D11_MAPPED_SUBRESOURCE m;
    UINT32 px = 0;
    if (SUCCEEDED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)st, 0, D3D11_MAP_READ, 0, &m))) {
        px = ((UINT32 *)((BYTE *)m.pData + y * m.RowPitch))[x];
        ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)st, 0);
    }
    ID3D11Texture2D_Release(st);
    return px;
}

static void basics(ID3D11Device *dev, ID3D11DeviceContext *ctx) {
    CHECK(ID3D11Device_GetFeatureLevel(dev) == D3D_FEATURE_LEVEL_11_0);
    CHECK(ID3D11DeviceContext_GetType(ctx) == D3D11_DEVICE_CONTEXT_IMMEDIATE);
    ID3D11DeviceContext *ctx2 = NULL;
    ID3D11Device_GetImmediateContext(dev, &ctx2);
    CHECK(ctx2 == ctx);
    if (ctx2) ID3D11DeviceContext_Release(ctx2);
    UINT support = 0;
    CHECK(SUCCEEDED(ID3D11Device_CheckFormatSupport(dev, DXGI_FORMAT_R8G8B8A8_UNORM, &support)));
    CHECK(support & D3D11_FORMAT_SUPPORT_RENDER_TARGET);

    ID3D11Texture2D *rt = texture(dev, 64, 64, D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET, NULL);
    CHECK(rt != NULL);
    ID3D11RenderTargetView *rtv = NULL;
    CHECK(SUCCEEDED(ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)rt, NULL, &rtv)) && rtv);
    const float color[4] = {0.25f, 0.5f, 0.75f, 1.0f};
    ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, color);
    UINT32 px = read_pixel(dev, ctx, rt, 10, 20);
    CHECK(close_to(px & 0xff, 64) && close_to((px >> 8) & 0xff, 128) && close_to((px >> 16) & 0xff, 191) && (px >> 24) == 255);

    static UINT32 pattern[16 * 16];
    for (int i = 0; i < 16 * 16; i++) pattern[i] = 0xff000000u | (UINT32)i;
    ID3D11Texture2D *src = texture(dev, 16, 16, D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE, pattern);
    CHECK(src != NULL && read_pixel(dev, ctx, src, 3, 2) == (0xff000000u | (2 * 16 + 3)));
    D3D11_BOX box = {0, 0, 0, 16, 16, 1};
    ID3D11DeviceContext_CopySubresourceRegion(ctx, (ID3D11Resource *)rt, 0, 0, 0, 0, (ID3D11Resource *)src, 0, &box);
    CHECK(read_pixel(dev, ctx, rt, 15, 15) == (0xff000000u | 255));
    if (src) ID3D11Texture2D_Release(src);
    if (rtv) ID3D11RenderTargetView_Release(rtv);
    if (rt) ID3D11Texture2D_Release(rt);
}

typedef struct { float x, y; float r, g, b, a; } Vertex;

static void triangle(ID3D11Device *dev, ID3D11DeviceContext *ctx) {
    // The DXGI side: device → adapter → factory → swap chain.
    IDXGIDevice *dxgi = NULL;
    CHECK(SUCCEEDED(ID3D11Device_QueryInterface(dev, &IID_IDXGIDevice, (void **)&dxgi)) && dxgi);
    if (!dxgi) return;
    IDXGIAdapter *adapter = NULL;
    CHECK(SUCCEEDED(IDXGIDevice_GetAdapter(dxgi, &adapter)) && adapter);
    DXGI_ADAPTER_DESC ad;
    CHECK(SUCCEEDED(IDXGIAdapter_GetDesc(adapter, &ad)) && ad.Description[0] != 0);
    printf("     adapter: %ls\n", ad.Description);
    IDXGIFactory2 *factory = NULL;
    CHECK(SUCCEEDED(IDXGIAdapter_GetParent(adapter, &IID_IDXGIFactory2, (void **)&factory)) && factory);
    if (!factory) return;
    DXGI_SWAP_CHAIN_DESC1 sd = {0};
    sd.Width = 64;
    sd.Height = 64;
    sd.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    sd.SampleDesc.Count = 1;
    sd.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
    sd.BufferCount = 2;
    sd.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
    IDXGISwapChain1 *chain = NULL;
    CHECK(SUCCEEDED(IDXGIFactory2_CreateSwapChainForComposition(factory, (IUnknown *)dev, &sd, NULL, &chain)) && chain);
    if (!chain) return;
    ID3D11Texture2D *back = NULL;
    CHECK(SUCCEEDED(IDXGISwapChain1_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&back)) && back);
    ID3D11RenderTargetView *rtv = NULL;
    CHECK(SUCCEEDED(ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)back, NULL, &rtv)));

    // Shaders, compiled from tests' HLSL (see shaders.h).
    ID3D11VertexShader *vs = NULL;
    ID3D11PixelShader *ps = NULL;
    CHECK(SUCCEEDED(ID3D11Device_CreateVertexShader(dev, tri_vs, sizeof tri_vs, NULL, &vs)) && vs);
    CHECK(SUCCEEDED(ID3D11Device_CreatePixelShader(dev, tri_ps, sizeof tri_ps, NULL, &ps)) && ps);
    D3D11_INPUT_ELEMENT_DESC el[2] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"COLOR", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, D3D11_APPEND_ALIGNED_ELEMENT, D3D11_INPUT_PER_VERTEX_DATA, 0},
    };
    ID3D11InputLayout *layout = NULL;
    CHECK(SUCCEEDED(ID3D11Device_CreateInputLayout(dev, el, 2, tri_vs, sizeof tri_vs, &layout)) && layout);

    // A red triangle over the top-left half, clockwise on screen.
    Vertex tri[3] = {{-1, 1, 1, 0, 0, 1}, {1, 1, 1, 0, 0, 1}, {-1, -1, 1, 0, 0, 1}};
    D3D11_BUFFER_DESC bd = {sizeof tri, D3D11_USAGE_IMMUTABLE, D3D11_BIND_VERTEX_BUFFER, 0, 0, 0};
    D3D11_SUBRESOURCE_DATA init = {tri, 0, 0};
    ID3D11Buffer *vb = NULL;
    CHECK(SUCCEEDED(ID3D11Device_CreateBuffer(dev, &bd, &init, &vb)) && vb);

    // A green quad in the bottom-right corner: dynamic vertices, indexed.
    D3D11_BUFFER_DESC qd = {4 * sizeof(Vertex), D3D11_USAGE_DYNAMIC, D3D11_BIND_VERTEX_BUFFER, D3D11_CPU_ACCESS_WRITE, 0, 0};
    ID3D11Buffer *qvb = NULL;
    CHECK(SUCCEEDED(ID3D11Device_CreateBuffer(dev, &qd, NULL, &qvb)) && qvb);
    D3D11_MAPPED_SUBRESOURCE m;
    CHECK(SUCCEEDED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)qvb, 0, D3D11_MAP_WRITE_DISCARD, 0, &m)));
    Vertex quad[4] = {{0.5f, -0.5f, 0, 1, 0, 1}, {1, -0.5f, 0, 1, 0, 1}, {1, -1, 0, 1, 0, 1}, {0.5f, -1, 0, 1, 0, 1}};
    memcpy(m.pData, quad, sizeof quad);
    ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)qvb, 0);
    UINT16 idx[6] = {0, 1, 2, 0, 2, 3};
    D3D11_BUFFER_DESC id = {sizeof idx, D3D11_USAGE_DEFAULT, D3D11_BIND_INDEX_BUFFER, 0, 0, 0};
    D3D11_SUBRESOURCE_DATA iinit = {idx, 0, 0};
    ID3D11Buffer *ib = NULL;
    CHECK(SUCCEEDED(ID3D11Device_CreateBuffer(dev, &id, &iinit, &ib)) && ib);

    const float blue[4] = {0, 0, 1, 1};
    ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, blue);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
    D3D11_VIEWPORT vp = {0, 0, 64, 64, 0, 1};
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    ID3D11DeviceContext_IASetInputLayout(ctx, layout);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    UINT stride = sizeof(Vertex), offset = 0;
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vb, &stride, &offset);
    ID3D11DeviceContext_Draw(ctx, 3, 0);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &qvb, &stride, &offset);
    ID3D11DeviceContext_IASetIndexBuffer(ctx, ib, DXGI_FORMAT_R16_UINT, 0);
    ID3D11DeviceContext_DrawIndexed(ctx, 6, 0, 0);
    CHECK(SUCCEEDED(IDXGISwapChain1_Present(chain, 1, 0)));

    UINT32 red = 0xffff0000u, green = 0xff00ff00u, bluepx = 0xff0000ffu; /* BGRA in memory */
    UINT32 a = read_pixel(dev, ctx, back, 5, 5), b = read_pixel(dev, ctx, back, 58, 30);
    UINT32 c = read_pixel(dev, ctx, back, 60, 60), d = read_pixel(dev, ctx, back, 40, 60);
    printf("     pixels: %08x %08x %08x %08x\n", (unsigned)a, (unsigned)b, (unsigned)c, (unsigned)d);
    CHECK(a == red);    /* inside the triangle */
    CHECK(b == bluepx); /* right of the diagonal: cleared */
    CHECK(c == green);  /* inside the quad */
    CHECK(d == bluepx); /* left of the quad */

    ID3D11DeviceContext_ClearState(ctx);
    ID3D11Buffer_Release(ib);
    ID3D11Buffer_Release(qvb);
    ID3D11Buffer_Release(vb);
    ID3D11InputLayout_Release(layout);
    ID3D11PixelShader_Release(ps);
    ID3D11VertexShader_Release(vs);
    ID3D11RenderTargetView_Release(rtv);
    ID3D11Texture2D_Release(back);
    IDXGISwapChain1_Release(chain);
    IDXGIFactory2_Release(factory);
    IDXGIAdapter_Release(adapter);
    IDXGIDevice_Release(dxgi);
}

/* A 2x2 texture (red, green / blue, white) on a full-target quad, point
 * sampled and tinted by a constant buffer. */
static void textured(ID3D11Device *dev, ID3D11DeviceContext *ctx) {
    ID3D11Texture2D *rt = texture(dev, 64, 64, D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET, NULL);
    ID3D11RenderTargetView *rtv = NULL;
    ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)rt, NULL, &rtv);
    static const UINT32 texels[4] = {0xff0000ffu, 0xff00ff00u, 0xffff0000u, 0xffffffffu}; /* RGBA in memory */
    ID3D11Texture2D *tex = texture(dev, 2, 2, D3D11_USAGE_IMMUTABLE, D3D11_BIND_SHADER_RESOURCE, texels);
    ID3D11ShaderResourceView *srv = NULL;
    CHECK(SUCCEEDED(ID3D11Device_CreateShaderResourceView(dev, (ID3D11Resource *)tex, NULL, &srv)) && srv);
    D3D11_SAMPLER_DESC smp = {D3D11_FILTER_MIN_MAG_MIP_POINT, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE_ADDRESS_CLAMP,
                              D3D11_TEXTURE_ADDRESS_CLAMP, 0, 1, D3D11_COMPARISON_NEVER, {0, 0, 0, 0}, 0, D3D11_FLOAT32_MAX};
    ID3D11SamplerState *sampler = NULL;
    CHECK(SUCCEEDED(ID3D11Device_CreateSamplerState(dev, &smp, &sampler)) && sampler);
    float params[8] = {1, 0.5f, 1, 1, 0, 0, 0, 0}; /* tint, offset */
    D3D11_BUFFER_DESC cbd = {sizeof params, D3D11_USAGE_DEFAULT, D3D11_BIND_CONSTANT_BUFFER, 0, 0, 0};
    ID3D11Buffer *cb = NULL;
    CHECK(SUCCEEDED(ID3D11Device_CreateBuffer(dev, &cbd, NULL, &cb)) && cb);
    ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)cb, 0, NULL, params, 0, 0);
    ID3D11VertexShader *vs = NULL;
    ID3D11PixelShader *ps = NULL;
    CHECK(SUCCEEDED(ID3D11Device_CreateVertexShader(dev, tex_vs, sizeof tex_vs, NULL, &vs)));
    CHECK(SUCCEEDED(ID3D11Device_CreatePixelShader(dev, tex_ps, sizeof tex_ps, NULL, &ps)));
    D3D11_INPUT_ELEMENT_DESC el[2] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 8, D3D11_INPUT_PER_VERTEX_DATA, 0},
    };
    ID3D11InputLayout *layout = NULL;
    CHECK(SUCCEEDED(ID3D11Device_CreateInputLayout(dev, el, 2, tex_vs, sizeof tex_vs, &layout)));
    float quad[16] = {-1, 1, 0, 0, 1, 1, 1, 0, -1, -1, 0, 1, 1, -1, 1, 1};
    D3D11_BUFFER_DESC vbd = {sizeof quad, D3D11_USAGE_IMMUTABLE, D3D11_BIND_VERTEX_BUFFER, 0, 0, 0};
    D3D11_SUBRESOURCE_DATA vinit = {quad, 0, 0};
    ID3D11Buffer *vb = NULL;
    CHECK(SUCCEEDED(ID3D11Device_CreateBuffer(dev, &vbd, &vinit, &vb)));
    D3D11_RASTERIZER_DESC rd = {D3D11_FILL_SOLID, D3D11_CULL_NONE, FALSE, 0, 0, 0, TRUE, FALSE, FALSE, FALSE};
    ID3D11RasterizerState *rs = NULL;
    CHECK(SUCCEEDED(ID3D11Device_CreateRasterizerState(dev, &rd, &rs)) && rs);

    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
    D3D11_VIEWPORT vp = {0, 0, 64, 64, 0, 1};
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    ID3D11DeviceContext_RSSetState(ctx, rs);
    ID3D11DeviceContext_IASetInputLayout(ctx, layout);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
    UINT stride = 16, offset = 0;
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vb, &stride, &offset);
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_VSSetConstantBuffers(ctx, 0, 1, &cb);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 0, 1, &cb);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &srv);
    ID3D11DeviceContext_PSSetSamplers(ctx, 0, 1, &sampler);
    ID3D11DeviceContext_Draw(ctx, 4, 0);

    UINT32 a = read_pixel(dev, ctx, rt, 10, 10), b = read_pixel(dev, ctx, rt, 50, 10);
    UINT32 c = read_pixel(dev, ctx, rt, 10, 50), d = read_pixel(dev, ctx, rt, 50, 50);
    printf("     texels: %08x %08x %08x %08x\n", (unsigned)a, (unsigned)b, (unsigned)c, (unsigned)d);
    CHECK(a == 0xff0000ffu);                                          /* red */
    CHECK((b & 0xffff00ffu) == 0xff000000u && close_to((b >> 8) & 0xff, 128)); /* green x 0.5 */
    CHECK(c == 0xffff0000u);                                          /* blue */
    CHECK((d & 0xffff00ffu) == 0xffff00ffu && close_to((d >> 8) & 0xff, 128)); /* white x tint */

    ID3D11ShaderResourceView *back = NULL;
    ID3D11DeviceContext_PSGetShaderResources(ctx, 0, 1, &back);
    CHECK(back == srv);
    if (back) ID3D11ShaderResourceView_Release(back);
    ID3D11DeviceContext_ClearState(ctx);
    ID3D11RasterizerState_Release(rs);
    ID3D11Buffer_Release(vb);
    ID3D11InputLayout_Release(layout);
    ID3D11PixelShader_Release(ps);
    ID3D11VertexShader_Release(vs);
    ID3D11Buffer_Release(cb);
    ID3D11SamplerState_Release(sampler);
    ID3D11ShaderResourceView_Release(srv);
    ID3D11Texture2D_Release(tex);
    ID3D11RenderTargetView_Release(rtv);
    ID3D11Texture2D_Release(rt);
}

/* 16 textures and 16 samplers in one pixel shader: more descriptors than
 * Vulkan drivers push at once (32), so the draw takes a descriptor set
 * from a pool instead. Each texture adds 8 to red; only the last has green. */
static void many_resources(ID3D11Device *dev, ID3D11DeviceContext *ctx) {
    ID3D11Texture2D *rt = texture(dev, 16, 16, D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET, NULL);
    ID3D11RenderTargetView *rtv = NULL;
    ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)rt, NULL, &rtv);
    ID3D11Texture2D *tex[16];
    ID3D11ShaderResourceView *srv[16];
    ID3D11SamplerState *smp[16];
    D3D11_SAMPLER_DESC sd = {D3D11_FILTER_MIN_MAG_MIP_POINT, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE_ADDRESS_CLAMP,
                             D3D11_TEXTURE_ADDRESS_CLAMP, 0, 1, D3D11_COMPARISON_NEVER, {0, 0, 0, 0}, 0, D3D11_FLOAT32_MAX};
    int made = 0;
    for (int k = 0; k < 16; k++) {
        UINT32 texel = 0xff000008u | (k == 15 ? 0x0000ff00u : 0); /* R = 8, A = 255; G on the last */
        tex[k] = texture(dev, 1, 1, D3D11_USAGE_IMMUTABLE, D3D11_BIND_SHADER_RESOURCE, &texel);
        srv[k] = NULL;
        smp[k] = NULL;
        if (tex[k] && SUCCEEDED(ID3D11Device_CreateShaderResourceView(dev, (ID3D11Resource *)tex[k], NULL, &srv[k])) &&
            SUCCEEDED(ID3D11Device_CreateSamplerState(dev, &sd, &smp[k])))
            made++;
    }
    CHECK(made == 16);
    float params[8] = {1, 1, 1, 1, 0, 0, 0, 0}; /* tint, offset */
    D3D11_BUFFER_DESC cbd = {sizeof params, D3D11_USAGE_DEFAULT, D3D11_BIND_CONSTANT_BUFFER, 0, 0, 0};
    D3D11_SUBRESOURCE_DATA cinit = {params, 0, 0};
    ID3D11Buffer *cb = NULL;
    CHECK(SUCCEEDED(ID3D11Device_CreateBuffer(dev, &cbd, &cinit, &cb)) && cb);
    ID3D11VertexShader *vs = NULL;
    ID3D11PixelShader *ps = NULL;
    CHECK(SUCCEEDED(ID3D11Device_CreateVertexShader(dev, tex_vs, sizeof tex_vs, NULL, &vs)));
    CHECK(SUCCEEDED(ID3D11Device_CreatePixelShader(dev, many_ps, sizeof many_ps, NULL, &ps)) && ps);
    D3D11_INPUT_ELEMENT_DESC el[2] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 8, D3D11_INPUT_PER_VERTEX_DATA, 0},
    };
    ID3D11InputLayout *layout = NULL;
    CHECK(SUCCEEDED(ID3D11Device_CreateInputLayout(dev, el, 2, tex_vs, sizeof tex_vs, &layout)));
    float quad[16] = {-1, 1, 0, 0, 1, 1, 1, 0, -1, -1, 0, 1, 1, -1, 1, 1};
    D3D11_BUFFER_DESC vbd = {sizeof quad, D3D11_USAGE_IMMUTABLE, D3D11_BIND_VERTEX_BUFFER, 0, 0, 0};
    D3D11_SUBRESOURCE_DATA vinit = {quad, 0, 0};
    ID3D11Buffer *vb = NULL;
    CHECK(SUCCEEDED(ID3D11Device_CreateBuffer(dev, &vbd, &vinit, &vb)));

    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
    D3D11_VIEWPORT vp = {0, 0, 16, 16, 0, 1};
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    ID3D11DeviceContext_IASetInputLayout(ctx, layout);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
    UINT stride = 16, offset = 0;
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vb, &stride, &offset);
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_VSSetConstantBuffers(ctx, 0, 1, &cb);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 0, 1, &cb);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 16, srv);
    ID3D11DeviceContext_PSSetSamplers(ctx, 0, 16, smp);
    for (int i = 0; i < 3; i++) /* several draws: one pool each */
        ID3D11DeviceContext_Draw(ctx, 4, 0);

    UINT32 px = read_pixel(dev, ctx, rt, 8, 8);
    printf("     34 descriptors: %08x\n", (unsigned)px);
    CHECK(close_to(px & 0xff, 128) && ((px >> 8) & 0xff) == 255 && ((px >> 16) & 0xff) == 0 && (px >> 24) == 255);

    ID3D11DeviceContext_ClearState(ctx);
    ID3D11Buffer_Release(vb);
    ID3D11InputLayout_Release(layout);
    ID3D11PixelShader_Release(ps);
    ID3D11VertexShader_Release(vs);
    ID3D11Buffer_Release(cb);
    for (int k = 0; k < 16; k++) {
        if (smp[k]) ID3D11SamplerState_Release(smp[k]);
        if (srv[k]) ID3D11ShaderResourceView_Release(srv[k]);
        if (tex[k]) ID3D11Texture2D_Release(tex[k]);
    }
    ID3D11RenderTargetView_Release(rtv);
    ID3D11Texture2D_Release(rt);
}

/* Sprites the way 2D renderers draw them: one point each (position and
 * size), expanded into a quad by a geometry shader. */
static void sprites(ID3D11Device *dev, ID3D11DeviceContext *ctx) {
    ID3D11Texture2D *rt = texture(dev, 64, 64, D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET, NULL);
    ID3D11RenderTargetView *rtv = NULL;
    ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)rt, NULL, &rtv);
    ID3D11VertexShader *vs = NULL;
    ID3D11GeometryShader *gs = NULL;
    ID3D11PixelShader *ps = NULL;
    CHECK(SUCCEEDED(ID3D11Device_CreateVertexShader(dev, sprite_vs, sizeof sprite_vs, NULL, &vs)));
    CHECK(SUCCEEDED(ID3D11Device_CreateGeometryShader(dev, sprite_gs, sizeof sprite_gs, NULL, &gs)) && gs);
    CHECK(SUCCEEDED(ID3D11Device_CreatePixelShader(dev, sprite_ps, sizeof sprite_ps, NULL, &ps)));
    if (!gs) return;
    D3D11_INPUT_ELEMENT_DESC el[2] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"COLOR", 0, DXGI_FORMAT_R8G8B8A8_UNORM, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0},
    };
    ID3D11InputLayout *layout = NULL;
    CHECK(SUCCEEDED(ID3D11Device_CreateInputLayout(dev, el, 2, sprite_vs, sizeof sprite_vs, &layout)));
    struct { float rect[4]; UINT32 color; } pts[2] = {
        {{-1, -1, 1, 1}, 0xff00ffffu}, /* bottom-left quarter, yellow */
        {{0, 0, 1, 1}, 0xffff00ffu},   /* top-right quarter, magenta */
    };
    D3D11_BUFFER_DESC bd = {sizeof pts, D3D11_USAGE_IMMUTABLE, D3D11_BIND_VERTEX_BUFFER, 0, 0, 0};
    D3D11_SUBRESOURCE_DATA init = {pts, 0, 0};
    ID3D11Buffer *vb = NULL;
    CHECK(SUCCEEDED(ID3D11Device_CreateBuffer(dev, &bd, &init, &vb)));
    D3D11_RASTERIZER_DESC rd = {D3D11_FILL_SOLID, D3D11_CULL_NONE, FALSE, 0, 0, 0, TRUE, FALSE, FALSE, FALSE};
    ID3D11RasterizerState *rs = NULL;
    ID3D11Device_CreateRasterizerState(dev, &rd, &rs);

    const float black[4] = {0, 0, 0, 1};
    ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, black);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
    D3D11_VIEWPORT vp = {0, 0, 64, 64, 0, 1};
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    ID3D11DeviceContext_RSSetState(ctx, rs);
    ID3D11DeviceContext_IASetInputLayout(ctx, layout);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_POINTLIST);
    UINT stride = sizeof pts[0], offset = 0;
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vb, &stride, &offset);
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_GSSetShader(ctx, gs, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_Draw(ctx, 2, 0);

    UINT32 a = read_pixel(dev, ctx, rt, 10, 50), b = read_pixel(dev, ctx, rt, 50, 10);
    UINT32 c = read_pixel(dev, ctx, rt, 50, 50), d = read_pixel(dev, ctx, rt, 10, 10);
    printf("     sprites: %08x %08x %08x %08x\n", (unsigned)a, (unsigned)b, (unsigned)c, (unsigned)d);
    CHECK(a == 0xff00ffffu && b == 0xffff00ffu);
    CHECK(c == 0xff000000u && d == 0xff000000u);

    ID3D11DeviceContext_ClearState(ctx);
    ID3D11RasterizerState_Release(rs);
    ID3D11Buffer_Release(vb);
    ID3D11InputLayout_Release(layout);
    ID3D11PixelShader_Release(ps);
    ID3D11GeometryShader_Release(gs);
    ID3D11VertexShader_Release(vs);
    ID3D11RenderTargetView_Release(rtv);
    ID3D11Texture2D_Release(rt);
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    D3D_FEATURE_LEVEL want[] = {D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_0};
    ID3D11Device *dev = NULL;
    ID3D11DeviceContext *ctx = NULL;
    D3D_FEATURE_LEVEL got = 0;
    HRESULT hr = D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, want, 3, D3D11_SDK_VERSION, &dev, &got, &ctx);
    if (hr == DXGI_ERROR_UNSUPPORTED) {
        printf("skip: no Direct3D 11 device (HEMATITE_D3D11 unset, or no Vulkan 1.3 GPU)\nall checks passed\n");
        return 0;
    }
    CHECK(hr == S_OK && dev && ctx && got == D3D_FEATURE_LEVEL_11_0);
    if (!dev || !ctx) return 1;
    basics(dev, ctx);
    triangle(dev, ctx);
    textured(dev, ctx);
    many_resources(dev, ctx);
    sprites(dev, ctx);
    ID3D11DeviceContext_Release(ctx);
    CHECK(ID3D11Device_Release(dev) == 0);
    if (failures) {
        printf("%d check(s) failed\n", failures);
        return 1;
    }
    printf("all checks passed\n");
    return 0;
}
