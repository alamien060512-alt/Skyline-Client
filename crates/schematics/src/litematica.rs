//! Litematica's `.litematic`: named regions of bit-packed palette indices.

use std::collections::BTreeMap;

use crate::{
    BlockState, Region, Schematic, SchematicError,
    model::{MAX_VOLUME, volume},
    nbt::{Compound, Value, read_gzip, write_gzip},
};

const VERSION: i32 = 6;
const SUB_VERSION: i32 = 1;
/// Java 1.20.1, the release that format version belongs to. Litematica upgrades older data.
const DATA_VERSION: i32 = 3465;
const MIN_BITS: u32 = 2;

pub(crate) fn parse(root: &Compound) -> Result<Schematic, SchematicError> {
    let regions = root
        .compound("Regions")
        .ok_or(SchematicError::Field("Regions"))?;
    let mut total = 0;
    let mut parsed = Vec::new();
    for (name, value) in regions.iter() {
        let Value::Compound(region) = value else {
            return Err(SchematicError::Field("Regions"));
        };
        let region = parse_region(name, region)?;
        total += region.blocks().len();
        if total > MAX_VOLUME {
            return Err(SchematicError::TooManyBlocks);
        }
        parsed.push(region);
    }
    let text = |key| {
        root.compound("Metadata")
            .and_then(|metadata| metadata.string(key))
            .unwrap_or_default()
            .to_owned()
    };
    Ok(Schematic {
        name: text("Name"),
        author: text("Author"),
        description: text("Description"),
        regions: parsed,
    })
}

fn parse_region(name: &str, region: &Compound) -> Result<Region, SchematicError> {
    let position = vector(region, "Position")?;
    let extent = vector(region, "Size")?;
    let size = extent.map(i32::unsigned_abs);
    // A negative size extends from the position towards lower coordinates; the blocks are stored
    // from the lowest corner either way.
    let mut min = position;
    for axis in 0..3 {
        if extent[axis] < 0 {
            min[axis] = position[axis]
                .checked_add(extent[axis] + 1)
                .ok_or(SchematicError::Field("Position"))?;
        }
    }
    let palette = region
        .list("BlockStatePalette")
        .ok_or(SchematicError::Field("BlockStatePalette"))?
        .iter()
        .map(palette_entry)
        .collect::<Result<Vec<_>, _>>()?;
    let packed = region
        .longs("BlockStates")
        .ok_or(SchematicError::Field("BlockStates"))?;
    let blocks = unpack(packed, bits_for(palette.len()), volume(size)?)?;
    Region::new(name.to_owned(), min, size, palette, blocks)
}

