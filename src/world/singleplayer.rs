//! Local worlds: chunk streaming, saving, block interaction and simple passive mobs.

use super::block::{BlockId, registry, registry_mut};
use super::chunk::Chunk;
use super::events::{EntityState, WorldEvent};
use super::leveldb::{self, WorldDb, WorldInfo};
use super::worldgen::{Generator, WorldGen, hash3};
use super::{ChunkKey, ClientWorld, chunk_of};
use crate::qol::inventory::Inventory;
use crossbeam_channel::{Receiver, Sender, unbounded};
use glam::{DVec3, IVec3, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::thread::JoinHandle;

enum StoreRequest {
    Load(ChunkKey),
    Save { chunk: Arc<Chunk>, sections: u32, new: bool },
    Flush,
}

struct Loaded {
    key: ChunkKey,
    chunk: Arc<Chunk>,
    generated: bool,
}

/// Player state RustBedrock keeps beside the world; the official player NBT is left alone.
#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct PlayerSave {
    pub pos: Option<DVec3>,
    pub yaw: f32,
    pub pitch: f32,
    pub inventory: Inventory,
    pub health: Option<f32>,
}

struct Mob {
    state: EntityState,
    vel: DVec3,
    health: f32,
    heading: f32,
    think: u32,
}

pub struct Singleplayer {
    pub info: WorldInfo,
    pub generator: WorldGen,
    store: Sender<StoreRequest>,
    loaded: Receiver<Loaded>,
    errors: Receiver<String>,
    worker: Option<JoinHandle<()>>,
    requested: HashSet<ChunkKey>,
    /// Modified sections per chunk, flushed every few seconds.
    dirty: HashMap<ChunkKey, u32>,
    last_center: Option<ChunkKey>,
    mobs: HashMap<u64, Mob>,
    next_id: u64,
    ticks: u64,
}

const PLAYER_FILE: &str = "rustbedrock_player.json";

impl Singleplayer {
    pub fn open(info: WorldInfo) -> anyhow::Result<(Self, PlayerSave, Vec<WorldEvent>)> {
        let generator = WorldGen::new(info.seed as u64, info.generator);
        let (store, requests) = unbounded();
        let (loaded_tx, loaded) = unbounded();
        let (err_tx, errors) = unbounded();
        let (ready_tx, ready) = unbounded();
        let (dir, for_worker) = (info.dir.clone(), generator.clone());
        let worker = std::thread::Builder::new().name("world-store".into()).spawn(move || {
            let db = match WorldDb::open(&dir, false) {
                Ok(db) => db,
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };
            let _ = ready_tx.send(Ok(()));
            run_store(db, requests, loaded_tx, err_tx, for_worker);
        })?;
        ready.recv()??;
        let save: PlayerSave = std::fs::read(info.dir.join(PLAYER_FILE))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let events = vec![WorldEvent::Reset { dimension: 0, seed: info.seed as u64, time: info.time }];
        let game = Self {
            info,
            generator,
            store,
            loaded,
            errors,
            worker: Some(worker),
            requested: HashSet::new(),
            dirty: HashMap::new(),
            last_center: None,
            mobs: HashMap::new(),
            next_id: 1,
            ticks: 0,
        };
        Ok((game, save, events))
    }

    /// One 20 TPS step. Returns events for the shared world plus errors for the chat log.
    pub fn tick(&mut self, world: &ClientWorld, player: DVec3, radius: i32) -> (Vec<WorldEvent>, Vec<String>) {
        self.ticks += 1;
        let mut events = Vec::new();
        self.stream(world, player, radius, &mut events);
        self.tick_mobs(world, player, &mut events);
        if self.ticks.is_multiple_of(100) {
            self.save_dirty(world);
        }
        (events, self.errors.try_iter().collect())
    }

