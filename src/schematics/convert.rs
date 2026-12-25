//! Java <-> Bedrock block states.
//!
//! Most names match since Bedrock's flattening. Orientation states are translated for the common
//! families; a state with no counterpart falls back to the Bedrock default for that block.

use crate::world::block::{BlockId, BlockRef, StateValue, States, registry, registry_mut};
use std::collections::BTreeMap;

pub type JavaProps = BTreeMap<String, String>;

/// `(java, bedrock)` for names that still differ.
const NAMES: &[(&str, &str)] = &[
    ("snow_block", "snow"),
    ("snow", "snow_layer"),
    ("spawner", "mob_spawner"),
    ("cobweb", "web"),
    ("dead_bush", "deadbush"),
    ("sugar_cane", "reeds"),
    ("lily_pad", "waterlily"),
    ("bricks", "brick_block"),
    ("nether_bricks", "nether_brick"),
    ("red_nether_bricks", "red_nether_brick"),
    ("end_stone_bricks", "end_bricks"),
    ("nether_quartz_ore", "quartz_ore"),
    ("terracotta", "hardened_clay"),
    ("magma_block", "magma"),
    ("slime_block", "slime"),
    ("melon", "melon_block"),
    ("jack_o_lantern", "lit_pumpkin"),
    ("note_block", "noteblock"),
    ("powered_rail", "golden_rail"),
    ("dirt_path", "grass_path"),
    ("nether_portal", "portal"),
    ("oak_door", "wooden_door"),
    ("oak_trapdoor", "trapdoor"),
    ("oak_fence_gate", "fence_gate"),
    ("oak_button", "wooden_button"),
    ("oak_pressure_plate", "wooden_pressure_plate"),
    ("stone_stairs", "normal_stone_stairs"),
    ("cobblestone_stairs", "stone_stairs"),
    ("stone_slab", "normal_stone_slab"),
    ("wall_torch", "torch"),
    ("redstone_wall_torch", "redstone_torch"),
    ("soul_wall_torch", "soul_torch"),
    ("light_gray_glazed_terracotta", "silver_glazed_terracotta"),
    ("cave_air", "air"),
    ("void_air", "air"),
    ("large_fern", "large_fern"),
    ("tall_grass", "tall_grass"),
];

fn strip(n: &str) -> &str {
    n.strip_prefix("minecraft:").unwrap_or(n)
}

const CARDINAL: [&str; 4] = ["south", "west", "north", "east"];

pub fn from_java(name: &str, props: &JavaProps) -> BlockId {
    let java = strip(name);
    let base = NAMES.iter().find(|(j, _)| *j == java).map_or(java, |(_, b)| b);
    let mut bedrock = format!("minecraft:{base}");
    let get = |k: &str| props.get(k).map(String::as_str);
    let mut s = States::new();
    let text = |v: &str| StateValue::String(v.into());
    let bit = |b: bool| StateValue::Byte(i8::from(b));
    if let Some(a) = get("axis") {
        s.insert("pillar_axis".into(), text(a));
    }
    if java.ends_with("_slab") {
        match get("type") {
            Some("double") => {
                bedrock = match java.strip_suffix("_slab") {
                    Some(b) if java.contains("cut_copper") => format!("minecraft:{}", b.replace("cut_copper", "double_cut_copper") + "_slab"),
                    Some("stone") => "minecraft:normal_stone_double_slab".into(),
                    Some(b) => format!("minecraft:{b}_double_slab"),
                    None => bedrock,
                }
            }
            t => {
                s.insert("minecraft:vertical_half".into(), text(t.unwrap_or("bottom")));
            }
        }
    }
    let facing = get("facing");
    if java.ends_with("_stairs") {
        let d = match facing {
            Some("east") => 0,
            Some("west") => 1,
            Some("south") => 2,
            _ => 3,
        };
        s.insert("weirdo_direction".into(), StateValue::Int(d));
        s.insert("upside_down_bit".into(), bit(get("half") == Some("top")));
    } else if let Some(f) = facing {
        s.insert("minecraft:cardinal_direction".into(), text(f));
        s.insert("minecraft:facing_direction".into(), text(f));
        let six = ["down", "up", "north", "south", "west", "east"].iter().position(|d| *d == f).unwrap_or(0);
        s.insert("facing_direction".into(), StateValue::Int(six as i32));
        if let Some(d) = CARDINAL.iter().position(|d| *d == f) {
            // Trapdoors use their own east/west/south/north numbering.
            let d = if java.ends_with("trapdoor") { ["east", "west", "south", "north"].iter().position(|x| *x == f).unwrap_or(0) } else { d };
            s.insert("direction".into(), StateValue::Int(d as i32));
        }
        if java.ends_with("torch") {
            let on = match f {
                "north" => "south",
                "south" => "north",
                "west" => "east",
                _ => "west",
            };
            s.insert("torch_facing_direction".into(), text(on));
        }
    }
    if let Some(o) = get("open") {
        s.insert("open_bit".into(), bit(o == "true"));
    }
    if java.ends_with("trapdoor") {
        s.insert("upside_down_bit".into(), bit(get("half") == Some("top")));
    }
    if java.ends_with("_door") {
        s.insert("upper_block_bit".into(), bit(get("half") == Some("upper")));
        s.insert("door_hinge_bit".into(), bit(get("hinge") == Some("right")));
    }
    if java == "snow"
        && let Some(l) = get("layers").and_then(|l| l.parse::<i32>().ok())
    {
        s.insert("height".into(), StateValue::Int(l - 1));
    }
    if java.ends_with("_leaves") {
        s.insert("persistent_bit".into(), bit(get("persistent") == Some("true")));
    }
    if let Some(a) = get("age").and_then(|a| a.parse().ok()) {
        s.insert("age".into(), StateValue::Int(a));
        s.insert("growth".into(), StateValue::Int(a));
    }
    if matches!(java, "water" | "lava")
        && let Some(l) = get("level").and_then(|l| l.parse().ok())
    {
        s.insert("liquid_depth".into(), StateValue::Int(l));
    }
    let states = {
        let r = registry();
        if r.has_vanilla() {
            r.complete(&bedrock, &s)
        } else {
            // Without the vanilla tables keep only states the family certainly has.
            let keep: &[&str] = if java.ends_with("_stairs") { &["weirdo_direction", "upside_down_bit"] } else { &["pillar_axis", "minecraft:vertical_half", "height", "liquid_depth"] };
            s.into_iter().filter(|(k, _)| keep.contains(&k.as_str())).collect()
        }
    };
    registry_mut().intern(&bedrock, states)
}

