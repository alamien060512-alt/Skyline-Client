//! Bedrock world folders: `level.dat` and the LevelDB chunk store.

use super::chunk::{self, Chunk, Wire};
use super::nbt::{self, Value, ValueExt, compound};
use super::worldgen::Generator;
use super::{MIN_Y, SECTIONS};
use crate::storage::paths::{sanitize, write_atomic};
use anyhow::{Context, Result, ensure};
use rusty_leveldb::{Compressor, CompressorList, DB, LdbIterator, Options, Status, StatusCode, WriteBatch};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Mojang's LevelDB fork stores blocks with zlib (id 2) or raw deflate (id 4).
struct Deflate {
    raw: bool,
}

const MAX_BLOCK: u64 = 256 << 20;

impl Compressor for Deflate {
    fn encode(&self, block: Vec<u8>) -> rusty_leveldb::Result<Vec<u8>> {
        let level = flate2::Compression::fast();
        let run = || -> std::io::Result<Vec<u8>> {
            if self.raw {
                let mut e = flate2::write::DeflateEncoder::new(Vec::new(), level);
                e.write_all(&block)?;
                e.finish()
            } else {
                let mut e = flate2::write::ZlibEncoder::new(Vec::new(), level);
                e.write_all(&block)?;
                e.finish()
            }
        };
        run().map_err(|e| Status::new(StatusCode::CompressionError, &e.to_string()))
    }
    fn decode(&self, block: Vec<u8>) -> rusty_leveldb::Result<Vec<u8>> {
        let mut out = Vec::with_capacity(block.len() * 4);
        let r = if self.raw {
            flate2::read::DeflateDecoder::new(block.as_slice()).take(MAX_BLOCK).read_to_end(&mut out)
        } else {
            flate2::read::ZlibDecoder::new(block.as_slice()).take(MAX_BLOCK).read_to_end(&mut out)
        };
        r.map(|_| out).map_err(|e| Status::new(StatusCode::CompressionError, &e.to_string()))
    }
}

fn options(create: bool) -> Options {
    let mut list = CompressorList::default();
    list.set_with_id(2, Deflate { raw: false });
    list.set_with_id(4, Deflate { raw: true });
    Options {
        create_if_missing: create,
        compressor: 4,
        compressor_list: Rc::new(list),
        write_buffer_size: 4 << 20,
        block_size: 160 << 10,
        ..Options::default()
    }
}

const TAG_DATA3D: u8 = 0x2b;
const TAG_VERSION: u8 = 0x2c;
const TAG_SUBCHUNK: u8 = 0x2f;
const TAG_FINALIZED: u8 = 0x36;
const CHUNK_VERSION: u8 = 41;

fn key(x: i32, z: i32, dim: i32, tag: u8, sub: Option<i8>) -> Vec<u8> {
    let mut k = Vec::with_capacity(14);
    k.extend(x.to_le_bytes());
    k.extend(z.to_le_bytes());
    if dim != 0 {
        k.extend(dim.to_le_bytes());
    }
    k.push(tag);
    k.extend(sub.map(|s| s as u8));
    k
}

/// An open world. `DB` is not `Send`; keep it on the thread that opened it.
pub struct WorldDb {
    db: DB,
}

impl WorldDb {
    pub fn open(world: &Path, create: bool) -> Result<Self> {
        let dir = world.join("db");
        if create {
            std::fs::create_dir_all(&dir)?;
        }
        ensure!(create || dir.is_dir(), "{} has no db folder", world.display());
        let db = DB::open(&dir, options(create)).map_err(|e| anyhow::anyhow!("cannot open {}: {e}", dir.display()))?;
        Ok(Self { db })
    }

    pub fn load_chunk(&mut self, x: i32, z: i32, dim: i32) -> Result<Option<Chunk>> {
        let version = self.db.get(&key(x, z, dim, TAG_VERSION, None)).or_else(|| self.db.get(&key(x, z, dim, 0x76, None)));
        if version.is_none() {
            return Ok(None);
        }
        let mut chunk = Chunk::empty(x, z);
        for i in 0..SECTIONS {
            let y = (MIN_Y >> 4) as i8 + i as i8;
            if let Some(bytes) = self.db.get(&key(x, z, dim, TAG_SUBCHUNK, Some(y))) {
                let (section, _) = chunk::read_subchunk(&mut Cursor::new(&bytes[..]), Wire::Disk)
                    .with_context(|| format!("chunk {x},{z} section {y}"))?;
                chunk.sections[i] = Some(section);
            }
        }
        chunk.rebuild_heightmap();
        if let Some(d) = self.db.get(&key(x, z, dim, TAG_DATA3D, None))
            && d.len() > 512
            && let Err(e) = chunk::read_biomes(&mut Cursor::new(&d[512..]), false, &mut chunk)
        {
            log::warn!("chunk {x},{z}: biomes unreadable: {e}");
        }
        Ok(Some(chunk))
    }

