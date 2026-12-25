//! World state shared by singleplayer, multiplayer and replay playback.
//!
//! All three sources feed [`ClientWorld::apply`] with [`WorldEvent`]s, so the renderer, HUD and
//! replay recorder never care where a session comes from.
pub mod block;
pub mod chunk;
pub mod events;
pub mod leveldb;
pub mod nbt;
pub mod singleplayer;
pub mod worldgen;

use block::BlockId;
use chunk::Chunk;
use events::{EntityState, WorldEvent};
use glam::{DVec3, IVec3, Vec3};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub const MIN_Y: i32 = -64;
pub const MAX_Y: i32 = 320;
pub const SECTIONS: usize = ((MAX_Y - MIN_Y) / 16) as usize;

pub type ChunkKey = (i32, i32);

#[derive(Clone, Debug)]
pub struct Entity {
    pub state: EntityState,
    pub prev_pos: DVec3,
    pub prev_yaw: f32,
    pub hurt_ticks: u8,
    pub swing_ticks: u8,
    pub sneaking: bool,
    pub on_ground: bool,
    pub walk_phase: f32,
}

impl Entity {
    pub fn lerp_pos(&self, a: f32) -> DVec3 {
        self.prev_pos.lerp(self.state.pos, f64::from(a))
    }
    pub fn size(&self) -> (f32, f32) {
        entity_size(&self.state.kind)
    }
}

/// `(width, height)` hitboxes for common mobs; the rest use a generic one.
pub fn entity_size(kind: &str) -> (f32, f32) {
    match kind.trim_start_matches("minecraft:") {
        "player" | "zombie" | "husk" | "drowned" | "skeleton" | "stray" | "villager_v2" | "witch" | "pillager" => (0.6, 1.8),
        "item" => (0.25, 0.25),
        "creeper" => (0.6, 1.7),
        "spider" => (1.4, 0.9),
        "cow" | "mooshroom" => (0.9, 1.3),
        "pig" => (0.9, 0.9),
        "sheep" => (0.9, 1.3),
        "chicken" => (0.6, 0.8),
        "enderman" => (0.6, 2.9),
        "iron_golem" => (1.4, 2.9),
        "horse" | "donkey" | "mule" => (1.4, 1.6),
        "slime" | "magma_cube" => (1.0, 1.0),
        "arrow" => (0.25, 0.25),
        "armor_stand" => (0.5, 1.975),
        "xp_orb" => (0.25, 0.25),
        _ => (0.8, 1.0),
    }
}

#[derive(Clone, Debug, Default)]
pub struct Skin {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<Vec<u8>>,
    pub slim: bool,
    pub cape: Option<(u32, u32, Arc<Vec<u8>>)>,
}

#[derive(Clone, Debug, Default)]
pub struct ScoreEntry {
    pub id: i64,
    pub name: String,
    pub score: i32,
}

#[derive(Clone, Debug, Default)]
pub struct Scoreboard {
    pub objective: String,
    pub title: String,
    pub entries: Vec<ScoreEntry>,
}

#[derive(Clone, Debug)]
pub struct Effect {
    pub id: i32,
    pub amplifier: i32,
    pub ticks: i32,
}

#[derive(Default)]
pub struct ClientWorld {
    pub chunks: HashMap<ChunkKey, Arc<Chunk>>,
    /// Sections whose mesh is stale.
    pub dirty: HashSet<IVec3>,
    pub removed_chunks: Vec<ChunkKey>,
    pub entities: HashMap<u64, Entity>,
    pub players: HashMap<uuid::Uuid, String>,
    pub skins: HashMap<uuid::Uuid, Skin>,
    pub skins_dirty: bool,
    pub scoreboard: Scoreboard,
    pub effects: Vec<Effect>,
    pub time: i64,
    pub day_cycle: bool,
    pub rain: f32,
    pub dimension: i32,
    pub seed: u64,
}

pub fn chunk_of(p: IVec3) -> ChunkKey {
    (p.x >> 4, p.z >> 4)
}

impl ClientWorld {
    pub fn block(&self, p: IVec3) -> BlockId {
        if p.y < MIN_Y || p.y >= MAX_Y {
            return BlockId::AIR;
        }
        self.chunks.get(&chunk_of(p)).map_or(BlockId::AIR, |c| c.block(p.x & 15, p.y, p.z & 15))
    }

