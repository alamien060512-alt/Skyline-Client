//! Chunk columns and the Bedrock sub-chunk codec (disk and network flavours).

use super::block::{BlockId, BlockRef, registry};
use super::nbt::{self, block_from_nbt, block_to_nbt};
use super::{MIN_Y, SECTIONS};
use anyhow::{Context, Result, bail, ensure};
use byteorder::{LittleEndian, ReadBytesExt};
use serde::{Deserialize, Serialize};
use std::io::{Cursor, Read};
use std::sync::Arc;

/// Block index inside a section, in Bedrock's XZY order.
pub fn idx(x: i32, y: i32, z: i32) -> usize {
    ((x << 8) | (z << 4) | y) as usize
}

#[derive(Clone)]
pub struct Section {
    pub palette: Vec<BlockId>,
    pub data: Box<[u16; 4096]>,
    /// Waterlogged cells (the second storage layer).
    pub water: Option<Box<[u64; 64]>>,
}

impl Section {
    pub fn filled(id: BlockId) -> Self {
        Self { palette: vec![id], data: Box::new([0; 4096]), water: None }
    }
    pub fn get(&self, i: usize) -> BlockId {
        self.palette[self.data[i] as usize]
    }
    pub fn set(&mut self, i: usize, id: BlockId) {
        let p = self.palette.iter().position(|b| *b == id).unwrap_or_else(|| {
            if self.palette.len() >= 4096 {
                self.compact();
            }
            self.palette.push(id);
            self.palette.len() - 1
        });
        self.data[i] = p as u16;
        if let Some(w) = &mut self.water {
            w[i / 64] &= !(1 << (i % 64));
        }
    }
    pub fn waterlogged(&self, i: usize) -> bool {
        self.water.as_ref().is_some_and(|w| w[i / 64] >> (i % 64) & 1 == 1)
    }
    /// Drops unused palette entries.
    fn compact(&mut self) {
        let mut map = vec![u16::MAX; self.palette.len()];
        let mut palette = Vec::new();
        for v in self.data.iter_mut() {
            let slot = &mut map[*v as usize];
            if *slot == u16::MAX {
                *slot = palette.len() as u16;
                palette.push(self.palette[*v as usize]);
            }
            *v = *slot;
        }
        self.palette = palette;
    }
    pub fn is_air(&self) -> bool {
        self.palette.iter().all(|b| *b == BlockId::AIR)
    }
}

#[derive(Clone)]
pub struct Chunk {
    pub x: i32,
    pub z: i32,
    pub sections: Vec<Option<Section>>,
    /// Biome id per column (`z * 16 + x`) at the surface.
    pub biomes: Box<[u8; 256]>,
    /// First Y above the highest non-air block per column.
    pub heightmap: Box<[i16; 256]>,
}

impl Chunk {
    pub fn empty(x: i32, z: i32) -> Self {
        Self { x, z, sections: vec![None; SECTIONS], biomes: Box::new([1; 256]), heightmap: Box::new([MIN_Y as i16; 256]) }
    }

    pub fn block(&self, x: i32, y: i32, z: i32) -> BlockId {
        let s = (y - MIN_Y) >> 4;
        match self.sections.get(s as usize) {
            Some(Some(sec)) => sec.get(idx(x, y & 15, z)),
            _ => BlockId::AIR,
        }
    }

    pub fn set_block(&mut self, x: i32, y: i32, z: i32, id: BlockId) {
        let Some(slot) = self.sections.get_mut(((y - MIN_Y) >> 4) as usize) else { return };
        if slot.is_none() && id == BlockId::AIR {
            return;
        }
        slot.get_or_insert_with(|| Section::filled(BlockId::AIR)).set(idx(x, y & 15, z), id);
        let h = &mut self.heightmap[(z * 16 + x) as usize];
        if id != BlockId::AIR {
            *h = (*h).max(y as i16 + 1);
        } else if i32::from(*h) == y + 1 {
            let mut top = y;
            while top > MIN_Y && self.block(x, top - 1, z) == BlockId::AIR {
                top -= 1;
            }
            self.heightmap[(z * 16 + x) as usize] = top as i16;
        }
    }