    fn stream(&mut self, world: &ClientWorld, player: DVec3, radius: i32, events: &mut Vec<WorldEvent>) {
        let center = chunk_of(player.floor().as_ivec3());
        let in_range = |k: ChunkKey, r: i32| (k.0 - center.0).pow(2) + (k.1 - center.1).pow(2) <= r * r;
        if self.last_center != Some(center) {
            self.last_center = Some(center);
            let r = radius + 1;
            let mut want: Vec<ChunkKey> = (-r..=r)
                .flat_map(|dx| (-r..=r).map(move |dz| (center.0 + dx, center.1 + dz)))
                .filter(|k| in_range(*k, r) && !self.requested.contains(k))
                .collect();
            want.sort_by_key(|k| (k.0 - center.0).pow(2) + (k.1 - center.1).pow(2));
            for k in want {
                self.requested.insert(k);
                let _ = self.store.send(StoreRequest::Load(k));
            }
            let gone: Vec<ChunkKey> = self.requested.iter().copied().filter(|k| !in_range(*k, r + 2)).collect();
            if !gone.is_empty() {
                self.save_dirty(world);
            }
            for k in gone {
                self.requested.remove(&k);
                events.push(WorldEvent::UnloadChunk { x: k.0, z: k.1 });
                self.mobs.retain(|id, m| {
                    let keep = chunk_of(m.state.pos.floor().as_ivec3()) != k;
                    if !keep {
                        events.push(WorldEvent::EntityRemove { id: *id });
                    }
                    keep
                });
            }
        }
        let arrived: Vec<Loaded> = self.loaded.try_iter().take(24).collect();
        for l in arrived {
            if !self.requested.contains(&l.key) {
                continue; // left range while loading
            }
            if self.info.generator != Generator::None && l.generated {
                self.spawn_mobs(&l.chunk, events);
            }
            events.push(WorldEvent::Chunk(l.chunk));
        }
    }

    /// Radius changed in the settings; re-evaluate which chunks we want.
    pub fn invalidate_radius(&mut self) {
        self.last_center = None;
    }

    pub fn block_changed(&mut self, pos: IVec3) {
        let s = (pos.y - super::MIN_Y) >> 4;
        if (0..super::SECTIONS as i32).contains(&s) {
            *self.dirty.entry(chunk_of(pos)).or_default() |= 1 << s;
        }
    }

    fn save_dirty(&mut self, world: &ClientWorld) {
        for (k, sections) in self.dirty.drain() {
            if let Some(chunk) = world.chunks.get(&k) {
                let _ = self.store.send(StoreRequest::Save { chunk: chunk.clone(), sections, new: false });
            }
        }
        let _ = self.store.send(StoreRequest::Flush);
    }

    /// Saves everything and waits for the store to close, so exports see a consistent folder.
    pub fn close(mut self, world: &ClientWorld, player: &PlayerSave) -> anyhow::Result<()> {
        self.save_dirty(world);
        let (dead, _) = unbounded();
        drop(std::mem::replace(&mut self.store, dead));
        if let Some(w) = self.worker.take() {
            w.join().map_err(|_| anyhow::anyhow!("world store thread panicked"))?;
        }
        if let Some(e) = self.errors.try_iter().next() {
            anyhow::bail!(e);
        }
        crate::storage::paths::write_atomic(&self.info.dir.join(PLAYER_FILE), &serde_json::to_vec_pretty(player)?)?;
        leveldb::touch_world(&self.info, world.time)
    }

    fn spawn_mobs(&mut self, chunk: &Chunk, events: &mut Vec<WorldEvent>) {
        let h = hash3(self.generator.seed ^ 0x4D0B, chunk.x, 0, chunk.z);
        if !h.is_multiple_of(12) || self.mobs.len() > 60 {
            return;
        }
        let kind = ["minecraft:pig", "minecraft:cow", "minecraft:sheep", "minecraft:chicken"][(h >> 8) as usize % 4];
        for i in 0..2 + (h >> 16) as i32 % 3 {
            let (x, z) = ((h >> (20 + i * 4)) as i32 & 15, (h >> (24 + i * 4)) as i32 & 15);
            let y = i32::from(chunk.heightmap[(z * 16 + x) as usize]);
            let ground = registry().props(chunk.block(x, y - 1, z)).opaque;
            if !ground || y < super::worldgen::SEA {
                continue;
            }
            let id = self.next_id;
            self.next_id += 1;
            let state = EntityState {
                id,
                kind: kind.into(),
                uuid: None,
                name: String::new(),
                pos: DVec3::new(f64::from(chunk.x * 16 + x) + 0.5, f64::from(y), f64::from(chunk.z * 16 + z) + 0.5),
                yaw: (h % 360) as f32,
                pitch: 0.0,
                head_yaw: 0.0,
            };
            events.push(WorldEvent::EntitySpawn(state.clone()));
            self.mobs.insert(id, Mob { state, vel: DVec3::ZERO, health: 10.0, heading: 0.0, think: i as u32 * 20 });
        }
    }

