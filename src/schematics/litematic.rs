//! `.litematic`: gzipped big-endian NBT with one tightly bit-packed long array per region.

use super::convert::{JavaProps, from_java, to_java};
use super::{Schematic, checked_volume};
use crate::world::block::{BlockId, registry};
use crate::world::nbt::{Value, ValueExt, compound, read_java, write_java_gz};
use anyhow::{Context, Result, ensure};
use glam::IVec3;

fn vec3(v: &Value) -> Option<IVec3> {
    Some(IVec3::new(v.int_at("x")? as i32, v.int_at("y")? as i32, v.int_at("z")? as i32))
}

pub fn java_palette(list: &[Value]) -> Vec<BlockId> {
    list.iter()
        .map(|e| {
            let props: JavaProps = e
                .get("Properties")
                .and_then(|p| p.map())
                .map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), v.text()?.to_string()))).collect())
                .unwrap_or_default();
            from_java(e.text_at("Name").unwrap_or("minecraft:air"), &props)
        })
        .collect()
}

fn width(palette: usize) -> usize {
    (usize::BITS - palette.saturating_sub(1).leading_zeros()).max(2) as usize
}

/// Litematica packs entries across long boundaries (the pre-1.16 layout).
fn unpack(longs: &[i64], bits: usize, i: usize) -> usize {
    let start = i * bits;
    let (w, o) = (start / 64, start % 64);
    let mut v = longs[w] as u64 >> o;
    if o + bits > 64 {
        v |= (longs[w + 1] as u64) << (64 - o);
    }
    (v & ((1 << bits) - 1)) as usize
}

pub fn read(bytes: &[u8]) -> Result<Schematic> {
    let root = read_java(bytes)?;
    let regions = root.get("Regions").and_then(|r| r.map()).context("not a litematic: no Regions")?;
    struct Region {
        origin: IVec3,
        size: IVec3,
        palette: Vec<BlockId>,
        longs: Vec<i64>,
    }
    let mut parsed = Vec::new();
    for (name, r) in regions {
        let pos = r.get("Position").and_then(vec3).with_context(|| format!("region {name}: Position"))?;
        let raw = r.get("Size").and_then(vec3).with_context(|| format!("region {name}: Size"))?;
        ensure!(raw.cmpne(IVec3::ZERO).all() && raw.cmpgt(IVec3::splat(-4097)).all(), "region {name} has invalid size {raw}");
        // Negative sizes extend towards negative coordinates from Position.
        let origin = pos + raw.min(IVec3::splat(-1)) + 1;
        let origin = IVec3::select(raw.cmplt(IVec3::ZERO), origin, pos);
        let size = raw.abs();
        let volume = checked_volume(size)?;
        let palette = java_palette(r.get("BlockStatePalette").and_then(|p| p.list()).context("BlockStatePalette")?);
        let longs = r.get("BlockStates").and_then(|p| p.longs()).context("BlockStates")?;
        ensure!(!palette.is_empty(), "region {name} has an empty palette");
        ensure!(longs.len() * 64 >= volume * width(palette.len()), "region {name} is truncated");
        parsed.push(Region { origin, size, palette, longs });
    }
    ensure!(!parsed.is_empty(), "litematic has no regions");
    let lo = parsed.iter().map(|r| r.origin).reduce(IVec3::min).expect("non-empty");
    let hi = parsed.iter().map(|r| r.origin.saturating_add(r.size)).reduce(IVec3::max).expect("non-empty");
    let meta = root.get("Metadata");
    let text = |k: &str| meta.and_then(|m| m.text_at(k)).unwrap_or_default().to_string();
    let mut out = Schematic::new(&text("Name"), hi.saturating_sub(lo))?;
    out.author = text("Author");
    for r in parsed {
        let bits = width(r.palette.len());
        for i in 0..r.size.x as usize * r.size.y as usize * r.size.z as usize {
            let id = r.palette.get(unpack(&r.longs, bits, i)).copied().unwrap_or(BlockId::AIR);
            if id != BlockId::AIR {
                let i = i as i32;
                let p = IVec3::new(i % r.size.x, i / (r.size.x * r.size.z), i / r.size.x % r.size.z);
                out.set(r.origin - lo + p, id)?;
            }
        }
    }
    Ok(out)
}