    pub fn rebuild_heightmap(&mut self) {
        for z in 0..16 {
            for x in 0..16 {
                let mut top = MIN_Y;
                'column: for (si, s) in self.sections.iter().enumerate().rev() {
                    let Some(s) = s else { continue };
                    for y in (0..16).rev() {
                        if s.get(idx(x, y, z)) != BlockId::AIR {
                            top = MIN_Y + si as i32 * 16 + y + 1;
                            break 'column;
                        }
                    }
                }
                self.heightmap[(z * 16 + x) as usize] = top as i16;
            }
        }
    }
}

/// Which palette encoding a sub-chunk uses.
#[derive(Clone, Copy)]
pub enum Wire {
    /// NBT block states (LevelDB).
    Disk,
    /// Zig-zag runtime IDs; the flag tells whether they are FNV hashes.
    Network { hashed: bool },
}

fn zigzag(cur: &mut Cursor<&[u8]>) -> Result<i32> {
    let mut v = 0u32;
    for shift in (0..35).step_by(7) {
        let b = cur.read_u8()?;
        v |= u32::from(b & 0x7f).wrapping_shl(shift);
        if b & 0x80 == 0 {
            return Ok((v >> 1) as i32 ^ -((v & 1) as i32));
        }
    }
    bail!("varint is too long")
}

/// Unpacks a paletted storage's index words.
fn read_indices(cur: &mut Cursor<&[u8]>, bits: u8) -> Result<Box<[u16; 4096]>> {
    let mut out = Box::new([0u16; 4096]);
    if bits == 0 {
        return Ok(out);
    }
    ensure!(matches!(bits, 1..=6 | 8 | 16), "invalid palette width {bits}");
    let per = 32 / usize::from(bits);
    let mask = (1u32 << bits) - 1;
    for chunk in out.chunks_mut(per) {
        let word = cur.read_u32::<LittleEndian>()?;
        for (i, v) in chunk.iter_mut().enumerate() {
            *v = (word >> (i * usize::from(bits)) & mask) as u16;
        }
    }
    Ok(out)
}

fn read_count(cur: &mut Cursor<&[u8]>, bits: u8, network: bool) -> Result<usize> {
    let n = if network {
        if bits == 0 { 1 } else { zigzag(cur)? }
    } else if bits == 0 {
        1
    } else {
        cur.read_i32::<LittleEndian>()?
    };
    ensure!((1..=4096).contains(&n), "invalid palette size {n}");
    Ok(n as usize)
}

fn read_storage(cur: &mut Cursor<&[u8]>, wire: Wire) -> Result<(Vec<BlockId>, Box<[u16; 4096]>)> {
    let bits = cur.read_u8()? >> 1;
    let mut data = read_indices(cur, bits)?;
    let count = read_count(cur, bits, matches!(wire, Wire::Network { .. }))?;
    let mut palette = Vec::with_capacity(count);
    for _ in 0..count {
        palette.push(match wire {
            Wire::Disk => {
                let v = nbt::read_le(cur)?;
                block_from_nbt(&v).context("palette entry has no name")?.id()
            }
            Wire::Network { hashed } => {
                let raw = zigzag(cur)? as u32;
                registry().from_network(raw, hashed).unwrap_or(BlockId::AIR)
            }
        });
    }
    for v in data.iter_mut() {
        if usize::from(*v) >= palette.len() {
            *v = 0;
        }
    }
    Ok((palette, data))
}

