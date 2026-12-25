//! Full-detail chunk meshing: light propagation, ambient occlusion and greedy merging into
//! 8-byte vertices.
//!
//! Vertex word 0: x, y, z in sixteenths (9 bits each), normal (3), AO (2).
//! Vertex word 1: texture layer (11), tint RGB444 (12), sky light (4), block light (4), cutout (1).

use crate::assets::terrain::Faces;
use crate::world::block::{BlockId, BlockProps, Layer, Shape, Tint};
use crate::world::chunk::{Chunk, idx};
use crate::world::{MIN_Y, SECTIONS};
use std::sync::Arc;

pub type Vertex = [u32; 2];

#[derive(Default, Clone)]
pub struct Mesh {
    /// Four vertices per quad.
    pub opaque: Vec<Vertex>,
    pub translucent: Vec<Vertex>,
}

/// 3x3 chunks centred on the one being meshed, indexed `(dz + 1) * 3 + dx + 1`.
pub type Neighborhood = [Arc<Chunk>; 9];

const PAD: i32 = 15;
const W: usize = 16 + 2 * PAD as usize;
const OPAQUE: u8 = 255;

pub const NORMALS: [[i32; 3]; 6] = [[-1, 0, 0], [1, 0, 0], [0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1]];

pub fn pack(p: [u32; 3], normal: u32, ao: u32, layer: u16, tint: u16, sky: u8, block: u8, cutout: bool) -> Vertex {
    [
        p[0] | p[1] << 9 | p[2] << 18 | normal << 27 | ao << 30,
        u32::from(layer & 0x7ff) | u32::from(tint & 0xfff) << 11 | u32::from(sky & 15) << 23 | u32::from(block & 15) << 27 | u32::from(cutout) << 31,
    ]
}

/// Biome tints as RGB444: grass, foliage, water.
fn biome_tint(biome: u8, tint: Tint) -> u16 {
    if tint == Tint::None {
        return 0xfff;
    }
    let (g, f, w) = match biome {
        2 | 17 | 37..=39 => (0xbb5, 0xaa2, 0x3ae),       // desert, badlands
        12 | 10 | 11 | 26 | 30 | 31 => (0x8b9, 0x6a7, 0x34c), // snowy
        5 | 19 | 160 => (0x8b8, 0x6a6, 0x37d),           // taiga
        4 | 18 | 27 | 28 | 29 => (0x7c5, 0x5a3, 0x47e),  // forests
        6 | 134 => (0x674, 0x673, 0x675),                // swamp
        21..=23 | 48 | 49 => (0x5c3, 0x3b1, 0x4be),      // jungle
        35 | 36 => (0xbb5, 0xaa2, 0x4ae),                // savanna
        3 | 20 | 34 => (0x8b8, 0x6a6, 0x37e),            // mountains
        _ => (0x9c5, 0x7a4, 0x47e),
    };
    match tint {
        Tint::Grass => g,
        Tint::Foliage => f,
        _ => w,
    }
}
pub fn tint_rgb(biome: u8, tint: Tint) -> [f32; 3] {
    let t = biome_tint(biome, tint);
    [t >> 8, t >> 4 & 15, t & 15].map(|v| f32::from(v) / 15.0)
}

struct Volume {
    base: i32,
    height: usize,
    ids: Vec<BlockId>,
    sky: Vec<u8>,
    light: Vec<u8>,
}

impl Volume {
    fn at(&self, x: i32, y: i32, z: i32) -> usize {
        ((y - self.base) as usize * W + (z + PAD) as usize) * W + (x + PAD) as usize
    }
}

/// Relaxes light outward from the seeds in `queue`.
fn flood(levels: &mut [u8], block: &[u8], queue: &mut Vec<u32>, height: usize) {
    let mut head = 0;
    while head < queue.len() {
        let i = queue[head] as usize;
        head += 1;
        let level = levels[i];
        if level <= 1 {
            continue;
        }
        let (x, z, y) = (i % W, i / W % W, i / (W * W));
        let mut visit = |j: usize| {
            let a = block[j];
            if a != OPAQUE {
                let n = level.saturating_sub(a.max(1));
                if n > levels[j] {
                    levels[j] = n;
                    queue.push(j as u32);
                }
            }
        };
        if x > 0 {
            visit(i - 1);
        }
        if x < W - 1 {
            visit(i + 1);
        }
        if z > 0 {
            visit(i - W);
        }
        if z < W - 1 {
            visit(i + W);
        }
        if y > 0 {
            visit(i - W * W);
        }
        if y < height - 1 {
            visit(i + W * W);
        }
    }
}

