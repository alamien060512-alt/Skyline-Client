//! Compares the blocks near the player with the schematic a few layers per frame, then draws every
//! cell's status as a tinted cube.

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use mod_render::geometry::{KIND_GROUND, ModVertex, STYLE_BILLBOARD};
use schematics::{BlockState, CellStatus, LayerFilter, Placed};

/// Cells this far from the player along each axis are compared.
const RADIUS: i32 = 24;
/// The player's block snaps to this grid, so walking restarts a sweep only sometimes.
const SNAP: i32 = 4;
const LAYERS_PER_FRAME: i32 = 4;
/// Most cells drawn, nearest first.
const MAX_CELLS: usize = 4_096;
/// Most missing cells shown as blocks, nearest first; dropped items share the renderer's room.
const MAX_GHOSTS: usize = 768;

/// Reads the block at a world position: `None` where nothing is loaded.
pub(super) trait Blocks {
    fn block(&mut self, position: [i32; 3]) -> Option<&BlockState>;
}

/// World block ids already translated to Java states.
#[derive(Default)]
pub(super) struct JavaStates(HashMap<u32, BlockState>);

impl JavaStates {
    pub(super) fn get(&mut self, id: u32, translate: impl FnOnce() -> BlockState) -> &BlockState {
        self.0.entry(id).or_insert_with(translate)
    }
}

/// What a sweep covers; a change starts another.
#[derive(Clone, Copy, PartialEq)]
struct Key {
    centre: [i32; 3],
    layers: LayerFilter,
}

struct Sweep {
    key: Key,
    low: [i32; 3],
    high: [i32; 3],
    next_y: i32,
    cells: BTreeMap<[i32; 3], CellStatus>,
    missing: BTreeMap<[i32; 3], BlockState>,
}

/// The current sweep and the last finished one.
#[derive(Default)]
pub(super) struct Hologram {
    sweep: Option<Sweep>,
    cells: BTreeMap<[i32; 3], CellStatus>,
    vertices: Arc<[ModVertex]>,
    ghosts: Arc<[([i32; 3], BlockState)]>,
}

impl Hologram {
    /// Compares the next few layers around `player` and returns what to draw.
    pub(super) fn advance(
        &mut self,
        placed: &Placed,
        layers: LayerFilter,
        player: [i32; 3],
        blocks: &mut impl Blocks,
    ) -> Arc<[ModVertex]> {
        let key = Key {
            centre: player.map(|axis| axis.div_euclid(SNAP) * SNAP + SNAP / 2),
            layers,
        };
        let sweep = match &mut self.sweep {
            Some(sweep) if sweep.key == key => sweep,
            sweep => {
                let Some(started) = Sweep::start(key, placed) else {
                    *sweep = None;
                    self.finish(BTreeMap::new(), BTreeMap::new(), player);
                    return Arc::clone(&self.vertices);
                };
                sweep.insert(started)
            }
        };
        let last = sweep
            .next_y
            .saturating_add(LAYERS_PER_FRAME - 1)
            .min(sweep.high[1]);
        for y in sweep.next_y..=last {
            if layers.shows(y) {
                sweep.compare_layer(y, placed, blocks);
            }
        }
        sweep.next_y = last + 1;
        if last == sweep.high[1] {
            let cells = std::mem::take(&mut sweep.cells);
            let missing = std::mem::take(&mut sweep.missing);
            // The next sweep notices blocks placed since.
            self.sweep = None;
            self.finish(cells, missing, player);
        }
        Arc::clone(&self.vertices)
    }

    /// Missing cells to show as their blocks, from the last finished sweep.
    pub(super) fn ghosts(&self) -> &Arc<[([i32; 3], BlockState)]> {
        &self.ghosts
    }

    fn finish(
        &mut self,
        cells: BTreeMap<[i32; 3], CellStatus>,
        missing: BTreeMap<[i32; 3], BlockState>,
        player: [i32; 3],
    ) {
        let mut ghosts: Vec<_> = missing.into_iter().collect();
        ghosts.sort_by_cached_key(|(at, _)| {
            (0..3)
                .map(|axis| (i64::from(at[axis]) - i64::from(player[axis])).pow(2))
                .sum::<i64>()
        });
        ghosts.truncate(MAX_GHOSTS);
        ghosts.sort_by_key(|(at, _)| *at);
        if *self.ghosts != *ghosts {
            // Walking reorders nothing here: the list is kept by position.
            self.ghosts = ghosts.into();
        }
        if self.cells != cells {
            self.vertices = vertices(&cells).into();
            self.cells = cells;
        }
    }

