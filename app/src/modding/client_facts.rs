//! The client's own memory use and the biome around its camera.

use bevy::{ecs::system::SystemParam, prelude::*};
use client_presentation::environment::EnvironmentContext;
use mod_host::{ClientFacts, ClientMemory};

const MEMORY_SECONDS: f64 = 1.0;

/// Keeps the last facts, since asking the system for memory costs a call.
#[derive(SystemParam)]
pub(super) struct Observer<'w, 's> {
    environment: Option<Res<'w, EnvironmentContext>>,
    facts: Local<'s, ClientFacts>,
    memory_at: Local<'s, Option<f64>>,
}

impl Observer<'_, '_> {
    /// The facts at `now` seconds; memory is measured about once a second.
    pub(super) fn read(&mut self, now: f64) -> &ClientFacts {
        if self.memory_at.is_none_or(|at| now - at >= MEMORY_SECONDS) {
            *self.memory_at = Some(now);
            self.facts.memory = launcher_host::memory::process_bytes().map(|used| ClientMemory {
                used,
                total: launcher_host::memory::physical_bytes(),
            });
        }
        let biome = self
            .environment
            .as_ref()
            .and_then(|context| context.camera_biome_identifier.clone());
        if self.facts.biome != biome {
            self.facts.biome = biome;
        }
        &self.facts
    }
}