fn build_volume(chunks: &Neighborhood, props: &[BlockProps], base: i32, top: i32) -> Volume {
    let height = (top - base) as usize;
    let size = W * W * height;
    let mut v = Volume { base, height, ids: vec![BlockId::AIR; size], sky: vec![0; size], light: vec![0; size] };
    let mut absorb = vec![0u8; size];
    let mut lamps = Vec::new();
    for (ci, chunk) in chunks.iter().enumerate() {
        let (ox, oz) = ((ci as i32 % 3 - 1) * 16, (ci as i32 / 3 - 1) * 16);
        let (x0, x1) = ((-PAD - ox).max(0), (16 + PAD - ox).min(16));
        let (z0, z1) = ((-PAD - oz).max(0), (16 + PAD - oz).min(16));
        for (si, s) in chunk.sections.iter().enumerate() {
            let sy = MIN_Y + si as i32 * 16;
            let Some(s) = s else { continue };
            if sy + 16 <= base || sy >= top || s.is_air() {
                continue;
            }
            // Resolve per palette entry, not per block.
            let info: Vec<(BlockId, u8, u8)> = s
                .palette
                .iter()
                .map(|b| {
                    let p = &props[b.0 as usize];
                    let a = if p.opaque {
                        OPAQUE
                    } else if p.is_liquid() {
                        2
                    } else if p.shape == Shape::Cube && p.layer == Layer::Cutout && !p.self_cull {
                        1
                    } else {
                        0
                    };
                    (*b, a, p.emission)
                })
                .collect();
            for x in x0..x1 {
                for z in z0..z1 {
                    for y in (base - sy).max(0)..(top - sy).min(16) {
                        let (id, a, e) = info[usize::from(s.data[idx(x, y, z)])];
                        if id == BlockId::AIR {
                            continue;
                        }
                        let i = v.at(x + ox, sy + y, z + oz);
                        v.ids[i] = id;
                        absorb[i] = a;
                        if e > 0 {
                            v.light[i] = e;
                            lamps.push(i as u32);
                        }
                    }
                }
            }
        }
    }
    flood(&mut v.light, &absorb, &mut lamps, height);
    // Sunlight falls straight down unattenuated until something absorbs it.
    let mut seeds = Vec::new();
    for column in 0..W * W {
        let mut level = 15u8;
        for y in (0..height).rev() {
            let i = y * W * W + column;
            let a = absorb[i];
            if a == OPAQUE {
                break;
            }
            level = level.saturating_sub(a);
            if level == 0 {
                break;
            }
            v.sky[i] = level;
        }
    }
    for i in 0..size {
        let l = v.sky[i];
        if l > 1 {
            let (x, z) = (i % W, i / W % W);
            let dark = |j: usize| absorb[j] != OPAQUE && v.sky[j] + 1 < l;
            if x > 0 && dark(i - 1) || x < W - 1 && dark(i + 1) || z > 0 && dark(i - W) || z < W - 1 && dark(i + W) || i >= W * W && dark(i - W * W) {
                seeds.push(i as u32);
            }
        }
    }
    flood(&mut v.sky, &absorb, &mut seeds, height);
    v
}

/// Meshes the sections selected by `mask` (bit per section index).
pub fn mesh_chunk(chunks: &Neighborhood, mask: u32, props: &[BlockProps], faces: &[Faces]) -> Vec<(usize, Mesh)> {
    let center = &chunks[4];
    let used: Vec<usize> = (0..SECTIONS).filter(|i| mask >> i & 1 == 1 && center.sections[*i].as_ref().is_some_and(|s| !s.is_air())).collect();
    let mut out: Vec<(usize, Mesh)> = (0..SECTIONS).filter(|i| mask >> i & 1 == 1 && !used.contains(i)).map(|i| (i, Mesh::default())).collect();
    let (Some(first), Some(last)) = (used.first(), used.last()) else { return out };
    let highest = chunks.iter().flat_map(|c| c.heightmap.iter()).max().map_or(MIN_Y, |h| i32::from(*h));
    let base = (MIN_Y + *first as i32 * 16 - PAD).max(MIN_Y - 1);
    let top = (MIN_Y + *last as i32 * 16 + 16 + PAD).max(highest + 1).min(crate::world::MAX_Y + 1);
    let v = build_volume(chunks, props, base, top);
    for s in used {
        out.push((s, mesh_section(&v, center, s, props, faces)));
    }
    out
}

