struct Input {
    float2 pos : POSITION;
    float2 uv : TEXCOORD;
    float4 color : COLOR;
};
struct Output {
    float4 pos : SV_POSITION;
    float2 uv : TEXCOORD;
    float4 color : COLOR;
};
Output vs(Input input) {
    Output o;
    o.pos = float4(input.pos,0,1);
    o.uv = input.uv;
    o.color = input.color;
    return o;
}
Texture2D atlas : register(t0);
SamplerState linearClamp : register(s0);
float4 ps(Output input) : SV_TARGET {
    return input.color * atlas.Sample(linearClamp, input.uv);
}