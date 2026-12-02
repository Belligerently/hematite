cbuffer Params : register(b0) { float4x4 mvp; float4 tint; int count; float threshold; };
cbuffer Extra : register(b1) { float4 table[8]; };
Texture2D tex : register(t0);
Texture2D<uint4> ids : register(t1);
SamplerState samp : register(s0);
struct VSIn { float3 pos : POSITION; float2 uv : TEXCOORD0; float4 color : COLOR; uint vid : SV_VertexID; };
struct VSOut { float4 pos : SV_Position; float2 uv : TEXCOORD0; float4 color : COLOR; nointerpolation uint idx : INDEX; };
VSOut vs(VSIn i) {
    VSOut o;
    o.pos = mul(mvp, float4(i.pos, 1));
    o.uv = i.uv;
    o.color = i.color * tint + table[i.vid % 8];
    o.idx = i.vid;
    return o;
}
float4 ps(VSOut i) : SV_Target {
    float4 c = tex.Sample(samp, i.uv) * i.color;
    float acc = 0;
    for (int k = 0; k < count; k++) {
        acc += sin(k * 0.5) * c.r;
        if (acc > threshold) break;
    }
    if (c.a < 0.01) discard;
    uint4 id = ids.Load(int3(i.idx & 3, 0, 0));
    float2 d = ddx(i.uv) + ddy(i.uv);
    c.rgb = lerp(c.rgb, float3(acc, d), saturate(c.a)) + float(id.x) * 0.001;
    c.g = max(c.g, sqrt(abs(c.b)));
    return c;
}
