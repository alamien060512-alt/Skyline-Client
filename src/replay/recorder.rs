//! `.mcreplay` files: a fixed-size JSON header followed by a zstd stream of
//! length-prefixed postcard records. Encoding happens on its own thread.

use crate::storage::paths::{sanitize, timestamp};
use crate::world::ClientWorld;
use crate::world::events::WorldEvent;
use anyhow::{Context, Result, bail, ensure};
use crossbeam_channel::{Sender, unbounded};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

const MAGIC: &[u8; 8] = b"MCREPLY1";
const HEADER: usize = 1024;
const MAX_RECORD: u32 = 64 << 20;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Header {
    pub name: String,
    pub source: String,
    pub recorded_at: String,
    pub player: String,
    /// Length in ticks; 0 if the client stopped before finishing the file.
    pub ticks: u32,
}

#[derive(Serialize, Deserialize)]
struct Record {
    tick: u32,
    event: WorldEvent,
}

enum Msg {
    Event(u32, WorldEvent),
    Finish(u32),
}

pub struct Recorder {
    tx: Sender<Msg>,
    worker: Option<JoinHandle<Result<()>>>,
    pub path: PathBuf,
    pub tick: u32,
}

fn write_header(f: &mut File, h: &Header) -> Result<()> {
    let mut json = serde_json::to_vec(h)?;
    ensure!(json.len() <= HEADER, "replay name is too long");
    json.resize(HEADER, b' ');
    f.seek(SeekFrom::Start(0))?;
    f.write_all(MAGIC)?;
    f.write_all(&json)?;
    Ok(())
}

impl Recorder {
    /// Starts recording, beginning with a snapshot of everything already loaded.
    pub fn start(dir: &Path, world: &ClientWorld, source: &str, player: &str) -> Result<Self> {
        let short = |s: &str| s.chars().take(80).collect::<String>();
        let name = format!("{} {}", sanitize(&short(source)), timestamp());
        let path = dir.join(format!("{name}.mcreplay"));
        let mut header = Header { name, source: short(source), recorded_at: timestamp(), player: short(player), ticks: 0 };
        let mut file = File::create(&path)?;
        write_header(&mut file, &header)?;
        let (tx, rx) = unbounded::<Msg>();
        let worker = std::thread::Builder::new().name("replay-writer".into()).spawn(move || -> Result<()> {
            let mut out = zstd::Encoder::new(BufWriter::new(file), 3)?;
            let mut end = 0;
            for msg in rx {
                match msg {
                    Msg::Event(tick, event) => {
                        end = tick;
                        let bytes = postcard::to_stdvec(&Record { tick, event })?;
                        out.write_all(&(bytes.len() as u32).to_le_bytes())?;
                        out.write_all(&bytes)?;
                    }
                    Msg::Finish(tick) => {
                        end = tick;
                        break;
                    }
                }
            }
            let mut file = out.finish()?.into_inner().map_err(|e| e.into_error())?;
            header.ticks = end.max(1);
            write_header(&mut file, &header)?;
            file.sync_all()?;
            Ok(())
        })?;
        let r = Self { tx, worker: Some(worker), path, tick: 0 };
        for e in snapshot(world) {
            r.record(&e);
        }
        Ok(r)
    }

    pub fn record(&self, event: &WorldEvent) {
        let _ = self.tx.send(Msg::Event(self.tick, event.clone()));
    }

    pub fn finish(mut self) -> Result<PathBuf> {
        let _ = self.tx.send(Msg::Finish(self.tick));
        match self.worker.take().map(JoinHandle::join) {
            Some(Ok(r)) => r?,
            _ => bail!("the replay writer crashed"),
        }
        Ok(self.path.clone())
    }
}

