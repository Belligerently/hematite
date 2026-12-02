struct VSOut { float4 pos : SV_Position; float4 color : COLOR; };
VSOut vs(float2 pos : POSITION, float4 color : COLOR) {
    VSOut o; o.pos = float4(pos, 0, 1); o.color = color; return o;
}
float4 ps(VSOut i) : SV_Target { return i.color; }
