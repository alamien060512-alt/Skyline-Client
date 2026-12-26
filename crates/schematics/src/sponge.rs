//! Sponge's `.schem`, versions 1 to 3, as WorldEdit writes it.

use crate::{
    BlockState, Region, Schematic, SchematicError,
    model::volume,
    nbt::{Compound, Value},
};

pub(crate) fn parse(root: &Compound) -> Result<Schematic, SchematicError> {
    let version = root.integer("Version").unwrap_or(1);
    let (palette, data) = match version {
        1 | 2 => (root.compound("Palette"), root.bytes("BlockData")),
        3 => {
            let blocks = root.compound("Blocks");
            (
                blocks.and_then(|blocks| blocks.compound("Palette")),
                blocks.and_then(|blocks| blocks.bytes("Data")),
            )
        }
        _ => return Err(SchematicError::SpongeVersion(version)),
    };
    let palette = parse_palette(palette.ok_or(SchematicError::Field("Palette"))?)?;
    let data = data.ok_or(SchematicError::Field("BlockData"))?;
    let side = |key: &'static str| match root.get(key) {
        // Dimensions are unsigned shorts in a signed tag.
        Some(Value::Short(value)) => Ok(u32::from(value.cast_unsigned())),
        _ => Err(SchematicError::Field(key)),
    };
    let size = [side("Width")?, side("Height")?, side("Length")?];
    let blocks = varints(data, volume(size)?)?;
    let min = match root.ints("Offset") {
        Some(&[x, y, z]) => [x, y, z],
        _ => [0; 3],
    };
    let text = |key| {
        root.compound("Metadata")
            .and_then(|metadata| metadata.string(key))
            .unwrap_or_default()
            .to_owned()
    };
    Ok(Schematic {
        name: text("Name"),
        author: text("Author"),
        description: String::new(),
        regions: vec![Region::new(text("Name"), min, size, palette, blocks)?],
    })
}

/// The palette maps states to indices; unused indices become air.
fn parse_palette(palette: &Compound) -> Result<Vec<BlockState>, SchematicError> {
    const FIELD: SchematicError = SchematicError::Field("Palette");
    // Indices are normally dense, and a huge one would only waste memory.
    let limit = palette.iter().count().saturating_mul(2) + 256;
    let mut out = Vec::new();
    for (state, index) in palette.iter() {
        let index = index
            .integer()
            .and_then(|index| usize::try_from(index).ok())
            .filter(|index| *index < limit)
            .ok_or(FIELD)?;
        if index >= out.len() {
            out.resize(index + 1, BlockState::air());
        }
        out[index] = BlockState::parse(state)?;
    }
    Ok(out)
}

/// Exactly `count` unsigned LEB128 values.
fn varints(mut data: &[u8], count: usize) -> Result<Vec<u32>, SchematicError> {
    const FIELD: SchematicError = SchematicError::Field("BlockData");
    // Every value takes at least one byte, which bounds the allocation by the input.
    if data.len() < count {
        return Err(FIELD);
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let mut value = 0_u32;
        let mut shift = 0;
        loop {
            let (&byte, rest) = data.split_first().ok_or(FIELD)?;
            data = rest;
            value |= u32::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                break;
            }
            shift += 7;
            if shift >= 32 {
                return Err(FIELD);
            }
        }
        out.push(value);
    }
    if data.is_empty() { Ok(out) } else { Err(FIELD) }
}