/// Decodes one sub-chunk. Returns the section and its explicit Y index when present (v9).
pub fn read_subchunk(cur: &mut Cursor<&[u8]>, wire: Wire) -> Result<(Section, Option<i8>)> {
    let version = cur.read_u8()?;
    let (layers, y) = match version {
        1 => (1, None),
        8 => (cur.read_u8()?, None),
        9 => {
            let n = cur.read_u8()?;
            (n, Some(cur.read_i8()?))
        }
        v => bail!("sub-chunk version {v} is not supported (open the world in Minecraft once to upgrade it)"),
    };
    let mut section = Section::filled(BlockId::AIR);
    for layer in 0..layers {
        let (palette, data) = read_storage(cur, wire)?;
        match layer {
            0 => (section.palette, section.data) = (palette, data),
            1 => {
                let wet: Vec<bool> = {
                    let reg = registry();
                    palette.iter().map(|b| reg.def(*b).name.ends_with("water")).collect()
                };
                if wet.iter().any(|w| *w) {
                    let mut bits = Box::new([0u64; 64]);
                    for (i, v) in data.iter().enumerate() {
                        if wet[usize::from(*v)] {
                            bits[i / 64] |= 1 << (i % 64);
                        }
                    }
                    section.water = Some(bits);
                }
            }
            _ => {}
        }
    }
    Ok((section, y))
}

fn write_storage(out: &mut Vec<u8>, palette: &[BlockRef], data: &[u16; 4096]) -> Result<()> {
    let bits = [1u8, 2, 3, 4, 5, 6, 8, 16].into_iter().find(|b| palette.len() <= 1 << b).unwrap_or(16);
    out.push(bits << 1);
    let per = 32 / usize::from(bits);
    for chunk in data.chunks(per) {
        let word = chunk.iter().enumerate().fold(0u32, |w, (i, v)| w | u32::from(*v) << (i * usize::from(bits)));
        out.extend(word.to_le_bytes());
    }
    out.extend((palette.len() as i32).to_le_bytes());
    for b in palette {
        out.extend(nbt::write_le(&block_to_nbt(b))?);
    }
    Ok(())
}

/// Encodes a version-9 sub-chunk for LevelDB.
pub fn write_subchunk_disk(section: &Section, y: i8) -> Result<Vec<u8>> {
    let mut s = section.clone();
    s.compact();
    let mut out = vec![9, if s.water.is_some() { 2 } else { 1 }, y as u8];
    let palette: Vec<BlockRef> = {
        let reg = registry();
        s.palette.iter().map(|b| reg.def(*b).to_ref()).collect()
    };
    write_storage(&mut out, &palette, &s.data)?;
    if let Some(w) = &s.water {
        let mut data = [0u16; 4096];
        for (i, v) in data.iter_mut().enumerate() {
            *v = (w[i / 64] >> (i % 64) & 1) as u16;
        }
        let reg = registry();
        let entry = |n: &str| BlockRef { name: n.into(), states: reg.default_states(n) };
        write_storage(&mut out, &[entry("minecraft:air"), entry("minecraft:water")], &data)?;
    }
    Ok(out)
}

/// Reads per-section biome storages and keeps the biome at each column's surface.
pub fn read_biomes(cur: &mut Cursor<&[u8]>, network: bool, chunk: &mut Chunk) -> Result<()> {
    let mut sections: Vec<Box<[u8; 4096]>> = Vec::new();
    for _ in 0..SECTIONS {
        let Ok(header) = cur.read_u8() else { break };
        if header == 0xff {
            match sections.last() {
                Some(prev) => sections.push(prev.clone()),
                None => bail!("first biome section cannot repeat"),
            }
            continue;
        }
        let bits = header >> 1;
        let data = read_indices(cur, bits)?;
        let count = read_count(cur, bits, network)?;
        let mut palette = Vec::with_capacity(count);
        for _ in 0..count {
            palette.push(if network { zigzag(cur)? } else { cur.read_i32::<LittleEndian>()? } as u8);
        }
        let mut out = Box::new([0u8; 4096]);
        for (o, v) in out.iter_mut().zip(data.iter()) {
            *o = palette.get(usize::from(*v)).copied().unwrap_or(0);
        }
        sections.push(out);
    }
    if sections.is_empty() {
        return Ok(());
    }
    for z in 0..16 {
        for x in 0..16 {
            let y = i32::from(chunk.heightmap[(z * 16 + x) as usize]).clamp(MIN_Y, MIN_Y + SECTIONS as i32 * 16 - 1);
            let s = (((y - MIN_Y) >> 4) as usize).min(sections.len() - 1);
            chunk.biomes[(z * 16 + x) as usize] = sections[s][idx(x, y & 15, z)];
        }
    }
    Ok(())
}

