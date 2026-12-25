//! Block-state registry: interned states, FNV network hashes and derived render/physics traits.

use glam::Vec3;
use parking_lot::{RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, LazyLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
#[repr(transparent)]
pub struct BlockId(pub u32);
impl BlockId {
    pub const AIR: Self = Self(0);
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub enum StateValue {
    Byte(i8),
    Int(i32),
    String(String),
}

pub type States = BTreeMap<String, StateValue>;

/// A block state by name, stable across processes; used in replays, schematics and saves.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct BlockRef {
    pub name: String,
    pub states: States,
}
impl BlockRef {
    pub fn id(&self) -> BlockId {
        if let Some(id) = registry().find(&self.name, &self.states) {
            return id;
        }
        registry_mut().intern(&self.name, self.states.clone())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Solid,
    Cutout,
    Translucent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Tint {
    None,
    Grass,
    Foliage,
    Water,
}

/// Geometry families. Heights are in sixteenths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Air,
    Cube,
    /// Axis-aligned slice of the block between two heights.
    Slice { bottom: u8, top: u8 },
    /// Weirdo direction 0-3 (east, west, south, north ascent) and upside-down bit.
    Stairs { dir: u8, flipped: bool },
    Cross,
    Liquid { level: u8, falling: bool },
    Fence,
    Pane,
    Torch,
    Cactus,
    /// Thin panel against one side: 0 north, 1 south, 2 west, 3 east (doors, ladders).
    Panel { side: u8, depth: u8 },
    Invisible,
}

#[derive(Clone, Copy, Debug)]
pub struct BlockProps {
    pub shape: Shape,
    pub layer: Layer,
    pub tint: Tint,
    /// Fully hides the faces of its neighbours and blocks light.
    pub opaque: bool,
    pub collides: bool,
    pub emission: u8,
    /// Seconds to break by hand at speed 1; negative = unbreakable.
    pub hardness: f32,
    /// Same-block faces are culled (glass, water, leaves in fast mode).
    pub self_cull: bool,
}

impl BlockProps {
    pub fn is_air(&self) -> bool {
        self.shape == Shape::Air
    }
    pub fn is_liquid(&self) -> bool {
        matches!(self.shape, Shape::Liquid { .. })
    }
    pub fn targetable(&self) -> bool {
        !matches!(self.shape, Shape::Air | Shape::Liquid { .. } | Shape::Invisible)
    }

    /// Selection boxes inside the unit cube.
    pub fn boxes(&self) -> Vec<(Vec3, Vec3)> {
        let b = |x0: f32, y0: f32, z0: f32, x1: f32, y1: f32, z1: f32| (Vec3::new(x0, y0, z0) / 16.0, Vec3::new(x1, y1, z1) / 16.0);
        match self.shape {
            Shape::Air | Shape::Invisible => vec![],
            Shape::Cube => vec![b(0., 0., 0., 16., 16., 16.)],
            Shape::Slice { bottom, top } => vec![b(0., f32::from(bottom), 0., 16., f32::from(top), 16.)],
            Shape::Stairs { dir, flipped } => {
                let (lo, hi) = if flipped { (8., 0.) } else { (0., 8.) };
                let half = match dir {
                    0 => (8., 0., 16., 16.),
                    1 => (0., 0., 8., 16.),
                    2 => (0., 8., 16., 16.),
                    _ => (0., 0., 16., 8.),
                };
                vec![b(0., lo, 0., 16., lo + 8., 16.), b(half.0, hi, half.1, half.2, hi + 8., half.3)]
            }
            Shape::Cross => vec![b(2., 0., 2., 14., 13., 14.)],
            Shape::Liquid { .. } => vec![b(0., 0., 0., 16., 14., 16.)],
            Shape::Fence => vec![b(6., 0., 6., 10., 16., 10.)],
            Shape::Pane => vec![b(7., 0., 0., 9., 16., 16.), b(0., 0., 7., 16., 16., 9.)],
            Shape::Torch => vec![b(7., 0., 7., 9., 10., 9.)],
            Shape::Cactus => vec![b(1., 0., 1., 15., 16., 15.)],
            Shape::Panel { side, depth } => {
                let d = f32::from(depth);
                vec![match side {
                    0 => b(0., 0., 0., 16., 16., d),
                    1 => b(0., 0., 16. - d, 16., 16., 16.),
                    2 => b(0., 0., 0., d, 16., 16.),
                    _ => b(16. - d, 0., 0., 16., 16., 16.),
                }]
            }
        }
    }

    pub fn collision(&self) -> Vec<(Vec3, Vec3)> {
        if !self.collides {
            return vec![];
        }
        let mut boxes = self.boxes();
        if self.shape == Shape::Fence {
            boxes[0].1.y = 1.5;
        }
        boxes
    }
}

pub struct BlockDef {
    pub name: Arc<str>,
    pub states: States,
    pub hash: u32,
    pub props: BlockProps,
}
impl BlockDef {
    pub fn to_ref(&self) -> BlockRef {
        BlockRef { name: self.name.to_string(), states: self.states.clone() }
    }
    /// `minecraft:oak_log` -> `Oak Log`.
    pub fn display_name(&self) -> String {
        display_name(&self.name)
    }
}

pub fn display_name(id: &str) -> String {
    id.rsplit(':')
        .next()
        .unwrap_or(id)
        .split('_')
        .map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Default)]
pub struct Registry {
    defs: Vec<BlockDef>,
    by_name: HashMap<Arc<str>, Vec<BlockId>>,
    by_hash: HashMap<u32, BlockId>,
    /// Vanilla default-first state list per block, loaded from `mojang-blocks.json`.
    vanilla: BTreeMap<String, Vec<(String, Vec<StateValue>)>>,
    sequential: Vec<BlockId>,
}

static REGISTRY: LazyLock<RwLock<Registry>> = LazyLock::new(|| {
    let mut r = Registry::default();
    r.intern("minecraft:air", States::new());
    RwLock::new(r)
});

pub fn registry() -> RwLockReadGuard<'static, Registry> {
    REGISTRY.read_recursive()
}
pub fn registry_mut() -> RwLockWriteGuard<'static, Registry> {
    REGISTRY.write()
}

