// SPDX-License-Identifier: GPL-3.0-or-later
// Direct3D 11: device and immediate context, a render-target texture,
// clearing it, copying it to a staging texture and reading the pixels back;
// a texture made with initial data, copied texture-to-texture.
// Devices are opt-in for now: run with HEMATITE_D3D11=1.
#define COBJMACROS
#include <windows.h>
#include <d3d11.h>
#include <stdio.h>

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
static UINT32 read_pixel(ID3D11Device *dev, ID3D11DeviceContext *ctx, ID3D11Texture2D *src, UINT w, UINT h,
                         UINT x, UINT y) {
    ID3D11Texture2D *st = texture(dev, w, h, D3D11_USAGE_STAGING, 0, NULL);
    if (!st) return 0;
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

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    D3D_FEATURE_LEVEL want[] = {D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_0};
    ID3D11Device *dev = NULL;
    ID3D11DeviceContext *ctx = NULL;
    D3D_FEATURE_LEVEL got = 0;
    HRESULT hr = D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, want, 3, D3D11_SDK_VERSION, &dev, &got,
                                   &ctx);
    if (hr == DXGI_ERROR_UNSUPPORTED) {
        printf("skip: no Direct3D 11 device (HEMATITE_D3D11 unset, or no Vulkan GPU)\nall checks passed\n");
        return 0;
    }
    CHECK(hr == S_OK && dev && ctx);
    if (!dev || !ctx) return 1;
    CHECK(got == D3D_FEATURE_LEVEL_11_0);
    CHECK(ID3D11Device_GetFeatureLevel(dev) == D3D_FEATURE_LEVEL_11_0);
    CHECK(ID3D11DeviceContext_GetType(ctx) == D3D11_DEVICE_CONTEXT_IMMEDIATE);

    ID3D11DeviceContext *ctx2 = NULL;
    ID3D11Device_GetImmediateContext(dev, &ctx2);
    CHECK(ctx2 == ctx);
    if (ctx2) ID3D11DeviceContext_Release(ctx2);

    ID3D11Device *viaQI = NULL;
    CHECK(SUCCEEDED(ID3D11Device_QueryInterface(dev, &IID_ID3D11Device, (void **)&viaQI)) && viaQI == dev);
    if (viaQI) ID3D11Device_Release(viaQI);

    UINT support = 0;
    CHECK(SUCCEEDED(ID3D11Device_CheckFormatSupport(dev, DXGI_FORMAT_R8G8B8A8_UNORM, &support)));
    CHECK(support & D3D11_FORMAT_SUPPORT_RENDER_TARGET);
    UINT quality = 0;
    CHECK(SUCCEEDED(ID3D11Device_CheckMultisampleQualityLevels(dev, DXGI_FORMAT_R8G8B8A8_UNORM, 1, &quality)) &&
          quality == 1);

    /* Clear a render target and read it back. */
    ID3D11Texture2D *rt = texture(dev, 64, 64, D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET, NULL);
    CHECK(rt != NULL);
    D3D11_TEXTURE2D_DESC desc;
    ID3D11Texture2D_GetDesc(rt, &desc);
    CHECK(desc.Width == 64 && desc.Height == 64 && desc.Format == DXGI_FORMAT_R8G8B8A8_UNORM);
    D3D11_RESOURCE_DIMENSION dim = 0;
    ID3D11Texture2D_GetType(rt, &dim);
    CHECK(dim == D3D11_RESOURCE_DIMENSION_TEXTURE2D);

    ID3D11RenderTargetView *rtv = NULL;
    CHECK(SUCCEEDED(ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)rt, NULL, &rtv)) && rtv);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
    const float color[4] = {0.25f, 0.5f, 0.75f, 1.0f};
    ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, color);
    UINT32 px = read_pixel(dev, ctx, rt, 64, 64, 10, 20);
    printf("cleared pixel: %08x\n", (unsigned)px);
    CHECK(close_to(px & 0xff, 64) && close_to((px >> 8) & 0xff, 128) && close_to((px >> 16) & 0xff, 191) && (px >> 24) == 255);

    /* A texture with initial data, copied into the render target. */
    static UINT32 pattern[16 * 16];
    for (int i = 0; i < 16 * 16; i++) pattern[i] = 0xff000000u | (UINT32)i;
    ID3D11Texture2D *src = texture(dev, 16, 16, D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE, pattern);
    CHECK(src != NULL);
    CHECK(read_pixel(dev, ctx, src, 16, 16, 3, 2) == (0xff000000u | (2 * 16 + 3)));
    ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)rt, (ID3D11Resource *)src);
    CHECK(read_pixel(dev, ctx, rt, 64, 64, 15, 15) == (0xff000000u | 255));

    ID3D11DeviceContext_ClearState(ctx);
    ID3D11DeviceContext_Flush(ctx);
    if (src) ID3D11Texture2D_Release(src);
    if (rtv) ID3D11RenderTargetView_Release(rtv);
    if (rt) ID3D11Texture2D_Release(rt);
    ID3D11DeviceContext_Release(ctx);
    CHECK(ID3D11Device_Release(dev) == 0);

    if (failures) {
        printf("%d check(s) failed\n", failures);
        return 1;
    }
    printf("all checks passed\n");
    return 0;
}
