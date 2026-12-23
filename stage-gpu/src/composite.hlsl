// egui vertices are premultiplied sRGBA. Match the existing gamma-space blend.
cbuffer View : register(b0) { float2 scale; float2 offset; }
struct Pixel {
    float4 position : SV_POSITION;
    float2 uv : TEXCOORD;
    float4 color : COLOR;
};
Pixel vertex(float2 pos : POSITION, float2 uv : TEXCOORD, float4 color : COLOR) {
    Pixel p;
    p.position = float4(pos * scale + offset, 0, 1);
    p.uv = uv;
    p.color = color;
    return p;
}

Texture2D image : register(t0);
Texture2D chroma : register(t1);
SamplerState linearClamp : register(s0);
float4 rgba(Pixel p) : SV_TARGET {
    return image.Sample(linearClamp, p.uv) * p.color;
}

// NV12 planes from the decoder. Decode at sample time so PVW, PGM, PiPs and
// recording can all use one immutable frame without any full-size RGB copy.
float4 video(Pixel p, float3x2 coefficients) {
    float y = (image.Sample(linearClamp, p.uv).r * 255 - 16) / 219;
    float2 uv = (chroma.Sample(linearClamp, p.uv).rg * 255 - 128) / 224;
    return float4(saturate(y + mul(coefficients, uv)), 1) * p.color;
}
float4 bt709(Pixel p) : SV_TARGET {
    return video(p, float3x2(0,1.5748, -0.187324,-0.468124, 1.8556,0));
}
float4 bt601(Pixel p) : SV_TARGET {
    return video(p, float3x2(0,1.402, -0.344136,-0.714136, 1.772,0));
}
