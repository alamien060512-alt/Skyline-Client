//! Draws a schematic's missing blocks with the models falling blocks use.

use std::sync::Arc;

use assets::{NetworkIdMode, RuntimeAssets};
use chunk_pipeline::WorldStream;
use render_model::{DroppedItemInstance, dropped_item_transform};

use super::{DroppedItemPublisher, ModelCache};

/// Blocks the client shows where a schematic still misses them. They are drawn only: nothing
/// collides with them or can target them.
#[derive(bevy::prelude::Resource, Default)]
pub struct GhostBlocks(pub Arc<[GhostBlock]>);

impl session_scope::ProcessScoped for GhostBlocks {}

/// One ghost block: a world cell and its sequential block-registry id.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GhostBlock {
    pub position: [i32; 3],
    pub state: u32,
}

/// Size of a ghost block against its cell, so it never reads as a placed one.
const GHOST_SCALE: f32 = 0.9;

/// Appends one instance per ghost whose block has a model. The planning pass only admits models.
pub(super) fn append(
    cache: &mut ModelCache,
    assets: &RuntimeAssets,
    stream: &WorldStream,
    ghosts: &[GhostBlock],
    instances: &mut Vec<DroppedItemInstance>,
) {
    for ghost in ghosts {
        let model = DroppedItemPublisher::block_model(
            cache,
            assets,
            NetworkIdMode::Sequential,
            ghost.state,
        );
        let Some(model) = cache.count_item(model) else {
            continue;
        };
        if cache.is_planning() {
            continue;
        }
        let center = ghost.position.map(|axis| axis as f32 + 0.5);
        let (block_level, sky_level) = stream.light_level_at(center);
        instances.push(DroppedItemInstance {
            model,
            world_from_item: dropped_item_transform(center, 0.0, GHOST_SCALE),
            position_remainder: [0.0; 3],
            block_level: u32::from(block_level),
            sky_level: u32::from(sky_level),
            overlay_rgba8: 0,
            glint: false,
        });
    }
}
