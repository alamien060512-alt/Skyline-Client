//! Terrain GPU memory, mesh scheduling, LOD streaming and culling.

use super::gpu::Gpu;
use super::lod::{self, LodStore, TileKey, TileMesh};
use super::mesh::{self, Mesh, Neighborhood, Vertex};
use crate::assets::terrain::Terrain;
use crate::util::Pool;
use crate::world::block::{BlockProps, registry};
use crate::world::{ChunkKey, ClientWorld, MIN_Y};
use crossbeam_channel::{Receiver, Sender, unbounded};
use glam::{DVec3, IVec3, Vec3, Vec4};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

const QUAD: u64 = 4 * std::mem::size_of::<Vertex>() as u64;
const MAX_QUADS: u32 = 1 << 16;
pub const BINS: usize = 64;
pub const RINGS: usize = 12;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct DrawGpu {
    pub origin: [i32; 3],
    pub kind: u32,
    pub lo: [i32; 3],
    pub base_vertex: i32,
    pub hi: [i32; 3],
    pub index_count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Slot {
    at: u32,
    quads: u32,
}

/// First-fit quad allocator over one growable vertex buffer.
struct Arena {
    buffer: wgpu::Buffer,
    capacity: u32,
    free: BTreeMap<u32, u32>,
}

fn vertex_buffer(gpu: &Gpu, quads: u32) -> wgpu::Buffer {
    gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("terrain vertices"),
        size: u64::from(quads) * QUAD,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    })
}

impl Arena {
    fn new(gpu: &Gpu, quads: u32) -> Self {
        Self { buffer: vertex_buffer(gpu, quads), capacity: quads, free: BTreeMap::from([(0, quads)]) }
    }

    fn take(&mut self, quads: u32) -> Option<Slot> {
        let (&at, &len) = self.free.iter().find(|(_, l)| **l >= quads)?;
        self.free.remove(&at);
        if len > quads {
            self.free.insert(at + quads, len - quads);
        }
        Some(Slot { at, quads })
    }

    fn alloc(&mut self, gpu: &Gpu, v: &[Vertex]) -> Option<Slot> {
        let quads = (v.len() / 4) as u32;
        if quads == 0 || quads > MAX_QUADS {
            return None;
        }
        let slot = self.take(quads).or_else(|| {
            self.grow(gpu, quads)?;
            self.take(quads)
        })?;
        gpu.queue.write_buffer(&self.buffer, u64::from(slot.at) * QUAD, bytemuck::cast_slice(v));
        Some(slot)
    }

    fn grow(&mut self, gpu: &Gpu, need: u32) -> Option<()> {
        let max = (gpu.device.limits().max_buffer_size / QUAD).min(u64::from(i32::MAX as u32 / 4)) as u32;
        let next = self.capacity.saturating_mul(2).max(self.capacity + need).min(max);
        if next <= self.capacity {
            log::warn!("terrain memory is exhausted; lower the render or LOD distance");
            return None;
        }
        let bigger = vertex_buffer(gpu, next);
        // Pending writes to the old buffer are flushed by this submission first.
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        enc.copy_buffer_to_buffer(&self.buffer, 0, &bigger, 0, u64::from(self.capacity) * QUAD);
        gpu.queue.submit([enc.finish()]);
        self.release(Slot { at: self.capacity, quads: next - self.capacity });
        self.buffer = bigger;
        self.capacity = next;
        Some(())
    }

    fn release(&mut self, s: Slot) {
        let (mut at, mut len) = (s.at, s.quads);
        if let Some((&p, &l)) = self.free.range(..at).next_back()
            && p + l == at
        {
            self.free.remove(&p);
            (at, len) = (p, l + len);
        }
        if let Some(l) = self.free.remove(&(at + len)) {
            len += l;
        }
        self.free.insert(at, len);
    }

    fn used(&self) -> u32 {
        self.capacity - self.free.values().sum::<u32>()
    }
}

struct SectionGpu {
    job: u64,
    opaque: Option<Slot>,
    translucent: Option<Slot>,
}

struct TileGpu {
    slot: Option<Slot>,
    min_y: i32,
    max_y: i32,
    solid_y: Option<i32>,
}

