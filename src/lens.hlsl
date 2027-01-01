cbuffer Scene : register(b0) {
    float2 size;
    float2 from;
    float2 area;
    float2 mouse;
    float4 tint;
    float bend;
    float frost;
    float shine;
    float rim;
    float scale;
    float text;
    uint count;
    uint unused;
    float4 box[16];
    float4 corner[16];
};
Texture2D back : register(t0);
SamplerState even : register(s0);

float4 vs(uint i : SV_VertexID) : SV_Position {
    return float4(float2((i << 1) & 2, i & 2) * float2(2, -2) + float2(-1, 1), 0, 1);
}

float outside(float2 p, float4 b, float r) {
    float2 h = b.zw * .5, q = abs(p - b.xy - h) - h + r;
    return length(max(q, 0)) + min(max(q.x, q.y), 0) - r;
}

float3 seen(float2 p, float lod) {
    return back.SampleLevel(even, clamp((p + from) / area, .5 / area, 1 - .5 / area), lod).rgb;
}

float3 behind(float2 p, float blur) {
    if (blur < .6) return seen(p, 0);
    float lod = max(log2(blur * .8), 0), all = 0;
    float3 sum = 0;
    for (uint i = 0; i < 16; i++) {
        float far = sqrt((i + .5) / 16) * 2, turn = i * 2.39996, w = exp(-far * far * .5);
        sum += seen(p + float2(cos(turn), sin(turn)) * far * blur, lod) * w;
        all += w;
    }
    return sum / all;
}

float4 ps(float4 at : SV_Position) : SV_Target {
    float2 p = at.xy;
    float4 color = 0;
    for (uint i = 0; i < count; i++) {
        float4 b = box[i];
        float r = corner[i].x, d = outside(p, b, r), cover = saturate(.5 - d);
        if (cover <= 0) continue;
        float2 n = float2(outside(p + float2(.75, 0), b, r) - outside(p - float2(.75, 0), b, r), outside(p + float2(0, .75), b, r) - outside(p - float2(0, .75), b, r));
        n /= max(length(n), .0001);
        float wide = max(min(rim, min(b.z, b.w) * .5), 1), t = saturate(-d / wide), q = 1 - t, q4 = q * q * q * q;
        float high = pow(max(1 - q4, 0), .25), slope = min(q * q * q / pow(max(1 - q4, .002), .75), 5);
        float in1 = atan(slope), in2 = asin(sin(in1) / 1.5);
        float away = bend * wide * 2.3 * (.35 + high) * tan(in1 - in2) * (1 - smoothstep(.8, 1, t));
        float f = saturate(frost - (1 - smoothstep(0, .5, t)) * .12 * bend);
        float blur = (f < .5 ? f * 14 : 7 + (f - .5) * 38) * scale;
        float3 g;
        if (away > .5) {
            g = float3(behind(p - n * away * .93, blur).r, behind(p - n * away, blur).g, behind(p - n * away * 1.07, blur).b);
        } else {
            g = behind(p, blur);
        }
        g = max(lerp(dot(g, float3(.3, .59, .11)), g, 1.28), 0);
        float much = tint.a;
        if (text > 0) {
            float unlike = abs(dot(seen(p, 6), float3(.3, .59, .11)) - dot(tint.rgb, float3(.3, .59, .11)));
            much = max(much, lerp(much, .72, smoothstep(.30, .75, unlike)));
        }
        g = lerp(g, tint.rgb, much);
        float l = dot(n, normalize(float2(-.45, -.9))), lit = pow(abs(l), 1.5) * (l > 0 ? 1 : .62), into = -d / scale;
        g += smoothstep(2.1, .7, into) * (.10 + .74 * lit) * shine + exp(-into / 6.5) * (.03 + .20 * lit) * shine;
        float2 m = (p - mouse) / scale;
        g += .085 * shine * exp(-dot(m, m) / 26000);
        color = lerp(color, float4(saturate(g), 1), cover);
    }
    return color;
}