    pub fn is_loaded(&self, p: IVec3) -> bool {
        self.chunks.contains_key(&chunk_of(p))
    }

    pub fn set_block(&mut self, p: IVec3, id: BlockId) -> BlockId {
        if p.y < MIN_Y || p.y >= MAX_Y {
            return BlockId::AIR;
        }
        let Some(chunk) = self.chunks.get_mut(&chunk_of(p)) else { return BlockId::AIR };
        let old = chunk.block(p.x & 15, p.y, p.z & 15);
        if old == id {
            return old;
        }
        Arc::make_mut(chunk).set_block(p.x & 15, p.y, p.z & 15, id);
        // Light reaches 15 blocks, so all 26 neighbours may change only when emission or
        // opacity does; otherwise only sections sharing a face matter.
        let light = {
            let reg = block::registry();
            let (a, b) = (reg.props(old), reg.props(id));
            a.emission != b.emission || a.opaque != b.opaque
        };
        let s = p >> 4;
        for d in neighbours() {
            let edge = |v: i32, d: i32| d == 0 || (d < 0 && v & 15 == 0) || (d > 0 && v & 15 == 15);
            if light || (edge(p.x, d.x) && edge(p.y, d.y) && edge(p.z, d.z)) {
                self.mark(s + d);
            }
        }
        old
    }

    fn mark(&mut self, s: IVec3) {
        if s.y >= MIN_Y >> 4 && s.y < MAX_Y >> 4 && self.chunks.contains_key(&(s.x, s.z)) {
            self.dirty.insert(s);
        }
    }

    fn mark_chunk(&mut self, (x, z): ChunkKey) {
        for y in MIN_Y >> 4..MAX_Y >> 4 {
            self.mark(IVec3::new(x, y, z));
        }
    }

    pub fn mark_all(&mut self) {
        for k in self.chunks.keys().copied().collect::<Vec<_>>() {
            self.mark_chunk(k);
        }
    }

    pub fn surface(&self, x: i32, z: i32) -> Option<i32> {
        self.chunks.get(&(x >> 4, z >> 4)).map(|c| i32::from(c.heightmap[((z & 15) * 16 + (x & 15)) as usize]))
    }