enum Done {
    Chunk { key: ChunkKey, job: u64, sections: Vec<(usize, Mesh)> },
    Tile(TileMesh),
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub sections: usize,
    pub tiles: usize,
    pub draws: usize,
    pub vertices: u64,
    pub vram_mib: u32,
    pub pending: usize,
}

pub struct TerrainGpu {
    arena: Arena,
    pub indices: wgpu::Buffer,
    sections: HashMap<IVec3, SectionGpu>,
    /// Chunks whose full-detail mesh is on the GPU.
    meshed: HashSet<ChunkKey>,
    tiles: HashMap<TileKey, TileGpu>,
    wanted: Vec<TileKey>,
    tiles_pending: HashSet<TileKey>,
    pool: Pool,
    tx: Sender<Done>,
    rx: Receiver<Done>,
    job: u64,
    in_flight: usize,
    props: Arc<Vec<BlockProps>>,
    pub lod: Option<Arc<LodStore>>,
    select_key: Option<(ChunkKey, u32, usize)>,
    pub opaque: Vec<DrawGpu>,
    pub translucent: Vec<DrawGpu>,
    pub slopes: Vec<f32>,
    pub stats: Stats,
}

impl TerrainGpu {
    pub fn new(gpu: &Gpu) -> Self {
        let mut idx = Vec::with_capacity(MAX_QUADS as usize * 6);
        for q in 0..MAX_QUADS {
            idx.extend([0, 1, 2, 0, 2, 3].map(|i| q * 4 + i));
        }
        let indices = wgpu::util::DeviceExt::create_buffer_init(
            &gpu.device,
            &wgpu::util::BufferInitDescriptor { label: Some("quad indices"), contents: bytemuck::cast_slice(&idx), usage: wgpu::BufferUsages::INDEX },
        );
        let (tx, rx) = unbounded();
        let start = if cfg!(target_os = "android") { 1 << 18 } else { 1 << 20 }; // 8 / 32 MiB
        Self {
            arena: Arena::new(gpu, start),
            indices,
            sections: HashMap::new(),
            meshed: HashSet::new(),
            tiles: HashMap::new(),
            wanted: vec![],
            tiles_pending: HashSet::new(),
            pool: Pool::new("mesher", crate::util::worker_count()),
            tx,
            rx,
            job: 0,
            in_flight: 0,
            props: Arc::default(),
            lod: None,
            select_key: None,
            opaque: vec![],
            translucent: vec![],
            slopes: vec![f32::NEG_INFINITY; BINS * RINGS],
            stats: Stats::default(),
        }
    }

    pub fn vertices(&self) -> &wgpu::Buffer {
        &self.arena.buffer
    }

    /// Drops everything, e.g. when leaving a world.
    pub fn clear(&mut self) {
        for s in self.sections.drain().map(|s| s.1) {
            s.opaque.into_iter().chain(s.translucent).for_each(|s| self.arena.release(s));
        }
        self.clear_tiles();
        self.meshed.clear();
        self.job += 1 << 32; // results of older jobs are ignored
    }

    fn clear_tiles(&mut self) {
        for t in self.tiles.drain().filter_map(|t| t.1.slot) {
            self.arena.release(t);
        }
        self.wanted.clear();
        self.select_key = None;
    }

    pub fn set_lod(&mut self, store: Option<LodStore>) {
        self.clear_tiles();
        self.lod = store.map(Arc::new);
    }

    pub fn flush_lod(&self) {
        if let Some(l) = self.lod.clone() {
            self.pool.run(move || l.flush());
        }
    }

    fn drop_section(&mut self, s: IVec3) {
        if let Some(g) = self.sections.remove(&s) {
            g.opaque.into_iter().chain(g.translucent).for_each(|s| self.arena.release(s));
        }
    }

