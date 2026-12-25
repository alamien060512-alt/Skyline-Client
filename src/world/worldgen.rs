//! Deterministic terrain for new singleplayer worlds and for LOD tiles beyond the loaded area.

use super::block::{BlockId, StateValue, States, registry_mut};
use super::chunk::Chunk;
use super::{MIN_Y, SECTIONS, chunk::Section, chunk::idx};
use serde::{Deserialize, Serialize};

pub const SEA: i32 = 63;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Generator {
    Overworld,
    Flat,
    /// Existing worlds: never invent terrain that the real game would generate differently.
    None,
}

/// Bedrock biome ids.
pub mod biome {
    pub const OCEAN: u8 = 0;
    pub const PLAINS: u8 = 1;
    pub const DESERT: u8 = 2;
    pub const MOUNTAINS: u8 = 3;
    pub const FOREST: u8 = 4;
    pub const TAIGA: u8 = 5;
    pub const SNOWY: u8 = 12;
    pub const BEACH: u8 = 16;
}

#[derive(Clone, Copy)]
pub struct Blocks {
    stone: BlockId,
    deepslate: BlockId,
    bedrock: BlockId,
    dirt: BlockId,
    grass: BlockId,
    sand: BlockId,
    sandstone: BlockId,
    gravel: BlockId,
    snow: BlockId,
    pub water: BlockId,
    log: BlockId,
    leaves: BlockId,
    spruce_log: BlockId,
    spruce_leaves: BlockId,
    short_grass: BlockId,
    poppy: BlockId,
    cactus: BlockId,
    coal: BlockId,
    iron: BlockId,
    diamond: BlockId,
    lava: BlockId,
}

impl Blocks {
    fn new() -> Self {
        let mut r = registry_mut();
        let mut b = |n: &str| r.intern_name(n);
        let mut blocks = Self {
            stone: b("stone"),
            deepslate: b("deepslate"),
            bedrock: b("bedrock"),
            dirt: b("dirt"),
            grass: b("grass_block"),
            sand: b("sand"),
            sandstone: b("sandstone"),
            gravel: b("gravel"),
            snow: b("snow"),
            water: b("water"),
            log: b("oak_log"),
            leaves: b("oak_leaves"),
            spruce_log: b("spruce_log"),
            spruce_leaves: b("spruce_leaves"),
            short_grass: b("short_grass"),
            poppy: b("poppy"),
            cactus: b("cactus"),
            coal: b("coal_ore"),
            iron: b("iron_ore"),
            diamond: b("deepslate_diamond_ore"),
            lava: b("lava"),
        };
        // Generated leaves must not decay when the official game opens the world.
        for (slot, name) in [(&mut blocks.leaves, "minecraft:oak_leaves"), (&mut blocks.spruce_leaves, "minecraft:spruce_leaves")] {
            let mut s: States = r.default_states(name);
            if s.contains_key("persistent_bit") {
                s.insert("persistent_bit".into(), StateValue::Byte(1));
            }
            *slot = r.intern(name, s);
        }
        blocks
    }
}

fn mix(mut h: u64) -> u64 {
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    h ^ h >> 33
}

