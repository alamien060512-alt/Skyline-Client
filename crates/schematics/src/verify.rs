//! Compares what a schematic wants with what is built, and counts what it needs.

use std::collections::BTreeMap;

use crate::{BlockState, Schematic};

/// How one world cell compares with the schematic.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum CellStatus {
    /// The wanted block is not there yet.
    Missing,
    /// A different block is there.
    WrongBlock,
    /// The right block faces the wrong way or is the wrong half or type.
    WrongState,
    /// A block stands where the schematic wants air.
    Obstructing,
    Correct,
}

/// Compares one cell; `None` when both are air.
#[must_use]
pub fn compare(wanted: &BlockState, found: &BlockState) -> Option<CellStatus> {
    Some(match (wanted.is_air(), found.is_air()) {
        (true, true) => return None,
        (true, false) => CellStatus::Obstructing,
        (false, true) => CellStatus::Missing,
        (false, false) if wanted.name() != found.name() => CellStatus::WrongBlock,
        (false, false) if !wanted.same_placement(found) => CellStatus::WrongState,
        (false, false) => CellStatus::Correct,
    })
}

/// One line of a material list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MaterialCount {
    /// The Java block id.
    pub block: String,
    pub count: u64,
}

/// The items a schematic takes, most used first. Doors, beds and tall plants count once, and a
/// double slab counts twice.
#[must_use]
pub fn materials(schematic: &Schematic) -> Vec<MaterialCount> {
    let mut totals = BTreeMap::<&str, u64>::new();
    for region in &schematic.regions {
        let mut used = vec![0_u64; region.palette().len()];
        for &block in region.blocks() {
            used[block as usize] += 1;
        }
        for (state, count) in region.palette().iter().zip(used) {
            let count = count * items_per_block(state);
            if count != 0 {
                *totals.entry(state.name()).or_default() += count;
            }
        }
    }
    let mut out: Vec<_> = totals
        .into_iter()
        .map(|(block, count)| MaterialCount {
            block: block.to_owned(),
            count,
        })
        .collect();
    // The map's order keeps equal counts alphabetical.
    out.sort_by_key(|material| std::cmp::Reverse(material.count));
    out
}

fn items_per_block(state: &BlockState) -> u64 {
    // `half=upper` marks doors and tall plants; stairs and trapdoors use `top`.
    if state.is_air()
        || state.property("half") == Some("upper")
        || state.property("part") == Some("head")
        || state.name() == "minecraft:piston_head"
    {
        return 0;
    }
    if state.property("type") == Some("double") {
        return 2;
    }
    ["layers", "candles", "eggs", "pickles"]
        .into_iter()
        .find_map(|key| state.property(key)?.parse().ok())
        .unwrap_or(1)
}