impl Registry {
    pub fn len(&self) -> usize {
        self.defs.len()
    }
    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }
    pub fn def(&self, id: BlockId) -> &BlockDef {
        self.defs.get(id.0 as usize).unwrap_or(&self.defs[0])
    }
    pub fn props(&self, id: BlockId) -> &BlockProps {
        &self.def(id).props
    }
    pub fn find(&self, name: &str, states: &States) -> Option<BlockId> {
        self.by_name.get(name)?.iter().copied().find(|id| self.def(*id).states == *states)
    }
    pub fn by_hash(&self, hash: u32) -> Option<BlockId> {
        self.by_hash.get(&hash).copied()
    }
    pub fn has_vanilla(&self) -> bool {
        !self.vanilla.is_empty()
    }
    pub fn vanilla_names(&self) -> impl Iterator<Item = &String> {
        self.vanilla.keys()
    }

    pub fn intern(&mut self, name: &str, states: States) -> BlockId {
        let name = if name.contains(':') { name.to_string() } else { format!("minecraft:{name}") };
        if let Some(id) = self.find(&name, &states) {
            return id;
        }
        let id = BlockId(self.defs.len() as u32);
        let name: Arc<str> = name.into();
        let hash = network_hash(&name, &states);
        let props = derive_props(&name, &states);
        self.by_name.entry(name.clone()).or_default().push(id);
        self.by_hash.insert(hash, id);
        self.defs.push(BlockDef { name, states, hash, props });
        id
    }

    /// Interns a block with its default (first-listed) vanilla states.
    pub fn intern_name(&mut self, name: &str) -> BlockId {
        let name = if name.contains(':') { name.to_string() } else { format!("minecraft:{name}") };
        let states = self.default_states(&name);
        self.intern(&name, states)
    }

    pub fn default_states(&self, name: &str) -> States {
        self.vanilla
            .get(name)
            .map(|p| p.iter().filter_map(|(k, v)| Some((k.clone(), v.first()?.clone()))).collect())
            .unwrap_or_default()
    }

    /// Fills in states a foreign source left out and drops ones the block does not have.
    pub fn complete(&self, name: &str, given: &States) -> States {
        match self.vanilla.get(name) {
            None => given.clone(),
            Some(props) => props
                .iter()
                .filter_map(|(k, values)| {
                    let v = given.get(k).filter(|v| values.contains(v)).or(values.first())?;
                    Some((k.clone(), v.clone()))
                })
                .collect(),
        }
    }

    /// Loads every vanilla permutation so hashed network IDs resolve. Returns the state count.
    pub fn load_vanilla(&mut self, json: &[u8]) -> anyhow::Result<usize> {
        #[derive(serde::Deserialize)]
        struct Doc {
            block_properties: Vec<Prop>,
            data_items: Vec<Item>,
        }
        #[derive(serde::Deserialize)]
        struct Prop {
            name: String,
            #[serde(rename = "type")]
            kind: String,
            values: Vec<Val>,
        }
        #[derive(serde::Deserialize)]
        struct Val {
            value: serde_json::Value,
        }
        #[derive(serde::Deserialize)]
        struct Item {
            name: String,
            #[serde(default)]
            properties: Vec<Named>,
        }
        #[derive(serde::Deserialize)]
        struct Named {
            name: String,
        }
        let doc: Doc = serde_json::from_slice(json)?;
        let mut domains = HashMap::new();
        for p in doc.block_properties {
            let values: Vec<StateValue> = p
                .values
                .iter()
                .filter_map(|v| match (p.kind.as_str(), &v.value) {
                    ("bool", serde_json::Value::Bool(b)) => Some(StateValue::Byte(*b as i8)),
                    (_, serde_json::Value::Number(n)) => n.as_i64().map(|n| StateValue::Int(n as i32)),
                    (_, serde_json::Value::String(s)) => Some(StateValue::String(s.clone())),
                    _ => None,
                })
                .collect();
            domains.insert(p.name, values);
        }
        let mut names = Vec::new();
        for item in doc.data_items {
            let props = item
                .properties
                .iter()
                .filter_map(|p| Some((p.name.clone(), domains.get(&p.name)?.clone())))
                .collect::<Vec<_>>();
            names.push(item.name.clone());
            self.vanilla.insert(item.name, props);
        }
        // Sequential runtime IDs order blocks by the FNV-1 (64-bit) hash of their name.
        names.sort_by_key(|n| fnv1_64(n.as_bytes()));
        self.sequential.clear();
        for name in names {
            let props = self.vanilla[&name].clone();
            let total: usize = props.iter().map(|(_, v)| v.len().max(1)).product();
            for mut n in 0..total {
                let mut states = States::new();
                for (k, values) in &props {
                    if !values.is_empty() {
                        states.insert(k.clone(), values[n % values.len()].clone());
                        n /= values.len();
                    }
                }
                let id = self.intern(&name, states);
                self.sequential.push(id);
            }
        }
        Ok(self.sequential.len())
    }

    /// Resolves a network runtime ID under the server's announced ID scheme.
    pub fn from_network(&self, id: u32, hashed: bool) -> Option<BlockId> {
        if hashed { self.by_hash(id) } else { self.sequential.get(id as usize).copied() }
    }
    pub fn to_network(&self, id: BlockId, hashed: bool) -> u32 {
        if hashed {
            self.def(id).hash
        } else {
            self.sequential.iter().position(|b| *b == id).unwrap_or(0) as u32
        }
    }

    /// A copy of all props, so mesher threads never hold the lock.
    pub fn snapshot(&self) -> Arc<Vec<BlockProps>> {
        Arc::new(self.defs.iter().map(|d| d.props).collect())
    }
}

