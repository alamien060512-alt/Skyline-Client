//! Coloured cell grids drawn as one cached mesh.

use std::{cell::RefCell, collections::BTreeMap, sync::Arc};

use json_ui::cells::{self, Grid};
use serde_json::Value;
use ui::{UiBlendMode, UiMesh, UiMeshBatch, UiMeshVertex, UiVisual};

use super::Canvas;

/// Grids kept between paints; a map changes far less often than frames are drawn.
const MAX_CACHED_GRIDS: usize = 16;

#[derive(PartialEq)]
struct Key {
    cells: String,
    columns: usize,
    palette: Vec<[u8; 4]>,
    page: u16,
}

thread_local! {
    /// Most recently drawn last.
    static CACHE: RefCell<Vec<(Key, Option<Arc<UiMesh>>)>> = const { RefCell::new(Vec::new()) };
}

impl Canvas<'_> {
    /// Fills the control with its cells, stretched to its size.
    pub(super) fn cells(
        &self,
        data: &BTreeMap<String, Value>,
        alpha: &dyn Fn([u8; 4]) -> [u8; 4],
    ) -> Option<UiVisual> {
        let read = cells::read(data)?;
        let palette: Vec<_> = cells::palette(data)?.into_iter().map(alpha).collect();
        CACHE.with_borrow_mut(|cache| {
            let found = cache.iter().position(|(key, _)| {
                key.columns == read.columns
                    && key.page == self.solid_page
                    && key.palette == palette
                    && key.cells == read.cells
            });
            let entry = match found {
                Some(index) => cache.remove(index),
                None => {
                    if cache.len() == MAX_CACHED_GRIDS {
                        cache.remove(0);
                    }
                    let grid = read.merged(palette.len());
                    let mesh = mesh(&grid, &palette, self.solid_page).map(Arc::new);
                    let key = Key {
                        cells: read.cells.to_owned(),
                        columns: read.columns,
                        palette,
                        page: self.solid_page,
                    };
                    (key, mesh)
                }
            };
            let mesh = entry.1.clone();
            cache.push(entry);
            mesh.map(UiVisual::Mesh)
        })
    }
}

/// One quad for each rectangle, in fractions of the node's bounds.
fn mesh(grid: &Grid, palette: &[[u8; 4]], page: u16) -> Option<UiMesh> {
    let size = grid.size.map(|cells| cells as f32);
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    for ([x, y, width, height], color) in &grid.rects {
        let color = palette[*color];
        if color[3] == 0 {
            continue;
        }
        let first = vertices.len() as u32;
        for (x, y) in [
            (*x, *y),
            (x + width, *y),
            (x + width, y + height),
            (*x, y + height),
        ] {
            vertices.push(UiMeshVertex {
                position: [x as f32 / size[0], y as f32 / size[1]],
                clip_z: 0.0,
                clip_w: 1.0,
                uv: [0.0; 2],
                color,
                model_light: 1.0,
                overlay_color: [0.0; 4],
                style_flags: 0,
                terrain_mips: false,
                alpha_test: false,
            });
        }
        indices.extend([0, 1, 2, 0, 2, 3].map(|corner| first + corner));
    }
    let end = indices.len() as u32;
    (end > 0)
        .then(|| {
            UiMesh::new(
                vertices.into(),
                indices.into(),
                Arc::new([UiMeshBatch {
                    texture_page: page,
                    index_range: 0..end,
                    blend: UiBlendMode::Alpha,
                    depth_test: false,
                    depth_write: false,
                    alpha_cutoff: None,
                }]),
            )
            .ok()
        })
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_largest_checkerboard_is_admitted_and_clear_cells_draw_nothing() {
        let text: String = (0..cells::MAX_CELLS)
            .map(|cell| {
                if (cell + cell / 64).is_multiple_of(2) {
                    '0'
                } else {
                    '1'
                }
            })
            .collect();
        let grid = cells::Cells {
            cells: &text,
            columns: 64,
        }
        .merged(2);
        let full = mesh(&grid, &[[255; 4], [0, 0, 0, 255]], 0).unwrap();
        assert_eq!(full.vertices().len(), cells::MAX_CELLS * 4);
        let half = mesh(&grid, &[[255; 4], [0; 4]], 0).unwrap();
        assert_eq!(half.vertices().len(), cells::MAX_CELLS * 2);
        assert!(mesh(&grid, &[[0; 4]; 2], 0).is_none());
    }
}
