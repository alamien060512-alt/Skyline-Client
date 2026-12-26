//! Resolves block textures through the pack stack into one GPU texture array.

use crate::packs::PackStack;
use crate::schematics::convert::to_java;
use crate::world::block::{BlockDef, registry};
use image::RgbaImage;
use std::collections::HashMap;
use std::sync::Arc;

/// Texture array layer per face: -X, +X, -Y, +Y, -Z, +Z.
pub type Faces = [u16; 6];

const MAX_RES: u32 = 128;

pub struct Terrain {
    pub res: u32,
    pub layers: Vec<RgbaImage>,
    /// Faces per `BlockId`.
    pub faces: Arc<Vec<Faces>>,
    /// Average colour per block's top face; drives LOD, minimap and item tint.
    pub colors: Arc<Vec<[u8; 3]>>,
    by_key: HashMap<String, u16>,
    by_content: HashMap<u64, u16>,
    keys: HashMap<String, Vec<String>>,
    blocks: serde_json::Map<String, serde_json::Value>,
    max_layers: usize,
}

/// Parses JSON that may contain `//` and `/* */` comments, as Bedrock packs do.
pub fn parse_jsonc(bytes: &[u8]) -> serde_json::Result<serde_json::Value> {
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::with_capacity(text.len());
    let mut it = text.trim_start_matches('\u{feff}').chars().peekable();
    let mut in_str = false;
    while let Some(c) = it.next() {
        match c {
            '\\' if in_str => {
                out.push(c);
                out.extend(it.next());
            }
            '"' => {
                in_str = !in_str;
                out.push(c);
            }
            '/' if !in_str && it.peek() == Some(&'/') => {
                while it.peek().is_some_and(|c| *c != '\n') {
                    it.next();
                }
            }
            '/' if !in_str && it.peek() == Some(&'*') => {
                it.next();
                let mut prev = ' ';
                for c in it.by_ref() {
                    if prev == '*' && c == '/' {
                        break;
                    }
                    prev = c;
                }
            }
            _ => out.push(c),
        }
    }
    serde_json::from_str(&out)
}

fn texture_paths(v: &serde_json::Value) -> Vec<String> {
    use serde_json::Value as V;
    match v {
        V::String(s) => vec![s.clone()],
        V::Array(a) => a.iter().flat_map(texture_paths).collect(),
        V::Object(o) => match o.get("path").or_else(|| o.get("variations")).or_else(|| o.get("textures")) {
            Some(p) => texture_paths(p),
            None => vec![],
        },
        _ => vec![],
    }
}

impl Terrain {
    pub fn build(packs: &PackStack, max_layers: usize) -> Self {
        let mut keys = HashMap::new();
        let mut blocks = serde_json::Map::new();
        // Lowest priority first so higher packs override single entries.
        for bytes in packs.read_all("textures/terrain_texture.json").into_iter().rev() {
            match parse_jsonc(&bytes) {
                Ok(v) => {
                    for (k, t) in v.get("texture_data").and_then(|t| t.as_object()).into_iter().flatten() {
                        let p = texture_paths(t);
                        if !p.is_empty() {
                            keys.insert(k.clone(), p);
                        }
                    }
                }
                Err(e) => log::warn!("terrain_texture.json: {e}"),
            }
        }
        for bytes in packs.read_all("blocks.json").into_iter().rev() {
            match parse_jsonc(&bytes) {
                Ok(serde_json::Value::Object(o)) => blocks.extend(o),
                Ok(_) => {}
                Err(e) => log::warn!("blocks.json: {e}"),
            }
        }
        let res = packs.block_resolution().clamp(16, MAX_RES);
        let mut t = Self {
            res,
            layers: vec![missing(res)],
            faces: Arc::default(),
            colors: Arc::default(),
            by_key: HashMap::new(),
            by_content: HashMap::new(),
            keys,
            blocks,
            max_layers,
        };
        t.extend(packs);
        log::info!("{} block states use {} texture layers of {max_layers}", t.faces.len(), t.layers.len());
        t
    }

    /// Resolves states interned since the last call. Returns true if anything was added.
    pub fn extend(&mut self, packs: &PackStack) -> bool {
        let reg = registry();
        if self.faces.len() == reg.len() {
            return false;
        }
        let mut faces = self.faces.to_vec();
        let mut colors = self.colors.to_vec();
        // Permutations of one block share textures except for axis rotation.
        let mut cache: HashMap<(Arc<str>, u8), Faces> = HashMap::new();
        for i in faces.len()..reg.len() {
            let def = reg.def(crate::world::block::BlockId(i as u32));
            let axis = match def.states.get("pillar_axis") {
                Some(crate::world::block::StateValue::String(a)) if a == "x" => 1,
                Some(crate::world::block::StateValue::String(a)) if a == "z" => 2,
                _ => 0,
            };
            let f = *cache.entry((def.name.clone(), axis)).or_insert_with(|| {
                let [w, e, d, u, n, s] = self.block_faces(def, packs);
                match axis {
                    1 => [d, u, n, s, w, e],
                    2 => [w, e, n, s, d, u],
                    _ => [w, e, d, u, n, s],
                }
            });
            faces.push(f);
            colors.push(average(&self.layers[f[3] as usize]));
        }
        self.faces = Arc::new(faces);
        self.colors = Arc::new(colors);
        true
    }