/// Events that rebuild `world` from nothing.
pub fn snapshot(world: &ClientWorld) -> Vec<WorldEvent> {
    let mut out = vec![WorldEvent::Reset { dimension: world.dimension, seed: world.seed, time: world.time }];
    for (uuid, name) in &world.players {
        let skin = world.skins.get(uuid).map(|s| crate::world::events::SkinData {
            width: s.width,
            height: s.height,
            rgba: s.rgba.to_vec(),
            slim: s.slim,
            cape: s.cape.as_ref().map(|(w, h, d)| (*w, *h, d.to_vec())),
        });
        out.push(WorldEvent::PlayerInfo { uuid: *uuid, name: name.clone(), skin });
    }
    out.extend(world.chunks.values().map(|c| WorldEvent::Chunk(c.clone())));
    out.extend(world.entities.values().map(|e| WorldEvent::EntitySpawn(e.state.clone())));
    out.push(WorldEvent::Weather { rain: world.rain });
    out
}

pub fn read_header(path: &Path) -> Result<Header> {
    let mut buf = [0u8; 8 + HEADER];
    File::open(path)?.read_exact(&mut buf).context("not a replay file")?;
    ensure!(&buf[..8] == MAGIC, "not a replay file");
    Ok(serde_json::from_slice(&buf[8..])?)
}

pub struct Replay {
    pub header: Header,
    pub events: Vec<(u32, WorldEvent)>,
}

/// Loads a replay. A file cut short by a crash plays up to its last complete record.
pub fn load(path: &Path) -> Result<Replay> {
    let mut header = read_header(path)?;
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start((8 + HEADER) as u64))?;
    let mut input = BufReader::new(zstd::Decoder::new(file)?);
    let mut events = Vec::new();
    let mut buf = Vec::new();
    loop {
        let mut len = [0u8; 4];
        if input.read_exact(&mut len).is_err() {
            break;
        }
        let len = u32::from_le_bytes(len);
        ensure!(len <= MAX_RECORD, "corrupt replay record");
        buf.clear();
        if (&mut input).take(len.into()).read_to_end(&mut buf).is_err() || buf.len() < len as usize {
            log::warn!("{} is truncated", path.display());
            break;
        }
        let r: Record = postcard::from_bytes(&buf).context("corrupt replay record (or recorded by another version)")?;
        events.push((r.tick, r.event));
    }
    ensure!(!events.is_empty(), "the replay is empty");
    if header.ticks == 0 {
        header.ticks = events.last().map_or(1, |e| e.0.max(1));
    }
    Ok(Replay { header, events })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::world::block::registry_mut;
    use crate::world::chunk::Chunk;
    use crate::world::events::EntityState;
    use glam::{DVec3, IVec3};
    use std::sync::Arc;

    pub fn sample(dir: &Path) -> PathBuf {
        let mut w = ClientWorld::default();
        w.apply(&WorldEvent::Chunk(Arc::new(Chunk::empty(0, 0))));
        let mut r = Recorder::start(dir, &w, "test/../world", "Ada").unwrap();
        r.record(&WorldEvent::EntitySpawn(EntityState {
            id: 7,
            kind: "minecraft:pig".into(),
            uuid: None,
            name: String::new(),
            pos: DVec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            head_yaw: 0.0,
        }));
        let stone = {
            let mut g = registry_mut();
            let id = g.intern_name("stone");
            g.def(id).to_ref()
        };
        for t in 1..=100 {
            r.tick = t;
            r.record(&WorldEvent::EntityMove { id: 7, pos: DVec3::X * f64::from(t), yaw: 0.0, pitch: 0.0, head_yaw: 0.0, on_ground: true });
            if t == 50 {
                r.record(&WorldEvent::Block { pos: IVec3::new(1, 2, 3), block: stone.clone() });
            }
        }
        r.finish().unwrap()
    }

    #[test]
    fn record_and_load() {
        let dir = tempfile::tempdir().unwrap();
        let p = sample(dir.path());
        assert_eq!(read_header(&p).unwrap().ticks, 100);
        let r = load(&p).unwrap();
        assert_eq!(r.events.last().unwrap().0, 100);
        // Truncated files still load.
        let bytes = std::fs::read(&p).unwrap();
        let cut = dir.path().join("cut.mcreplay");
        std::fs::write(&cut, &bytes[..bytes.len() - 20]).unwrap();
        let _ = load(&cut); // must not panic
        std::fs::write(&cut, b"junk").unwrap();
        assert!(load(&cut).is_err());
    }
}
