//! The single event vocabulary that drives world state and is what replays store.

use super::block::BlockRef;
use super::chunk::{Chunk, Section};
use glam::{DVec3, IVec3};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EntityState {
    pub id: u64,
    /// `minecraft:zombie`, `minecraft:player`...
    pub kind: String,
    pub uuid: Option<uuid::Uuid>,
    pub name: String,
    pub pos: DVec3,
    pub yaw: f32,
    pub pitch: f32,
    pub head_yaw: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SkinData {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub slim: bool,
    pub cape: Option<(u32, u32, Vec<u8>)>,
}
impl SkinData {
    pub fn to_skin(&self) -> super::Skin {
        super::Skin {
            width: self.width,
            height: self.height,
            rgba: Arc::new(self.rgba.clone()),
            slim: self.slim,
            cape: self.cape.as_ref().map(|(w, h, d)| (*w, *h, Arc::new(d.clone()))),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub enum WorldEvent {
    Reset { dimension: i32, seed: u64, time: i64 },
    Chunk(#[serde(with = "arc_chunk")] Arc<Chunk>),
    /// `y` is the absolute section index (block Y / 16).
    Section { x: i32, y: i32, z: i32, section: Option<Section> },
    UnloadChunk { x: i32, z: i32 },
    Block { pos: IVec3, block: BlockRef },
    EntitySpawn(EntityState),
    EntityMove { id: u64, pos: DVec3, yaw: f32, pitch: f32, head_yaw: f32, on_ground: bool },
    EntityRemove { id: u64 },
    EntityHurt { id: u64 },
    EntitySwing { id: u64 },
    PlayerInfo { uuid: uuid::Uuid, name: String, skin: Option<SkinData> },
    PlayerGone { uuid: uuid::Uuid },
    Time(i64),
    Weather { rain: f32 },
    Chat { sender: String, message: String },
    Objective { name: String, title: String },
    /// `score: None` removes the row.
    Score { objective: String, id: i64, name: String, score: Option<i32> },
    Effect { id: i32, amplifier: i32, ticks: i32 },
    /// The recording player's own view; lets the viewer offer a first-person track.
    Camera { pos: DVec3, yaw: f32, pitch: f32 },
}

mod arc_chunk {
    use super::*;
    pub fn serialize<S: serde::Serializer>(c: &Arc<Chunk>, s: S) -> Result<S::Ok, S::Error> {
        c.as_ref().serialize(s)
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Arc<Chunk>, D::Error> {
        Chunk::deserialize(d).map(Arc::new)
    }
}

pub const LOCAL_PLAYER: u64 = u64::MAX;
