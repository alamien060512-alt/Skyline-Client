//! Distant terrain: a quadtree of LOD0-LOD9 tiles reaching 4,096 chunks.
//!
//! Each tile is 32x32 cells of `2^level` blocks. Column data comes from chunks the player has
//! visited (cached on disk as LZ4 regions) and, for worlds RustBedrock generated, from the terrain
//! function. Unknown terrain is simply left empty.
//!
//! Tile vertex word 0: x (6), z (6), y + 64 (9), normal (3). Word 1: RGB888 plus water flag.

use super::mesh::Vertex;
use crate::storage::paths::write_atomic;
use crate::world::block::{Tint, registry};
use crate::world::chunk::Chunk;
use crate::world::worldgen::{Generator, WorldGen};
use crate::world::{ChunkKey, MIN_Y};
use glam::DVec3;
use parking_lot::{Mutex, RwLock};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

pub const CELLS: i32 = 32;
pub const LEVELS: u8 = 10;
const REGION: i32 = 32;

/// `(height, r, g, b, water)` per column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Column {
    /// First air Y; `i16::MIN` when unknown.
    pub height: i16,
    pub rgb: [u8; 3],
    pub water: bool,
}
const UNKNOWN: Column = Column { height: i16::MIN, rgb: [0; 3], water: false };
const COLUMN_BYTES: usize = 6;

pub type Summary = [Column; 256];

/// Condenses a chunk to one coloured column per block.
pub fn summarize(chunk: &Chunk, colors: &[[u8; 3]]) -> Summary {
    let reg = registry();
    std::array::from_fn(|i| {
        let (x, z) = ((i % 16) as i32, (i / 16) as i32);
        let mut y = i32::from(chunk.heightmap[i]);
        // Look through plants and other tiny shapes.
        while y > MIN_Y {
            let p = reg.props(chunk.block(x, y - 1, z));
            if p.opaque || p.is_liquid() || matches!(p.shape, crate::world::block::Shape::Cube) {
                break;
            }
            y -= 1;
        }
        if y <= MIN_Y {
            return UNKNOWN;
        }
        let id = chunk.block(x, y - 1, z);
        let p = reg.props(id);
        Column { height: y as i16, rgb: tinted(colors.get(id.0 as usize).copied().unwrap_or([128; 3]), chunk.biomes[i], p.tint), water: p.is_liquid() && p.tint == Tint::Water }
    })
}

fn tinted(c: [u8; 3], biome: u8, tint: Tint) -> [u8; 3] {
    let t = super::mesh::tint_rgb(biome, tint);
    std::array::from_fn(|i| (f32::from(c[i]) * t[i]) as u8)
}

#[derive(Default)]
struct Regions {
    loaded: HashMap<ChunkKey, HashMap<ChunkKey, Arc<Summary>>>,
    dirty: HashSet<ChunkKey>,
}

/// Column source shared with the tile workers.
pub struct LodStore {
    dir: PathBuf,
    regions: RwLock<Regions>,
    io: Mutex<()>,
    generator: Option<WorldGen>,
    colors: Arc<Vec<[u8; 3]>>,
}

fn region_of(k: ChunkKey) -> ChunkKey {
    (k.0.div_euclid(REGION), k.1.div_euclid(REGION))
}

impl LodStore {
    pub fn new(dir: PathBuf, generator: Option<WorldGen>, colors: Arc<Vec<[u8; 3]>>) -> Self {
        Self { dir, regions: RwLock::default(), io: Mutex::new(()), generator: generator.filter(|g| g.kind != Generator::None), colors }
    }

    fn file(&self, r: ChunkKey) -> PathBuf {
        self.dir.join(format!("r.{}.{}.lz4", r.0, r.1))
    }

    fn ensure(&self, r: ChunkKey) {
        if self.regions.read().loaded.contains_key(&r) {
            return;
        }
        let _io = self.io.lock();
        if self.regions.read().loaded.contains_key(&r) {
            return;
        }
        let map = std::fs::read(self.file(r)).ok().and_then(|b| decode_region(&b)).unwrap_or_default();
        self.regions.write().loaded.insert(r, map);
    }

