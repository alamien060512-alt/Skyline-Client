//! Turns the schematic's missing cells into the blocks the renderer draws for them.

use std::{collections::HashMap, sync::Arc};

use assets::facts::JavaBlockMapping;
use client_presentation::dropped_items::{GhostBlock, GhostBlocks};
use schematics::BlockState;

/// Block-registry ids by Java state, and the last list published.
#[derive(Default)]
pub(super) struct Registry {
    states: Option<HashMap<BlockState, u32>>,
    names: HashMap<String, u32>,
    published: Arc<[([i32; 3], BlockState)]>,
}

impl Registry {
    /// Publishes `cells` when the list changed. A state the registry lacks falls back to the
    /// first state of its block, and a block it lacks entirely is left out.
    pub(super) fn publish(
        &mut self,
        ghosts: &mut GhostBlocks,
        cells: &Arc<[([i32; 3], BlockState)]>,
    ) {
        if Arc::ptr_eq(&self.published, cells) || (self.published.is_empty() && cells.is_empty()) {
            return;
        }
        self.published = Arc::clone(cells);
        if cells.is_empty() {
            ghosts.0 = Arc::default();
            return;
        }
        ghosts.0 = cells
            .iter()
            .filter_map(|(position, wanted)| {
                Some(GhostBlock {
                    position: *position,
                    state: self.id(wanted)?,
                })
            })
            .collect();
    }

    fn id(&mut self, wanted: &BlockState) -> Option<u32> {
        let names = &mut self.names;
        let states = self.states.get_or_insert_with(|| {
            let mut states = HashMap::new();
            let all = JavaBlockMapping::pinned()
                .ok()
                .into_iter()
                .flat_map(|mapping| mapping.block_states());
            for (id, state) in (0_u32..).zip(all) {
                let Some(state) = state else { continue };
                let state = BlockState::new(state.name(), state.properties());
                names.entry(state.name().to_owned()).or_insert(id);
                states.entry(state).or_insert(id);
            }
            states
        });
        states
            .get(wanted)
            .or_else(|| self.names.get(wanted.name()))
            .copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_cells_publish_registry_ids_and_clear_again() {
        let mut registry = Registry::default();
        let mut ghosts = GhostBlocks::default();
        let cells: Arc<[_]> = [
            ([1, 2, 3], BlockState::parse("minecraft:stone").unwrap()),
            (
                [4, 5, 6],
                BlockState::parse("minecraft:no_such_block").unwrap(),
            ),
        ]
        .into();
        registry.publish(&mut ghosts, &cells);
        assert_eq!(ghosts.0.len(), 1);
        assert_eq!(ghosts.0[0].position, [1, 2, 3]);
        registry.publish(&mut ghosts, &Arc::default());
        assert!(ghosts.0.is_empty());
    }
}
