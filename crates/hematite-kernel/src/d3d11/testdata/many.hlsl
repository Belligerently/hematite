// 16 textures and 16 samplers in one pixel shader: with the vertex shader's
// constant buffer, more descriptors than most drivers can push (32).
cbuffer Params : register(b0) { float4 tint; float2 offset; };
Texture2D t0 : register(t0); SamplerState s0 : register(s0);
Texture2D t1 : register(t1); SamplerState s1 : register(s1);
Texture2D t2 : register(t2); SamplerState s2 : register(s2);
Texture2D t3 : register(t3); SamplerState s3 : register(s3);
Texture2D t4 : register(t4); SamplerState s4 : register(s4);
Texture2D t5 : register(t5); SamplerState s5 : register(s5);
Texture2D t6 : register(t6); SamplerState s6 : register(s6);
Texture2D t7 : register(t7); SamplerState s7 : register(s7);
Texture2D t8 : register(t8); SamplerState s8 : register(s8);
Texture2D t9 : register(t9); SamplerState s9 : register(s9);
Texture2D t10 : register(t10); SamplerState s10 : register(s10);
Texture2D t11 : register(t11); SamplerState s11 : register(s11);
Texture2D t12 : register(t12); SamplerState s12 : register(s12);
Texture2D t13 : register(t13); SamplerState s13 : register(s13);
Texture2D t14 : register(t14); SamplerState s14 : register(s14);
Texture2D t15 : register(t15); SamplerState s15 : register(s15);
struct VSOut { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
float4 ps(VSOut i) : SV_Target {
    float4 c = 0;
    c += t0.Sample(s0, i.uv);
    c += t1.Sample(s1, i.uv);
    c += t2.Sample(s2, i.uv);
    c += t3.Sample(s3, i.uv);
    c += t4.Sample(s4, i.uv);
    c += t5.Sample(s5, i.uv);
    c += t6.Sample(s6, i.uv);
    c += t7.Sample(s7, i.uv);
    c += t8.Sample(s8, i.uv);
    c += t9.Sample(s9, i.uv);
    c += t10.Sample(s10, i.uv);
    c += t11.Sample(s11, i.uv);
    c += t12.Sample(s12, i.uv);
    c += t13.Sample(s13, i.uv);
    c += t14.Sample(s14, i.uv);
    c += t15.Sample(s15, i.uv);
    return c * tint;
}