    pub fn insert(&self, chunk: &Chunk) {
        let k = (chunk.x, chunk.z);
        let r = region_of(k);
        self.ensure(r);
        let s = Arc::new(summarize(chunk, &self.colors));
        let mut g = self.regions.write();
        g.loaded.entry(r).or_default().insert(k, s);
        g.dirty.insert(r);
    }

    /// Writes changed regions; call from a worker thread.
    pub fn flush(&self) {
        let _io = self.io.lock();
        let dirty: Vec<_> = self.regions.write().dirty.drain().collect();
        for r in dirty {
            let bytes = self.regions.read().loaded.get(&r).map(encode_region);
            if let Some(b) = bytes
                && let Err(e) = write_atomic(&self.file(r), &b)
            {
                log::warn!("LOD cache: {e}");
            }
        }
    }

    fn column(&self, x: i32, z: i32, coarse: bool) -> Column {
        let k = (x >> 4, z >> 4);
        // Coarse levels touch thousands of regions; only consult ones already in memory there.
        let r = region_of(k);
        if !coarse {
            self.ensure(r);
        }
        if let Some(s) = self.regions.read().loaded.get(&r).and_then(|m| m.get(&k)) {
            return s[((z & 15) * 16 + (x & 15)) as usize];
        }
        let Some(g) = &self.generator else { return UNKNOWN };
        let c = g.column(x, z);
        let surface = g.surface(c);
        let reg = registry();
        let tint = reg.props(surface).tint;
        let water = surface == g.blocks.water;
        let height = if water { crate::world::worldgen::SEA } else { c.height };
        Column { height: height as i16, rgb: tinted(self.colors.get(surface.0 as usize).copied().unwrap_or([128; 3]), c.biome, tint), water }
    }
}

fn encode_region(m: &HashMap<ChunkKey, Arc<Summary>>) -> Vec<u8> {
    let mut raw = Vec::with_capacity(m.len() * (8 + 256 * COLUMN_BYTES));
    for (k, s) in m {
        raw.extend(k.0.to_le_bytes());
        raw.extend(k.1.to_le_bytes());
        for c in s.iter() {
            raw.extend(c.height.to_le_bytes());
            raw.extend(c.rgb);
            raw.push(c.water.into());
        }
    }
    lz4_flex::compress_prepend_size(&raw)
}

fn decode_region(b: &[u8]) -> Option<HashMap<ChunkKey, Arc<Summary>>> {
    const RECORD: usize = 8 + 256 * COLUMN_BYTES;
    let size = u32::from_le_bytes(b.get(..4)?.try_into().ok()?) as usize;
    if size > RECORD * (REGION * REGION) as usize {
        return None;
    }
    let raw = lz4_flex::decompress_size_prepended(b).ok()?;
    let int = |b: &[u8]| i32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    Some(
        raw.chunks_exact(RECORD)
            .map(|r| {
                let s: Summary = std::array::from_fn(|i| {
                    let c = &r[8 + i * COLUMN_BYTES..][..COLUMN_BYTES];
                    Column { height: i16::from_le_bytes([c[0], c[1]]), rgb: [c[2], c[3], c[4]], water: c[5] != 0 }
                });
                ((int(r), int(&r[4..])), Arc::new(s))
            })
            .collect(),
    )
}

/// `mask` marks which quarters of a LOD0 tile (2x2 chunks) full-detail chunks already cover.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TileKey {
    pub level: u8,
    pub x: i32,
    pub z: i32,
    pub mask: u8,
}

impl TileKey {
    pub fn size(&self) -> i32 {
        CELLS << self.level
    }
    pub fn origin(&self) -> (i32, i32) {
        (self.x * self.size(), self.z * self.size())
    }
}

pub struct TileMesh {
    pub key: TileKey,
    pub vertices: Vec<Vertex>,
    pub min_y: i32,
    pub max_y: i32,
    /// Lowest ground in the tile, or `None` if it has holes; drives horizon occlusion.
    pub solid_y: Option<i32>,
}