    /// Writes only `sections` (bit per section); entities and block entities stay untouched.
    pub fn save_sections(&mut self, chunk: &Chunk, dim: i32, sections: u32, new: bool) -> Result<()> {
        let mut batch = WriteBatch::default();
        for (i, s) in chunk.sections.iter().enumerate() {
            if sections >> i & 1 == 0 {
                continue;
            }
            let y = (MIN_Y >> 4) as i8 + i as i8;
            let k = key(chunk.x, chunk.z, dim, TAG_SUBCHUNK, Some(y));
            match s {
                Some(s) => batch.put(&k, &chunk::write_subchunk_disk(s, y)?),
                None => batch.delete(&k),
            }
        }
        if new {
            batch.put(&key(chunk.x, chunk.z, dim, TAG_VERSION, None), &[CHUNK_VERSION]);
            batch.put(&key(chunk.x, chunk.z, dim, TAG_FINALIZED, None), &2i32.to_le_bytes());
            batch.put(&key(chunk.x, chunk.z, dim, TAG_DATA3D, None), &chunk::write_data3d(chunk));
        }
        self.db.write(batch, false).map_err(|e| anyhow::anyhow!("chunk save failed: {e}"))
    }

    pub fn flush(&mut self) -> Result<()> {
        self.db.flush().map_err(|e| anyhow::anyhow!("flush failed: {e}"))
    }

    pub fn close(mut self) -> Result<()> {
        self.db.close().map_err(|e| anyhow::anyhow!("close failed: {e}"))
    }

    pub fn key_count(&mut self) -> usize {
        let Ok(mut it) = self.db.new_iter() else { return 0 };
        let mut n = 0;
        while it.advance() {
            n += 1;
        }
        n
    }
}

#[derive(Clone, Debug)]
pub struct WorldInfo {
    pub dir: PathBuf,
    pub name: String,
    pub seed: i64,
    pub creative: bool,
    pub time: i64,
    pub spawn: [i32; 3],
    pub last_played: i64,
    /// Which terrain to generate for missing chunks.
    pub generator: Generator,
    pub icon: Option<PathBuf>,
}

pub fn read_level_dat(world: &Path) -> Result<Value> {
    let bytes = std::fs::read(world.join("level.dat")).context("level.dat")?;
    ensure!(bytes.len() > 8, "level.dat is truncated");
    nbt::read_le(&mut Cursor::new(&bytes[8..]))
}

fn write_level_dat(world: &Path, v: &Value) -> Result<()> {
    let body = nbt::write_le(v)?;
    let mut out = Vec::with_capacity(body.len() + 8);
    out.extend(10i32.to_le_bytes());
    out.extend((body.len() as i32).to_le_bytes());
    out.extend(body);
    write_atomic(&world.join("level.dat"), &out)?;
    Ok(())
}