    /// Cells of each status in the last finished sweep.
    pub(super) fn counts(&self) -> BTreeMap<CellStatus, usize> {
        let mut counts = BTreeMap::new();
        for status in self.cells.values() {
            *counts.entry(*status).or_default() += 1;
        }
        counts
    }
}

impl Sweep {
    /// `None` when no part of the schematic is in range.
    fn start(key: Key, placed: &Placed) -> Option<Self> {
        let (min, max) = placed.placement().bounds(placed.schematic())?;
        let low: [i32; 3] =
            std::array::from_fn(|axis| min[axis].max(key.centre[axis].saturating_sub(RADIUS)));
        let high: [i32; 3] =
            std::array::from_fn(|axis| max[axis].min(key.centre[axis].saturating_add(RADIUS)));
        let mut sweep = Self {
            key,
            low,
            high,
            next_y: low[1],
            cells: BTreeMap::new(),
            missing: BTreeMap::new(),
        };
        (0..3).all(|axis| low[axis] <= high[axis]).then(|| {
            sweep.next_y = low[1];
            sweep
        })
    }

    fn compare_layer(&mut self, y: i32, placed: &Placed, blocks: &mut impl Blocks) {
        for x in self.low[0]..=self.high[0] {
            for z in self.low[2]..=self.high[2] {
                let position = [x, y, z];
                let Some(wanted) = placed.block(position) else {
                    continue;
                };
                let Some(found) = blocks.block(position) else {
                    continue;
                };
                if let Some(status) = schematics::compare(wanted, found) {
                    if status == CellStatus::Missing {
                        self.missing.insert(position, wanted.clone());
                    }
                    self.cells.insert(position, status);
                    // Bounded without tracking distances: the cap applies when drawing.
                }
            }
        }
    }
}

const fn colour(status: CellStatus) -> [f32; 4] {
    match status {
        // Light, so the block drawn inside shows through.
        CellStatus::Missing => [0.25, 0.55, 1.0, 0.18],
        CellStatus::WrongBlock => [1.0, 0.15, 0.15, 0.4],
        CellStatus::WrongState => [1.0, 0.55, 0.1, 0.4],
        CellStatus::Obstructing => [0.7, 0.2, 1.0, 0.4],
        CellStatus::Correct => [0.2, 1.0, 0.3, 0.12],
    }
}

/// Triangles for every cell face that does not touch a cell of the same status.
fn vertices(cells: &BTreeMap<[i32; 3], CellStatus>) -> Vec<ModVertex> {
    // Corners as (x, y, z) bits, for the faces -X, +X, -Y, +Y, -Z and +Z.
    const FACES: [[usize; 4]; 6] = [
        [0, 4, 6, 2],
        [1, 3, 7, 5],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 2, 3, 1],
        [4, 5, 7, 6],
    ];
    let mut out = Vec::new();
    for (position, status) in nearest(cells) {
        // A missing block's cube stays inside its cell, clear of the neighbours it touches; the
        // others sit just outside the block they mark.
        let inset = if status == CellStatus::Missing {
            0.01
        } else {
            -0.004
        };
        for (face, corners) in FACES.into_iter().enumerate() {
            let axis = face / 2;
            let mut neighbour = position;
            neighbour[axis] = neighbour[axis].saturating_add(if face % 2 == 0 { -1 } else { 1 });
            if cells.get(&neighbour) == Some(&status) {
                continue;
            }
            let [a, b, c, d] = corners.map(|corner| {
                std::array::from_fn::<f32, 3, _>(|axis| {
                    let far = corner >> axis & 1 == 1;
                    position[axis] as f32 + if far { 1.0 - inset } else { inset }
                })
            });
            for [x, y, z] in [a, b, c, a, c, d] {
                out.push(ModVertex {
                    anchor: [x, y, z, KIND_GROUND],
                    color: colour(status),
                    style: [STYLE_BILLBOARD, 0.0, 0.0, 1.0],
                    ..Default::default()
                });
            }
        }
    }
    out
}

