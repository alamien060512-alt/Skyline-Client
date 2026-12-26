// Sky, entities, lines and overlays.
struct SkyOut { @builtin(position) pos: vec4<f32>, @location(0) ndc: vec2<f32> };

@vertex fn vs_sky(@builtin(vertex_index) i: u32) -> SkyOut {
    var o: SkyOut;
    o.ndc = vec2<f32>(f32((i << 1u) & 2u) * 2.0 - 1.0, f32(i & 2u) * 2.0 - 1.0);
    o.pos = vec4<f32>(o.ndc, g.cam_frac.w, 1.0);
    return o;
}

fn hash(p: vec3<f32>) -> f32 {
    let q = fract(p * 0.3183099 + vec3<f32>(0.71, 0.113, 0.419));
    return fract(17.0 * q.x * q.y * q.z * (q.x + q.y + q.z) * 50.0);
}

@fragment fn fs_sky(i: SkyOut) -> @location(0) vec4<f32> {
    let far = g.inv_view_proj * vec4<f32>(i.ndc, 0.5, 1.0);
    let dir = normalize(far.xyz / far.w);
    var c = sky_color(dir);
    let clear = 1.0 - g.light.w;
    if g.sun.w > 0.0 && dir.y > -0.1 {
        let cell = floor(dir * 160.0);
        if hash(cell) > 0.9985 { c += vec3<f32>(0.9) * g.sun.w * hash(cell + 7.0) * clear; }
    }
    // Square sun and moon.
    let s = g.sun.xyz;
    let right = normalize(cross(s, vec3<f32>(0.0, 0.0, 1.0)));
    let up = cross(right, s);
    let f = dot(dir, s);
    let q = max(abs(dot(dir, right)), abs(dot(dir, up))) / max(abs(f), 0.001);
    if f > 0.0 {
        // Mixing keeps the halo dimmer than the disc, which would otherwise look dark inside it.
        c = mix(c, vec3<f32>(0.98, 0.9, 0.74), exp(-max(q - 0.075, 0.0) * 14.0) * 0.45 * clear);
        if q < 0.075 { c = mix(c, vec3<f32>(1.0, 0.98, 0.88), clear); }
    } else if q < 0.05 {
        c = mix(c, vec3<f32>(0.8, 0.84, 0.92), clear);
    }
    return vec4<f32>(c, 1.0);
}

@group(1) @binding(0) var skin: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct EIn {
    @location(0) pos: vec3<f32>, // camera relative
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) overlay: vec4<f32>,
    @location(4) light: vec4<f32>, // sky, block, shade, unlit
};
struct EOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) overlay: vec4<f32>,
    @location(3) light: vec4<f32>,
    @location(4) rel: vec3<f32>,
};

@vertex fn vs_entity(v: EIn) -> EOut {
    return EOut(g.view_proj * vec4<f32>(v.pos, 1.0), v.uv, v.color, v.overlay, v.light, v.pos);
}

fn entity(i: EOut) -> vec4<f32> {
    let t = textureSample(skin, samp, i.uv) * i.color;
    var c = mix(t.rgb, i.overlay.rgb, i.overlay.a);
    let l = shade(i.light.x * 15.0, i.light.y * 15.0, 3u, length(i.rel)) * i.light.z;
    c = mix(fogged(c * l, i.rel), c, i.light.w);
    return vec4<f32>(c, t.a);
}
@fragment fn fs_entity(i: EOut) -> @location(0) vec4<f32> {
    let c = entity(i);
    if c.a < 0.1 { discard; }
    return vec4<f32>(c.rgb, 1.0);
}
@fragment fn fs_blend(i: EOut) -> @location(0) vec4<f32> { return entity(i); }
