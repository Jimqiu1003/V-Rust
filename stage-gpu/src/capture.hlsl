// Convert the final sRGB-like program bytes, including all overlays, to
// 8-bit limited BT.601 just as the RGBA -> yuv420p software filter does.
// One thread emits a 4x2 region. Two Y words and one interleaved UV word
// share one R32_UINT surface and can be mapped as tightly packed NV12.
Texture2D<float4> image : register(t0);
RWTexture2D<uint> packed : register(u0);

uint word(float4 values) {
    uint4 bytes = (uint4)clamp(floor(values + 0.5), 0.0, 255.0);
    return bytes.x | (bytes.y << 8) | (bytes.z << 16) | (bytes.w << 24);
}

float y(float3 rgb) {
    return 16.0 + dot(rgb, float3(65.481, 128.553, 24.966));
}

float2 uv(float3 rgb) {
    return 128.0 + float2(dot(rgb, float3(-37.79684, -74.20316, 112.0)),
                          dot(rgb, float3(112.0, -93.78602, -18.21398)));
}

void convert(uint2 id, bool cubic) {
    uint w, h;
    image.GetDimensions(w, h);
    int2 p = int2(id.x * 4, id.y * 2);
    if (p.x >= (int)w || p.y >= (int)h) return;
    // Horizontal reduction is an average of pairs. The vertical kernel
    // depends on the requested FFmpeg scale flags even at original size.
    float3 left = 0, right = 0;
    [unroll]
    for (int j = -3; j <= 4; ++j) {
        if (!cubic && (j < -1 || j > 2)) continue;
        int row = clamp(p.y + j, 0, (int)h - 1);
        float3 a = image.Load(int3(p.x + 0, row, 0)).rgb;
        float3 b = image.Load(int3(p.x + 1, row, 0)).rgb;
        float3 c = image.Load(int3(p.x + 2, row, 0)).rgb;
        float3 d = image.Load(int3(p.x + 3, row, 0)).rgb;
        if (j == 0 || j == 1)
            packed[uint2(id.x, p.y + j)] = word(float4(y(a), y(b), y(c), y(d)));
        int dist = j <= 0 ? -j : j - 1;
        float weight = cubic ? (dist == 0 ? 279 : dist == 1 ? 77 : dist == 2 ? -27 : -9) / 1280.0
                             : (dist == 0 ? 3 : 1) / 16.0;
        left += (a + b) * weight;
        right += (c + d) * weight;
    }
    packed[uint2(id.x, h + id.y)] = word(float4(uv(left), uv(right)));
}

[numthreads(8, 8, 1)]
void bilinear(uint3 id : SV_DispatchThreadID) { convert(id.xy, false); }

[numthreads(8, 8, 1)]
void bicubic(uint3 id : SV_DispatchThreadID) { convert(id.xy, true); }
