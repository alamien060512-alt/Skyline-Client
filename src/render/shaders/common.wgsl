struct Globals {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    cam_int: vec4<i32>,
    cam_frac: vec4<f32>,
    sun: vec4<f32>,        // xyz direction, w = star visibility
    sky_top: vec4<f32>,
    sky_horizon: vec4<f32>,
    fog: vec4<f32>,        // start, end, underwater, lod start
    light: vec4<f32>,      // daylight, minimum light, time, rain
    held: vec4<f32>,       // range, viewport width, viewport height, texture resolution
};
@group(0) @binding(0) var<uniform> g: Globals;

fn shade(sky: f32, block: f32, normal: u32, dist: f32) -> vec3<f32> {
    let held = max(0.0, g.held.x - dist) / 15.0;
    let b = max(block / 15.0, held);
    let s = sky / 15.0;
    let bl = b / (4.0 - 3.0 * b);
    let sl = s / (4.0 - 3.0 * s) * g.light.x;
    let warm = vec3<f32>(1.0, 0.92, 0.78) * bl;
    let cold = mix(vec3<f32>(0.55, 0.65, 1.0), vec3<f32>(1.0), g.light.x) * sl;
    var face = array<f32, 8>(0.7, 0.7, 0.5, 1.0, 0.82, 0.82, 0.95, 0.95);
    let lit = max(max(warm, cold), vec3<f32>(0.035)) * face[normal];
    return mix(lit, vec3<f32>(face[normal] * 0.3 + 0.7), g.light.y);
}

fn sky_color(dir: vec3<f32>) -> vec3<f32> {
    let h = clamp(dir.y * 1.6, 0.0, 1.0);
    var c = mix(g.sky_horizon.rgb, g.sky_top.rgb, pow(h, 0.6));
    let toward = max(dot(dir, g.sun.xyz), 0.0);
    let low = 1.0 - smoothstep(0.0, 0.35, abs(g.sun.y));
    c += vec3<f32>(1.0, 0.45, 0.15) * pow(toward, 5.0) * low * 0.55 * (1.0 - g.light.w);
    return c;
}

fn fogged(color: vec3<f32>, rel: vec3<f32>) -> vec3<f32> {
    let d = length(rel.xz);
    let f = smoothstep(g.fog.x, g.fog.y, max(d, abs(rel.y)));
    let sky = sky_color(normalize(vec3<f32>(rel.x, max(rel.y, 0.0) * 0.3, rel.z)));
    if g.fog.z > 0.5 {
        return mix(color * vec3<f32>(0.45, 0.65, 0.95), vec3<f32>(0.05, 0.16, 0.38), 1.0 - exp(-length(rel) * 0.06));
    }
    return mix(color, sky, f);
}