#[derive(Clone, Copy, PartialEq)]
struct Cell {
    layer: u16,
    tint: u16,
    sky: u8,
    block: u8,
    ao: [u8; 4],
    cutout: bool,
    translucent: bool,
}

fn mesh_section(v: &Volume, chunk: &Chunk, section: usize, props: &[BlockProps], faces: &[Faces]) -> Mesh {
    let mut mesh = Mesh::default();
    let oy = MIN_Y + section as i32 * 16;
    let strides = [1isize, (W * W) as isize, W as isize]; // x, y, z
    let get = |x: i32, y: i32, z: i32| -> Option<usize> { (y >= v.base && y < v.base + v.height as i32).then(|| v.at(x, y, z)) };
    let is_opaque = |i: isize| -> bool { v.ids.get(i as usize).is_some_and(|b| props[b.0 as usize].opaque) };
    let light = |x: i32, y: i32, z: i32| -> (u8, u8) {
        match get(x, y, z) {
            Some(i) => (v.sky[i], v.light[i]),
            None => (if y < v.base { 0 } else { 15 }, 0),
        }
    };

    for (n, normal) in NORMALS.iter().enumerate() {
        let axis = n / 2; // 0 = x, 1 = y, 2 = z
        let (ua, va) = [(2, 1), (0, 2), (0, 1)][axis];
        for slice in 0..16i32 {
            let mut grid: [Option<Cell>; 256] = [None; 256];
            let mut any = false;
            for b in 0..16i32 {
                for a in 0..16i32 {
                    let mut p = [0i32; 3];
                    (p[axis], p[ua], p[va]) = (slice, a, b);
                    let i = v.at(p[0], oy + p[1], p[2]);
                    let id = v.ids[i];
                    let pr = &props[id.0 as usize];
                    if pr.shape != Shape::Cube {
                        continue;
                    }
                    let q = [p[0] + normal[0], oy + p[1] + normal[1], p[2] + normal[2]];
                    if let Some(j) = get(q[0], q[1], q[2]) {
                        let nid = v.ids[j];
                        let np = &props[nid.0 as usize];
                        if np.opaque || (pr.self_cull && nid == id) {
                            continue;
                        }
                    } else if q[1] < v.base {
                        continue; // underside of the world
                    }
                    let (sky, block) = light(q[0], q[1], q[2]);
                    let base = i as isize + strides[axis] * normal[axis] as isize;
                    let (du, dv) = (strides[ua], strides[va]);
                    let corner = |su: isize, sv: isize| -> u8 {
                        let (s1, s2) = (is_opaque(base + du * su), is_opaque(base + dv * sv));
                        if s1 && s2 { 0 } else { 3 - u8::from(s1) - u8::from(s2) - u8::from(is_opaque(base + du * su + dv * sv)) }
                    };
                    let biome = chunk.biomes[(p[2] * 16 + p[0]) as usize];
                    // Only the top and sides of grass are tinted.
                    let tint = if pr.tint == Tint::Grass && n == 2 { Tint::None } else { pr.tint };
                    grid[(b * 16 + a) as usize] = Some(Cell {
                        layer: faces[id.0 as usize][n],
                        tint: biome_tint(biome, tint),
                        sky,
                        block: block.max(pr.emission),
                        ao: [corner(-1, -1), corner(1, -1), corner(1, 1), corner(-1, 1)],
                        cutout: pr.layer == Layer::Cutout,
                        translucent: pr.layer == Layer::Translucent,
                    });
                    any = true;
                }
            }
            if !any {
                continue;
            }
            for b in 0..16usize {
                let mut a = 0usize;
                while a < 16 {
                    let Some(c) = grid[b * 16 + a] else {
                        a += 1;
                        continue;
                    };
                    let (mut w, mut h) = (1, 1);
                    // Quads may only grow where AO is flat, or interpolation would change.
                    if c.ao.iter().all(|v| *v == c.ao[0]) {
                        while a + w < 16 && grid[b * 16 + a + w] == Some(c) {
                            w += 1;
                        }
                        while b + h < 16 && (a..a + w).all(|x| grid[(b + h) * 16 + x] == Some(c)) {
                            h += 1;
                        }
                    }
                    for y in b..b + h {
                        grid[y * 16 + a..y * 16 + a + w].fill(None);
                    }
                    let plane = (slice + i32::from(normal[axis] > 0)) as u32 * 16;
                    let corners = [(a, b), (a + w, b), (a + w, b + h), (a, b + h)].map(|(u, vv)| {
                        let mut p = [0u32; 3];
                        (p[axis], p[ua], p[va]) = (plane, u as u32 * 16, vv as u32 * 16);
                        p
                    });
                    let verts: [Vertex; 4] = std::array::from_fn(|i| pack(corners[i], n as u32, c.ao[i].into(), c.layer, c.tint, c.sky, c.block, c.cutout));
                    let target = if c.translucent { &mut mesh.translucent } else { &mut mesh.opaque };
                    push_quad(target, verts, winding_flip(n), c.ao[0] + c.ao[2] < c.ao[1] + c.ao[3]);
                    a += w;
                }
            }
        }
    }

    for x in 0..16i32 {
        for z in 0..16i32 {
            for y in 0..16i32 {
                let i = v.at(x, oy + y, z);
                let id = v.ids[i];
                let water = chunk.sections[section].as_ref().is_some_and(|s| s.waterlogged(idx(x, y, z)));
                let pr = &props[id.0 as usize];
                if matches!(pr.shape, Shape::Air | Shape::Cube | Shape::Invisible) {
                    continue;
                }
                let biome = chunk.biomes[(z * 16 + x) as usize];
                let own = (v.sky[i], v.light[i].max(pr.emission));
                let f = &faces[id.0 as usize];
                let neighbour = |n: usize| {
                    let d = NORMALS[n];
                    get(x + d[0], oy + y + d[1], z + d[2]).map(|j| v.ids[j]).unwrap_or(BlockId::AIR)
                };
                let origin = [x as u32 * 16, y as u32 * 16, z as u32 * 16];
                let tint = biome_tint(biome, pr.tint);
                let cutout = pr.layer != Layer::Translucent;
                match pr.shape {
                    Shape::Liquid { level, falling } => {
                        let same = |b: BlockId| props[b.0 as usize].is_liquid();
                        let h = if falling || same(neighbour(3)) { 16 } else { 14 - u32::from(level.min(7)) * 12 / 7 };
                        liquid(&mut mesh, origin, h, f, tint, own, pr.layer == Layer::Translucent, |n| {
                            let b = neighbour(n);
                            !same(b) && !(props[b.0 as usize].opaque && n != 3)
                        });
                    }
                    Shape::Cross => cross(&mut mesh.opaque, origin, f[4], tint, own),
                    Shape::Fence => {
                        cuboid(&mut mesh.opaque, origin, [6, 0, 6], [10, 16, 10], f, tint, own, cutout, 0);
                        let joins = |n: usize| {
                            let q = &props[neighbour(n).0 as usize];
                            q.opaque || q.shape == Shape::Fence
                        };
                        for (n, lo, hi) in [(0, [0, 6, 7], [6, 15, 9]), (1, [10, 6, 7], [16, 15, 9]), (4, [7, 6, 0], [9, 15, 6]), (5, [7, 6, 10], [9, 15, 16])] {
                            if joins(n) {
                                cuboid(&mut mesh.opaque, origin, lo, hi, f, tint, own, cutout, 0);
                            }
                        }
                    }
                    Shape::Pane => {
                        let joins = |n: usize| {
                            let q = &props[neighbour(n).0 as usize];
                            q.shape == Shape::Cube || q.shape == Shape::Pane
                        };
                        let arms = [joins(0), joins(1), joins(4), joins(5)];
                        let all = !arms.iter().any(|a| *a);
                        cuboid(&mut mesh.opaque, origin, [7, 0, 7], [9, 16, 9], f, tint, own, cutout, 0);
                        for (on, lo, hi) in [(arms[0], [0, 0, 7], [7, 16, 9]), (arms[1], [9, 0, 7], [16, 16, 9]), (arms[2], [7, 0, 0], [9, 16, 7]), (arms[3], [7, 0, 9], [9, 16, 16])] {
                            if on || all {
                                cuboid(&mut mesh.opaque, origin, lo, hi, f, tint, own, cutout, 0);
                            }
                        }
                    }
                    _ => {
                        // Faces flush with an opaque neighbour are hidden.
                        let mut hidden = 0u8;
                        for n in 0..6 {
                            if props[neighbour(n).0 as usize].opaque {
                                hidden |= 1 << n;
                            }
                        }
                        let best = (0..6).map(|n| NORMALS[n]).map(|d| light(x + d[0], oy + y + d[1], z + d[2])).fold(own, |a, b| (a.0.max(b.0), a.1.max(b.1)));
                        for (lo, hi) in pr.boxes() {
                            let c = |p: glam::Vec3| [(p.x * 16.0) as u32, (p.y * 16.0) as u32, (p.z * 16.0) as u32];
                            cuboid(&mut mesh.opaque, origin, c(lo), c(hi), f, tint, best, cutout, hidden);
                        }
                    }
                }
                if water && !pr.is_liquid() {
                    let w = biome_tint(biome, Tint::Water);
                    let layer = crate::render::WATER_LAYER.load(std::sync::atomic::Ordering::Relaxed);
                    liquid(&mut mesh, origin, 14, &[layer; 6], w, own, true, |n| n == 3 && !props[neighbour(3).0 as usize].opaque);
                }
            }
        }
    }
    mesh
}