pub fn to_java(b: &BlockRef) -> (String, JavaProps) {
    let bedrock = strip(&b.name);
    let mut java = NAMES.iter().find(|(_, x)| *x == bedrock).map_or(bedrock, |(j, _)| j).to_string();
    let mut p = JavaProps::new();
    let text = |k: &str| match b.states.get(k) {
        Some(StateValue::String(s)) => Some(s.clone()),
        _ => None,
    };
    let int = |k: &str| match b.states.get(k) {
        Some(StateValue::Int(i)) => Some(*i),
        Some(StateValue::Byte(i)) => Some(i32::from(*i)),
        _ => None,
    };
    let mut put = |k: &str, v: &str| {
        p.insert(k.into(), v.into());
    };
    if let Some(a) = text("pillar_axis") {
        put("axis", &a);
    }
    if java.ends_with("_double_slab") || java.contains("double_cut_copper_slab") {
        java = java.replace("_double_slab", "_slab").replace("double_cut", "cut").replace("normal_stone_slab", "stone_slab");
        put("type", "double");
    } else if let Some(h) = text("minecraft:vertical_half") {
        put("type", &h);
    }
    if java.ends_with("_stairs") {
        put("facing", ["east", "west", "south", "north"][int("weirdo_direction").unwrap_or(0).rem_euclid(4) as usize]);
        put("half", if int("upside_down_bit") == Some(1) { "top" } else { "bottom" });
    } else if java.ends_with("trapdoor") {
        put("facing", ["east", "west", "south", "north"][int("direction").unwrap_or(0).rem_euclid(4) as usize]);
        put("half", if int("upside_down_bit") == Some(1) { "top" } else { "bottom" });
    } else if let Some(d) = text("minecraft:cardinal_direction").or_else(|| text("minecraft:facing_direction")) {
        put("facing", &d);
    } else if let Some(f) = int("facing_direction") {
        put("facing", ["down", "up", "north", "south", "west", "east"][f.clamp(0, 5) as usize]);
    }
    if java.ends_with("_door") {
        put("half", if int("upper_block_bit") == Some(1) { "upper" } else { "lower" });
        put("hinge", if int("door_hinge_bit") == Some(1) { "right" } else { "left" });
    }
    if let Some(o) = int("open_bit") {
        put("open", if o == 1 { "true" } else { "false" });
    }
    if java == "snow" {
        put("layers", &(int("height").unwrap_or(0) + 1).to_string());
    }
    if java.ends_with("_leaves") {
        put("persistent", if int("persistent_bit") == Some(1) { "true" } else { "false" });
    }
    if matches!(java.as_str(), "water" | "lava") {
        put("level", &int("liquid_depth").unwrap_or(0).to_string());
    }
    (format!("minecraft:{java}"), p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stairs_and_names() {
        let props: JavaProps = [("facing", "south"), ("half", "top")].map(|(k, v)| (k.to_string(), v.to_string())).into();
        let id = from_java("minecraft:oak_stairs", &props);
        let b = registry().def(id).to_ref();
        assert_eq!(b.states["weirdo_direction"], StateValue::Int(2));
        assert_eq!(to_java(&b), ("minecraft:oak_stairs".into(), props));
        let name = |java: &str, p: &JavaProps| {
            let id = from_java(java, p); // must finish before the read lock is taken
            registry().def(id).name.to_string()
        };
        assert_eq!(name("minecraft:cobweb", &JavaProps::new()), "minecraft:web");
        let double: JavaProps = [("type".to_string(), "double".to_string())].into();
        assert_eq!(name("minecraft:oak_slab", &double), "minecraft:oak_double_slab");
    }
}