    pub fn apply(&mut self, event: &WorldEvent) {
        match event {
            WorldEvent::Reset { dimension, seed, time } => {
                let keys: Vec<_> = self.chunks.keys().copied().collect();
                let (players, skins) = (std::mem::take(&mut self.players), std::mem::take(&mut self.skins));
                *self = Self {
                    removed_chunks: keys,
                    dimension: *dimension,
                    seed: *seed,
                    time: *time,
                    day_cycle: true,
                    players,
                    skins,
                    skins_dirty: true,
                    ..Self::default()
                };
            }
            WorldEvent::Chunk(chunk) => {
                let key = (chunk.x, chunk.z);
                self.chunks.insert(key, chunk.clone());
                for dx in -1..=1 {
                    for dz in -1..=1 {
                        self.mark_chunk((key.0 + dx, key.1 + dz));
                    }
                }
            }
            WorldEvent::Section { x, y, z, section } => {
                if let Some(chunk) = self.chunks.get_mut(&(*x, *z)) {
                    let idx = y - (MIN_Y >> 4);
                    if (0..SECTIONS as i32).contains(&idx) {
                        let c = Arc::make_mut(chunk);
                        c.sections[idx as usize] = section.clone();
                        c.rebuild_heightmap();
                        for d in neighbours() {
                            self.mark(IVec3::new(*x, *y, *z) + d);
                        }
                    }
                }
            }
            WorldEvent::UnloadChunk { x, z } => {
                if self.chunks.remove(&(*x, *z)).is_some() {
                    self.removed_chunks.push((*x, *z));
                    self.dirty.retain(|s| (s.x, s.z) != (*x, *z));
                }
            }
            WorldEvent::Block { pos, block } => {
                self.set_block(*pos, block.id());
            }
            WorldEvent::EntitySpawn(state) => {
                self.entities.insert(
                    state.id,
                    Entity {
                        prev_pos: state.pos,
                        prev_yaw: state.yaw,
                        state: state.clone(),
                        hurt_ticks: 0,
                        swing_ticks: 0,
                        sneaking: false,
                        on_ground: true,
                        walk_phase: 0.0,
                    },
                );
            }
            WorldEvent::EntityMove { id, pos, yaw, pitch, head_yaw, on_ground } => {
                if let Some(e) = self.entities.get_mut(id) {
                    e.state.pos = *pos;
                    e.state.yaw = *yaw;
                    e.state.pitch = *pitch;
                    e.state.head_yaw = *head_yaw;
                    e.on_ground = *on_ground;
                }
            }
            WorldEvent::EntityRemove { id } => {
                self.entities.remove(id);
            }
            WorldEvent::EntityHurt { id } => {
                if let Some(e) = self.entities.get_mut(id) {
                    e.hurt_ticks = 10;
                }
            }
            WorldEvent::EntitySwing { id } => {
                if let Some(e) = self.entities.get_mut(id) {
                    e.swing_ticks = 6;
                }
            }
            WorldEvent::PlayerInfo { uuid, name, skin } => {
                self.players.insert(*uuid, name.clone());
                if let Some(s) = skin {
                    self.skins.insert(*uuid, s.to_skin());
                    self.skins_dirty = true;
                }
            }
            WorldEvent::PlayerGone { uuid } => {
                self.players.remove(uuid);
            }
            WorldEvent::Time(t) => self.time = *t,
            WorldEvent::Weather { rain } => self.rain = *rain,
            WorldEvent::Objective { name, title } => {
                self.scoreboard = Scoreboard { objective: name.clone(), title: title.clone(), entries: vec![] };
            }
            WorldEvent::Score { objective, id, name, score } => {
                if self.scoreboard.objective == *objective {
                    self.scoreboard.entries.retain(|e| e.id != *id);
                    if let Some(score) = score {
                        self.scoreboard.entries.push(ScoreEntry { id: *id, name: name.clone(), score: *score });
                        self.scoreboard.entries.sort_by_key(|e| e.score);
                    }
                }
            }
            WorldEvent::Effect { id, amplifier, ticks } => {
                self.effects.retain(|e| e.id != *id);
                if *ticks != 0 {
                    self.effects.push(Effect { id: *id, amplifier: *amplifier, ticks: *ticks });
                }
            }
            WorldEvent::Chat { .. } | WorldEvent::Camera { .. } => {}
        }
    }

    /// Advances interpolation and timers by one 20 TPS tick. Call before applying that tick's events.
    pub fn tick(&mut self) {
        if self.day_cycle {
            self.time += 1;
        }
        for e in self.entities.values_mut() {
            let step = (e.state.pos - e.prev_pos).with_y(0.0).length() as f32;
            e.walk_phase += step.min(1.0) * 4.0;
            e.prev_pos = e.state.pos;
            e.prev_yaw = e.state.yaw;
            e.hurt_ticks = e.hurt_ticks.saturating_sub(1);
            e.swing_ticks = e.swing_ticks.saturating_sub(1);
        }
        for e in &mut self.effects {
            e.ticks = (e.ticks - 1).max(0);
        }
        self.effects.retain(|e| e.ticks > 0);
    }

    /// Voxel traversal; returns the hit block and the face normal.
    pub fn raycast(&self, origin: DVec3, dir: Vec3, max: f64) -> Option<(IVec3, IVec3, DVec3)> {
        let dir = dir.normalize_or_zero().as_dvec3();
        if dir == DVec3::ZERO {
            return None;
        }
        let mut cell = origin.floor().as_ivec3();
        let step = dir.signum().as_ivec3();
        let next = |o: f64, d: f64, c: i32| {
            if d == 0.0 { f64::INFINITY } else { (f64::from(c) + if d > 0.0 { 1.0 } else { 0.0 } - o) / d }
        };
        let mut t_max = DVec3::new(next(origin.x, dir.x, cell.x), next(origin.y, dir.y, cell.y), next(origin.z, dir.z, cell.z));
        let delta = dir.recip().abs();
        let reg = block::registry();
        loop {
            let props = reg.props(self.block(cell));
            if props.targetable() {
                for (min, max_b) in props.boxes() {
                    let (lo, hi) = (cell.as_dvec3() + min.as_dvec3(), cell.as_dvec3() + max_b.as_dvec3());
                    if let Some((t, n)) = ray_box(origin, dir, lo, hi)
                        && t <= max
                    {
                        return Some((cell, n, origin + dir * t));
                    }
                }
            }
            let axis = if t_max.x < t_max.y && t_max.x < t_max.z { 0 } else if t_max.y < t_max.z { 1 } else { 2 };
            if t_max[axis] > max {
                return None;
            }
            cell[axis] += step[axis];
            t_max[axis] += delta[axis];
        }
    }

