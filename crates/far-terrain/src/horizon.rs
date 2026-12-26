//! Terrain past the detailed far tiles, out to [`crate::config::MAX_DISTANT_CHUNKS`]: a pyramid
//! of one height and one look per cell, kept beside the region files it is made from. It holds
//! only what the server has sent at some time; nothing is invented past that.

mod mesh;
mod pyramid;
mod worker;

pub use worker::DistantTerrain;

use std::path::PathBuf;

use crate::{SurfacePalette, TileKey, config::DISTANT_SPLIT_WIDTHS};

/// Levels stored: a base cell is one column, a top cell is one region wide.
const BASE_LEVEL: u8 = 4;
const TOP_LEVEL: u8 = 9;
/// The finest level drawn, above every detailed far tile's.
const FINEST_DRAWN: u8 = crate::config::LEVEL_COUNT;

const _: () = assert!(1 << BASE_LEVEL == crate::COLUMN_SIDE);
const _: () = assert!(FINEST_DRAWN > BASE_LEVEL && FINEST_DRAWN <= TOP_LEVEL);

/// What distant terrain is drawn for.
#[derive(Clone, PartialEq)]
pub struct DistantView {
    /// The world's cache directory, from [`crate::FarTerrainCache::directory`].
    pub directory: PathBuf,
    pub palette: SurfacePalette,
    /// Horizontal camera position in blocks.
    pub centre: [i32; 2],
    /// Detailed far tiles draw everything within this distance.
    pub inner_blocks: i32,
    pub reach_blocks: i32,
}

/// The tiles between the detailed far terrain and the reach, finer toward the camera.
fn select(view: &DistantView) -> Vec<TileKey> {
    let centre = view.centre.map(|axis| axis as f32);
    let (inner, reach) = (view.inner_blocks as f32, view.reach_blocks as f32);
    let corner = |side: i32| {
        TileKey::containing(
            TOP_LEVEL,
            view.centre[0].saturating_add(side * view.reach_blocks),
            view.centre[1].saturating_add(side * view.reach_blocks),
        )
    };
    let (low, high) = (corner(-1), corner(1));
    let mut pending: Vec<TileKey> = (low.z..=high.z)
        .flat_map(|z| {
            (low.x..=high.x).map(move |x| TileKey {
                level: TOP_LEVEL,
                x,
                z,
            })
        })
        .collect();
    let mut selected = Vec::new();
    while let Some(tile) = pending.pop() {
        let (nearest, farthest) = tile.distances(centre);
        if nearest > reach || farthest <= inner {
            continue;
        }
        if tile.level > FINEST_DRAWN && nearest < DISTANT_SPLIT_WIDTHS * tile.width_blocks() as f32
        {
            pending.extend(tile.children());
        } else {
            selected.push(tile);
        }
    }
    selected.sort_unstable();
    selected
}

#[cfg(test)]
mod tests;