    /// Schedules stale meshes, uploads finished ones and picks LOD tiles.
    pub fn update(&mut self, gpu: &Gpu, world: &mut ClientWorld, textures: &Terrain, eye: DVec3, radius: u32, lod_distance: u32, quality: f64) {
        for k in std::mem::take(&mut world.removed_chunks) {
            self.meshed.remove(&k);
            for y in MIN_Y >> 4..crate::world::MAX_Y >> 4 {
                self.drop_section(IVec3::new(k.0, y, k.1));
            }
        }
        if self.props.len() != registry().len() {
            self.props = registry().snapshot();
        }
        self.schedule(world, textures, eye);
        let finished: Vec<Done> = self.rx.try_iter().take(64).collect();
        for d in finished {
            self.accept(gpu, world, d);
        }
        self.update_lod(eye, radius, lod_distance, quality);
        self.stats = Stats {
            sections: self.sections.len(),
            tiles: self.tiles.len(),
            draws: self.opaque.len() + self.translucent.len(),
            vertices: u64::from(self.arena.used()) * 4,
            vram_mib: (u64::from(self.arena.capacity) * QUAD >> 20) as u32,
            pending: self.in_flight + world.dirty.len() + self.tiles_pending.len(),
        };
    }

    fn schedule(&mut self, world: &mut ClientWorld, textures: &Terrain, eye: DVec3) {
        let limit = crate::util::worker_count() * 6;
        // Atlas entries must exist for every state before a mesher indexes them.
        if world.dirty.is_empty() || self.in_flight >= limit || textures.faces.len() < self.props.len() {
            return;
        }
        let mut chunks: HashMap<ChunkKey, u32> = HashMap::new();
        for s in &world.dirty {
            *chunks.entry((s.x, s.z)).or_default() |= 1 << (s.y - (MIN_Y >> 4));
        }
        let (ex, ez) = (eye.x / 16.0, eye.z / 16.0);
        let mut order: Vec<(ChunkKey, u32)> = chunks.into_iter().collect();
        order.sort_by_cached_key(|(k, _)| ((f64::from(k.0) + 0.5 - ex).powi(2) + (f64::from(k.1) + 0.5 - ez).powi(2)) as i64);
        for (k, mask) in order {
            if self.in_flight >= limit {
                break;
            }
            let near: Option<Vec<_>> = (0..9).map(|i| world.chunks.get(&(k.0 + i % 3 - 1, k.1 + i / 3 - 1)).cloned()).collect();
            let Some(n) = near.and_then(|v| Neighborhood::try_from(v).ok()) else { continue };
            // The first mesh of a chunk always covers all of it.
            let mask = if self.meshed.contains(&k) { mask } else { u32::MAX };
            world.dirty.retain(|s| (s.x, s.z) != k || mask >> (s.y - (MIN_Y >> 4)) & 1 == 0);
            self.job += 1;
            self.in_flight += 1;
            let (job, tx, props, faces, lod) = (self.job, self.tx.clone(), self.props.clone(), textures.faces.clone(), self.lod.clone());
            self.pool.run(move || {
                let sections = std::panic::catch_unwind(|| mesh::mesh_chunk(&n, mask, &props, &faces)).unwrap_or_default();
                if let Some(l) = lod {
                    l.insert(&n[4]);
                }
                let _ = tx.send(Done::Chunk { key: k, job, sections });
            });
        }
    }

    fn accept(&mut self, gpu: &Gpu, world: &ClientWorld, d: Done) {
        match d {
            Done::Chunk { key, job, sections } => {
                self.in_flight -= 1;
                if job >> 32 != self.job >> 32 || !world.chunks.contains_key(&key) {
                    return;
                }
                for (i, m) in sections {
                    let at = IVec3::new(key.0, (MIN_Y >> 4) + i as i32, key.1);
                    if self.sections.get(&at).is_some_and(|s| s.job > job) {
                        continue;
                    }
                    self.drop_section(at);
                    let g = SectionGpu { job, opaque: self.arena.alloc(gpu, &m.opaque), translucent: self.arena.alloc(gpu, &m.translucent) };
                    if g.opaque.is_some() || g.translucent.is_some() {
                        self.sections.insert(at, g);
                    }
                }
                self.meshed.insert(key);
            }
            Done::Tile(t) => {
                if !self.tiles_pending.remove(&t.key) || !self.wanted.contains(&t.key) {
                    return;
                }
                let slot = self.arena.alloc(gpu, &t.vertices);
                self.tiles.insert(t.key, TileGpu { slot, min_y: t.min_y, max_y: t.max_y, solid_y: t.solid_y });
            }
        }
    }

