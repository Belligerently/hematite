// SPDX-License-Identifier: GPL-3.0-or-later
// Direct3D 11 in a window: a swap chain for a window (Hematite opens one),
// a textured quad moving across a cleared background, presented with vsync
// for about three seconds. A demo for looking at; the checks are in
// d3d11.c.
#define COBJMACROS
#include <windows.h>
#include <d3d11.h>
#include <dxgi1_2.h>
#include <math.h>
#include <stdio.h>
#include "shaders.h"

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    ID3D11Device *dev = NULL;
    ID3D11DeviceContext *ctx = NULL;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION, &dev, NULL, &ctx))) {
        printf("no Direct3D 11 device\n");
        return 0;
    }
    IDXGIFactory2 *factory = NULL;
    CreateDXGIFactory1(&IID_IDXGIFactory2, (void **)&factory);
    DXGI_SWAP_CHAIN_DESC1 sd = {0};
    sd.Width = 640;
    sd.Height = 360;
    sd.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    sd.SampleDesc.Count = 1;
    sd.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
    sd.BufferCount = 2;
    sd.SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD;
    IDXGISwapChain1 *chain = NULL;
    if (FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)dev, NULL, &sd, NULL, NULL, &chain))) {
        printf("no swap chain\n");
        return 1;
    }
    ID3D11Texture2D *back = NULL;
    IDXGISwapChain1_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&back);
    ID3D11RenderTargetView *rtv = NULL;
    ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)back, NULL, &rtv);

    UINT32 texels[64];
    for (int i = 0; i < 64; i++) texels[i] = ((i / 8 + i % 8) & 1) ? 0xffffffffu : 0xff2080ffu;
    D3D11_TEXTURE2D_DESC td = {8, 8, 1, 1, DXGI_FORMAT_R8G8B8A8_UNORM, {1, 0}, D3D11_USAGE_IMMUTABLE, D3D11_BIND_SHADER_RESOURCE, 0, 0};
    D3D11_SUBRESOURCE_DATA tinit = {texels, 32, 0};
    ID3D11Texture2D *tex = NULL;
    ID3D11Device_CreateTexture2D(dev, &td, &tinit, &tex);
    ID3D11ShaderResourceView *srv = NULL;
    ID3D11Device_CreateShaderResourceView(dev, (ID3D11Resource *)tex, NULL, &srv);
    D3D11_SAMPLER_DESC smp = {D3D11_FILTER_MIN_MAG_MIP_POINT, D3D11_TEXTURE_ADDRESS_WRAP, D3D11_TEXTURE_ADDRESS_WRAP,
                              D3D11_TEXTURE_ADDRESS_WRAP, 0, 1, D3D11_COMPARISON_NEVER, {0}, 0, D3D11_FLOAT32_MAX};
    ID3D11SamplerState *sampler = NULL;
    ID3D11Device_CreateSamplerState(dev, &smp, &sampler);
    D3D11_BUFFER_DESC cbd = {32, D3D11_USAGE_DYNAMIC, D3D11_BIND_CONSTANT_BUFFER, D3D11_CPU_ACCESS_WRITE, 0, 0};
    ID3D11Buffer *cb = NULL;
    ID3D11Device_CreateBuffer(dev, &cbd, NULL, &cb);
    ID3D11VertexShader *vs = NULL;
    ID3D11PixelShader *ps = NULL;
    ID3D11Device_CreateVertexShader(dev, tex_vs, sizeof tex_vs, NULL, &vs);
    ID3D11Device_CreatePixelShader(dev, tex_ps, sizeof tex_ps, NULL, &ps);
    D3D11_INPUT_ELEMENT_DESC el[2] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 8, D3D11_INPUT_PER_VERTEX_DATA, 0},
    };
    ID3D11InputLayout *layout = NULL;
    ID3D11Device_CreateInputLayout(dev, el, 2, tex_vs, sizeof tex_vs, &layout);
    float quad[16] = {-0.4f, 0.4f, 0, 0, 0.4f, 0.4f, 2, 0, -0.4f, -0.4f, 0, 2, 0.4f, -0.4f, 2, 2};
    D3D11_BUFFER_DESC vbd = {sizeof quad, D3D11_USAGE_IMMUTABLE, D3D11_BIND_VERTEX_BUFFER, 0, 0, 0};
    D3D11_SUBRESOURCE_DATA vinit = {quad, 0, 0};
    ID3D11Buffer *vb = NULL;
    ID3D11Device_CreateBuffer(dev, &vbd, &vinit, &vb);

    DWORD start = GetTickCount();
    int frames = 0;
    while (GetTickCount() - start < 3000) {
        float t = (GetTickCount() - start) / 1000.0f;
        const float bg[4] = {0.1f, 0.1f, 0.15f, 1};
        ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, bg);
        D3D11_MAPPED_SUBRESOURCE m;
        ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)cb, 0, D3D11_MAP_WRITE_DISCARD, 0, &m);
        float params[8] = {1, 1, 1, 1, 0.5f * sinf(t * 2), 0.3f * cosf(t * 3), 0, 0};
        memcpy(m.pData, params, sizeof params);
        ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)cb, 0);
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
        D3D11_VIEWPORT vp = {0, 0, 640, 360, 0, 1};
        ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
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
        if (FAILED(IDXGISwapChain1_Present(chain, 1, 0))) {
            printf("Present failed\n");
            return 1;
        }
        frames++;
    }
    printf("%d frames presented\n", frames);
    return 0;
}
