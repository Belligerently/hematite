// SV_InstanceID (counts from 0 whatever the draw's start instance),
// Texture.Load with a texel offset, and SV_Position.w in a pixel shader.
cbuffer per_instance : register(b0) { float4 offsets[16]; };
Texture2D<float4> tex : register(t0);

struct v2p {
    float4 pos : SV_Position;
    float4 color : COLOR;
};

v2p vs(float2 p : POSITION, uint id : SV_InstanceID) {
    v2p o;
    o.pos = float4(p + offsets[id].xy, 0, 1);
    o.color = float4(id / 16.0, 0, 0, 1);
    return o;
}

float4 ps(v2p i) : SV_Target {
    float4 t = tex.Load(int3(i.pos.xy, 0), int2(1, -1));
    return t * i.color * i.pos.w;
}
