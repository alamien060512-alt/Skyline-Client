// Frustum and horizon culling: writes one indexed-indirect draw per terrain batch.
struct Draw {
    origin: vec3<i32>,
    kind: u32,
    lo: vec3<i32>,
    base_vertex: i32,
    hi: vec3<i32>,
    index_count: u32,
};
struct Args {
    index_count: u32,
    instance_count: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
};
struct Cull {
    planes: array<vec4<f32>, 4>,
    cam_int: vec4<i32>,
    cam_frac: vec4<f32>,
    count: u32,
    horizon: u32,
    pad0: u32,
    pad1: u32,
};
@group(0) @binding(0) var<uniform> c: Cull;
@group(0) @binding(1) var<storage, read> draws: array<Draw>;
@group(0) @binding(2) var<storage, read_write> args: array<Args>;
// rings * bins slopes: terrain rises at least this steeply before the ring's distance.
@group(0) @binding(3) var<storage, read> slopes: array<f32>;

const BINS: i32 = 64;
const RINGS: i32 = 12;
const TAU: f32 = 6.28318530718;

fn hidden_by_horizon(lo: vec3<f32>, hi: vec3<f32>) -> bool {
    let near = length(max(max(lo.xz, -hi.xz), vec2<f32>(0.0)));
    let ring = i32(floor(log2(max(near, 1.0) / 32.0)));
    if ring < 0 { return false; }
    let far = length(max(abs(lo.xz), abs(hi.xz)));
    let top = select(hi.y / far, hi.y / near, hi.y > 0.0);
    let mid = atan2(lo.z + hi.z, lo.x + hi.x);
    var half = 0.0;
    for (var k = 0; k < 4; k++) {
        let p = vec2<f32>(select(lo.x, hi.x, (k & 1) == 1), select(lo.z, hi.z, k > 1));
        var d = abs(atan2(p.y, p.x) - mid);
        d = min(d, TAU - d);
        half = max(half, d);
    }
    let a = i32(floor((mid - half) / TAU * f32(BINS)));
    let b = i32(floor((mid + half) / TAU * f32(BINS)));
    if b - a >= BINS { return false; }
    for (var i = a; i <= b; i++) {
        let bin = ((i % BINS) + BINS) % BINS;
        if top >= slopes[min(ring, RINGS - 1) * BINS + bin] { return false; }
    }
    return true;
}

@compute @workgroup_size(64) fn cull(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if i >= c.count { return; }
    let d = draws[i];
    let lo = vec3<f32>(d.origin + d.lo - c.cam_int.xyz) - c.cam_frac.xyz;
    let hi = vec3<f32>(d.origin + d.hi - c.cam_int.xyz) - c.cam_frac.xyz;
    var visible = true;
    for (var p = 0; p < 4; p++) {
        let n = c.planes[p];
        let v = select(lo, hi, n.xyz > vec3<f32>(0.0));
        if dot(n.xyz, v) + n.w < 0.0 { visible = false; }
    }
    if visible && c.horizon == 1u && hidden_by_horizon(lo, hi) { visible = false; }
    args[i] = Args(d.index_count, u32(visible), 0u, d.base_vertex, i);
}
