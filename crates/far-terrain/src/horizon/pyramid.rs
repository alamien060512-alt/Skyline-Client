//! The stored cells, their files and how a column's change reaches every level.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::PathBuf,
};

use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};

use super::{BASE_LEVEL, TOP_LEVEL};
use crate::{
    ColumnPos, ColumnSummary, MaterialId, RegionPos, TileKey,
    config::{MAX_DISTANT_TILES, TILE_CELLS},
};

const MAGIC: &[u8; 8] = b"CNBRHZN\x01";
const CELL_BYTES: usize = 8;
const TILE_BYTES: usize = TILE_CELLS * TILE_CELLS * CELL_BYTES;
/// Region position and modification time.
const SEEN_BYTES: usize = 16;
const DIRECTORY: &str = "distant";
const SEEN_FILE: &str = "regions";

/// The height and look of the ground over one square.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Cell {
    /// Y of the top face.
    pub height: i16,
    pub biome: u16,
    pub material: MaterialId,
}

impl Cell {
    /// Nothing known, or nothing there.
    pub const UNKNOWN: Self = Self {
        height: i16::MIN,
        biome: 0,
        material: MaterialId::UNKNOWN,
    };

    pub fn is_known(self) -> bool {
        self.height != i16::MIN
    }

    /// The column's most common top, at the height a quarter of it reaches, so lone trees and
    /// towers do not lift it.
    pub fn of(summary: &ColumnSummary) -> Self {
        let mut looks = BTreeMap::<(u32, u16), usize>::new();
        let mut heights = Vec::with_capacity(crate::COLUMN_CELLS);
        for span in summary.cells().filter_map(<[_]>::first) {
            heights.push(span.max_y.saturating_add(1));
            *looks
                .entry((span.material.network_hash(), span.biome))
                .or_default() += 1;
        }
        let quarter = crate::COLUMN_CELLS / crate::config::SOLID_SHARE;
        if heights.len() < quarter {
            return Self::UNKNOWN;
        }
        heights.sort_unstable_by_key(|&height| std::cmp::Reverse(height));
        let ((material, biome), _) = looks
            .into_iter()
            .max_by_key(|(_, count)| *count)
            .expect("some cell has a span");
        Self {
            height: heights[quarter - 1],
            biome,
            material: MaterialId::from_network_hash(material),
        }
    }

    /// One cell for four: their middle height, with the look of the one nearest it. One known
    /// cell alone is not enough, or thin strips would widen at every level.
    fn over(children: [Self; 4]) -> Self {
        let mut known: Vec<Self> = children
            .into_iter()
            .filter(|cell| cell.is_known())
            .collect();
        if known.len() < 2 {
            return Self::UNKNOWN;
        }
        known.sort_by_key(|cell| cell.height);
        let (low, high) = (known[(known.len() - 1) / 2], known[known.len() / 2]);
        Self {
            height: low.height.midpoint(high.height),
            ..high
        }
    }

    fn write(self, bytes: &mut Vec<u8>) {
        bytes.extend_from_slice(&self.height.to_le_bytes());
        bytes.extend_from_slice(&self.biome.to_le_bytes());
        bytes.extend_from_slice(&self.material.network_hash().to_le_bytes());
    }

    fn read(bytes: &[u8; CELL_BYTES]) -> Self {
        let [a, b, c, d, material @ ..] = *bytes;
        Self {
            height: i16::from_le_bytes([a, b]),
            biome: u16::from_le_bytes([c, d]),
            material: MaterialId::from_network_hash(u32::from_le_bytes(material)),
        }
    }
}

type Cells = Box<[Cell]>;

/// One world's cells, read from disk as they are needed.
pub(super) struct Pyramid {
    directory: PathBuf,
    /// Tiles in memory; `None` for one the disk does not have.
    tiles: BTreeMap<TileKey, Option<Cells>>,
    unsaved: BTreeSet<TileKey>,
    /// When each region file read so far was written.
    seen: BTreeMap<RegionPos, u64>,
}

