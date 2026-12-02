// A point per sprite (position and size), expanded to a quad by the
// geometry shader, as 2D renderers (RetroArch's menu among them) do.
struct VSIn { float4 rect : POSITION; float4 color : COLOR; };
struct GSIn { float4 rect : RECT; float4 color : COLOR; };
struct PSIn { float4 pos : SV_Position; float2 uv : TEXCOORD0; float4 color : COLOR; };
GSIn vs(VSIn i) { GSIn o; o.rect = i.rect; o.color = i.color; return o; }
[maxvertexcount(4)]
void gs(point GSIn p[1], inout TriangleStream<PSIn> s) {
    PSIn o;
    o.color = p[0].color;
    float2 corners[4] = { float2(0, 0), float2(1, 0), float2(0, 1), float2(1, 1) };
    for (int k = 0; k < 4; k++) {
        float2 c = corners[k];
        o.pos = float4(p[0].rect.xy + c * p[0].rect.zw, 0, 1);
        o.uv = c;
        s.Append(o);
    }
}
float4 ps(PSIn i) : SV_Target { return i.color; }