fn vert(x: i32, y: i32, z: i32, n: u32, c: Column) -> Vertex {
    let y = (y - MIN_Y).clamp(0, 511) as u32;
    [x as u32 | (z as u32) << 6 | y << 12 | n << 21, u32::from(c.rgb[0]) | u32::from(c.rgb[1]) << 8 | u32::from(c.rgb[2]) << 16 | u32::from(c.water) << 24]
}

pub fn build_tile(store: &LodStore, key: TileKey) -> TileMesh {
    let step = 1 << key.level;
    let (ox, oz) = key.origin();
    const N: usize = CELLS as usize + 2;
    // One extra ring gives the borders correct side walls.
    let mut grid = vec![UNKNOWN; N * N];
    for gz in 0..N {
        for gx in 0..N {
            let (x, z) = (ox + (gx as i32 - 1) * step + step / 2, oz + (gz as i32 - 1) * step + step / 2);
            grid[gz * N + gx] = store.column(x, z, key.level > 3);
        }
    }
    let at = |x: i32, z: i32| grid[(z + 1) as usize * N + (x + 1) as usize];
    let covered = |x: i32, z: i32| key.mask != 0 && key.mask >> ((z / 16) * 2 + x / 16) & 1 == 1;
    let mut out = TileMesh { key, vertices: vec![], min_y: i32::MAX, max_y: i32::MIN, solid_y: Some(i32::MAX) };
    for z in 0..CELLS {
        let mut x = 0;
        while x < CELLS {
            let c = at(x, z);
            if c.height == i16::MIN || covered(x, z) {
                out.solid_y = None;
                x += 1;
                continue;
            }
            let h = i32::from(c.height);
            out.min_y = out.min_y.min(h);
            out.max_y = out.max_y.max(h);
            out.solid_y = out.solid_y.map(|y| y.min(h));
            // Tops merge along x.
            let mut w = 1;
            while x + w < CELLS && at(x + w, z) == c && !covered(x + w, z) {
                w += 1;
            }
            out.vertices.extend([vert(x, h, z, 3, c), vert(x, h, z + 1, 3, c), vert(x + w, h, z + 1, 3, c), vert(x + w, h, z, 3, c)]);
            for i in x..x + w {
                for (n, dx, dz) in [(0u32, -1, 0), (1, 1, 0), (4, 0, -1), (5, 0, 1)] {
                    let o = at(i + dx, z + dz);
                    let edge = !(0..CELLS).contains(&(i + dx)) || !(0..CELLS).contains(&(z + dz));
                    let mut low = if o.height == i16::MIN { h - 8 } else { i32::from(o.height) };
                    if edge {
                        // Skirts hide cracks against coarser neighbours.
                        low = low.min(h - 2 * step.min(16));
                    }
                    if low >= h || (c.water && !edge) {
                        continue;
                    }
                    let low = low.max(MIN_Y);
                    out.min_y = out.min_y.min(low);
                    let (x0, z0) = (i, z);
                    let q = match n {
                        0 => [(x0, z0), (x0, z0 + 1)],
                        1 => [(x0 + 1, z0 + 1), (x0 + 1, z0)],
                        4 => [(x0 + 1, z0), (x0, z0)],
                        _ => [(x0, z0 + 1), (x0 + 1, z0 + 1)],
                    };
                    let v = |p: (i32, i32), y| vert(p.0, y, p.1, n, c);
                    out.vertices.extend([v(q[0], low), v(q[1], low), v(q[1], h), v(q[0], h)]);
                }
            }
            x += w;
        }
    }
    out
}