pub fn world_info(dir: &Path) -> Result<WorldInfo> {
    let v = read_level_dat(dir)?;
    let name = std::fs::read_to_string(dir.join("levelname.txt"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| v.text_at("LevelName").map(str::to_string))
        .unwrap_or_else(|| "World".into());
    let int = |k: &str| v.int_at(k).unwrap_or(0);
    Ok(WorldInfo {
        dir: dir.to_path_buf(),
        name,
        seed: int("RandomSeed"),
        creative: int("GameType") == 1,
        time: int("Time"),
        spawn: [int("SpawnX") as i32, int("SpawnY") as i32, int("SpawnZ") as i32],
        last_played: int("LastPlayed"),
        generator: match v.text_at("RustBedrockGenerator") {
            Some("overworld") => Generator::Overworld,
            Some("flat") => Generator::Flat,
            _ => Generator::None,
        },
        icon: Some(dir.join("world_icon.jpeg")).filter(|p| p.is_file()),
    })
}

/// Newest first; unreadable folders are skipped with a log line.
pub fn list_worlds(root: &Path) -> Vec<WorldInfo> {
    let mut out: Vec<WorldInfo> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("level.dat").is_file())
        .filter_map(|e| world_info(&e.path()).map_err(|err| log::warn!("skipping world {}: {err:#}", e.path().display())).ok())
        .collect();
    out.sort_by_key(|w| std::cmp::Reverse(w.last_played));
    out
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

pub fn create_world(root: &Path, name: &str, seed: i64, creative: bool, generator: Generator) -> Result<WorldInfo> {
    let base = sanitize(name);
    let dir = (0..)
        .map(|i| if i == 0 { root.join(&base) } else { root.join(format!("{base} ({i})")) })
        .find(|p| !p.exists())
        .expect("unbounded range");
    std::fs::create_dir_all(dir.join("db"))?;
    std::fs::write(dir.join("levelname.txt"), name)?;
    let spawn = super::worldgen::WorldGen::new(seed as u64, generator).spawn();
    let version = || Value::List([1, 26, 60, 0, 0].map(Value::Int).to_vec());
    let level = compound([
        ("LevelName", Value::String(name.into())),
        ("RandomSeed", Value::Long(seed)),
        ("GameType", Value::Int(i32::from(creative))),
        ("Generator", Value::Int(if generator == Generator::Flat { 2 } else { 1 })),
        ("Difficulty", Value::Int(1)),
        ("Time", Value::Long(1000)),
        ("LastPlayed", Value::Long(now())),
        ("SpawnX", Value::Int(spawn.0)),
        ("SpawnY", Value::Int(spawn.1)),
        ("SpawnZ", Value::Int(spawn.2)),
        ("StorageVersion", Value::Int(10)),
        ("NetworkVersion", Value::Int(bedrock_protocol::PROTOCOL_VERSION)),
        ("Platform", Value::Int(2)),
        ("commandsEnabled", Value::Byte(1)),
        ("dodaylightcycle", Value::Byte(1)),
        ("spawnMobs", Value::Byte(1)),
        ("lastOpenedWithVersion", version()),
        ("MinimumCompatibleClientVersion", version()),
        (
            "FlatWorldLayers",
            Value::String(
                r#"{"biome_id":1,"block_layers":[{"block_name":"minecraft:bedrock","count":1},{"block_name":"minecraft:dirt","count":2},{"block_name":"minecraft:grass_block","count":1}],"encoding_version":6,"structure_options":null,"world_version":"version.post_1_18"}"#.into(),
            ),
        ),
        ("RustBedrockGenerator", Value::String(if generator == Generator::Flat { "flat" } else { "overworld" }.into())),
    ]);
    write_level_dat(&dir, &level)?;
    WorldDb::open(&dir, true)?.close()?;
    world_info(&dir)
}

/// Updates time, last-played and mode without disturbing any other `level.dat` field.
pub fn touch_world(info: &WorldInfo, time: i64) -> Result<()> {
    let mut v = read_level_dat(&info.dir)?;
    if let Value::Compound(m) = &mut v {
        m.insert("Time".into(), Value::Long(time));
        m.insert("LastPlayed".into(), Value::Long(now()));
    }
    let _ = std::fs::copy(info.dir.join("level.dat"), info.dir.join("level.dat_old"));
    write_level_dat(&info.dir, &v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::block::{BlockId, registry_mut};
    use crate::world::worldgen::WorldGen;

    #[test]
    fn world_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let info = create_world(dir.path(), "My: World", 99, true, Generator::Overworld).unwrap();
        assert_eq!((info.name.as_str(), info.seed, info.creative), ("My: World", 99, true));
        let g = WorldGen::new(99, Generator::Overworld);
        let mut c = g.generate(2, -7);
        let gold = registry_mut().intern_name("gold_block");
        c.set_block(4, 200, 9, gold);
        {
            let mut db = WorldDb::open(&info.dir, false).unwrap();
            assert!(db.load_chunk(2, -7, 0).unwrap().is_none());
            db.save_sections(&c, 0, u32::MAX, true).unwrap();
            db.close().unwrap();
        }
        let mut db = WorldDb::open(&info.dir, false).unwrap();
        let back = db.load_chunk(2, -7, 0).unwrap().unwrap();
        assert_eq!(back.block(4, 200, 9), gold);
        assert_eq!(back.biomes, c.biomes);
        for y in MIN_Y..120 {
            assert_eq!(back.block(8, y, 8), c.block(8, y, 8), "y={y}");
        }
        assert_ne!(back.block(0, MIN_Y, 0), BlockId::AIR);
        assert!(db.key_count() > 4);
        touch_world(&info, 5555).unwrap();
        assert_eq!(world_info(&info.dir).unwrap().time, 5555);
        assert_eq!(list_worlds(dir.path()).len(), 1);
    }
}
