//! Facts about the client itself, and the retained view changes and chat it takes from a mod.

use super::Instance;
use std::sync::Arc;

/// What the client reports about itself; retained until the client replaces it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClientFacts {
    pub memory: Option<ClientMemory>,
    /// The identifier of the biome at the camera.
    pub biome: Option<Arc<str>>,
}

/// Physical memory in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientMemory {
    pub used: u64,
    pub total: u64,
}

/// A mod's retained changes to how the client draws the world.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewChanges {
    /// Multiplies one-shot particle bursts.
    pub particle_density: Option<f32>,
    pub hide_block_outline: bool,
    /// A colour the sky turns to, and how far.
    pub sky_tint: Option<[f32; 4]>,
}

impl ViewChanges {
    /// Combines a later mod's changes: the earliest density and tint, and any request to hide.
    #[must_use]
    pub fn or(self, later: Self) -> Self {
        Self {
            particle_density: self.particle_density.or(later.particle_density),
            hide_block_outline: self.hide_block_outline || later.hide_block_outline,
            sky_tint: self.sky_tint.or(later.sky_tint),
        }
    }
}

impl Instance {
    pub(crate) fn set_client_facts(&mut self, facts: &ClientFacts) {
        let current = &mut self.store.data_mut().player_state.client;
        if current != facts {
            current.clone_from(facts);
        }
    }

    pub(crate) fn view_changes(&self) -> ViewChanges {
        self.store.data().environment.view
    }

    pub(crate) fn take_chat(&mut self) -> Vec<String> {
        std::mem::take(&mut self.store.data_mut().world.chat)
    }
}

#[cfg(test)]
#[path = "client_facts_tests.rs"]
mod tests;