/// `Data3D` record: height map plus one repeated biome storage.
pub fn write_data3d(chunk: &Chunk) -> Vec<u8> {
    let mut out = Vec::with_capacity(4096);
    for h in chunk.heightmap.iter() {
        out.extend((h - MIN_Y as i16).to_le_bytes());
    }
    let mut palette: Vec<u8> = chunk.biomes.to_vec();
    palette.sort_unstable();
    palette.dedup();
    let bits = [1u8, 2, 3, 4, 5, 6, 8].into_iter().find(|b| palette.len() <= 1 << b).unwrap_or(8);
    out.push(bits << 1 | 1);
    let mut data = vec![0u16; 4096];
    for (i, v) in data.iter_mut().enumerate() {
        let (x, z) = (i >> 8, i >> 4 & 15);
        *v = palette.binary_search(&chunk.biomes[z * 16 + x]).unwrap_or(0) as u16;
    }
    for c in data.chunks(32 / usize::from(bits)) {
        let word = c.iter().enumerate().fold(0u32, |w, (i, v)| w | u32::from(*v) << (i * usize::from(bits)));
        out.extend(word.to_le_bytes());
    }
    out.extend((palette.len() as i32).to_le_bytes());
    for p in palette {
        out.extend(i32::from(p).to_le_bytes());
    }
    out.extend(std::iter::repeat_n(0xff, SECTIONS - 1));
    out
}

/// Decodes the payload of a `LevelChunk` packet that carries its sub-chunks inline.
pub fn read_level_chunk(x: i32, z: i32, count: usize, payload: &[u8], hashed: bool, first_section: i32) -> Result<Chunk> {
    let mut chunk = Chunk::empty(x, z);
    let mut cur = Cursor::new(payload);
    for i in 0..count.min(64) {
        let (section, y) = read_subchunk(&mut cur, Wire::Network { hashed })?;
        let abs = y.map_or(first_section + i as i32, i32::from);
        if let Some(slot) = chunk.sections.get_mut((abs - (MIN_Y >> 4)) as usize) {
            *slot = Some(section);
        }
    }
    chunk.rebuild_heightmap();
    if let Err(e) = read_biomes(&mut cur, true, &mut chunk) {
        log::debug!("chunk {x},{z}: biomes skipped: {e}");
    }
    Ok(chunk)
}

// ---- Portable serde form (replays, LOD cache, IPC): block names instead of session-local IDs. ----

#[derive(Serialize, Deserialize)]
pub struct PortableSection {
    palette: Vec<BlockRef>,
    data: Vec<u16>,
    water: Option<Vec<u64>>,
}

impl Serialize for Section {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let reg = registry();
        PortableSection {
            palette: self.palette.iter().map(|b| reg.def(*b).to_ref()).collect(),
            data: self.data.to_vec(),
            water: self.water.as_ref().map(|w| w.to_vec()),
        }
        .serialize(s)
    }
}
impl<'de> Deserialize<'de> for Section {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let p = PortableSection::deserialize(d)?;
        let data: Box<[u16; 4096]> = p.data.try_into().map_err(|_| D::Error::custom("section must have 4096 cells"))?;
        if p.palette.is_empty() || data.iter().any(|v| usize::from(*v) >= p.palette.len()) {
            return Err(D::Error::custom("section index outside its palette"));
        }
        let water = match p.water {
            Some(w) => Some(w.try_into().map_err(|_| D::Error::custom("water mask must have 64 words"))?),
            None => None,
        };
        Ok(Self { palette: p.palette.iter().map(BlockRef::id).collect(), data, water })
    }
}

