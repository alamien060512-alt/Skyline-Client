//! Java schematic files (Litematica and Sponge/WorldEdit), their placement in a world, and the
//! comparison of a placement against what is built there. Block states keep their Java names;
//! callers translate world blocks to Java states before comparing.

mod block_state;
mod litematica;
mod model;
mod nbt;
mod placement;
mod sponge;
mod verify;

pub use block_state::BlockState;
pub use litematica::write as write_litematic;
pub use model::{MAX_VOLUME, Region, Schematic};
pub use placement::{LayerFilter, Placed, Placement, Rotation};
pub use verify::{CellStatus, MaterialCount, compare, materials};

use std::path::Path;

/// File extensions [`read`] accepts, lower case.
pub const EXTENSIONS: [&str; 3] = ["litematic", "schem", "schematic"];

/// Whether `path` has a schematic extension.
#[must_use]
pub fn is_schematic_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            EXTENSIONS
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

#[derive(Debug, thiserror::Error)]
pub enum SchematicError {
    #[error("cannot decompress the schematic: {0}")]
    Compression(#[from] std::io::Error),
    #[error("the schematic is larger than {0} bytes once decompressed")]
    TooManyBytes(u64),
    #[error("the schematic holds more than {MAX_VOLUME} blocks")]
    TooManyBlocks,
    #[error("malformed NBT: {0}")]
    Nbt(&'static str),
    #[error("missing or invalid schematic field {0}")]
    Field(&'static str),
    #[error("invalid block state {0:?}")]
    BlockState(String),
    #[error("a block refers to a palette entry that does not exist")]
    PaletteIndex,
    #[error("unsupported Sponge schematic version {0}")]
    SpongeVersion(i64),
    #[error(
        "this is a pre-1.13 schematic with numeric block ids; convert it to .schem or .litematic first"
    )]
    NumericIds,
}

/// Reads any supported schematic, recognising the format from its content rather than its name.
pub fn read(bytes: &[u8]) -> Result<Schematic, SchematicError> {
    let root = nbt::read_gzip(bytes)?;
    if root.compound("Regions").is_some() {
        return litematica::parse(&root);
    }
    // Sponge version 3 nests everything one level below the root.
    let sponge = root.compound("Schematic").unwrap_or(&root);
    if sponge.get("Palette").is_some() || sponge.get("Blocks").is_some_and(nbt::Value::is_compound)
    {
        return sponge::parse(sponge);
    }
    if root.get("Blocks").is_some() {
        return Err(SchematicError::NumericIds);
    }
    Err(SchematicError::Field("Regions, Palette or Blocks"))
}

#[cfg(test)]
mod tests;
