//! What the mod draws in the world: the block outline and waypoint beams.

use super::App;
use super::apply::rgba;
use crate::format;
use crate::module;
use crate::outline;
use mod_api::player_mod::cinnabar::extension::{
    gameplay::{self, Vector3},
    render, terrain,
};

/// The most beams drawn, nearest first.
const BEAMS: usize = 16;
const BEAM_WIDTH: f32 = 0.35;
/// How far a beam reaches above and below its waypoint.
const BEAM_HEIGHT: f32 = 256.0;

/// The outlined block and its boxes, kept while its sample is unchanged.
#[derive(Default)]
pub(super) struct Outline {
    block: [i32; 3],
    stamp: Option<terrain::Stamp>,
    boxes: Vec<[f64; 6]>,
}

impl App {
    /// Draws this frame's world lines; what is not drawn again disappears.
    pub(super) fn draw_world(&mut self) {
        if self.on(module!("outline")) {
            self.draw_outline();
        }
        if self.on(module!("waypoints")) && self.store.profile().flag(module!("waypoints", "beams"))
        {
            self.draw_beams();
        }
    }

    fn draw_outline(&mut self) {
        let Ok(Some(centre)) = gameplay::read_block_target() else {
            return;
        };
        let block = [centre.x, centre.y, centre.z].map(format::block);
        if self.outline.block != block {
            self.outline = Outline {
                block,
                ..Outline::default()
            };
        }
        let [x, y, z] = block;
        let query = terrain::RegionQuery {
            min: terrain::Position { x, y, z },
            max: terrain::Position {
                x: x + 1,
                y: y + 1,
                z: z + 1,
            },
            geometry: terrain::Geometry::SELECTION,
        };
        if let Ok(terrain::ReadResult::Changed(region)) =
            terrain::read_region(query, self.outline.stamp)
        {
            self.outline.stamp = Some(region.stamp);
            self.outline.boxes = selection(&region);
        }
        let profile = self.store.profile();
        let [r, g, b] = if profile.flag(module!("outline", "rainbow")) {
            outline::rainbow(self.now)
        } else {
            profile.color(module!("outline", "color"))
        };
        let width = profile.number(module!("outline", "width"));
        let lines: Vec<_> = self
            .outline
            .boxes
            .iter()
            .flat_map(|bounds| outline::edges(block, *bounds))
            .map(|points| render::Line {
                points: points.into_iter().map(vector).collect(),
                width,
                color: rgba([r, g, b, 1.0]),
                pattern: render::LinePattern::Solid,
            })
            .collect();
        let _ = render::draw_lines(&lines);
    }

    fn draw_beams(&mut self) {
        let beams: Vec<_> = self
            .observed
            .nearby(&self.store)
            .into_iter()
            .take(BEAMS)
            .map(|point| {
                let [x, y, z] = point.position.map(|axis| axis as f32);
                let color = if point.death {
                    [1.0, 0.25, 0.25, 0.5]
                } else {
                    [0.3, 0.9, 1.0, 0.5]
                };
                render::Beam {
                    start: vector([x + 0.5, y - BEAM_HEIGHT, z + 0.5]),
                    end: vector([x + 0.5, y + BEAM_HEIGHT, z + 0.5]),
                    width: BEAM_WIDTH,
                    color: rgba(color),
                    intensity: 0.6,
                }
            })
            .collect();
        if !beams.is_empty() {
            let _ = render::draw(&render::Primitives {
                decals: Vec::new(),
                ribbons: Vec::new(),
                beams,
                billboards: Vec::new(),
            });
        }
    }
}

/// The selection boxes of a one-block region's first layer.
fn selection(region: &terrain::Region) -> Vec<[f64; 6]> {
    let Some(state) = region
        .states
        .first()
        .and_then(|state| region.palette.get(usize::from(*state)))
    else {
        return Vec::new();
    };
    let shape = match state.selection {
        terrain::ShapeBinding::Fixed(shape) => Some(shape),
        terrain::ShapeBinding::PerCell => region
            .overrides
            .iter()
            .find(|cell| cell.slot == 0)
            .and_then(|cell| cell.selection),
        terrain::ShapeBinding::NotRequested => None,
    };
    let Some(terrain::ResolvedShape::Known(shape)) = shape else {
        return Vec::new();
    };
    let at = |index: usize| {
        region
            .shape_offsets
            .get(index)
            .map(|offset| *offset as usize)
    };
    let (Some(start), Some(end)) = (at(shape as usize), at(shape as usize + 1)) else {
        return Vec::new();
    };
    region
        .shape_boxes
        .as_chunks::<6>()
        .0
        .get(start..end)
        .unwrap_or_default()
        .to_vec()
}

fn vector([x, y, z]: [f32; 3]) -> Vector3 {
    Vector3 { x, y, z }
}
