@group(1) @binding(0) var blocks: texture_2d_array<f32>;
@group(1) @binding(1) var samp: sampler;

struct In {
    @location(0) data: vec2<u32>,
    @location(1) origin: vec3<i32>,
    @location(2) kind: u32, // 0 = full detail, n = LOD level n - 1
};
struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) rel: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec3<f32>,
    @location(3) light: vec3<f32>, // sky, block, ao
    @location(4) @interpolate(flat) info: vec3<u32>, // layer, normal, flags (1 cutout, 2 lod, 4 water)
};

@vertex fn vs(v: In) -> Out {
    var o: Out;
    let a = v.data.x;
    let b = v.data.y;
    var local: vec3<f32>;
    if v.kind == 0u {
        local = vec3<f32>(f32(a & 511u), f32((a >> 9u) & 511u), f32((a >> 18u) & 511u)) / 16.0;
        let n = (a >> 27u) & 7u;
        let t = (b >> 11u) & 4095u;
        o.color = vec3<f32>(f32(t >> 8u), f32((t >> 4u) & 15u), f32(t & 15u)) / 15.0;
        o.light = vec3<f32>(f32((b >> 23u) & 15u), f32((b >> 27u) & 15u), f32(a >> 30u) / 3.0);
        o.info = vec3<u32>(b & 2047u, n, b >> 31u);
        switch n {
            case 0u, 1u: { o.uv = vec2<f32>(local.z, -local.y); }
            case 2u, 3u: { o.uv = vec2<f32>(local.x, local.z); }
            default: { o.uv = vec2<f32>(local.x, -local.y); }
        }
    } else {
        let cell = f32(1u << (v.kind - 1u));
        local = vec3<f32>(f32(a & 63u) * cell, f32((a >> 12u) & 511u) - 64.0, f32((a >> 6u) & 63u) * cell);
        o.color = vec3<f32>(f32(b & 255u), f32((b >> 8u) & 255u), f32((b >> 16u) & 255u)) / 255.0;
        o.light = vec3<f32>(15.0, 0.0, 1.0);
        o.info = vec3<u32>(0u, (a >> 21u) & 7u, 2u | ((b >> 24u) & 1u) * 4u);
        o.uv = vec2<f32>(0.0);
    }
    o.rel = vec3<f32>(v.origin - g.cam_int.xyz) - g.cam_frac.xyz + local;
    o.pos = g.view_proj * vec4<f32>(o.rel, 1.0);
    return o;
}

fn lit(i: Out, c: vec3<f32>) -> vec3<f32> {
    let ao = 0.45 + 0.55 * i.light.z;
    return fogged(c * shade(i.light.x, i.light.y, i.info.y, length(i.rel)) * ao, i.rel);
}

@fragment fn fs(i: Out) -> @location(0) vec4<f32> {
    let t = textureSample(blocks, samp, i.uv, i.info.x);
    if (i.info.z & 2u) != 0u {
        return vec4<f32>(lit(i, i.color), 1.0);
    }
    if (i.info.z & 1u) != 0u {
        if t.a < 0.5 { discard; }
        return vec4<f32>(lit(i, t.rgb * i.color), 1.0);
    }
    // Solid textures use alpha as a tint mask (grass sides).
    return vec4<f32>(lit(i, t.rgb * mix(vec3<f32>(1.0), i.color, t.a)), 1.0);
}

@fragment fn fs_translucent(i: Out) -> @location(0) vec4<f32> {
    let t = textureSample(blocks, samp, i.uv + vec2<f32>(0.0, g.light.z * 0.03), i.info.x);
    let view = normalize(i.rel);
    var c = lit(i, t.rgb * i.color);
    var a = t.a;
    if any(i.color < vec3<f32>(0.99)) && i.info.y == 3u {
        // Water picks up the sky at grazing angles.
        let f = pow(1.0 - abs(view.y), 4.0);
        c = mix(c, sky_color(reflect(view, vec3<f32>(0.0, 1.0, 0.0))), f * 0.5 * g.light.x);
        a = mix(max(a, 0.6), 0.95, f);
    }
    return vec4<f32>(c, a);
}
