@group(0) @binding(0) var scene: texture_2d<f32>;
@group(0) @binding(1) var history: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var<uniform> p: vec4<f32>; // history weight, blur radius (px), 1/w, 1/h

struct Out { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs(@builtin(vertex_index) i: u32) -> Out {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return Out(vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0), uv);
}
@fragment fn fs(i: Out) -> @location(0) vec4<f32> {
    var c = textureSampleLevel(scene, samp, i.uv, 0.0).rgb;
    if p.y > 0.0 {
        // Menu backdrop: 24 taps on a golden-angle spiral.
        for (var k = 1; k < 25; k++) {
            let a = f32(k) * 2.39996;
            let r = sqrt(f32(k) / 24.0) * p.y;
            c += textureSampleLevel(scene, samp, i.uv + vec2<f32>(cos(a), sin(a)) * r * p.zw, 0.0).rgb;
        }
        c /= 25.0;
    }
    c = mix(c, textureSampleLevel(history, samp, i.uv, 0.0).rgb, p.x);
    return vec4<f32>(c, 1.0);
}
