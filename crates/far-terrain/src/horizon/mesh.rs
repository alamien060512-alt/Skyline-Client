//! Meshes one distant tile: merged tops, and walls wherever the ground steps down.

use super::{
    DistantView,
    pyramid::{Cell, Pyramid},
};
use crate::{
    FACE_NEGATIVE_X, FACE_NEGATIVE_Z, FACE_POSITIVE_X, FACE_POSITIVE_Z, FACE_UP, FarQuad,
    PackedQuad, SpanLight, TileKey, TileMesh, config::TILE_CELLS,
};

/// Lit by open sky, as nearly all ground seen from this far is.
const OPEN_SKY: SpanLight = SpanLight::new(15, 0);

/// The tile's mesh; it has no quads where nothing is known.
/// Cells wholly inside the view's inner distance are left to the detailed tiles there.
pub(super) fn mesh(pyramid: &mut Pyramid, key: TileKey, view: &DistantView) -> TileMesh {
    let side = TILE_CELLS as i32;
    let [first_x, first_z] = [key.x * side, key.z * side];
    // Heights snap to steps that stay below a pixel or two here, so more of them merge.
    let step = 1_i16 << key.level.saturating_sub(super::BASE_LEVEL);
    let snap = |mut cell: Cell| {
        if cell.is_known() {
            cell.height = cell.height.div_euclid(step) * step;
        }
        cell
    };
    // One more cell on every side, whose heights decide the edge walls.
    let around: Vec<Cell> = (-1..=side)
        .flat_map(|z| (-1..=side).map(move |x| [x, z]))
        .map(|[x, z]| snap(pyramid.cell(key.level, [first_x + x, first_z + z])))
        .collect();
    let cell = |x: i32, z: i32| around[((z + 1) * (side + 2) + x + 1) as usize];
    let centre = view.centre.map(|axis| axis as f32);
    let blocks = key.cell_blocks() as f32;
    let inside = |x: i32, z: i32| {
        let farthest = |first: i32, at: i32, centre: f32| {
            let start = (first + at) as f32 * blocks - centre;
            start.abs().max((start + blocks).abs())
        };
        farthest(first_x, x, centre[0]).hypot(farthest(first_z, z, centre[1]))
            < view.inner_blocks as f32
    };
    let crosses = key.distances(centre).0 < view.inner_blocks as f32;
    let drawn: Vec<bool> = (0..side * side)
        .map(|at| {
            let [x, z] = [at % side, at / side];
            cell(x, z).is_known() && !(crosses && inside(x, z))
        })
        .collect();
    let mut quads = Vec::new();
    tops(&cell, &drawn, &mut quads);
    // Walls at the tile's edge reach further down, closing the cracks beside other levels.
    let skirt = 1_i16 << key.level;
    walls(&cell, &drawn, skirt, &mut quads);
    if quads.is_empty() {
        return TileMesh::empty(key);
    }
    let known = |at: &usize| cell(*at as i32 % side, *at as i32 / side);
    let cells = 0..TILE_CELLS * TILE_CELLS;
    let heights = || {
        quads.iter().flat_map(|quad| {
            let FarQuad { top, bottom, .. } = FarQuad::unpack(*quad);
            [top, bottom]
        })
    };
    let (min_y, max_y) = (
        heights().min().unwrap_or_default(),
        heights().max().unwrap_or_default(),
    );
    TileMesh::distant(
        key,
        cells
            .flat_map(|at| {
                let [r, g, b] = {
                    let cell = known(&at);
                    view.palette.distant(cell.material, cell.biome)
                };
                [r, g, b, 0]
            })
            .collect(),
        [min_y, max_y],
        quads.into_boxed_slice(),
    )
}

/// Tops of equal height as rectangles; each cell keeps its own colour.
fn tops(cell: &impl Fn(i32, i32) -> Cell, drawn: &[bool], quads: &mut Vec<PackedQuad>) {
    let side = TILE_CELLS as i32;
    let mut done: Vec<bool> = drawn.iter().map(|drawn| !drawn).collect();
    let at = |x: i32, z: i32| (z * side + x) as usize;
    for z in 0..side {
        for x in 0..side {
            let height = cell(x, z).height;
            if done[at(x, z)] {
                continue;
            }
            let free =
                |done: &[bool], x: i32, z: i32| !done[at(x, z)] && cell(x, z).height == height;
            let width = (x..side).take_while(|&x| free(&done, x, z)).count() as i32;
            let length = (z..side)
                .take_while(|&z| (x..x + width).all(|x| free(&done, x, z)))
                .count() as i32;
            for z in z..z + length {
                done[at(x, z)..at(x + width - 1, z) + 1].fill(true);
            }
            quads.push(quad(FACE_UP, [x, z], [width, length], [height; 2]).pack());
        }
    }
}

/// Walls down to each lower neighbour, merged along the edge they share.
fn walls(
    cell: &impl Fn(i32, i32) -> Cell,
    drawn: &[bool],
    skirt: i16,
    quads: &mut Vec<PackedQuad>,
) {
    let side = TILE_CELLS as i32;
    for (face, [dx, dz]) in [
        (FACE_POSITIVE_X, [1, 0]),
        (FACE_NEGATIVE_X, [-1, 0]),
        (FACE_POSITIVE_Z, [0, 1]),
        (FACE_NEGATIVE_Z, [0, -1]),
    ] {
        // `line` counts across the face and `along` runs beside it.
        let position = |line: i32, along: i32| {
            if dx != 0 {
                [line, along]
            } else {
                [along, line]
            }
        };
        for line in 0..side {
            let mut open: Option<(i32, [i16; 2])> = None;
            for along in 0..=side {
                let wall = (along < side)
                    .then(|| {
                        let [x, z] = position(line, along);
                        let here = cell(x, z);
                        let beside = cell(x + dx, z + dz);
                        let edge = !(0..side).contains(&(line + dx + dz));
                        drawn[(z * side + x) as usize].then_some(())?;
                        let floor = here.height.saturating_sub(skirt);
                        let bottom = match (beside.is_known(), edge) {
                            (true, false) => beside.height,
                            (true, true) => beside.height.min(floor),
                            (false, _) => floor,
                        };
                        (bottom < here.height).then_some([here.height, bottom])
                    })
                    .flatten();
                if let Some((start, look)) = open
                    && wall != Some(look)
                {
                    let run = along - start;
                    let extent = if dx != 0 { [0, run] } else { [run, 0] };
                    quads.push(quad(face, position(line, start), extent, look).pack());
                    open = None;
                }
                if let Some(look) = wall {
                    open.get_or_insert((along, look));
                }
            }
        }
    }
}

fn quad(
    face: u32,
    [x, z]: [i32; 2],
    [width, length]: [i32; 2],
    [top, bottom]: [i16; 2],
) -> FarQuad {
    FarQuad {
        face,
        x: x as u32,
        z: z as u32,
        width: width as u32,
        length: length as u32,
        top,
        bottom,
        light: OPEN_SKY,
        colour: 0,
    }
}