/// Every cell, or the [`MAX_CELLS`] nearest the middle of them, finished blocks last.
fn nearest(cells: &BTreeMap<[i32; 3], CellStatus>) -> Vec<([i32; 3], CellStatus)> {
    let mut out: Vec<_> = cells.iter().map(|(at, status)| (*at, *status)).collect();
    if out.len() > MAX_CELLS {
        let middle: [i64; 3] = std::array::from_fn(|axis| {
            out.iter().map(|(at, _)| i64::from(at[axis])).sum::<i64>() / out.len() as i64
        });
        let order = |(at, status): &([i32; 3], CellStatus)| {
            let distance: i64 = (0..3)
                .map(|axis| (i64::from(at[axis]) - middle[axis]).pow(2))
                .sum();
            (*status == CellStatus::Correct, distance)
        };
        out.select_nth_unstable_by_key(MAX_CELLS, order);
        out.truncate(MAX_CELLS);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use schematics::{Placement, Region, Schematic};

    /// A world of stone below height 0 and air above, unloaded west of x = -8.
    struct Flat {
        stone: BlockState,
        air: BlockState,
    }

    impl Blocks for Flat {
        fn block(&mut self, position: [i32; 3]) -> Option<&BlockState> {
            (position[0] >= -8).then_some(if position[1] < 0 {
                &self.stone
            } else {
                &self.air
            })
        }
    }

    fn flat() -> Flat {
        Flat {
            stone: BlockState::parse("stone").unwrap(),
            air: BlockState::air(),
        }
    }

    /// A solid box of `block` with its lowest corner at `origin`.
    fn solid(block: &str, origin: [i32; 3], size: [u32; 3]) -> Placed {
        let count = size.iter().product::<u32>() as usize;
        let palette = vec![BlockState::parse(block).unwrap()];
        Placed::new(
            Arc::new(Schematic {
                name: String::new(),
                author: String::new(),
                description: String::new(),
                regions: vec![
                    Region::new(String::new(), [0; 3], size, palette, vec![0; count]).unwrap(),
                ],
            }),
            Placement {
                origin,
                ..Default::default()
            },
        )
    }

    fn sweep(hologram: &mut Hologram, placed: &Placed, layers: LayerFilter) -> usize {
        for _ in 0..=2 * RADIUS {
            hologram.advance(placed, layers, [0; 3], &mut flat());
        }
        hologram.vertices.len()
    }

    #[test]
    fn a_sweep_reports_each_status_and_skips_unloaded_blocks() {
        let mut hologram = Hologram::default();
        sweep(
            &mut hologram,
            &solid("stone", [-10, -1, 0], [4, 2, 1]),
            LayerFilter::All,
        );
        assert_eq!(
            hologram.counts(),
            BTreeMap::from([(CellStatus::Missing, 2), (CellStatus::Correct, 2)])
        );
        sweep(
            &mut hologram,
            &solid("dirt", [0, -1, 0], [1, 2, 1]),
            LayerFilter::Single(-1),
        );
        assert_eq!(
            hologram.counts(),
            BTreeMap::from([(CellStatus::WrongBlock, 1)])
        );
    }

    #[test]
    fn faces_between_cells_of_one_status_are_not_drawn() {
        let mut hologram = Hologram::default();
        let one = sweep(
            &mut hologram,
            &solid("stone", [0; 3], [1, 1, 1]),
            LayerFilter::All,
        );
        assert_eq!(one, 6 * 6);
        let two = sweep(
            &mut hologram,
            &solid("stone", [0; 3], [2, 1, 1]),
            LayerFilter::All,
        );
        assert_eq!(two, 10 * 6);
    }

    #[test]
    fn far_schematics_draw_nothing_and_huge_ones_are_capped() {
        let mut hologram = Hologram::default();
        let far = solid("stone", [500, 0, 0], [1, 1, 1]);
        assert_eq!(sweep(&mut hologram, &far, LayerFilter::All), 0);
        let huge = solid("stone", [0; 3], [32, 32, 32]);
        let drawn = sweep(&mut hologram, &huge, LayerFilter::All);
        assert!(drawn <= MAX_CELLS * 36);
        assert!(hologram.counts()[&CellStatus::Missing] > MAX_CELLS);
    }
}