    fn update_lod(&mut self, eye: DVec3, radius: u32, distance: u32, quality: f64) {
        let Some(store) = self.lod.clone() else { return };
        if distance <= radius {
            if !self.tiles.is_empty() {
                self.clear_tiles();
            }
            return;
        }
        let center = ((eye.x / 16.0).floor() as i32, (eye.z / 16.0).floor() as i32);
        let key = (center, distance, self.meshed.len());
        if self.select_key != Some(key) {
            self.select_key = Some(key);
            let meshed = &self.meshed;
            let reach = meshed.iter().map(|k| (k.0 - center.0).abs().max((k.1 - center.1).abs()) + 1).max().unwrap_or(0);
            self.wanted = lod::select(eye, distance, quality, &|k| meshed.contains(&k), reach);
        }
        let mut missing: Vec<TileKey> = self.wanted.iter().filter(|t| !self.tiles.contains_key(t) && !self.tiles_pending.contains(t)).copied().collect();
        missing.sort_by_key(|t| {
            let (x, z) = t.origin();
            ((f64::from(x + t.size() / 2) - eye.x).powi(2) + (f64::from(z + t.size() / 2) - eye.z).powi(2)) as i64
        });
        for t in missing {
            if self.tiles_pending.len() >= 64 {
                break;
            }
            self.tiles_pending.insert(t);
            let (store, tx) = (store.clone(), self.tx.clone());
            self.pool.run(move || {
                let _ = tx.send(Done::Tile(lod::build_tile(&store, t)));
            });
        }
        // Replace old tiles only when the whole new selection is ready, so no holes flash up.
        if self.tiles.len() > self.wanted.len() && self.tiles_pending.is_empty() && self.wanted.iter().all(|t| self.tiles.contains_key(t)) {
            let keep: HashSet<TileKey> = self.wanted.iter().copied().collect();
            let stale: Vec<TileKey> = self.tiles.keys().filter(|t| !keep.contains(t)).copied().collect();
            for t in stale {
                if let Some(s) = self.tiles.remove(&t).and_then(|t| t.slot) {
                    self.arena.release(s);
                }
            }
        }
    }

    /// True once nothing is queued; offline rendering waits for this.
    pub fn idle(&self, world: &ClientWorld) -> bool {
        let meshable = |s: &IVec3| (0..9).all(|i| world.chunks.contains_key(&(s.x + i % 3 - 1, s.z + i / 3 - 1)));
        self.in_flight == 0 && self.tiles_pending.is_empty() && !world.dirty.iter().any(meshable) && (self.lod.is_none() || self.wanted.iter().all(|t| self.tiles.contains_key(t)))
    }

    pub fn pending_report(&self, world: &ClientWorld) -> String {
        let missing = self.wanted.iter().filter(|t| !self.tiles.contains_key(t)).count();
        format!("{} jobs, {} dirty sections, {} tiles queued, {missing} of {} tiles missing", self.in_flight, world.dirty.len(), self.tiles_pending.len(), self.wanted.len())
    }

