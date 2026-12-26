//! The client's own depth-tested world drawing. Each owner replaces only its layer, and the
//! renderer receives them as one buffer.

use std::sync::Arc;

use bevy::{ecs::system::SystemParam, prelude::*};
use mod_render::geometry::ModVertex;
use render_scene::ModRenderScene;

/// Who drew a part of the overlay.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Layer {
    ChunkBorders,
    Hitboxes,
    Schematic,
}

const LAYER_COUNT: usize = Layer::Schematic as usize + 1;

/// The layers and the buffer they were last joined into. Owners clear their own layers when their
/// world ends.
#[derive(Resource, Default)]
pub(crate) struct WorldOverlay {
    layers: [Arc<[ModVertex]>; LAYER_COUNT],
    joined: Arc<[ModVertex]>,
}

impl session_scope::ProcessScoped for WorldOverlay {}

impl WorldOverlay {
    /// Replaces one layer; unchanged content keeps the joined buffer.
    fn replace(&mut self, layer: Layer, vertices: Arc<[ModVertex]>) {
        let current = &mut self.layers[layer as usize];
        if Arc::ptr_eq(current, &vertices) || (current.is_empty() && vertices.is_empty()) {
            return;
        }
        *current = vertices;
        let mut drawn = self.layers.iter().filter(|layer| !layer.is_empty());
        self.joined = match (drawn.next(), drawn.next()) {
            (None, _) => Arc::default(),
            (Some(only), None) => Arc::clone(only),
            _ => self
                .layers
                .iter()
                .flat_map(|layer| layer.iter().copied())
                .collect(),
        };
    }
}

/// Publishes a layer to the renderer.
#[derive(SystemParam)]
pub(crate) struct OverlayWriter<'w> {
    overlay: ResMut<'w, WorldOverlay>,
    scene: Option<ResMut<'w, ModRenderScene>>,
}

impl OverlayWriter<'_> {
    pub(crate) fn set(&mut self, layer: Layer, vertices: Arc<[ModVertex]>) {
        self.overlay.replace(layer, vertices);
        let Some(scene) = self.scene.as_mut() else {
            return;
        };
        let joined = &self.overlay.joined;
        if joined.is_empty() && scene.debug_vertices.is_empty() {
            return;
        }
        // The scene drops every buffer when a mod unloads, so compare with what it holds now.
        crate::modding::render::update_overlay(scene, |scene| {
            scene.set_debug_vertices(Arc::clone(joined));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vertices(count: usize) -> Arc<[ModVertex]> {
        vec![ModVertex::default(); count].into()
    }

    #[test]
    fn layers_join_and_clear_independently() {
        let mut overlay = WorldOverlay::default();
        let borders = vertices(6);
        overlay.replace(Layer::ChunkBorders, Arc::clone(&borders));
        assert!(
            Arc::ptr_eq(&overlay.joined, &borders),
            "one layer is shared"
        );
        overlay.replace(Layer::Schematic, vertices(12));
        assert_eq!(overlay.joined.len(), 18);
        let joined = Arc::clone(&overlay.joined);
        overlay.replace(Layer::ChunkBorders, borders);
        assert!(Arc::ptr_eq(&overlay.joined, &joined), "nothing changed");
        overlay.replace(Layer::ChunkBorders, Arc::default());
        assert_eq!(overlay.joined.len(), 12);
        overlay.replace(Layer::Schematic, Arc::default());
        assert!(overlay.joined.is_empty());
    }
}