#[derive(Serialize, Deserialize)]
struct PortableChunk(i32, i32, Vec<Option<Section>>, Vec<u8>);

impl Serialize for Chunk {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        PortableChunk(self.x, self.z, self.sections.clone(), self.biomes.to_vec()).serialize(s)
    }
}
impl<'de> Deserialize<'de> for Chunk {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let PortableChunk(x, z, sections, biomes) = PortableChunk::deserialize(d)?;
        if sections.len() != SECTIONS {
            return Err(D::Error::custom("wrong section count"));
        }
        let biomes = biomes.try_into().map_err(|_| D::Error::custom("wrong biome count"))?;
        let mut c = Self { sections, biomes, ..Self::empty(x, z) };
        c.rebuild_heightmap();
        Ok(c)
    }
}

pub type SharedChunk = Arc<Chunk>;

/// Reads exactly the rest of a cursor; used by callers that hand over trailing block entities.
pub fn remaining(cur: &mut Cursor<&[u8]>) -> Vec<u8> {
    let mut out = Vec::new();
    let _ = cur.read_to_end(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::block::registry_mut;

    #[test]
    fn disk_round_trip() {
        let mut s = Section::filled(BlockId::AIR);
        let ids: Vec<BlockId> = ["stone", "dirt", "oak_log", "sand", "glass"].iter().map(|n| registry_mut().intern_name(n)).collect();
        for i in 0..4096 {
            if i % 3 != 0 {
                s.set(i, ids[i % ids.len()]);
            }
        }
        let mut w = Box::new([0u64; 64]);
        w[3] = 0xff;
        s.water = Some(w);
        let bytes = write_subchunk_disk(&s, -4).unwrap();
        let (back, y) = read_subchunk(&mut Cursor::new(&bytes), Wire::Disk).unwrap();
        assert_eq!(y, Some(-4));
        assert!((0..4096).all(|i| back.get(i) == s.get(i)));
        assert!(back.waterlogged(3 * 64) && !back.waterlogged(0));
    }

    #[test]
    fn network_single_value_storage() {
        let stone = registry_mut().intern_name("stone");
        let hash = registry().def(stone).hash as i32;
        let mut raw = vec![9, 1, 2, 1]; // v9, one layer, y=2, 0 bits + runtime flag
        let mut z = ((hash << 1) ^ (hash >> 31)) as u32;
        while z >= 0x80 {
            raw.push(z as u8 | 0x80);
            z >>= 7;
        }
        raw.push(z as u8);
        let (s, y) = read_subchunk(&mut Cursor::new(&raw), Wire::Network { hashed: true }).unwrap();
        assert_eq!((s.get(77), y), (stone, Some(2)));
    }

    #[test]
    fn portable_and_biomes() {
        let mut c = Chunk::empty(3, -2);
        c.set_block(1, 70, 2, registry_mut().intern_name("stone"));
        c.biomes[5] = 4;
        let bytes = postcard::to_stdvec(&c).unwrap();
        let back: Chunk = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(back.heightmap[2 * 16 + 1], 71);
        assert_eq!(back.block(1, 70, 2), c.block(1, 70, 2));
        let d3 = write_data3d(&c);
        let mut fresh = Chunk::empty(3, -2);
        read_biomes(&mut Cursor::new(&d3[512..]), false, &mut fresh).unwrap();
        assert_eq!(fresh.biomes, c.biomes);
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(read_subchunk(&mut Cursor::new(&[9, 1, 0, 0x20, 1, 2]), Wire::Disk).is_err());
        assert!(read_subchunk(&mut Cursor::new(&[77]), Wire::Disk).is_err());
    }
}