    /// Rebuilds the draw lists: opaque front to back, translucent back to front.
    pub fn build_draws(&mut self, eye: DVec3) {
        self.opaque.clear();
        self.translucent.clear();
        let mut trans: Vec<(i64, DrawGpu)> = Vec::new();
        let mut opaque: Vec<(i64, DrawGpu)> = Vec::new();
        let dist = |c: DVec3| (c.distance_squared(eye) * 4.0) as i64;
        for (s, g) in &self.sections {
            let d = |slot: Slot| DrawGpu {
                origin: (*s * 16).to_array(),
                kind: 0,
                lo: [0; 3],
                hi: [16; 3],
                base_vertex: (slot.at * 4) as i32,
                index_count: slot.quads * 6,
            };
            let key = dist((*s * 16 + 8).as_dvec3());
            opaque.extend(g.opaque.map(|o| (key, d(o))));
            trans.extend(g.translucent.map(|o| (key, d(o))));
        }
        self.slopes.fill(f32::NEG_INFINITY);
        // While a new selection streams in, overlapping old tiles stay underneath it.
        let ready = self.wanted.iter().all(|t| self.tiles.contains_key(t));
        let wanted: HashSet<&TileKey> = if ready { self.wanted.iter().collect() } else { HashSet::new() };
        let mut occluders = Vec::new();
        for (k, t) in &self.tiles {
            if ready && !wanted.contains(k) {
                continue;
            }
            let Some(slot) = t.slot else { continue };
            let (x, z) = k.origin();
            opaque.push((
                dist(DVec3::new(f64::from(x + k.size() / 2), f64::from(t.max_y), f64::from(z + k.size() / 2))),
                DrawGpu {
                    origin: [x, 0, z],
                    kind: u32::from(k.level) + 1,
                    lo: [0, t.min_y, 0],
                    hi: [k.size(), t.max_y, k.size()],
                    base_vertex: (slot.at * 4) as i32,
                    index_count: slot.quads * 6,
                },
            ));
            if let Some(y) = t.solid_y {
                occluders.push((*k, y));
            }
        }
        for (k, y) in occluders {
            self.occlude(eye, k, y);
        }
        // Rings are cumulative: anything nearer also hides what is farther.
        for r in 1..RINGS {
            for b in 0..BINS {
                self.slopes[r * BINS + b] = self.slopes[r * BINS + b].max(self.slopes[(r - 1) * BINS + b]);
            }
        }
        opaque.sort_unstable_by_key(|d| d.0);
        trans.sort_unstable_by_key(|d| std::cmp::Reverse(d.0));
        self.opaque.extend(opaque.into_iter().map(|d| d.1));
        self.translucent.extend(trans.into_iter().map(|d| d.1));
    }

    /// Records the slope below which a tile certainly blocks the view.
    fn occlude(&mut self, eye: DVec3, k: TileKey, solid_y: i32) {
        let ((ox, oz), s) = (k.origin(), f64::from(k.size()));
        let (x0, z0) = (f64::from(ox) - eye.x, f64::from(oz) - eye.z);
        let (x1, z1) = (x0 + s, z0 + s);
        if x0 <= 0.0 && x1 >= 0.0 && z0 <= 0.0 && z1 >= 0.0 {
            return; // we are standing on it
        }
        let near = x0.max(-x1).max(0.0).hypot(z0.max(-z1).max(0.0));
        let far = x0.abs().max(x1.abs()).hypot(z0.abs().max(z1.abs()));
        let ring = (far / 32.0).log2().ceil().max(0.0) as usize;
        if ring >= RINGS || near < 1.0 {
            return;
        }
        let rise = f64::from(solid_y) - 1.0 - eye.y;
        let slope = (rise / if rise > 0.0 { far } else { near }) as f32;
        let mid = (z0 + z1).atan2(x0 + x1);
        let tau = std::f64::consts::TAU;
        let half = [(x0, z0), (x1, z0), (x0, z1), (x1, z1)]
            .iter()
            .map(|(x, z)| {
                let d = (z.atan2(*x) - mid).abs();
                d.min(tau - d)
            })
            .fold(0.0, f64::max);
        let bins = BINS as f64;
        // Only bins the tile spans completely.
        let first = ((mid - half) / tau * bins).ceil() as i32;
        let last = ((mid + half) / tau * bins).floor() as i32;
        for b in first..last {
            let i = ring * BINS + b.rem_euclid(BINS as i32) as usize;
            self.slopes[i] = self.slopes[i].max(slope);
        }
    }

    /// CPU frustum test for devices without indirect drawing.
    pub fn visible(d: &DrawGpu, planes: &[Vec4; 4], cam_int: IVec3, cam_frac: Vec3) -> bool {
        let o = IVec3::from(d.origin) - cam_int;
        let (lo, hi) = ((o + IVec3::from(d.lo)).as_vec3() - cam_frac, (o + IVec3::from(d.hi)).as_vec3() - cam_frac);
        planes.iter().all(|p| {
            let n = p.truncate();
            n.dot(Vec3::select(n.cmpgt(Vec3::ZERO), hi, lo)) + p.w >= 0.0
        })
    }
}