fn palette_entry(value: &Value) -> Result<BlockState, SchematicError> {
    const FIELD: SchematicError = SchematicError::Field("BlockStatePalette");
    let Value::Compound(entry) = value else {
        return Err(FIELD);
    };
    let name = entry.string("Name").ok_or(FIELD)?;
    let properties = entry
        .compound("Properties")
        .into_iter()
        .flat_map(Compound::iter)
        .map(|(key, value)| match value {
            Value::String(value) => Ok((key, value.as_str())),
            _ => Err(FIELD),
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(BlockState::new(name, properties))
}

fn vector(parent: &Compound, key: &'static str) -> Result<[i32; 3], SchematicError> {
    let vector = parent.compound(key).ok_or(SchematicError::Field(key))?;
    let component = |axis| {
        vector
            .integer(axis)
            .and_then(|value| i32::try_from(value).ok())
            .ok_or(SchematicError::Field(key))
    };
    Ok([component("x")?, component("y")?, component("z")?])
}

/// Bits per block for a palette of `length` entries.
fn bits_for(length: usize) -> u32 {
    (usize::BITS - length.saturating_sub(1).leading_zeros()).max(MIN_BITS)
}

/// Reads `count` values of `bits` bits, which may straddle two longs.
fn unpack(longs: &[i64], bits: u32, count: usize) -> Result<Vec<u32>, SchematicError> {
    if bits > 32 || longs.len() < (count * bits as usize).div_ceil(64) {
        return Err(SchematicError::Field("BlockStates"));
    }
    let mask = (1_u64 << bits) - 1;
    Ok((0..count)
        .map(|index| {
            let bit = index * bits as usize;
            let (word, shift) = (bit / 64, (bit % 64) as u32);
            let mut value = longs[word].cast_unsigned() >> shift;
            if shift + bits > 64 {
                value |= longs[word + 1].cast_unsigned() << (64 - shift);
            }
            (value & mask) as u32
        })
        .collect())
}

/// The inverse of [`unpack`].
fn pack(values: impl ExactSizeIterator<Item = u32>, bits: u32) -> Vec<i64> {
    let mut words = vec![0_u64; (values.len() * bits as usize).div_ceil(64)];
    for (index, value) in values.enumerate() {
        let bit = index * bits as usize;
        let (word, shift) = (bit / 64, (bit % 64) as u32);
        words[word] |= u64::from(value) << shift;
        if shift + bits > 64 {
            words[word + 1] |= u64::from(value) >> (64 - shift);
        }
    }
    words.into_iter().map(u64::cast_signed).collect()
}

/// Encodes a schematic as a `.litematic` file. `now_millis` is its Unix creation time.
///
/// The result is read back before it is returned, so a file this client cannot open is an error.
pub fn write(schematic: &Schematic, now_millis: i64) -> Result<Vec<u8>, SchematicError> {
    let mut regions = Compound::default();
    let mut total_blocks = 0_usize;
    let mut total_volume = 0_usize;
    for (index, region) in schematic.regions.iter().enumerate() {
        let name = if region.name.is_empty() || regions.get(&region.name).is_some() {
            format!("{} {}", region.name, index + 1).trim().to_owned()
        } else {
            region.name.clone()
        };
        total_volume += region.blocks().len();
        total_blocks += region
            .blocks()
            .iter()
            .filter(|&&block| !region.palette()[block as usize].is_air())
            .count();
        regions.insert(&name, Value::Compound(write_region(region)));
    }
    let size = schematic.bounds().map_or([0; 3], |(_, size)| size);
    let mut metadata = Compound::default();
    metadata.insert("Name", Value::String(schematic.name.clone()));
    metadata.insert("Author", Value::String(schematic.author.clone()));
    metadata.insert("Description", Value::String(schematic.description.clone()));
    metadata.insert("RegionCount", Value::Int(schematic.regions.len() as i32));
    metadata.insert("TotalBlocks", Value::Int(total_blocks as i32));
    metadata.insert("TotalVolume", Value::Int(total_volume as i32));
    metadata.insert("TimeCreated", Value::Long(now_millis));
    metadata.insert("TimeModified", Value::Long(now_millis));
    metadata.insert("EnclosingSize", position(size.map(u32::cast_signed)));

    let mut root = Compound::default();
    root.insert("Version", Value::Int(VERSION));
    root.insert("SubVersion", Value::Int(SUB_VERSION));
    root.insert("MinecraftDataVersion", Value::Int(DATA_VERSION));
    root.insert("Metadata", Value::Compound(metadata));
    root.insert("Regions", Value::Compound(regions));
    let bytes = write_gzip(&root)?;
    parse(&read_gzip(&bytes)?)?;
    Ok(bytes)
}

/// Litematica treats palette entry 0 as air, so a region's palette is rebuilt around that.
fn write_region(region: &Region) -> Compound {
    let mut palette = vec![BlockState::air()];
    let mut indices = BTreeMap::from([(BlockState::air(), 0_u32)]);
    let remap: Vec<u32> = region
        .palette()
        .iter()
        .map(|state| {
            *indices.entry(state.clone()).or_insert_with(|| {
                palette.push(state.clone());
                palette.len() as u32 - 1
            })
        })
        .collect();
    let packed = pack(
        region.blocks().iter().map(|&block| remap[block as usize]),
        bits_for(palette.len()),
    );
    let palette = palette
        .iter()
        .map(|state| {
            let mut entry = Compound::default();
            entry.insert("Name", Value::String(state.name().to_owned()));
            let mut properties = Compound::default();
            for (key, value) in state.properties() {
                properties.insert(key, Value::String(value.to_owned()));
            }
            if properties.iter().next().is_some() {
                entry.insert("Properties", Value::Compound(properties));
            }
            Value::Compound(entry)
        })
        .collect();
    let mut out = Compound::default();
    out.insert("Position", position(region.min));
    out.insert("Size", position(region.size().map(u32::cast_signed)));
    out.insert("BlockStatePalette", Value::List(palette));
    out.insert("BlockStates", Value::Longs(packed));
    for empty in [
        "Entities",
        "TileEntities",
        "PendingBlockTicks",
        "PendingFluidTicks",
    ] {
        out.insert(empty, Value::List(Vec::new()));
    }
    out
}

fn position([x, y, z]: [i32; 3]) -> Value {
    let mut out = Compound::default();
    for (axis, value) in [("x", x), ("y", y), ("z", z)] {
        out.insert(axis, Value::Int(value));
    }
    Value::Compound(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palettes_use_the_fewest_bits_from_two_up() {
        for (length, bits) in [(1, 2), (4, 2), (5, 3), (8, 3), (9, 4), (16, 4), (17, 5)] {
            assert_eq!(bits_for(length), bits, "{length}");
        }
    }

    #[test]
    fn packed_values_straddle_longs() {
        for bits in 2..=17 {
            let values: Vec<u32> = (0..200_u32)
                .map(|value| value.wrapping_mul(2_654_435_761) >> (32 - bits))
                .collect();
            let packed = pack(values.iter().copied(), bits);
            assert_eq!(
                unpack(&packed, bits, values.len()).unwrap(),
                values,
                "{bits}"
            );
        }
        // Litematica's layout: the thirteenth 5-bit value takes 4 bits of one long, 1 of the next.
        let packed = pack(
            (0..13).map(|index| if index == 12 { 0b1_0001 } else { 0 }),
            5,
        );
        assert_eq!(packed, [0b0001_i64 << 60, 1]);
        assert!(unpack(&packed[..1], 5, 13).is_err());
    }
}