    fn tick_mobs(&mut self, world: &ClientWorld, player: DVec3, events: &mut Vec<WorldEvent>) {
        let reg = registry();
        for m in self.mobs.values_mut() {
            if m.state.pos.distance_squared(player) > 64.0 * 64.0 || !world.is_loaded(m.state.pos.floor().as_ivec3()) {
                continue;
            }
            m.think = m.think.wrapping_add(1);
            let r = hash3(m.state.id, m.think as i32 / 40, 0, 0);
            if m.think.is_multiple_of(40) {
                m.heading = (r % 360) as f32;
            }
            let walking = r % 3 == 0 || m.vel.with_y(0.0).length_squared() > 0.02;
            if walking {
                let (s, c) = f64::from(m.heading).to_radians().sin_cos();
                m.vel.x += (-s * 0.06 - m.vel.x) * 0.2;
                m.vel.z += (c * 0.06 - m.vel.z) * 0.2;
                m.state.yaw += crate::util::wrap_degrees(m.heading - m.state.yaw) * 0.2;
                m.state.head_yaw = m.state.yaw;
            } else {
                m.vel.x *= 0.6;
                m.vel.z *= 0.6;
            }
            m.vel.y = (m.vel.y - 0.08) * 0.98;
            let (w, h) = super::entity_size(&m.state.kind);
            let before = m.state.pos;
            let step = crate::physics::sweep(world, &reg, m.state.pos, m.vel, w, h, 0.0);
            m.state.pos = step.pos;
            if step.on_ground {
                m.vel.y = if step.hit_wall && walking { 0.42 } else { 0.0 };
            }
            if reg.props(world.block(m.state.pos.floor().as_ivec3())).is_liquid() {
                m.vel.y = 0.08;
            }
            if before.distance_squared(m.state.pos) > 1e-6 || walking {
                let s = &m.state;
                events.push(WorldEvent::EntityMove { id: s.id, pos: s.pos, yaw: s.yaw, pitch: 0.0, head_yaw: s.head_yaw, on_ground: step.on_ground });
            }
        }
    }

    /// Damages a mob with knockback; returns the resulting events.
    pub fn attack(&mut self, id: u64, dir: Vec3, damage: f32, sprint: bool) -> Vec<WorldEvent> {
        let Some(m) = self.mobs.get_mut(&id) else { return vec![] };
        m.health -= damage;
        let push = Vec3::new(dir.x, 0.0, dir.z).normalize_or_zero().as_dvec3() * if sprint { 0.7 } else { 0.4 };
        m.vel = DVec3::new(push.x, 0.4, push.z);
        if m.health <= 0.0 {
            self.mobs.remove(&id);
            vec![WorldEvent::EntityHurt { id }, WorldEvent::EntityRemove { id }]
        } else {
            vec![WorldEvent::EntityHurt { id }]
        }
    }
}

fn run_store(mut db: WorldDb, requests: Receiver<StoreRequest>, loaded: Sender<Loaded>, errors: Sender<String>, world_gen: WorldGen) {
    // Chunks generated off-thread come back here to be saved.
    let (done_tx, done) = unbounded::<Arc<Chunk>>();
    let pool = crate::util::Pool::new("worldgen", crate::util::worker_count());
    let mut pending = 0usize;
    let fail = |e: anyhow::Error| {
        log::error!("{e:#}");
        let _ = errors.send(format!("World storage: {e:#}"));
    };
    let save_new = |db: &mut WorldDb, chunk: Arc<Chunk>| {
        if let Err(e) = db.save_sections(&chunk, 0, u32::MAX, true) {
            fail(e);
        }
    };
    loop {
        crossbeam_channel::select_biased! {
            recv(done) -> c => if let Ok(c) = c { pending -= 1; save_new(&mut db, c); },
            recv(requests) -> r => match r {
                Ok(StoreRequest::Load(key)) => match db.load_chunk(key.0, key.1, 0) {
                    Ok(Some(c)) => { let _ = loaded.send(Loaded { key, chunk: Arc::new(c), generated: false }); }
                    Ok(None) if world_gen.kind == Generator::None => {
                        let _ = loaded.send(Loaded { key, chunk: Arc::new(Chunk::empty(key.0, key.1)), generated: false });
                    }
                    Ok(None) => {
                        pending += 1;
                        let (world_gen, loaded, done_tx) = (world_gen.clone(), loaded.clone(), done_tx.clone());
                        pool.run(move || {
                            let chunk = Arc::new(world_gen.generate(key.0, key.1));
                            let _ = loaded.send(Loaded { key, chunk: chunk.clone(), generated: true });
                            let _ = done_tx.send(chunk);
                        });
                    }
                    // Never regenerate over data we could not read.
                    Err(e) => {
                        let _ = errors.send(format!("Chunk {},{} is unreadable: {e:#}", key.0, key.1));
                    }
                },
                Ok(StoreRequest::Save { chunk, sections, new }) => if let Err(e) = db.save_sections(&chunk, 0, sections, new) {
                    let _ = errors.send(format!("World storage: {e:#}"));
                },
                Ok(StoreRequest::Flush) => if let Err(e) = db.flush() {
                    let _ = errors.send(format!("World storage: {e:#}"));
                },
                Err(_) => break,
            }
        }
    }
    while pending > 0 {
        let Ok(c) = done.recv() else { break };
        pending -= 1;
        save_new(&mut db, c);
    }
    if let Err(e) = db.flush().and_then(|()| db.close()) {
        let _ = errors.send(format!("World storage: {e:#}"));
    }
}