/// Faces whose (u, v) basis is left-handed relative to the outward normal.
fn winding_flip(n: usize) -> bool {
    matches!(n, 1 | 3 | 4)
}

/// `flip` reverses the winding, `turn` rotates the split diagonal for smooth AO.
fn push_quad(out: &mut Vec<Vertex>, v: [Vertex; 4], flip: bool, turn: bool) {
    let mut o = if flip { [v[0], v[3], v[2], v[1]] } else { v };
    if turn {
        o.rotate_left(1);
    }
    out.extend(o);
}

#[allow(clippy::too_many_arguments)]
fn cuboid(out: &mut Vec<Vertex>, o: [u32; 3], lo: [u32; 3], hi: [u32; 3], f: &Faces, tint: u16, light: (u8, u8), cutout: bool, hidden: u8) {
    for n in 0..6 {
        let axis = n / 2;
        let at = if n % 2 == 1 { hi[axis] } else { lo[axis] };
        if hidden >> n & 1 == 1 && at == if n % 2 == 1 { 16 } else { 0 } {
            continue;
        }
        let (ua, va) = [(2, 1), (0, 2), (0, 1)][axis];
        let quad = [(lo[ua], lo[va]), (hi[ua], lo[va]), (hi[ua], hi[va]), (lo[ua], hi[va])].map(|(u, v)| {
            let mut p = o;
            p[axis] += at;
            p[ua] += u;
            p[va] += v;
            pack(p, n as u32, 3, f[n], tint, light.0, light.1, cutout)
        });
        push_quad(out, quad, winding_flip(n), false);
    }
}

