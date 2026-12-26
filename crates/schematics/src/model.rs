//! The blocks of one schematic, independent of the file format they came from.

use crate::{BlockState, SchematicError};

/// Most cells one schematic may hold over all its regions.
pub const MAX_VOLUME: usize = 1 << 26;

/// A named box of blocks.
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    pub name: String,
    /// The region's lowest corner relative to the schematic's origin.
    pub min: [i32; 3],
    size: [u32; 3],
    palette: Vec<BlockState>,
    /// Palette indices, X fastest, then Z, then Y.
    blocks: Vec<u32>,
}

impl Region {
    /// Checks that `blocks` fills `size` and that every index names a palette entry.
    pub fn new(
        name: String,
        min: [i32; 3],
        size: [u32; 3],
        palette: Vec<BlockState>,
        blocks: Vec<u32>,
    ) -> Result<Self, SchematicError> {
        if volume(size)? != blocks.len() {
            return Err(SchematicError::Field("block count"));
        }
        // The far corner stays representable, so cell positions never overflow.
        if min
            .iter()
            .zip(size)
            .any(|(min, size)| min.checked_add_unsigned(size).is_none())
        {
            return Err(SchematicError::Field("region position"));
        }
        if blocks.iter().any(|&index| index as usize >= palette.len()) {
            return Err(SchematicError::PaletteIndex);
        }
        Ok(Self {
            name,
            min,
            size,
            palette,
            blocks,
        })
    }

    #[must_use]
    pub const fn size(&self) -> [u32; 3] {
        self.size
    }

    #[must_use]
    pub fn palette(&self) -> &[BlockState] {
        &self.palette
    }

    #[must_use]
    pub fn blocks(&self) -> &[u32] {
        &self.blocks
    }

    /// The palette index at a position relative to the schematic's origin.
    #[must_use]
    pub fn palette_index(&self, position: [i32; 3]) -> Option<u32> {
        let mut local = [0; 3];
        for axis in 0..3 {
            let offset = i64::from(position[axis]) - i64::from(self.min[axis]);
            local[axis] = usize::try_from(offset)
                .ok()
                .filter(|offset| *offset < self.size[axis] as usize)?;
        }
        let [width, _, length] = self.size.map(|side| side as usize);
        Some(self.blocks[(local[1] * length + local[2]) * width + local[0]])
    }
}

/// The number of cells in a box, within [`MAX_VOLUME`].
pub(crate) fn volume(size: [u32; 3]) -> Result<usize, SchematicError> {
    size.iter()
        .try_fold(1_usize, |total, side| total.checked_mul(*side as usize))
        .filter(|total| *total <= MAX_VOLUME)
        .ok_or(SchematicError::TooManyBlocks)
}

/// A parsed schematic. Regions may overlap; a later region's blocks win.
#[derive(Clone, Debug, PartialEq)]
pub struct Schematic {
    pub name: String,
    pub author: String,
    pub description: String,
    pub regions: Vec<Region>,
}

impl Schematic {
    /// The lowest corner and size of the box around every region, or `None` without blocks.
    #[must_use]
    pub fn bounds(&self) -> Option<([i32; 3], [u32; 3])> {
        let filled = || {
            self.regions
                .iter()
                .filter(|region| !region.blocks.is_empty())
        };
        filled().next()?;
        let min: [i32; 3] = std::array::from_fn(|axis| {
            filled()
                .map(|region| region.min[axis])
                .min()
                .unwrap_or_default()
        });
        let size = std::array::from_fn(|axis| {
            filled()
                .map(|region| {
                    region.min[axis]
                        .saturating_add_unsigned(region.size[axis])
                        .abs_diff(min[axis])
                })
                .max()
                .unwrap_or_default()
        });
        Some((min, size))
    }

    /// The block at a position relative to the origin, `None` outside every region.
    #[must_use]
    pub fn block(&self, position: [i32; 3]) -> Option<&BlockState> {
        self.regions.iter().rev().find_map(|region| {
            region
                .palette_index(position)
                .map(|index| &region.palette[index as usize])
        })
    }
}