    /// Nearest entity under the crosshair within `max` blocks, with its distance.
    pub fn raycast_entity(&self, origin: DVec3, dir: Vec3, max: f64, skip: u64) -> Option<(u64, f64)> {
        let dir = dir.normalize_or_zero().as_dvec3();
        self.entities
            .values()
            .filter(|e| e.state.id != skip && e.state.kind != "minecraft:item")
            .filter_map(|e| {
                let (w, h) = e.size();
                let half = f64::from(w) / 2.0 + 0.1;
                let lo = e.state.pos - DVec3::new(half, 0.1, half);
                let hi = e.state.pos + DVec3::new(half, f64::from(h) + 0.1, half);
                ray_box(origin, dir, lo, hi).filter(|(t, _)| *t <= max).map(|(t, _)| (e.state.id, t))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }
}

fn neighbours() -> impl Iterator<Item = IVec3> {
    (0..27).map(|i| IVec3::new(i % 3 - 1, i / 3 % 3 - 1, i / 9 - 1))
}

pub fn ray_box(o: DVec3, d: DVec3, lo: DVec3, hi: DVec3) -> Option<(f64, IVec3)> {
    let (mut t0, mut t1, mut n) = (f64::NEG_INFINITY, f64::INFINITY, IVec3::ZERO);
    for a in 0..3 {
        if d[a].abs() < 1e-12 {
            if o[a] < lo[a] || o[a] > hi[a] {
                return None;
            }
            continue;
        }
        let (mut a0, mut a1) = ((lo[a] - o[a]) / d[a], (hi[a] - o[a]) / d[a]);
        if a0 > a1 {
            std::mem::swap(&mut a0, &mut a1);
        }
        if a0 > t0 {
            t0 = a0;
            n = IVec3::ZERO;
            n[a] = if d[a] > 0.0 { -1 } else { 1 };
        }
        t1 = t1.min(a1);
    }
    (t0 <= t1 && t1 >= 0.0).then_some((t0.max(0.0), n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raycast_hits_expected_face() {
        let mut w = ClientWorld::default();
        w.apply(&WorldEvent::Chunk(Arc::new(Chunk::empty(0, 0))));
        let stone = block::registry_mut().intern_name("minecraft:stone");
        w.set_block(IVec3::new(5, 10, 5), stone);
        let hit = w.raycast(DVec3::new(5.5, 14.0, 5.5), Vec3::NEG_Y, 10.0).unwrap();
        assert_eq!((hit.0, hit.1), (IVec3::new(5, 10, 5), IVec3::Y));
        assert!((hit.2.y - 11.0).abs() < 1e-9);
        assert!(w.raycast(DVec3::new(5.5, 14.0, 5.5), Vec3::NEG_Y, 2.0).is_none());
        assert_eq!(w.surface(5, 5), Some(11));
    }

    #[test]
    fn edits_dirty_touching_sections_only() {
        let mut w = ClientWorld::default();
        w.apply(&WorldEvent::Chunk(Arc::new(Chunk::empty(0, 0))));
        w.dirty.clear();
        let glass = block::registry_mut().intern_name("minecraft:glass");
        w.set_block(IVec3::new(5, 5, 5), glass);
        assert_eq!(w.dirty.len(), 1);
        w.set_block(IVec3::new(5, 16, 5), glass);
        assert!(w.dirty.contains(&IVec3::new(0, 1, 0)) && w.dirty.contains(&IVec3::new(0, 0, 0)));
    }
}