fn cross(out: &mut Vec<Vertex>, o: [u32; 3], layer: u16, tint: u16, light: (u8, u8)) {
    for (n, a, b) in [(6, [1, 1], [15, 15]), (7, [15, 1], [1, 15])] {
        let q = [(a, 0), (b, 0), (b, 16), (a, 16)].map(|(p, y)| pack([o[0] + p[0], o[1] + y, o[2] + p[1]], n, 3, layer, tint, light.0, light.1, true));
        push_quad(out, q, false, false);
        push_quad(out, q, true, false);
    }
}

#[allow(clippy::too_many_arguments)]
fn liquid(mesh: &mut Mesh, o: [u32; 3], h: u32, f: &Faces, tint: u16, light: (u8, u8), translucent: bool, visible: impl Fn(usize) -> bool) {
    let mut hidden = 0u8;
    for n in 0..6 {
        if !visible(n) {
            hidden |= 1 << n;
        }
    }
    let out = if translucent { &mut mesh.translucent } else { &mut mesh.opaque };
    for n in 0..6u8 {
        if hidden >> n & 1 == 0 {
            // Reuse the box emitter one face at a time; a lowered top is never flush.
            let only = !(1u8 << n);
            let (lo, hi) = ([0, 0, 0], [16, h, 16]);
            let start = out.len();
            cuboid(out, o, lo, hi, f, tint, light, false, only);
            if h < 16 && n != 3 {
                // The lowered top is emitted by `cuboid` regardless of `only`; keep one copy.
                let quads: Vec<Vertex> = out[start..].chunks(4).filter(|q| q[0][0] >> 27 & 7 == u32::from(n)).flatten().copied().collect();
                out.truncate(start);
                out.extend(quads);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::block::{registry, registry_mut};

    fn setup(edit: impl Fn(&mut Chunk)) -> Vec<(usize, Mesh)> {
        let mut c = Chunk::empty(0, 0);
        edit(&mut c);
        let empty = Arc::new(Chunk::empty(0, 0));
        let mut n: Neighborhood = std::array::from_fn(|_| empty.clone());
        n[4] = Arc::new(c);
        let props = registry().snapshot();
        let faces = vec![[1u16; 6]; props.len()];
        mesh_chunk(&n, u32::MAX, &props, &faces)
    }

    fn id(n: &str) -> BlockId {
        registry_mut().intern_name(n)
    }

    /// Outward-facing check: the triangle normal must agree with the packed normal.
    fn check_winding(v: &[Vertex]) {
        for q in v.chunks(4) {
            let p = |i: usize| {
                let w = q[i][0];
                glam::IVec3::new((w & 511) as i32, (w >> 9 & 511) as i32, (w >> 18 & 511) as i32)
            };
            let n = (q[0][0] >> 27 & 7) as usize;
            let c = (p(1) - p(0)).cross(p(2) - p(0)).signum();
            if n < 6 {
                assert_eq!(c.to_array(), NORMALS[n], "face {n}");
            }
        }
    }

    #[test]
    fn single_block_and_flat_floor() {
        let stone = id("stone");
        let m = setup(|c| c.set_block(5, 5, 5, stone));
        let quads: usize = m.iter().map(|m| m.1.opaque.len() / 4).sum();
        assert_eq!(quads, 6);
        m.iter().for_each(|m| check_winding(&m.1.opaque));
        let m = setup(|c| (0..256).for_each(|i| c.set_block(i % 16, 5, i / 16, stone)));
        // The underside keeps its light gradient, everything else merges.
        let quads = m.iter().flat_map(|m| m.1.opaque.chunks(4)).filter(|q| q[0][0] >> 27 & 7 != 2).count();
        assert_eq!(quads, 5, "a 16x16 slab merges to one quad per side");
    }

    #[test]
    fn light_and_shapes() {
        let (torch, stone, slab, water) = (id("torch"), id("stone"), id("oak_slab"), id("water"));
        let m = setup(|c| {
            for x in 0..16 {
                for z in 0..16 {
                    for y in 0..12 {
                        c.set_block(x, y, z, stone);
                    }
                }
            }
            for (x, y, z) in [(8, 5, 8), (9, 5, 8), (10, 5, 8)] {
                c.set_block(x, y, z, BlockId::AIR);
            }
            c.set_block(8, 5, 8, torch);
        });
        let sec = &m.iter().find(|m| m.0 == 4).unwrap().1;
        let top_of_hole: Vec<u32> = sec.opaque.iter().filter(|v| v[0] >> 9 & 511 == 5 * 16 && v[0] >> 27 & 7 == 3).map(|v| v[1] >> 27 & 15).collect();
        assert!(top_of_hole.contains(&13) && top_of_hole.contains(&12), "{top_of_hole:?}");
        assert!(sec.opaque.iter().any(|v| v[1] >> 23 & 15 == 15), "surface sees the sky");
        let m = setup(|c| {
            c.set_block(1, 1, 1, slab);
            c.set_block(4, 1, 4, water);
        });
        let sec = &m.iter().find(|m| m.0 == 4).unwrap().1;
        assert_eq!((sec.opaque.len() / 4, sec.translucent.len() / 4), (6, 6));
        check_winding(&sec.opaque);
        check_winding(&sec.translucent);
    }
}