pub fn write(s: &Schematic) -> Result<Vec<u8>> {
    let bits = width(s.palette.len());
    let mut longs = vec![0i64; (s.blocks.len() * bits).div_ceil(64)];
    for (i, v) in s.blocks.iter().enumerate() {
        let (w, o) = (i * bits / 64, i * bits % 64);
        longs[w] |= (u64::from(*v) << o) as i64;
        if o + bits > 64 {
            longs[w + 1] |= (u64::from(*v) >> (64 - o)) as i64;
        }
    }
    let palette = {
        let reg = registry();
        s.palette
            .iter()
            .map(|b| {
                let (name, props) = to_java(&reg.def(*b).to_ref());
                let mut e = vec![("Name".to_string(), Value::String(name))];
                if !props.is_empty() {
                    e.push(("Properties".into(), Value::Compound(props.into_iter().map(|(k, v)| (k, Value::String(v))).collect())));
                }
                Value::Compound(e.into_iter().collect())
            })
            .collect()
    };
    let xyz = |v: IVec3| compound([("x", Value::Int(v.x)), ("y", Value::Int(v.y)), ("z", Value::Int(v.z))]);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    let region = compound([
        ("Position", xyz(IVec3::ZERO)),
        ("Size", xyz(s.size)),
        ("BlockStatePalette", Value::List(palette)),
        ("BlockStates", Value::LongArray(longs)),
        ("TileEntities", Value::List(vec![])),
        ("Entities", Value::List(vec![])),
        ("PendingBlockTicks", Value::List(vec![])),
        ("PendingFluidTicks", Value::List(vec![])),
    ]);
    let name = if s.name.is_empty() { "Unnamed" } else { &s.name };
    write_java_gz(&compound([
        ("Version", Value::Int(6)),
        ("SubVersion", Value::Int(1)),
        ("MinecraftDataVersion", Value::Int(3953)),
        (
            "Metadata",
            compound([
                ("Name", Value::String(name.into())),
                ("Author", Value::String(s.author.clone())),
                ("Description", Value::String("Exported by RustBedrock".into())),
                ("RegionCount", Value::Int(1)),
                ("TotalBlocks", Value::Int(s.block_count() as i32)),
                ("TotalVolume", Value::Int(s.blocks.len() as i32)),
                ("TimeCreated", Value::Long(now)),
                ("TimeModified", Value::Long(now)),
                ("EnclosingSize", xyz(s.size)),
            ]),
        ),
        ("Regions", Value::Compound([(name.to_string(), region)].into())),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let s = crate::schematics::sample();
        let back = read(&write(&s).unwrap()).unwrap();
        assert_eq!((back.size, back.name.as_str()), (s.size, "Sample"));
        for (p, id) in s.iter() {
            assert_eq!(back.get(p), id, "{p}");
        }
    }

    #[test]
    fn negative_region_size() {
        let r = compound([
            ("Position", compound([("x", Value::Int(1)), ("y", Value::Int(0)), ("z", Value::Int(0))])),
            ("Size", compound([("x", Value::Int(-2)), ("y", Value::Int(1)), ("z", Value::Int(1))])),
            (
                "BlockStatePalette",
                Value::List(vec![compound([("Name", Value::String("minecraft:air".into()))]), compound([("Name", Value::String("minecraft:stone".into()))])]),
            ),
            ("BlockStates", Value::LongArray(vec![0b0100])),
        ]);
        let doc = compound([("Regions", Value::Compound([("r".to_string(), r)].into()))]);
        let s = read(&write_java_gz(&doc).unwrap()).unwrap();
        assert_eq!(s.size, IVec3::new(2, 1, 1));
        assert_eq!(s.get(IVec3::ZERO), BlockId::AIR);
        assert_ne!(s.get(IVec3::X), BlockId::AIR);
    }

    #[test]
    fn rejects_junk() {
        assert!(read(b"nope").is_err());
        assert!(checked_volume(IVec3::splat(4000)).is_err());
    }
}
