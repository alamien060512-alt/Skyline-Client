//! Feeds the map from the columns the client holds.

use super::App;
use crate::format;
use crate::map::{Point, SIDE, Section, View};
use crate::module;
use crate::modules::ZOOMS;
use mod_api::player_mod::cinnabar::extension::terrain::{
    self, ColumnArea, ColumnParts, ColumnQuery, ColumnResult, ReadError,
};

const EDGE: i32 = 16;
/// Seconds between looks at which columns changed.
const LIST_SECONDS: f64 = 1.0;
/// Seconds between images.
const IMAGE_SECONDS: f64 = 0.1;
/// Blocks along each side of a cell of the large map.
const LARGE_ZOOM: i32 = 4;
/// The dimension with a ceiling, whose map is of what lies below the player.
const NETHER: i32 = 1;

/// What the map waits for.
#[derive(Default)]
pub(super) struct Reader {
    list_at: f64,
    image_at: f64,
    drawing: bool,
    /// Whether the next read also names its blocks, from this state on.
    names: Option<u32>,
    large: bool,
}

impl App {
    /// Turns the large map on or off.
    pub(super) fn toggle_map(&mut self) {
        self.reader.large = !self.reader.large;
    }

    pub(super) fn large_map(&self) -> bool {
        self.reader.large && self.on(module!("map"))
    }

    /// Does this frame's share of the map's work.
    pub(super) fn update_map(&mut self) {
        let Some(world) = self
            .observed
            .world
            .as_ref()
            .filter(|_| self.on(module!("map")))
        else {
            self.reader.large = false;
            return;
        };
        let place = (world.session, world.dimension);
        let [x, y, z] = world.position.map(format::block);
        if self.map_place != Some(place) {
            self.map_place = Some(place);
            self.map.clear();
            self.reader = Reader::default();
        }
        let zoom = if self.reader.large {
            LARGE_ZOOM
        } else {
            ZOOMS[self.store.profile().choice(module!("map", "zoom"))].1
        };
        if self.now >= self.reader.list_at {
            self.list_columns([x, z], zoom);
        }
        let top = (place.1 == NETHER).then(|| y.div_euclid(EDGE) + 1);
        if let Some(column) = self.map.wanted() {
            self.read_column(column, top);
        }
        self.map.scan();
        if self.reader.drawing || self.now >= self.reader.image_at {
            if !self.reader.drawing {
                self.reader.image_at = self.now + IMAGE_SECONDS;
            }
            let (observed, store, map) = (&self.observed, &self.store, &mut self.map);
            let points = self.store.profile().flag(module!("map", "points"));
            self.reader.drawing = !map.draw(|| View {
                center: [x, z],
                zoom,
                yaw: observed.yaw,
                points: if points {
                    let point = |point: crate::config::Waypoint| Point {
                        at: [point.position[0], point.position[2]],
                        death: point.death,
                    };
                    observed.nearby(store).into_iter().map(point).collect()
                } else {
                    Vec::new()
                },
            });
        }
    }

    fn list_columns(&mut self, center: [i32; 2], zoom: i32) {
        let center = center.map(|block| block.div_euclid(EDGE));
        let reach = SIDE as i32 / 2 * zoom / EDGE + 1;
        let area = ColumnArea {
            min_x: center[0] - reach,
            min_z: center[1] - reach,
            max_x: center[0] + reach + 1,
            max_z: center[1] + reach + 1,
        };
        // The client answers a list some frames after it is first asked for.
        if let Ok(Some(list)) = terrain::list_columns(area) {
            self.reader.list_at = self.now + LIST_SECONDS;
            let columns: Vec<_> = list
                .columns
                .iter()
                .map(|column| ([column.x, column.z], column.revision))
                .collect();
            self.map.offer(&columns, center);
        }
    }

    fn read_column(&mut self, column: [i32; 2], top: Option<i32>) {
        let mut parts = ColumnParts::BLOCKS;
        if self.reader.names.is_some() {
            parts |= ColumnParts::STATES;
        }
        let query = ColumnQuery {
            x: column[0],
            z: column[1],
            parts,
            min_section: i32::MIN,
            max_section: top.unwrap_or(i32::MAX),
            first_state: self.reader.names.unwrap_or_default(),
            first_block_entity: 0,
        };
        let read = match terrain::read_column(query, None) {
            Ok(ColumnResult::Changed(read)) => read,
            Ok(_) | Err(ReadError::BudgetExhausted) => return,
            Err(_) => {
                self.reader.names = None;
                self.map.skip();
                return;
            }
        };
        let registry = read.stamp.registry;
        for state in &read.states {
            self.map
                .name(registry, state.runtime_id, state.identifier.as_deref());
        }
        if let Some(first) = self.reader.names {
            let named = first + read.states.len() as u32;
            if named < read.state_count && !read.states.is_empty() {
                self.reader.names = Some(named);
                return;
            }
        }
        let sections: Vec<_> = read
            .sections
            .into_iter()
            .filter_map(|section| {
                let blocks = section.layers.into_iter().next()?;
                Some(Section {
                    y: section.y,
                    bits: blocks.bits,
                    words: blocks.words,
                    palette: blocks.palette,
                })
            })
            .collect();
        // Blocks without a name after a complete listing stay see-through.
        if self.reader.names.take().is_none() && !self.map.knows(registry, &sections) {
            self.reader.names = Some(0);
            return;
        }
        self.map.read(read.stamp.revision, sections);
    }
}