pub fn hash3(seed: u64, x: i32, y: i32, z: i32) -> u64 {
    mix(seed ^ mix(x as u32 as u64 | (z as u32 as u64) << 32) ^ mix(y as u32 as u64 ^ 0x9e37_79b9_7f4a_7c15))
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Value noise in `[-1, 1]`.
fn noise2(seed: u64, x: f32, z: f32) -> f32 {
    let (xf, zf) = (x.floor(), z.floor());
    let (xi, zi) = (xf as i32, zf as i32);
    let v = |dx, dz| (hash3(seed, xi + dx, 0, zi + dz) >> 40) as f32 / (1u32 << 23) as f32 - 1.0;
    let (tx, tz) = (smooth(x - xf), smooth(z - zf));
    lerp(lerp(v(0, 0), v(1, 0), tx), lerp(v(0, 1), v(1, 1), tx), tz)
}

fn noise3(seed: u64, x: f32, y: f32, z: f32) -> f32 {
    let (xf, yf, zf) = (x.floor(), y.floor(), z.floor());
    let (xi, yi, zi) = (xf as i32, yf as i32, zf as i32);
    let v = |dx, dy, dz| (hash3(seed, xi + dx, yi + dy, zi + dz) >> 40) as f32 / (1u32 << 23) as f32 - 1.0;
    let (tx, ty, tz) = (smooth(x - xf), smooth(y - yf), smooth(z - zf));
    let plane = |dy| lerp(lerp(v(0, dy, 0), v(1, dy, 0), tx), lerp(v(0, dy, 1), v(1, dy, 1), tx), tz);
    lerp(plane(0), plane(1), ty)
}

fn fbm(seed: u64, x: f32, z: f32, octaves: u32) -> f32 {
    let (mut sum, mut amp, mut freq) = (0.0, 0.5, 1.0);
    for o in 0..octaves {
        sum += noise2(seed.wrapping_add(u64::from(o) * 7919), x * freq, z * freq) * amp;
        amp *= 0.5;
        freq *= 2.0;
    }
    sum
}

#[derive(Clone, Copy)]
pub struct Column {
    /// First air/water Y above ground.
    pub height: i32,
    pub biome: u8,
}

#[derive(Clone)]
pub struct WorldGen {
    pub seed: u64,
    pub kind: Generator,
    pub blocks: Blocks,
}

impl WorldGen {
    pub fn new(seed: u64, kind: Generator) -> Self {
        Self { seed, kind, blocks: Blocks::new() }
    }

    pub fn column(&self, x: i32, z: i32) -> Column {
        if self.kind == Generator::Flat {
            return Column { height: MIN_Y + 4, biome: biome::PLAINS };
        }
        let (fx, fz) = (x as f32, z as f32);
        let continent = fbm(self.seed, fx / 900.0, fz / 900.0, 5) + 0.12;
        let hills = fbm(self.seed ^ 0xA1, fx / 160.0, fz / 160.0, 4);
        let ridge = 1.0 - fbm(self.seed ^ 0xB2, fx / 420.0, fz / 420.0, 4).abs() * 3.0;
        let mountain = ((noise2(self.seed ^ 0xC3, fx / 1400.0, fz / 1400.0) - 0.05) * 2.5).clamp(0.0, 1.0);
        let land = (continent * 4.0).clamp(-1.0, 1.0);
        let mut h = SEA as f32 + 2.0 + land * 18.0 + hills * 14.0 * (0.4 + land.max(0.0));
        h += ridge.max(0.0).powi(2) * mountain * land.max(0.0) * 120.0;
        let height = (h as i32).clamp(MIN_Y + 8, 300);
        let temp = noise2(self.seed ^ 0xD4, fx / 1100.0, fz / 1100.0);
        let wet = noise2(self.seed ^ 0xE5, fx / 700.0, fz / 700.0);
        let biome = if height < SEA - 2 {
            biome::OCEAN
        } else if height <= SEA + 1 {
            biome::BEACH
        } else if height > 130 {
            biome::MOUNTAINS
        } else if temp > 0.35 && wet < 0.2 {
            biome::DESERT
        } else if temp < -0.55 {
            biome::SNOWY
        } else if temp < -0.25 {
            biome::TAIGA
        } else if wet > 0.0 {
            biome::FOREST
        } else {
            biome::PLAINS
        };
        Column { height, biome }
    }

    /// Top block of a column, as seen from above.
    pub fn surface(&self, c: Column) -> BlockId {
        let b = &self.blocks;
        if self.kind == Generator::Flat {
            return b.grass;
        }
        match c.biome {
            _ if c.height <= SEA => b.water,
            biome::DESERT | biome::BEACH => b.sand,
            biome::SNOWY => b.snow,
            biome::MOUNTAINS if c.height > 165 => b.snow,
            biome::MOUNTAINS => b.stone,
            _ => b.grass,
        }
    }

    pub fn generate(&self, cx: i32, cz: i32) -> Chunk {
        let mut chunk = Chunk::empty(cx, cz);
        match self.kind {
            Generator::None => return chunk,
            Generator::Flat => {
                let mut s = Section::filled(BlockId::AIR);
                for x in 0..16 {
                    for z in 0..16 {
                        for (y, id) in [self.blocks.bedrock, self.blocks.dirt, self.blocks.dirt, self.blocks.grass].into_iter().enumerate() {
                            s.set(idx(x, y as i32, z), id);
                        }
                    }
                }
                chunk.sections[0] = Some(s);
                chunk.rebuild_heightmap();
                return chunk;
            }
            Generator::Overworld => {}
        }
        let b = self.blocks;
        let mut columns = [Column { height: 0, biome: 0 }; 256];
        for z in 0..16 {
            for x in 0..16 {
                let c = self.column(cx * 16 + x, cz * 16 + z);
                columns[(z * 16 + x) as usize] = c;
                chunk.biomes[(z * 16 + x) as usize] = c.biome;
            }
        }
        let top = columns.iter().map(|c| c.height).max().unwrap_or(0).max(SEA + 1);
        for si in 0..SECTIONS as i32 {
            let base = MIN_Y + si * 16;
            if base >= top {
                break;
            }
            // Cave density on a 4-block lattice, interpolated: cheap and smooth.
            let mut lattice = [[[0f32; 5]; 5]; 5];
            for (lx, plane) in lattice.iter_mut().enumerate() {
                for (ly, row) in plane.iter_mut().enumerate() {
                    for (lz, v) in row.iter_mut().enumerate() {
                        let p = [(cx * 16 + lx as i32 * 4) as f32, (base + ly as i32 * 4) as f32, (cz * 16 + lz as i32 * 4) as f32];
                        let a = noise3(self.seed ^ 0x51, p[0] / 40.0, p[1] / 24.0, p[2] / 40.0);
                        let c = noise3(self.seed ^ 0x52, p[0] / 40.0, p[1] / 24.0, p[2] / 40.0);
                        *v = a * a + c * c;
                    }
                }
            }
            let mut s = Section::filled(BlockId::AIR);
            for x in 0..16 {
                for z in 0..16 {
                    let c = columns[(z * 16 + x) as usize];
                    let sandy = matches!(c.biome, biome::DESERT | biome::BEACH);
                    for y in 0..16 {
                        let wy = base + y;
                        let id = if wy < c.height {
                            let depth = c.height - wy;
                            if wy == MIN_Y {
                                b.bedrock
                            } else if depth > 4 && wy > MIN_Y + 4 && {
                                let (gx, gy, gz) = (x as usize / 4, y as usize / 4, z as usize / 4);
                                let (tx, ty, tz) = ((x % 4) as f32 / 4.0, (y % 4) as f32 / 4.0, (z % 4) as f32 / 4.0);
                                let l = |dx: usize, dy: usize| lerp(lattice[gx + dx][gy + dy][gz], lattice[gx + dx][gy + dy][gz + 1], tz);
                                lerp(lerp(l(0, 0), l(1, 0), tx), lerp(l(0, 1), l(1, 1), tx), ty) < 0.012
                            } {
                                if wy < MIN_Y + 10 { b.lava } else { BlockId::AIR }
                            } else if depth == 1 {
                                if c.height <= SEA {
                                    if c.height < SEA - 8 { b.gravel } else { b.sand }
                                } else {
                                    self.surface(c)
                                }
                            } else if depth <= 4 {
                                if sandy { if depth == 4 { b.sandstone } else { b.sand } } else if c.biome == biome::MOUNTAINS { b.stone } else { b.dirt }
                            } else {
                                let h = hash3(self.seed ^ 0x0E, (cx * 16 + x) >> 1, wy >> 1, (cz * 16 + z) >> 1) % 1000;
                                match h {
                                    0..=7 if wy > 0 => b.coal,
                                    8..=12 if wy < 70 && wy > 0 => b.iron,
                                    13..=14 if wy < -20 => b.diamond,
                                    _ if wy < 0 => b.deepslate,
                                    _ => b.stone,
                                }
                            }
                        } else if wy < SEA {
                            b.water
                        } else {
                            continue;
                        };
                        if id != BlockId::AIR {
                            s.set(idx(x, y, z), id);
                        }
                    }
                }
            }
            if !s.is_air() {
                chunk.sections[si as usize] = Some(s);
            }
        }
        self.decorate(&mut chunk);
        chunk.rebuild_heightmap();
        chunk
    }

    /// Plants whose trunk is in this or a neighbouring chunk, so canopies cross borders seamlessly.
    fn decorate(&self, chunk: &mut Chunk) {
        let b = self.blocks;
        let (ox, oz) = (chunk.x * 16, chunk.z * 16);
        for wx in ox - 3..ox + 19 {
            for wz in oz - 3..oz + 19 {
                let r = hash3(self.seed ^ 0x77, wx, 1, wz);
                let roll = r % 10_000;
                if roll >= 1200 {
                    continue;
                }
                let c = self.column(wx, wz);
                if c.height <= SEA + 1 {
                    continue;
                }
                let inside = (ox..ox + 16).contains(&wx) && (oz..oz + 16).contains(&wz);
                let trees = match c.biome {
                    biome::FOREST => 140,
                    biome::TAIGA => 110,
                    biome::PLAINS => 6,
                    biome::SNOWY => 12,
                    _ => 0,
                };
                if roll < trees {
                    let tall = matches!(c.biome, biome::TAIGA | biome::SNOWY);
                    let trunk = if tall { 7 } else { 4 } + (r >> 32) as i32 % 3;
                    let (log, leaf) = if tall { (b.spruce_log, b.spruce_leaves) } else { (b.log, b.leaves) };
                    let mut put = |x: i32, y: i32, z: i32, id: BlockId| {
                        if (ox..ox + 16).contains(&x) && (oz..oz + 16).contains(&z) {
                            let (lx, lz) = (x - ox, z - oz);
                            if id == log || chunk.block(lx, y, lz) == BlockId::AIR {
                                chunk.set_block(lx, y, lz, id);
                            }
                        }
                    };
                    let top = c.height + trunk;
                    let span = if tall { trunk - 1 } else { 4 };
                    for i in 0..span {
                        let y = top + 1 - i;
                        let rad = if tall { [0, 1, 2, 1, 2, 3, 2, 3][i as usize % 8] } else if i < 2 { 1 } else { 2 };
                        for dx in -rad..=rad {
                            for dz in -rad..=rad {
                                let corner = i32::abs(dx) == rad && i32::abs(dz) == rad && rad > 0;
                                if !(corner && (tall || hash3(r, dx, y, dz) & 1 == 0)) {
                                    put(wx + dx, y, wz + dz, leaf);
                                }
                            }
                        }
                    }
                    for y in c.height..top {
                        put(wx, y, wz, log);
                    }
                } else if inside {
                    let (lx, lz) = (wx - ox, wz - oz);
                    if chunk.block(lx, c.height, lz) != BlockId::AIR || chunk.block(lx, c.height - 1, lz) == BlockId::AIR {
                        continue;
                    }
                    match c.biome {
                        biome::DESERT if roll < 40 => {
                            for y in 0..2 + (r >> 20) as i32 % 2 {
                                chunk.set_block(lx, c.height + y, lz, b.cactus);
                            }
                        }
                        biome::PLAINS | biome::FOREST if roll > 1150 => chunk.set_block(lx, c.height, lz, b.poppy),
                        biome::PLAINS | biome::FOREST | biome::TAIGA => chunk.set_block(lx, c.height, lz, b.short_grass),
                        _ => {}
                    }
                }
            }
        }
    }

    /// A dry, open spawn near the origin.
    pub fn spawn(&self) -> (i32, i32, i32) {
        for r in 0..200 {
            for (x, z) in [(r * 16, 0), (0, r * 16), (-r * 16, 0), (0, -r * 16), (r * 16, r * 16)] {
                let c = self.column(x, z);
                if self.kind == Generator::Flat || (c.height > SEA + 1 && c.biome != biome::MOUNTAINS) {
                    return (x, c.height, z);
                }
            }
        }
        (0, self.column(0, 0).height.max(SEA + 1), 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_and_seamless() {
        let g = WorldGen::new(42, Generator::Overworld);
        let (a, b) = (g.generate(3, -5), g.generate(3, -5));
        for x in 0..16 {
            for z in 0..16 {
                for y in MIN_Y..200 {
                    assert_eq!(a.block(x, y, z), b.block(x, y, z));
                }
                let c = g.column(3 * 16 + x, -5 * 16 + z);
                assert_ne!(a.block(x, MIN_Y, z), BlockId::AIR);
                assert!(i32::from(a.heightmap[(z * 16 + x) as usize]) >= c.height.max(SEA) - 1);
            }
        }
    }

    #[test]
    fn has_varied_biomes() {
        let g = WorldGen::new(7, Generator::Overworld);
        let set: std::collections::HashSet<u8> = (0..4000).map(|i| g.column(i * 37 % 9000, i * 91 % 9000).biome).collect();
        assert!(set.len() >= 6, "{set:?}");
    }
}