fn fnv1_64(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325, |h: u64, b| h.wrapping_mul(0x0100_0000_01b3) ^ u64::from(*b))
}

/// FNV-1a over the little-endian NBT `{name, states}` compound, as Bedrock hashes block IDs.
pub fn network_hash(name: &str, states: &States) -> u32 {
    fn string(out: &mut Vec<u8>, s: &str) {
        out.extend((s.len() as u16).to_le_bytes());
        out.extend(s.as_bytes());
    }
    let mut nbt = vec![10, 0, 0, 8];
    string(&mut nbt, "name");
    string(&mut nbt, name);
    nbt.push(10);
    string(&mut nbt, "states");
    for (k, v) in states {
        nbt.push(match v {
            StateValue::Byte(_) => 1,
            StateValue::Int(_) => 3,
            StateValue::String(_) => 8,
        });
        string(&mut nbt, k);
        match v {
            StateValue::Byte(b) => nbt.push(*b as u8),
            StateValue::Int(i) => nbt.extend(i.to_le_bytes()),
            StateValue::String(s) => string(&mut nbt, s),
        }
    }
    nbt.extend([0, 0]);
    nbt.iter().fold(0x811c_9dc5, |h: u32, b| (h ^ u32::from(*b)).wrapping_mul(0x0100_0193))
}