impl Pyramid {
    /// Opens the pyramid of the world cached in `world`.
    pub fn open(world: &std::path::Path) -> Self {
        let directory = world.join(DIRECTORY);
        let seen = read(&directory.join(SEEN_FILE))
            .map(|bytes| {
                bytes
                    .as_chunks::<SEEN_BYTES>()
                    .0
                    .iter()
                    .map(|entry| {
                        let [x, z] = [0, 4].map(|at| {
                            i32::from_le_bytes(entry[at..at + 4].try_into().expect("four bytes"))
                        });
                        let time = u64::from_le_bytes(entry[8..].try_into().expect("eight bytes"));
                        (RegionPos { x, z }, time)
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            directory,
            tiles: BTreeMap::new(),
            unsaved: BTreeSet::new(),
            seen,
        }
    }

    /// Whether the region file written at `time` still has to be read.
    pub fn is_new(&self, region: RegionPos, time: u64) -> bool {
        self.seen.get(&region) != Some(&time)
    }

    /// Takes a region file's columns in and returns the tiles that changed, at every level.
    pub fn admit(
        &mut self,
        region: RegionPos,
        time: u64,
        columns: impl IntoIterator<Item = (ColumnPos, Cell)>,
    ) -> BTreeSet<TileKey> {
        let mut tiles = BTreeSet::new();
        let mut changed: BTreeSet<[i32; 2]> = columns
            .into_iter()
            .filter(|&(pos, cell)| self.set(BASE_LEVEL, [pos.x, pos.z], cell, &mut tiles))
            .map(|(pos, _)| [pos.x >> 1, pos.z >> 1])
            .collect();
        for level in BASE_LEVEL + 1..=TOP_LEVEL {
            changed = std::mem::take(&mut changed)
                .into_iter()
                .filter(|&[x, z]| {
                    let children = [[0, 0], [1, 0], [0, 1], [1, 1]]
                        .map(|[dx, dz]| self.cell(level - 1, [x * 2 + dx, z * 2 + dz]));
                    self.set(level, [x, z], Cell::over(children), &mut tiles)
                })
                .map(|[x, z]| [x >> 1, z >> 1])
                .collect();
        }
        self.seen.insert(region, time);
        tiles
    }

    /// The cell at a level's own coordinates.
    pub fn cell(&mut self, level: u8, [x, z]: [i32; 2]) -> Cell {
        let (key, index) = place(level, [x, z]);
        self.tile(key).map_or(Cell::UNKNOWN, |cells| cells[index])
    }

    fn tile(&mut self, key: TileKey) -> Option<&Cells> {
        self.tiles
            .entry(key)
            .or_insert_with(|| {
                let bytes = read(&self.directory.join(file_name(key)))?;
                let cells = bytes.as_chunks::<CELL_BYTES>().0;
                (cells.len() == TILE_CELLS * TILE_CELLS)
                    .then(|| cells.iter().map(Cell::read).collect())
            })
            .as_ref()
    }

    /// Stores a cell and records its tile; false when it already was that.
    fn set(
        &mut self,
        level: u8,
        at: [i32; 2],
        cell: Cell,
        changed: &mut BTreeSet<TileKey>,
    ) -> bool {
        if self.cell(level, at) == cell {
            return false;
        }
        let (key, index) = place(level, at);
        let tile = self.tiles.entry(key).or_default();
        tile.get_or_insert_with(|| vec![Cell::UNKNOWN; TILE_CELLS * TILE_CELLS].into())[index] =
            cell;
        self.unsaved.insert(key);
        changed.insert(key);
        true
    }

    /// Writes what changed, the regions read last so an interrupted save reads them again, and
    /// drops the tiles in memory once there are too many.
    pub fn save(&mut self) -> std::io::Result<()> {
        if !self.unsaved.is_empty() {
            fs::create_dir_all(&self.directory)?;
            while let Some(key) = self.unsaved.first().copied() {
                if let Some(Some(cells)) = self.tiles.get(&key) {
                    let mut bytes = Vec::with_capacity(TILE_BYTES);
                    for cell in cells {
                        cell.write(&mut bytes);
                    }
                    write(&self.directory.join(file_name(key)), &bytes)?;
                }
                self.unsaved.remove(&key);
            }
            let mut bytes = Vec::with_capacity(self.seen.len() * SEEN_BYTES);
            for (region, time) in &self.seen {
                bytes.extend_from_slice(&region.x.to_le_bytes());
                bytes.extend_from_slice(&region.z.to_le_bytes());
                bytes.extend_from_slice(&time.to_le_bytes());
            }
            write(&self.directory.join(SEEN_FILE), &bytes)?;
        }
        if self.tiles.len() > MAX_DISTANT_TILES {
            self.tiles.clear();
        }
        Ok(())
    }
}

/// The tile holding a level's cell, and its index there.
fn place(level: u8, [x, z]: [i32; 2]) -> (TileKey, usize) {
    let side = TILE_CELLS as i32;
    (
        TileKey {
            level,
            x: x.div_euclid(side),
            z: z.div_euclid(side),
        },
        (z.rem_euclid(side) * side + x.rem_euclid(side)) as usize,
    )
}

fn file_name(key: TileKey) -> String {
    format!("{}.{}.{}.cells", key.level, key.x, key.z)
}

/// The contents of a file from [`write`]; `None` for a missing or damaged one.
fn read(path: &std::path::Path) -> Option<Vec<u8>> {
    let bytes = fs::read(path).ok()?;
    let (body, checksum) = bytes.split_last_chunk::<8>()?;
    if xxhash_rust::xxh64::xxh64(body, 0).to_le_bytes() != *checksum {
        return None;
    }
    let mut contents = Vec::new();
    DeflateDecoder::new(body.strip_prefix(MAGIC)?)
        .read_to_end(&mut contents)
        .ok()?;
    Some(contents)
}

/// Replaces a file with compressed, checksummed `contents`.
fn write(path: &std::path::Path, contents: &[u8]) -> std::io::Result<()> {
    let mut encoder = DeflateEncoder::new(MAGIC.to_vec(), Compression::fast());
    encoder.write_all(contents)?;
    let mut bytes = encoder.finish()?;
    let checksum = xxhash_rust::xxh64::xxh64(&bytes, 0);
    bytes.extend_from_slice(&checksum.to_le_bytes());
    crate::disk::write_atomic(path, &bytes)
}
