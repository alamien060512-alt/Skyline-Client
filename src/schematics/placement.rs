//! A schematic placed in the world: validation, layer slicing, materials and easy place.

use super::Schematic;
use crate::world::ClientWorld;
use crate::world::block::{BlockId, display_name, registry};
use glam::IVec3;
use std::collections::BTreeMap;
use std::sync::Arc;

/// How the world differs from the schematic at one position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Correct,
    /// Nothing placed yet (blue).
    Missing,
    /// A different block (red).
    WrongBlock,
    /// Right block, wrong orientation or state (orange).
    WrongState,
    /// A block where the schematic has air (magenta).
    Extra,
}

impl Verdict {
    pub fn color(self) -> [f32; 4] {
        match self {
            Self::Correct => [0.2, 1.0, 0.3, 0.0],
            Self::Missing => [0.25, 0.65, 1.0, 0.35],
            Self::WrongBlock => [1.0, 0.15, 0.15, 0.5],
            Self::WrongState => [1.0, 0.6, 0.1, 0.5],
            Self::Extra => [1.0, 0.2, 1.0, 0.4],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerMode {
    All,
    Single,
    Below,
    Above,
}

#[derive(Clone)]
pub struct Placement {
    pub schematic: Arc<Schematic>,
    pub origin: IVec3,
    /// Clockwise quarter turns seen from above.
    pub rotation: u8,
    pub mirror: bool,
    pub visible: bool,
    pub mode: LayerMode,
    pub layer: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Material {
    pub name: String,
    pub label: String,
    pub total: u32,
    pub missing: u32,
}

impl Placement {
    pub fn new(schematic: Arc<Schematic>, origin: IVec3) -> Self {
        Self { schematic, origin, rotation: 0, mirror: false, visible: true, mode: LayerMode::All, layer: 0 }
    }

    pub fn size(&self) -> IVec3 {
        let s = self.schematic.size;
        if self.rotation % 2 == 1 { IVec3::new(s.z, s.y, s.x) } else { s }
    }

    pub fn to_world(&self, p: IVec3) -> IVec3 {
        let s = self.schematic.size;
        let p = if self.mirror { IVec3::new(s.x - 1 - p.x, p.y, p.z) } else { p };
        let q = match self.rotation % 4 {
            0 => p,
            1 => IVec3::new(s.z - 1 - p.z, p.y, p.x),
            2 => IVec3::new(s.x - 1 - p.x, p.y, s.z - 1 - p.z),
            _ => IVec3::new(p.z, p.y, s.x - 1 - p.x),
        };
        self.origin + q
    }

    fn to_local(&self, w: IVec3) -> IVec3 {
        let s = self.schematic.size;
        let q = w - self.origin;
        let p = match self.rotation % 4 {
            0 => q,
            1 => IVec3::new(q.z, q.y, s.z - 1 - q.x),
            2 => IVec3::new(s.x - 1 - q.x, q.y, s.z - 1 - q.z),
            _ => IVec3::new(s.x - 1 - q.z, q.y, q.x),
        };
        if self.mirror { IVec3::new(s.x - 1 - p.x, p.y, p.z) } else { p }
    }

    /// Expected block at a world position, with orientation adjusted for rotation and mirroring.
    pub fn expected(&self, world: IVec3) -> Option<BlockId> {
        let p = self.to_local(world);
        self.schematic.contains(p).then(|| rotate_state(self.schematic.get(p), self.rotation % 4, self.mirror))
    }

    pub fn layer_visible(&self, y: i32) -> bool {
        let y = y - self.origin.y;
        match self.mode {
            LayerMode::All => true,
            LayerMode::Single => y == self.layer,
            LayerMode::Below => y <= self.layer,
            LayerMode::Above => y >= self.layer,
        }
    }

    pub fn shift_layer(&mut self, d: i32) {
        if self.mode == LayerMode::All {
            self.mode = LayerMode::Single;
        }
        self.layer = (self.layer + d).clamp(0, self.schematic.size.y - 1);
    }

    pub fn verdict(&self, world: &ClientWorld, p: IVec3) -> Verdict {
        let Some(want) = self.expected(p) else { return Verdict::Correct };
        compare(want, world.block(p))
    }

    /// Every mismatch inside the visible layers, up to `limit`.
    pub fn mismatches(&self, world: &ClientWorld, limit: usize) -> Vec<(IVec3, Verdict)> {
        let mut out = Vec::new();
        let size = self.size();
        for y in 0..size.y {
            if !self.layer_visible(self.origin.y + y) {
                continue;
            }
            for z in 0..size.z {
                for x in 0..size.x {
                    let p = self.origin + IVec3::new(x, y, z);
                    if !world.is_loaded(p) {
                        continue;
                    }
                    let v = self.verdict(world, p);
                    if v != Verdict::Correct {
                        out.push((p, v));
                        if out.len() >= limit {
                            return out;
                        }
                    }
                }
            }
        }
        out
    }

    /// Material list, most-missing first.
    pub fn materials(&self, world: &ClientWorld) -> Vec<Material> {
        let mut map: BTreeMap<String, (u32, u32)> = BTreeMap::new();
        for (p, _) in self.schematic.iter() {
            let w = self.to_world(p);
            let Some(want) = self.expected(w) else { continue };
            let reg = registry();
            let def = reg.def(want);
            if def.props.is_air() {
                continue;
            }
            let e = map.entry(def.name.to_string()).or_default();
            e.0 += 1;
            if compare(want, world.block(w)) != Verdict::Correct {
                e.1 += 1;
            }
        }
        let mut out: Vec<Material> =
            map.into_iter().map(|(name, (total, missing))| Material { label: display_name(&name), name, total, missing }).collect();
        out.sort_by_key(|m| std::cmp::Reverse((m.missing, m.total)));
        out
    }
}

pub fn compare(want: BlockId, have: BlockId) -> Verdict {
    if want == have {
        return Verdict::Correct;
    }
    let reg = registry();
    let (w, h) = (reg.def(want), reg.def(have));
    if w.props.is_air() {
        if h.props.is_air() { Verdict::Correct } else { Verdict::Extra }
    } else if h.props.is_air() {
        Verdict::Missing
    } else if w.name == h.name {
        Verdict::WrongState
    } else {
        Verdict::WrongBlock
    }
}

fn rotate_state(id: BlockId, turns: u8, mirror: bool) -> BlockId {
    use crate::world::block::{StateValue, registry_mut};
    if turns == 0 && !mirror {
        return id;
    }
    let (name, mut states) = {
        let r = registry();
        let d = r.def(id);
        if d.states.is_empty() {
            return id;
        }
        (d.name.clone(), d.states.clone())
    };
    // Directions as indices into a clockwise ring.
    let turn = |ring: &[i32; 4], v: i32| -> i32 {
        let Some(mut i) = ring.iter().position(|r| *r == v) else { return v };
        if mirror && i % 2 == 1 {
            i = (i + 2) % 4; // east <-> west
        }
        ring[(i + turns as usize) % 4]
    };
    const NAMES: [&str; 4] = ["north", "east", "south", "west"];
    for (k, v) in &mut states {
        match (k.as_str(), v) {
            ("pillar_axis", StateValue::String(a)) if turns % 2 == 1 => match a.as_str() {
                "x" => *a = "z".into(),
                "z" => *a = "x".into(),
                _ => {}
            },
            ("minecraft:cardinal_direction" | "minecraft:facing_direction" | "minecraft:block_face" | "torch_facing_direction", StateValue::String(d)) => {
                if let Some(i) = NAMES.iter().position(|n| n == d) {
                    *d = NAMES[turn(&[0, 1, 2, 3], i as i32) as usize].into();
                }
            }
            ("weirdo_direction", StateValue::Int(d)) => *d = turn(&[3, 0, 2, 1], *d),
            ("facing_direction", StateValue::Int(d)) => *d = turn(&[2, 5, 3, 4], *d),
            ("direction", StateValue::Int(d)) => {
                *d = if name.ends_with("trapdoor") { turn(&[3, 0, 2, 1], *d) } else { turn(&[2, 3, 0, 1], *d) }
            }
            _ => {}
        }
    }
    if let Some(found) = registry().find(&name, &states) {
        return found;
    }
    registry_mut().intern(&name, states)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::block::registry_mut;
    use crate::world::chunk::Chunk;
    use crate::world::events::WorldEvent;

    fn world() -> ClientWorld {
        let mut w = ClientWorld::default();
        for x in -1..2 {
            for z in -1..2 {
                w.apply(&WorldEvent::Chunk(Arc::new(Chunk::empty(x, z))));
            }
        }
        w
    }

    #[test]
    fn transforms_invert() {
        let s = Arc::new(crate::schematics::sample());
        for rotation in 0..4 {
            for mirror in [false, true] {
                let p = Placement { rotation, mirror, ..Placement::new(s.clone(), IVec3::new(3, 5, -2)) };
                for (l, _) in s.iter() {
                    let w = p.to_world(l);
                    assert_eq!(p.to_local(w), l);
                    assert!((w - p.origin).cmplt(p.size()).all() && (w - p.origin).cmpge(IVec3::ZERO).all());
                }
            }
        }
    }

    #[test]
    fn validates_and_counts() {
        let s = Arc::new(crate::schematics::sample());
        let total = s.block_count();
        let mut w = world();
        let mut p = Placement::new(s.clone(), IVec3::new(0, 10, 0));
        assert_eq!(p.mismatches(&w, usize::MAX).len(), total);
        for (l, id) in s.iter() {
            w.set_block(p.to_world(l), id);
        }
        assert!(p.mismatches(&w, usize::MAX).is_empty());
        let dirt = registry_mut().intern_name("dirt");
        w.set_block(p.to_world(IVec3::ZERO), dirt);
        assert_eq!(p.verdict(&w, p.to_world(IVec3::ZERO)), Verdict::WrongBlock);
        assert_eq!(p.materials(&w).iter().map(|m| m.missing).sum::<u32>(), 1);
        p.shift_layer(1);
        assert_eq!((p.mode, p.layer), (LayerMode::Single, 1));
        assert!(p.mismatches(&w, usize::MAX).is_empty()); // the error is on layer 0
    }
}