/// The block a placed item becomes, oriented to the clicked face and player yaw.
pub fn placement_state(name: &str, face: IVec3, hit: Vec3, yaw: f32) -> BlockId {
    use super::block::StateValue::{Byte, Int, String as Str};
    let mut reg = registry_mut();
    let mut s = reg.default_states(name);
    // Yaw 0 looks towards +Z (south).
    let quarter = ((yaw / 90.0).round() as i32).rem_euclid(4);
    let upper = face.y < 0 || (face.y == 0 && hit.y > 0.5);
    let facing = ["south", "west", "north", "east"][quarter as usize];
    for (k, v) in s.iter_mut() {
        let new = match k.as_str() {
            "pillar_axis" => Str(if face.y != 0 { "y" } else if face.x != 0 { "x" } else { "z" }.into()),
            "minecraft:vertical_half" => Str(if upper { "top" } else { "bottom" }.into()),
            "upside_down_bit" => Byte(i8::from(upper)),
            "weirdo_direction" => Int([2, 1, 3, 0][quarter as usize]),
            "minecraft:cardinal_direction" => Str(["north", "east", "south", "west"][quarter as usize].into()),
            "minecraft:facing_direction" | "minecraft:block_face" => Str(facing.into()),
            "facing_direction" => Int(match (face.x, face.z) {
                (1, _) => 5,
                (-1, _) => 4,
                (_, 1) => 3,
                (_, -1) => 2,
                _ => i32::from(face.y > 0),
            }),
            "persistent_bit" => Byte(1),
            _ => continue,
        };
        if std::mem::discriminant(v) == std::mem::discriminant(&new) {
            *v = new;
        }
    }
    reg.intern(name, s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_survive_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let info = leveldb::create_world(dir.path(), "w", 5, true, Generator::Overworld).unwrap();
        let spawn = DVec3::new(f64::from(info.spawn[0]), f64::from(info.spawn[1]), f64::from(info.spawn[2]));
        let brick = registry_mut().intern_name("brick_block");
        let at = IVec3::new(info.spawn[0], 250, info.spawn[2]);
        for round in 0..2 {
            let (mut sp, mut save, ev) = Singleplayer::open(leveldb::world_info(&info.dir).unwrap()).unwrap();
            let mut w = ClientWorld::default();
            ev.iter().for_each(|e| w.apply(e));
            for _ in 0..600 {
                let (ev, errs) = sp.tick(&w, spawn, 2);
                assert!(errs.is_empty(), "{errs:?}");
                ev.iter().for_each(|e| w.apply(e));
                if w.chunks.len() >= 21 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(w.chunks.len() >= 21);
            if round == 0 {
                w.set_block(at, brick);
                sp.block_changed(at);
                save.pos = Some(DVec3::new(1.0, 2.0, 3.0));
            } else {
                assert_eq!(w.block(at), brick);
                assert_eq!(save.pos, Some(DVec3::new(1.0, 2.0, 3.0)));
            }
            sp.close(&w, &save).unwrap();
        }
    }
}
