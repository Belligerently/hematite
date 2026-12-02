cbuffer Params : register(b0) { float4 tint; float2 offset; };
Texture2D tex : register(t0);
SamplerState samp : register(s0);
struct VSOut { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
VSOut vs(float2 pos : POSITION, float2 uv : TEXCOORD0) {
    VSOut o; o.pos = float4(pos + offset, 0, 1); o.uv = uv; return o;
}
float4 ps(VSOut i) : SV_Target { return tex.Sample(samp, i.uv) * tint; }