fn state_int(states: &States, keys: &[&str]) -> i32 {
    keys.iter()
        .find_map(|k| match states.get(*k)? {
            StateValue::Int(i) => Some(*i),
            StateValue::Byte(b) => Some(i32::from(*b)),
            StateValue::String(s) => Some(match s.as_str() {
                "bottom" | "north" | "down" => 0,
                "top" | "south" | "up" => 1,
                "west" => 2,
                "east" => 3,
                _ => 0,
            }),
        })
        .unwrap_or(0)
}

const CROSS: &[&str] = &[
    "short_grass", "fern", "dandelion", "poppy", "blue_orchid", "allium", "azure_bluet", "oxeye_daisy", "cornflower",
    "lily_of_the_valley", "wither_rose", "torchflower", "deadbush", "web", "reeds", "seagrass", "kelp", "tallgrass", "tall_grass",
    "large_fern", "sunflower", "lilac", "rose_bush", "peony", "double_plant", "wheat", "carrots", "potatoes", "beetroot",
    "nether_wart", "sweet_berry_bush", "crimson_roots", "warped_roots", "nether_sprouts", "weeping_vines", "twisting_vines",
    "cave_vines", "cave_vines_body_with_berries", "cave_vines_head_with_berries", "hanging_roots", "spore_blossom",
    "brown_mushroom", "red_mushroom", "crimson_fungus", "warped_fungus", "amethyst_cluster", "pointed_dripstone", "bamboo_sapling",
    "pitcher_plant", "open_eyeblossom", "closed_eyeblossom", "bush", "firefly_bush", "short_dry_grass", "tall_dry_grass",
];
const INVISIBLE: &[&str] = &[
    "barrier", "light_block", "structure_void", "moving_block", "invisible_bedrock", "client_request_placeholder_block",
    "end_portal", "end_gateway", "bubble_column",
];