    fn block_faces(&mut self, def: &BlockDef, packs: &PackStack) -> Faces {
        let name = def.name.strip_prefix("minecraft:").unwrap_or(&def.name).to_string();
        if def.props.is_air() {
            return [0; 6];
        }
        const SIDES: [[&str; 2]; 6] = [["west", "side"], ["east", "side"], ["down", "down"], ["up", "up"], ["north", "side"], ["south", "side"]];
        let entry = self.blocks.get(&name).or_else(|| self.blocks.get(&*def.name)).or_else(|| self.blocks.get(legacy_name(&name))).and_then(|b| b.get("textures")).cloned();
        let java = to_java(&def.to_ref()).0.replace("minecraft:", "");
        std::array::from_fn(|i| {
            let key = match &entry {
                Some(serde_json::Value::String(s)) => Some(s.clone()),
                Some(serde_json::Value::Object(o)) => {
                    SIDES[i].iter().chain(["side", "up"].iter()).find_map(|s| o.get(*s)).and_then(|v| v.as_str()).map(str::to_string)
                }
                _ => None,
            };
            let cache_key = format!("{}|{java}|{}", key.as_deref().unwrap_or(&name), SIDES[i][1]);
            if let Some(l) = self.by_key.get(&cache_key) {
                return *l;
            }
            let img = self.load(key.as_deref(), &java, SIDES[i][1], packs).unwrap_or_else(|| procedural(&name, i, self.res));
            let layer = self.push(img);
            self.by_key.insert(cache_key, layer);
            layer
        })
    }

    fn load(&self, key: Option<&str>, java: &str, side: &str, packs: &PackStack) -> Option<RgbaImage> {
        let bedrock: Vec<String> = key.and_then(|k| self.keys.get(k)).cloned().unwrap_or_default();
        let java_names: Vec<String> = match side {
            "up" => vec![format!("{java}_top"), java.into()],
            "down" => vec![format!("{java}_bottom"), format!("{java}_top"), java.into()],
            _ => vec![format!("{java}_side"), java.into()],
        };
        // grass_block's underside is plain dirt in Java packs.
        let java_names = if java == "grass_block" && side == "down" { vec!["dirt".into()] } else { java_names };
        let mut img = packs.block_texture(bedrock.first().map(String::as_str), &java_names)?;
        if img.1 && java == "grass_block" && side == "side" {
            // Java keeps the tinted fringe in a separate overlay; fold it into the alpha mask.
            let overlay = packs.block_texture(None, &["grass_block_side_overlay".into()]).map(|o| fit(o.0, img.0.width()));
            for (x, y, p) in img.0.enumerate_pixels_mut() {
                p.0[3] = 0;
                if let Some(o) = overlay.as_ref().map(|o| o.get_pixel(x, y.min(o.height() - 1))).filter(|o| o.0[3] > 0) {
                    *p = image::Rgba([o.0[0], o.0[1], o.0[2], 255]);
                }
            }
        }
        Some(fit(img.0, self.res))
    }

    /// Adds a layer, or reuses an identical one: many blocks share a texture and layers are scarce.
    fn push(&mut self, img: RgbaImage) -> u16 {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        img.as_raw().hash(&mut h);
        let hash = h.finish();
        if let Some(l) = self.by_content.get(&hash).filter(|l| self.layers[usize::from(**l)] == img) {
            return *l;
        }
        if self.layers.len() >= self.max_layers {
            log::warn!("texture array is full ({} layers)", self.max_layers);
            return 0;
        }
        self.layers.push(img);
        let layer = (self.layers.len() - 1) as u16;
        self.by_content.insert(hash, layer);
        layer
    }
}

/// Names `blocks.json` still uses for blocks that were renamed since.
fn legacy_name(name: &str) -> &str {
    match name {
        "grass_block" => "grass",
        "sea_lantern" => "seaLantern",
        "trip_wire" => "tripWire",
        "iron_chain" => "chain",
        "underwater_tnt" => "tnt",
        "underwater_torch" => "torch",
        "piston_arm_collision" => "pistonArmCollision",
        "sticky_piston_arm_collision" => "stickyPistonArmCollision",
        n if n.starts_with("colored_torch") => "torch",
        n => n.strip_prefix("hard_").unwrap_or(n), // Education Edition glass
    }
}

/// First animation frame, scaled to `res` with nearest sampling to stay crisp.
fn fit(img: RgbaImage, res: u32) -> RgbaImage {
    let w = img.width().max(1);
    let img = if img.height() > w { image::imageops::crop_imm(&img, 0, 0, w, w).to_image() } else { img };
    if img.dimensions() == (res, res) {
        return img;
    }
    let filter = if img.width() > res { image::imageops::FilterType::Triangle } else { image::imageops::FilterType::Nearest };
    image::imageops::resize(&img, res, res, filter)
}

