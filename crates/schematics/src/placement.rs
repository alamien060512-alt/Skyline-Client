//! Where a schematic stands in the world and which of its layers show.

use std::sync::Arc;

use crate::{BlockState, Schematic};

/// Clockwise turns about the vertical axis, seen from above.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Rotation {
    #[default]
    None,
    Clockwise90,
    Half,
    CounterClockwise90,
}

impl Rotation {
    #[must_use]
    pub const fn quarter_turns(self) -> u8 {
        self as u8
    }

    #[must_use]
    pub const fn degrees(self) -> u16 {
        self as u16 * 90
    }

    /// One more clockwise quarter turn.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::None => Self::Clockwise90,
            Self::Clockwise90 => Self::Half,
            Self::Half => Self::CounterClockwise90,
            Self::CounterClockwise90 => Self::None,
        }
    }

    const fn inverse(self) -> Self {
        match self {
            Self::Clockwise90 => Self::CounterClockwise90,
            Self::CounterClockwise90 => Self::Clockwise90,
            same => same,
        }
    }

    /// Turns a block offset about the origin's column. Clockwise takes east (+X) to south (+Z).
    fn apply(self, [x, y, z]: [i32; 3]) -> [i32; 3] {
        match self {
            Self::None => [x, y, z],
            Self::Clockwise90 => [z.wrapping_neg(), y, x],
            Self::Half => [x.wrapping_neg(), y, z.wrapping_neg()],
            Self::CounterClockwise90 => [z, y, x.wrapping_neg()],
        }
    }
}

/// The world height layers a hologram shows.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LayerFilter {
    #[default]
    All,
    Single(i32),
    Below(i32),
    Above(i32),
    /// Both ends included.
    Range(i32, i32),
}

impl LayerFilter {
    #[must_use]
    pub const fn shows(self, y: i32) -> bool {
        match self {
            Self::All => true,
            Self::Single(layer) => y == layer,
            Self::Below(layer) => y <= layer,
            Self::Above(layer) => y >= layer,
            Self::Range(low, high) => low <= y && y <= high,
        }
    }
}

/// The world position of a schematic's origin, and its turn about it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Placement {
    pub origin: [i32; 3],
    pub rotation: Rotation,
}

impl Placement {
    /// The world position of a cell given relative to the schematic's origin.
    #[must_use]
    pub fn to_world(self, cell: [i32; 3]) -> [i32; 3] {
        let turned = self.rotation.apply(cell);
        std::array::from_fn(|axis| self.origin[axis].wrapping_add(turned[axis]))
    }

    /// The inverse of [`Self::to_world`].
    #[must_use]
    pub fn to_cell(self, world: [i32; 3]) -> [i32; 3] {
        let offset = std::array::from_fn(|axis| world[axis].wrapping_sub(self.origin[axis]));
        self.rotation.inverse().apply(offset)
    }

    /// The lowest and highest world cells the schematic covers.
    #[must_use]
    pub fn bounds(self, schematic: &Schematic) -> Option<([i32; 3], [i32; 3])> {
        let (min, size) = schematic.bounds()?;
        let max = std::array::from_fn(|axis| min[axis].saturating_add_unsigned(size[axis] - 1));
        let (a, b) = (self.to_world(min), self.to_world(max));
        Some((
            std::array::from_fn(|axis| a[axis].min(b[axis])),
            std::array::from_fn(|axis| a[axis].max(b[axis])),
        ))
    }
}

/// A schematic standing in the world, its palettes already turned so lookups allocate nothing.
#[derive(Clone, Debug)]
pub struct Placed {
    schematic: Arc<Schematic>,
    placement: Placement,
    palettes: Vec<Vec<BlockState>>,
}

impl Placed {
    #[must_use]
    pub fn new(schematic: Arc<Schematic>, placement: Placement) -> Self {
        let palettes = schematic
            .regions
            .iter()
            .map(|region| {
                region
                    .palette()
                    .iter()
                    .map(|state| state.rotated(placement.rotation))
                    .collect()
            })
            .collect();
        Self {
            schematic,
            placement,
            palettes,
        }
    }

    #[must_use]
    pub const fn schematic(&self) -> &Arc<Schematic> {
        &self.schematic
    }

    #[must_use]
    pub const fn placement(&self) -> Placement {
        self.placement
    }

    /// The turned block the schematic wants at a world position, `None` outside every region.
    #[must_use]
    pub fn block(&self, world: [i32; 3]) -> Option<&BlockState> {
        let cell = self.placement.to_cell(world);
        self.schematic
            .regions
            .iter()
            .zip(&self.palettes)
            .rev()
            .find_map(|(region, palette)| {
                region
                    .palette_index(cell)
                    .map(|index| &palette[index as usize])
            })
    }
}
