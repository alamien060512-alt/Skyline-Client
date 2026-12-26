//! Grids of flat coloured cells, such as a map a mod computes.

use std::collections::BTreeMap;

use serde_json::Value;

/// Renderer name shared by validation and painting.
pub const RENDERER: &str = "cinnabar_cells";
/// Most cells in one grid.
pub const MAX_CELLS: usize = 64 * 64;
/// Most entries of the `colors` palette.
pub const MAX_COLORS: usize = 64;
/// The bound text property holding one character for each cell.
pub const CELLS_PROPERTY: &str = "#cells";
/// The character that selects the first colour; the next one selects the second, and so on.
const FIRST_COLOR: u8 = b'0';

/// A grid as authored: the bound or static cells, row by row from the top, and their width.
#[derive(Clone, Copy)]
pub struct Cells<'a> {
    pub cells: &'a str,
    pub columns: usize,
}

/// Rows of equal colour merged into rectangles, `[x, y, width, height]` in cells.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grid {
    pub size: [usize; 2],
    /// Each rectangle with its palette index; empty cells have none.
    pub rects: Vec<([usize; 4], usize)>,
}

/// Reads the grid; none when it has no whole rows or exceeds [`MAX_CELLS`].
pub fn read(data: &BTreeMap<String, Value>) -> Option<Cells<'_>> {
    let text = |key: &str| data.get(key).and_then(Value::as_str);
    let cells = text(CELLS_PROPERTY).or_else(|| text("cells"))?;
    let columns = usize::try_from(data.get("columns")?.as_u64()?).ok()?;
    (columns > 0
        && !cells.is_empty()
        && cells.is_ascii()
        && cells.len() <= MAX_CELLS
        && cells.len().is_multiple_of(columns))
    .then_some(Cells { cells, columns })
}

/// The palette's straight RGBA colours; none when an entry is no colour or there are too many.
pub fn palette(data: &BTreeMap<String, Value>) -> Option<Vec<[u8; 4]>> {
    let colors = data.get("colors")?.as_array()?;
    (colors.len() <= MAX_COLORS)
        .then(|| colors.iter().map(crate::color_value).collect())
        .flatten()
}

impl Cells<'_> {
    /// Merges equal neighbours, first along rows and then down equal spans. A character outside
    /// a palette of `colors` entries leaves its cell empty.
    pub fn merged(self, colors: usize) -> Grid {
        let mut grid = Grid {
            size: [self.columns, self.cells.len() / self.columns],
            rects: Vec::new(),
        };
        // Rectangles that end at the row above, in column order.
        let mut above: Vec<usize> = Vec::new();
        for (y, row) in self.cells.as_bytes().chunks(self.columns).enumerate() {
            let (mut x, mut current, mut next) = (0, Vec::new(), 0);
            for run in row.chunk_by(|left, right| left == right) {
                let (start, width) = (x, run.len());
                x += width;
                let Some(color) = run[0]
                    .checked_sub(FIRST_COLOR)
                    .map(usize::from)
                    .filter(|color| *color < colors)
                else {
                    continue;
                };
                while above
                    .get(next)
                    .is_some_and(|rect| grid.rects[*rect].0[0] < start)
                {
                    next += 1;
                }
                let grown = above.get(next).copied().filter(|rect| {
                    let ([left, _, wide, _], same) = grid.rects[*rect];
                    left == start && wide == width && same == color
                });
                current.push(match grown {
                    Some(rect) => {
                        grid.rects[rect].0[3] += 1;
                        rect
                    }
                    None => {
                        grid.rects.push(([start, y, width, 1], color));
                        grid.rects.len() - 1
                    }
                });
            }
            above = current;
        }
        grid
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn data(value: Value) -> BTreeMap<String, Value> {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn equal_neighbours_merge_and_unknown_cells_stay_empty() {
        let cells = Cells {
            cells: "0011001 1111",
            columns: 4,
        };
        let grid = cells.merged(2);
        assert_eq!(grid.size, [4, 3]);
        assert_eq!(
            grid.rects,
            [
                ([0, 0, 2, 2], 0),
                ([2, 0, 2, 1], 1),
                ([2, 1, 1, 1], 1),
                ([0, 2, 4, 1], 1),
            ]
        );
        assert_eq!(cells.merged(1).rects, [([0, 0, 2, 2], 0)]);
    }

    /// Every filled cell is covered exactly once, whatever the grid holds.
    #[test]
    fn rectangles_cover_each_filled_cell_once() {
        let mut seed = 7_u32;
        let text: String = (0..MAX_CELLS)
            .map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                char::from(b"0012 "[(seed >> 16) as usize % 5])
            })
            .collect();
        let grid = Cells {
            cells: &text,
            columns: 64,
        }
        .merged(3);
        let mut covered = vec![b' '; MAX_CELLS];
        for ([x, y, width, height], color) in grid.rects {
            for cell in (y..y + height).flat_map(|y| (x..x + width).map(move |x| y * 64 + x)) {
                assert_eq!(covered[cell], b' ');
                covered[cell] = b'0' + color as u8;
            }
        }
        assert_eq!(covered, text.as_bytes());
    }

    #[test]
    fn malformed_grids_and_palettes_are_refused() {
        let bound = data(json!({"cells":"00","#cells":"0101","columns":2}));
        assert_eq!(read(&bound).unwrap().cells, "0101");
        for bad in [
            json!({"cells":"00"}),
            json!({"cells":"000","columns":2}),
            json!({"cells":"","columns":2}),
            json!({"cells":"00","columns":0}),
            json!({"cells":"\u{e9}","columns":1}),
            json!({"cells":"0".repeat(MAX_CELLS + 64),"columns":64}),
        ] {
            assert!(read(&data(bad)).is_none());
        }
        assert!(palette(&data(json!({"colors":[[1,1,1],[1,1,1,0.5]]}))).is_some());
        assert!(palette(&data(json!({"colors":["nonsense"]}))).is_none());
        assert!(palette(&data(json!({"colors":vec![[1,1,1]; MAX_COLORS + 1]}))).is_none());
    }
}