fn missing(res: u32) -> RgbaImage {
    RgbaImage::from_fn(res, res, |x, y| if (x < res / 2) == (y < res / 2) { image::Rgba([0, 0, 0, 255]) } else { image::Rgba([248, 0, 248, 255]) })
}

fn average(img: &RgbaImage) -> [u8; 3] {
    let (mut sum, mut n) = ([0u64; 3], 0u64);
    for p in img.pixels().filter(|p| p.0[3] > 16) {
        (0..3).for_each(|i| sum[i] += u64::from(p.0[i]));
        n += 1;
    }
    sum.map(|s| (s / n.max(1)) as u8)
}

/// Original stand-in art used until the vanilla pack is installed.
fn procedural(name: &str, face: usize, res: u32) -> RgbaImage {
    const COLORS: &[(&str, [u8; 3])] = &[
        ("grass_block", [150, 150, 150]), ("short_grass", [140, 140, 140]), ("leaves", [130, 130, 130]), ("dirt", [134, 96, 67]),
        ("deepslate", [80, 80, 84]), ("sandstone", [216, 203, 155]), ("red_sand", [190, 102, 33]), ("sand", [219, 207, 163]),
        ("gravel", [131, 127, 126]), ("snow", [249, 254, 254]), ("water", [170, 170, 170]), ("lava", [207, 92, 15]),
        ("planks", [162, 130, 78]), ("log", [109, 85, 50]), ("glass", [200, 225, 235]), ("coal", [90, 90, 90]),
        ("iron", [180, 165, 150]), ("gold", [246, 208, 61]), ("diamond", [98, 237, 228]), ("brick", [150, 97, 83]),
        ("bedrock", [60, 60, 60]), ("glowstone", [220, 180, 110]), ("cactus", [85, 127, 43]), ("poppy", [200, 40, 30]),
        ("torch", [255, 216, 0]), ("cobble", [115, 115, 115]), ("stone", [125, 125, 125]), ("wool", [230, 230, 230]),
        ("oak", [162, 130, 78]), ("spruce", [114, 84, 48]),
    ];
    let seed = name.bytes().fold(0x9E37u64, |h, b| h.wrapping_mul(31).wrapping_add(b.into()));
    let base = COLORS.iter().find(|(k, _)| name.contains(k)).map_or_else(|| [80 + (seed % 140) as u8, 80 + (seed / 7 % 140) as u8, 80 + (seed / 53 % 140) as u8], |c| c.1);
    let px = |x: u32, y: u32| {
        let (x, y) = ((x * 16 / res) as i32, (y * 16 / res) as i32);
        let n = (crate::world::worldgen::hash3(seed, x, face as i32, y) % 40) as i32 - 20;
        let mut c = base.map(|v| (i32::from(v) + n).clamp(0, 255) as u8);
        let mut a = 255;
        if name == "grass_block" && (face / 2 != 1) {
            // Sides: tinted fringe over dirt, following the vanilla alpha-mask convention.
            if y > 3 + (n & 1) {
                c = [134, 96, 67].map(|v: i32| (v + n).clamp(0, 255) as u8);
                a = 0;
            }
        } else if name == "grass_block" && face == 2 {
            c = [134, 96, 67].map(|v: i32| (v + n).clamp(0, 255) as u8);
        } else if name == "glass" {
            a = if x == 0 || y == 0 || x == 15 || y == 15 || (x + y == 9 && x < 7) { 255 } else { 0 };
        } else if name.contains("leaves") {
            a = if n < -12 { 0 } else { 255 };
        } else if name != "grass_block" && (name.contains("grass") || name.contains("poppy")) {
            let stem = (x * 7 + 3) % 5 == 0 && y > 15 - (crate::world::worldgen::hash3(seed, x, 0, 0) % 13) as i32;
            let flower = name.contains("poppy") && (5..11).contains(&x) && (2..8).contains(&y);
            a = if flower || (stem && !name.contains("poppy")) || (name.contains("poppy") && x == 8 && y > 7) { 255 } else { 0 };
        } else if name == "water" {
            a = 170;
        } else if name.contains("planks") && y % 4 == 3 {
            c = c.map(|v| v / 4 * 3);
        }
        image::Rgba([c[0], c[1], c[2], a])
    };
    RgbaImage::from_fn(res, res, px)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jsonc() {
        let v = parse_jsonc(b"// c\n{\"a\": \"http://x\", /* y */ \"b\": 1}").unwrap();
        assert_eq!(v["a"], "http://x");
        assert_eq!(v["b"], 1);
    }

    #[test]
    fn builds_without_any_pack() {
        crate::world::block::registry_mut().intern_name("stone");
        let t = Terrain::build(&PackStack::default(), 2048);
        assert_eq!(t.faces.len(), registry().len());
        assert!(t.layers.len() > 1 && t.layers.iter().all(|l| l.dimensions() == (16, 16)));
    }
}