fn derive_props(full: &str, states: &States) -> BlockProps {
    let name = full.strip_prefix("minecraft:").unwrap_or(full);
    let ends = |s: &str| name.ends_with(s);
    let has = |s: &str| name.contains(s);
    let mut p = BlockProps {
        shape: Shape::Cube,
        layer: Layer::Solid,
        tint: Tint::None,
        opaque: true,
        collides: true,
        emission: 0,
        hardness: 1.5,
        self_cull: false,
    };
    if name == "air" || ends("_air") {
        p.shape = Shape::Air;
    } else if INVISIBLE.contains(&name) || name.starts_with("light_block") {
        p.shape = Shape::Invisible;
        p.collides = matches!(name, "barrier" | "invisible_bedrock");
    } else if matches!(name, "water" | "flowing_water" | "lava" | "flowing_lava") {
        let depth = state_int(states, &["liquid_depth"]);
        p.shape = Shape::Liquid { level: (depth & 7) as u8, falling: depth & 8 != 0 };
        if has("water") {
            p.layer = Layer::Translucent;
            p.tint = Tint::Water;
        } else {
            p.emission = 15;
        }
        p.collides = false;
    } else if ends("double_slab") || ends("double_cut_copper_slab") || (ends("_slab") && has("double")) {
        // Double slabs are full cubes.
    } else if ends("_slab") {
        p.shape = if state_int(states, &["minecraft:vertical_half", "top_slot_bit"]) == 1 {
            Shape::Slice { bottom: 8, top: 16 }
        } else {
            Shape::Slice { bottom: 0, top: 8 }
        };
    } else if ends("_stairs") {
        p.shape = Shape::Stairs {
            dir: (state_int(states, &["weirdo_direction"]) & 3) as u8,
            flipped: state_int(states, &["upside_down_bit"]) == 1,
        };
    } else if ends("_carpet") {
        p.shape = Shape::Slice { bottom: 0, top: 1 };
    } else if name == "snow_layer" {
        p.shape = Shape::Slice { bottom: 0, top: (((state_int(states, &["height"]) & 7) + 1) * 2) as u8 };
    } else if ends("_pressure_plate") || ends("_rail") || name == "rail" || matches!(name, "waterlily" | "redstone_wire" | "pink_petals" | "wildflowers" | "leaf_litter" | "tripwire") || ends("repeater") || ends("comparator") {
        p.shape = Shape::Slice { bottom: 0, top: 1 };
        p.collides = name == "waterlily";
        p.layer = Layer::Cutout;
        if name == "waterlily" {
            p.tint = Tint::Foliage;
        }
    } else if ends("_trapdoor") || name == "trapdoor" {
        p.shape = if state_int(states, &["open_bit"]) == 1 {
            Shape::Panel { side: [2, 3, 0, 1][(state_int(states, &["direction"]) & 3) as usize], depth: 3 }
        } else if state_int(states, &["upside_down_bit"]) == 1 {
            Shape::Slice { bottom: 13, top: 16 }
        } else {
            Shape::Slice { bottom: 0, top: 3 }
        };
        p.layer = Layer::Cutout;
    } else if ends("_door") {
        let side = match states.get("minecraft:cardinal_direction") {
            Some(StateValue::String(s)) => match s.as_str() {
                "south" => 0,
                "north" => 1,
                "east" => 2,
                _ => 3,
            },
            _ => [2, 0, 3, 1][(state_int(states, &["direction"]) & 3) as usize],
        };
        p.shape = Shape::Panel { side, depth: 3 };
        p.layer = Layer::Cutout;
        p.collides = state_int(states, &["open_bit"]) == 0;
    } else if name == "ladder" || name == "vine" || name == "glow_lichen" || ends("wall_sign") {
        p.shape = Shape::Panel { side: [0, 0, 1, 0, 3, 2][(state_int(states, &["facing_direction"]).clamp(0, 5)) as usize], depth: 1 };
        p.layer = Layer::Cutout;
        p.collides = name == "ladder";
        if name == "vine" {
            p.tint = Tint::Foliage;
        }
    } else if ends("_fence") || ends("_wall") || ends("_fence_gate") || name == "fence_gate" || ends("hanging_sign") || ends("standing_sign") {
        p.shape = Shape::Fence;
        p.collides = !has("sign") && state_int(states, &["open_bit"]) == 0;
    } else if ends("_pane") || matches!(name, "iron_bars") || ends("_bars") {
        p.shape = Shape::Pane;
        p.layer = Layer::Cutout;
    } else if has("torch") && name != "torchflower" || name == "lever" || ends("_button") || name == "end_rod" || ends("candle") || name == "lightning_rod" {
        p.shape = Shape::Torch;
        p.layer = Layer::Cutout;
        p.collides = false;
    } else if name == "cactus" {
        p.shape = Shape::Cactus;
        p.layer = Layer::Cutout;
    } else if CROSS.contains(&name) || ends("_sapling") || ends("_tulip") || ends("_coral") || ends("_coral_fan") || ends("_stem") && (has("melon") || has("pumpkin")) || ends("_bud") {
        p.shape = Shape::Cross;
        p.layer = Layer::Cutout;
        p.collides = false;
        p.hardness = 0.0;
        if matches!(name, "short_grass" | "fern" | "tallgrass" | "tall_grass" | "large_fern" | "bush") {
            p.tint = Tint::Grass;
        }
    } else if matches!(name, "farmland" | "grass_path" | "dirt_path") {
        p.shape = Shape::Slice { bottom: 0, top: 15 };
    } else if ends("bed") && name != "bedrock" {
        p.shape = Shape::Slice { bottom: 0, top: 9 };
    } else if name == "enchanting_table" {
        p.shape = Shape::Slice { bottom: 0, top: 12 };
    } else if ends("leaves") || ends("leaves_flowered") {
        p.layer = Layer::Cutout;
        p.opaque = false;
        p.hardness = 0.2;
        if !has("cherry") && !has("azalea") && !has("pale_oak") {
            p.tint = Tint::Foliage;
        }
    } else if has("glass") || name == "slime" || name == "honey_block" || name == "ice" || name == "portal" {
        p.layer = if name == "glass" { Layer::Cutout } else { Layer::Translucent };
        p.opaque = false;
        p.self_cull = true;
        p.hardness = 0.3;
        p.collides = name != "portal";
    } else if matches!(name, "mob_spawner" | "trial_spawner" | "vault") || has("grate") || name == "mangrove_roots" {
        p.layer = Layer::Cutout;
        p.opaque = false;
    }
    if name == "grass_block" {
        p.tint = Tint::Grass;
    }
    if p.shape != Shape::Cube {
        p.opaque = false;
    }
    p.emission = p.emission.max(match name {
        "glowstone" | "sea_lantern" | "beacon" | "shroomlight" | "lit_pumpkin" | "fire" | "campfire" | "lantern" | "jack_o_lantern" => 15,
        "torch" | "end_rod" => 14,
        "soul_torch" | "soul_lantern" | "soul_fire" | "soul_campfire" | "crying_obsidian" => 10,
        "redstone_torch" | "glow_lichen" => 7,
        "magma" => 3,
        "amethyst_cluster" => 5,
        _ if ends("froglight") => 15,
        _ if name.starts_with("lit_") => 13,
        _ => 0,
    });
    let soil = ["dirt", "grass_block", "sand", "red_sand", "gravel", "clay", "podzol", "mycelium", "farmland", "snow"];
    if matches!(name, "bedrock" | "barrier" | "command_block" | "end_portal_frame") {
        p.hardness = -1.0;
    } else if soil.contains(&name) {
        p.hardness = 0.5;
    } else if ends("_log") || ends("_planks") || ends("_wood") {
        p.hardness = 2.0;
    } else if name.starts_with("deepslate") || ends("_ore") {
        p.hardness = 3.0;
    } else if has("obsidian") {
        p.hardness = 50.0;
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn air_hash_matches_bedrock() {
        assert_eq!(network_hash("minecraft:air", &States::new()) as i32, -604_749_536);
    }

    #[test]
    fn shapes() {
        let mut r = Registry::default();
        r.intern("air", States::new());
        let slab = r.intern("oak_slab", [("minecraft:vertical_half".to_string(), StateValue::String("top".into()))].into());
        assert_eq!(r.props(slab).shape, Shape::Slice { bottom: 8, top: 16 });
        let stone = r.intern("stone", States::new());
        assert!(r.props(stone).opaque);
        assert_eq!(r.intern("minecraft:stone", States::new()), stone);
        let bedrock = r.intern("bedrock", States::new());
        assert_eq!(r.props(bedrock).shape, Shape::Cube);
        let double = r.intern("oak_double_slab", States::new());
        assert!(r.props(double).opaque);
    }

    #[test]
    fn vanilla_permutations() {
        let json = br#"{"block_properties":[{"name":"a","type":"bool","values":[{"value":false},{"value":true}]},
            {"name":"b","type":"int","values":[{"value":0},{"value":1},{"value":2}]}],
            "data_items":[{"name":"minecraft:x","properties":[{"name":"a"},{"name":"b"}]}]}"#;
        let mut r = Registry::default();
        r.intern("air", States::new());
        assert_eq!(r.load_vanilla(json).unwrap(), 6);
        let id = r.intern_name("x");
        assert_eq!(r.by_hash(r.def(id).hash), Some(id));
        assert_eq!(r.from_network(r.to_network(id, false), false), Some(id));
    }
}
