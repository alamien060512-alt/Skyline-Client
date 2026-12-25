//! The Java-style `F3` overlay text.

use super::terrain::Stats;
use crate::physics::Player;
use crate::world::ClientWorld;
use crate::world::block::registry;
use glam::IVec3;

pub struct DebugInfo<'a> {
    pub fps: f32,
    pub frame_ms: f32,
    pub world: &'a ClientWorld,
    pub player: &'a Player,
    pub stats: Stats,
    pub adapter: &'a wgpu::AdapterInfo,
    pub indirect: bool,
    pub size: (u32, u32),
    pub target: Option<IVec3>,
    pub session: &'a str,
    pub ping: Option<u32>,
    pub render_distance: u32,
    pub lod_distance: u32,
    pub shader: Option<&'a str>,
}

pub fn direction(yaw: f32) -> (&'static str, &'static str) {
    [("south", "+Z"), ("west", "-X"), ("north", "-Z"), ("east", "+X")][((yaw / 90.0).round() as i32).rem_euclid(4) as usize]
}

pub fn biome_name(id: u8) -> &'static str {
    match id {
        0 => "Ocean", 1 => "Plains", 2 => "Desert", 3 => "Mountains", 4 => "Forest", 5 => "Taiga", 6 => "Swamp", 7 => "River",
        8 => "Nether Wastes", 9 => "The End", 10 => "Frozen Ocean", 11 => "Frozen River", 12 => "Snowy Plains", 13 => "Snowy Mountains",
        14 => "Mushroom Fields", 16 => "Beach", 21 => "Jungle", 24 => "Deep Ocean", 25 => "Stony Shore", 26 => "Snowy Beach",
        27 => "Birch Forest", 29 => "Dark Forest", 30 => "Snowy Taiga", 32 => "Old Growth Taiga", 35 => "Savanna", 37 => "Badlands",
        40..=47 => "Warm Ocean", 48 | 49 => "Bamboo Jungle", 178 => "Soul Sand Valley", 179 => "Crimson Forest", 180 => "Warped Forest",
        181 => "Basalt Deltas", 182 => "Jagged Peaks", 183 => "Frozen Peaks", 184 => "Snowy Slopes", 185 => "Grove", 186 => "Meadow",
        187 => "Lush Caves", 188 => "Dripstone Caves", 189 => "Stony Peaks", 190 => "Deep Dark", 191 => "Mangrove Swamp",
        192 => "Cherry Grove", 193 => "Pale Garden", _ => "Unknown",
    }
}

/// Left and right columns.
pub fn lines(d: &DebugInfo<'_>) -> (Vec<String>, Vec<String>) {
    let p = d.player.pos;
    let b = p.floor().as_ivec3();
    let c = (b.x >> 4, b.y >> 4, b.z >> 4);
    let (facing, axis) = direction(d.player.yaw);
    let chunk = d.world.chunks.get(&(c.0, c.2));
    let biome = chunk.map_or("Unloaded", |ch| biome_name(ch.biomes[((b.z & 15) * 16 + (b.x & 15)) as usize]));
    let day = d.world.time.div_euclid(24000);
    let left = vec![
        format!("RustBedrock {} (Bedrock {}, protocol {})", env!("CARGO_PKG_VERSION"), bedrock_protocol::GAME_VERSION, bedrock_protocol::PROTOCOL_VERSION),
        format!("{:.0} fps  {:.1} ms", d.fps, d.frame_ms),
        match d.ping {
            Some(ms) => format!("{} ({ms} ms)", d.session),
            None => d.session.to_string(),
        },
        format!("C: {}/{} chunks, {} sections, {} LOD tiles, {} pending", d.world.chunks.len(), (2 * d.render_distance + 1).pow(2), d.stats.sections, d.stats.tiles, d.stats.pending),
        format!("D: {} + LOD {} chunks", d.render_distance, d.lod_distance),
        format!("E: {} entities", d.world.entities.len()),
        String::new(),
        format!("XYZ: {:.3} / {:.5} / {:.3}", p.x, p.y, p.z),
        format!("Block: {} {} {}", b.x, b.y, b.z),
        format!("Chunk: {} {} {} in {} {} {}", b.x & 15, b.y & 15, b.z & 15, c.0, c.1, c.2),
        format!("Facing: {facing} (towards {axis}) ({:.1} / {:.1})", crate::util::wrap_degrees(d.player.yaw), d.player.pitch),
        format!("Biome: {biome}"),
        format!("Day {day}, time {}", d.world.time.rem_euclid(24000)),
    ];
    let mut right = vec![
        format!("Rust {}bit", usize::BITS),
        crate::util::memory_mib().map_or_else(String::new, |m| format!("Mem: {m} MiB")),
        format!("Terrain: {} MiB, {:.1} M vertices", d.stats.vram_mib, d.stats.vertices as f64 / 1e6),
        String::new(),
        format!("Display: {}x{}", d.size.0, d.size.1),
        d.adapter.name.clone(),
        format!("{:?} {}", d.adapter.backend, d.adapter.driver_info),
        format!("Culling: {}", if d.indirect { "GPU compute + multi-draw indirect" } else { "CPU" }),
        format!("Shaders: {}", d.shader.unwrap_or("off")),
    ];
    if let Some(t) = d.target {
        let reg = registry();
        let def = reg.def(d.world.block(t));
        right.push(String::new());
        right.push(format!("Targeted block: {} {} {}", t.x, t.y, t.z));
        right.push(def.name.to_string());
        for (k, v) in &def.states {
            use crate::world::block::StateValue as S;
            right.push(match v {
                S::Byte(b) => format!("{k}: {}", *b != 0),
                S::Int(i) => format!("{k}: {i}"),
                S::String(s) => format!("{k}: {s}"),
            });
        }
    }
    (left, right)
}

pub const HELP: &[&str] = &[
    "F3 + A  Reload chunks",
    "F3 + B  Hitboxes",
    "F3 + D  Clear chat",
    "F3 + G  Chunk borders",
    "F3 + H  Advanced tooltips",
    "F3 + N  Toggle spectator (own worlds)",
    "F3 + Q  This help",
    "F3 + T  Reload resource packs",
];
