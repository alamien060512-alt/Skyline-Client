//! Sponge schematics (`.schem`), versions 2 and 3.

use super::convert::{JavaProps, from_java, to_java};
use super::{Schematic, checked_volume};
use crate::world::block::{BlockId, registry};
use crate::world::nbt::{Value, ValueExt, compound, read_java, write_java_gz};
use anyhow::{Context, Result, bail, ensure};
use glam::IVec3;

/// `minecraft:oak_log[axis=y]`.
fn parse_state(s: &str) -> BlockId {
    let (name, props) = s.split_once('[').unwrap_or((s, ""));
    let props: JavaProps = props.trim_end_matches(']').split(',').filter_map(|p| p.split_once('=')).map(|(k, v)| (k.into(), v.into())).collect();
    from_java(name, &props)
}

fn state_string(id: BlockId) -> String {
    let (name, props) = to_java(&registry().def(id).to_ref());
    if props.is_empty() {
        name
    } else {
        format!("{name}[{}]", props.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(","))
    }
}

pub fn read(bytes: &[u8]) -> Result<Schematic> {
    let root = read_java(bytes)?;
    let s = root.get("Schematic").unwrap_or(&root);
    let dim = |k: &str| s.int_at(k).map(|v| (v as i16 as u16).into()).with_context(|| format!("not a Sponge schematic: no {k}"));
    let size = IVec3::new(dim("Width")?, dim("Height")?, dim("Length")?);
    let volume = checked_volume(size)?;
    let (palette, data) = match s.get("Blocks") {
        Some(b) => (b.get("Palette"), b.get("Data")),
        None => (s.get("Palette"), s.get("BlockData")),
    };
    let palette = palette.and_then(|p| p.map()).context("Palette")?;
    let data = data.and_then(|d| d.raw_bytes()).context("block data")?;
    let mut ids = vec![BlockId::AIR; palette.len()];
    for (k, v) in palette {
        let i = v.int().unwrap_or(-1);
        ensure!((0..palette.len() as i64).contains(&i), "palette index {i} is out of range");
        ids[i as usize] = parse_state(k);
    }
    let name = s.get("Metadata").and_then(|m| m.text_at("Name")).unwrap_or_default();
    let mut out = Schematic::new(name, size)?;
    let mut it = data.iter();
    for i in 0..volume as i32 {
        let mut v = 0usize;
        for shift in (0..).step_by(7) {
            ensure!(shift < 35, "varint is too long");
            let Some(b) = it.next() else { bail!("block data is truncated") };
            v |= usize::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                break;
            }
        }
        let id = ids.get(v).copied().context("block index outside the palette")?;
        if id != BlockId::AIR {
            out.set(IVec3::new(i % size.x, i / (size.x * size.z), i / size.x % size.z), id)?;
        }
    }
    Ok(out)
}

pub fn write(s: &Schematic) -> Result<Vec<u8>> {
    // Distinct Bedrock states can map to one Java state, so indices are merged here.
    let mut palette = std::collections::HashMap::<String, usize>::new();
    let map: Vec<usize> = s
        .palette
        .iter()
        .map(|b| {
            let n = palette.len();
            *palette.entry(state_string(*b)).or_insert(n)
        })
        .collect();
    let mut data = Vec::with_capacity(s.blocks.len());
    for b in &s.blocks {
        let mut v = map[*b as usize];
        while v >= 0x80 {
            data.push(v as u8 | 0x80);
            v >>= 7;
        }
        data.push(v as u8);
    }
    write_java_gz(&compound([(
        "Schematic",
        compound([
            ("Version", Value::Int(3)),
            ("DataVersion", Value::Int(3953)),
            ("Width", Value::Short(s.size.x as i16)),
            ("Height", Value::Short(s.size.y as i16)),
            ("Length", Value::Short(s.size.z as i16)),
            ("Metadata", compound([("Name", Value::String(s.name.clone())), ("Author", Value::String(s.author.clone()))])),
            (
                "Blocks",
                compound([
                    ("Palette", Value::Compound(palette.into_iter().map(|(k, v)| (k, Value::Int(v as i32))).collect())),
                    ("Data", Value::ByteArray(data)),
                    ("BlockEntities", Value::List(vec![])),
                ]),
            ),
        ]),
    )]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let s = crate::schematics::sample();
        let back = read(&write(&s).unwrap()).unwrap();
        assert_eq!(back.size, s.size);
        for (p, id) in s.iter() {
            assert_eq!(back.get(p), id, "{p}");
        }
        assert!(read(&[1, 2, 3]).is_err());
    }
}