/// Chooses the tiles to draw around `eye`. `loaded` says whether a chunk is drawn in full detail.
pub fn select(eye: DVec3, distance_chunks: u32, quality: f64, loaded: &dyn Fn(ChunkKey) -> bool, full_radius: i32) -> Vec<TileKey> {
    let reach = f64::from(distance_chunks) * 16.0;
    if reach <= 0.0 {
        return vec![];
    }
    // The smallest root level whose tile spans the horizon keeps the root grid tiny.
    let mut root = LEVELS - 1;
    while root > 0 && f64::from(CELLS << (root - 1)) * 4.0 >= reach {
        root -= 1;
    }
    let size = CELLS << root;
    let (rx, rz) = ((eye.x / f64::from(size)).floor() as i32, (eye.z / f64::from(size)).floor() as i32);
    let r = (reach / f64::from(size)).ceil() as i32;
    let mut out = Vec::new();
    let mut stack: Vec<TileKey> = (-r..=r).flat_map(|z| (-r..=r).map(move |x| TileKey { level: root, x: rx + x, z: rz + z, mask: 0 })).collect();
    let eye_chunk = ((eye.x / 16.0).floor() as i32, (eye.z / 16.0).floor() as i32);
    while let Some(t) = stack.pop() {
        let s = f64::from(t.size());
        let (ox, oz) = t.origin();
        let dx = (f64::from(ox) - eye.x).max(eye.x - f64::from(ox) - s).max(0.0);
        let dz = (f64::from(oz) - eye.z).max(eye.z - f64::from(oz) - s).max(0.0);
        let near = dx.hypot(dz);
        if near > reach {
            continue;
        }
        if t.level == 0 {
            let mut mask = 0u8;
            for q in 0..4 {
                if loaded((t.x * 2 + q % 2, t.z * 2 + q / 2)) {
                    mask |= 1 << q;
                }
            }
            if mask != 15 {
                out.push(TileKey { mask, ..t });
            }
            continue;
        }
        // Anything touching full-detail terrain must be cut to LOD0 so the seam follows chunks.
        let (cx, cz) = (ox >> 4, oz >> 4);
        let c = t.size() >> 4;
        let touches = cx <= eye_chunk.0 + full_radius && cx + c > eye_chunk.0 - full_radius && cz <= eye_chunk.1 + full_radius && cz + c > eye_chunk.1 - full_radius;
        if near < s * quality || touches {
            for q in 0..4 {
                stack.push(TileKey { level: t.level - 1, x: t.x * 2 + q % 2, z: t.z * 2 + q / 2, mask: 0 });
            }
        } else {
            out.push(t);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_covers_the_plane_once() {
        let loaded = |k: ChunkKey| k.0.pow(2) + k.1.pow(2) <= 64;
        let tiles = select(DVec3::new(5.0, 80.0, -3.0), 4096, 2.0, &loaded, 9);
        assert!(tiles.len() < 3000, "{}", tiles.len());
        assert_eq!(tiles.iter().map(|t| t.level).max(), Some(9));
        for p in 0..500i32 {
            let (x, z) = ((p * 7919) % 60000 - 30000, (p * 104_729) % 60000 - 30000);
            let n = tiles
                .iter()
                .filter(|t| {
                    let ((ox, oz), s) = (t.origin(), t.size());
                    (ox..ox + s).contains(&x) && (oz..oz + s).contains(&z)
                })
                .count();
            assert_eq!(n, usize::from(!loaded((x >> 4, z >> 4)) || n == 1), "{x},{z}");
        }
    }

    #[test]
    fn tiles_and_cache() {
        let dir = tempfile::tempdir().unwrap();
        let g = WorldGen::new(3, Generator::Overworld);
        let chunk = g.generate(1, 1);
        let colors = Arc::new(vec![[100u8, 120, 140]; registry().len()]);
        let store = LodStore::new(dir.path().into(), Some(g.clone()), colors.clone());
        let k = TileKey { level: 0, x: 0, z: 0, mask: 0 };
        let m = build_tile(&store, k);
        assert!(m.vertices.len() >= 4 && m.max_y >= m.min_y);
        let half = build_tile(&store, TileKey { mask: 0b0111, ..k });
        assert!(half.vertices.len() < m.vertices.len());
        store.insert(&chunk);
        store.flush();
        // A store without a generator only knows what was cached.
        let cached = LodStore::new(dir.path().into(), None, colors);
        assert_eq!(cached.column(20, 20, false).height, store.column(20, 20, false).height);
        assert_eq!(cached.column(5000, 5000, false), UNKNOWN);
        assert!(build_tile(&cached, TileKey { level: 3, x: 50, z: 50, mask: 0 }).vertices.is_empty());
        std::fs::write(dir.path().join("r.0.0.lz4"), b"garbage").unwrap();
        assert_eq!(LodStore::new(dir.path().into(), None, Arc::default()).column(20, 20, false), UNKNOWN);
    }
}
