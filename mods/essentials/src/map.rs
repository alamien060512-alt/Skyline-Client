//! A map of the surface around the player, built from the terrain the client holds.
//!
//! Work is spread over frames: a column is scanned a bounded number of blocks at a time, and an
//! image is drawn a few rows at a time and shown once complete.

use std::collections::{BTreeMap, VecDeque};

/// Cells along each side of the image, the most one drawn grid holds.
pub const SIDE: usize = 64;
/// Blocks along each side of a column and a section.
const EDGE: usize = 16;
/// Blocks looked at in one frame.
const SCAN_STEPS: usize = 3_000;
/// Image rows drawn in one frame.
const ROWS_PER_FRAME: usize = 8;
/// Columns kept around the last list; the largest map shows fewer.
const MAX_TILES: usize = 1_024;
/// The hue of blocks that show what is below them.
const CLEAR: u8 = u8::MAX;
/// Darker, plain and brighter variants of each hue.
const SHADES: [f32; 3] = [0.8, 1.0, 1.18];
/// The character of the first palette entry; the next one is the second entry, and so on.
const FIRST: u8 = b'0';
/// A character no palette entry has.
const EMPTY: u8 = b' ';

const MARKER: usize = 0;
const DEATH: usize = 1;
const PLAYER: usize = 2;
const SHADOW: usize = 3;
/// Colours of what is drawn over the terrain, after the hues in the palette.
const OVERLAYS: [[f32; 3]; 4] = [
    [0.3, 0.9, 1.0],
    [1.0, 0.25, 0.25],
    [1.0, 0.6, 0.1],
    [0.05, 0.05, 0.08],
];

/// The colours blocks are drawn in, read from `colors.txt`.
#[derive(Debug)]
pub struct Colors {
    hues: Vec<[f32; 3]>,
    words: Vec<(&'static str, u8)>,
}

impl Default for Colors {
    fn default() -> Self {
        let mut colors = Self {
            hues: Vec::new(),
            words: Vec::new(),
        };
        let lines = include_str!("map/colors.txt")
            .lines()
            .filter(|line| !line.starts_with('#'));
        for (color, words) in lines.filter_map(|line| line.split_once(" :")) {
            let hue = if color == "-" {
                CLEAR
            } else {
                let mut channels = color.split(' ').filter_map(|value| value.parse().ok());
                let mut next = || channels.next().unwrap_or_default();
                colors.hues.push([next(), next(), next()]);
                colors.hues.len() as u8 - 1
            };
            colors
                .words
                .extend(words.split_whitespace().map(|word| (word, hue)));
        }
        colors
    }
}

impl Colors {
    /// The hue of a block; the last one covers names no line knows.
    fn of(&self, identifier: Option<&str>) -> u8 {
        let name = identifier.map(|name| name.rsplit(':').next().unwrap_or(name));
        name.and_then(|name| {
            let mut words = self.words.iter();
            words.find(|(word, _)| name.contains(word))
        })
        .map_or(self.hues.len() as u8 - 1, |(_, hue)| *hue)
    }

    /// Every colour an image can name, in order.
    pub fn palette(&self) -> Vec<[f32; 3]> {
        let shaded = |hue: &[f32; 3]| SHADES.map(|shade| hue.map(|c| (c * shade).min(1.0)));
        self.hues.iter().flat_map(shaded).chain(OVERLAYS).collect()
    }

    fn overlay(&self, overlay: usize) -> u8 {
        FIRST + (self.hues.len() * SHADES.len() + overlay) as u8
    }
}

/// One 16-block cube of a column as the client stores it: a palette index for each block
/// `((x * 16) + z) * 16 + y`, packed from the low bits of each word.
#[derive(Clone, Debug, Default)]
pub struct Section {
    pub y: i32,
    pub bits: u8,
    pub words: Vec<u32>,
    pub palette: Vec<u32>,
}

impl Section {
    fn entry(&self, cell: usize) -> usize {
        if self.bits == 0 {
            return 0;
        }
        let bits = usize::from(self.bits);
        let per_word = 32 / bits;
        let word = self.words.get(cell / per_word).copied().unwrap_or_default();
        (word >> (cell % per_word * bits)) as usize & ((1 << bits) - 1)
    }
}

/// The top visible block of each cell of one column.
#[derive(Clone, Debug)]
struct Tile {
    revision: u64,
    hues: [u8; EDGE * EDGE],
    heights: [i16; EDGE * EDGE],
}

/// A column being scanned from the top.
#[derive(Debug)]
struct Scan {
    column: [i32; 2],
    /// Sections from the top that hold something visible, with each palette entry's hue.
    sections: Vec<(Section, Vec<u8>)>,
    tile: Tile,
    cell: usize,
    section: usize,
    /// Blocks of the current section already passed.
    depth: usize,
}

/// A point drawn over the terrain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub at: [i32; 2],
    pub death: bool,
}

/// What an image shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    /// The player's block, east and south.
    pub center: [i32; 2],
    /// Blocks along each side of one cell.
    pub zoom: i32,
    /// The player's yaw in degrees, left positive from north.
    pub yaw: f32,
    pub points: Vec<Point>,
}

#[derive(Debug)]
struct Drawing {
    view: View,
    cells: Vec<u8>,
}

/// Everything known of one dimension's surface.
#[derive(Debug, Default)]
pub struct Map {
    pub colors: Colors,
    /// Hues by runtime ID.
    hues: BTreeMap<u32, u8>,
    registry: Option<u64>,
    tiles: BTreeMap<[i32; 2], Tile>,
    wanted: VecDeque<[i32; 2]>,
    scan: Option<Scan>,
    drawing: Option<Drawing>,
    image: Option<String>,
}

impl Map {
    /// Forgets the terrain, for another world or dimension.
    pub fn clear(&mut self) {
        *self = Self {
            colors: std::mem::take(&mut self.colors),
            ..Self::default()
        };
    }

    /// Takes the columns the client holds with their revisions, and queues those that changed,
    /// nearest to `center` first.
    pub fn offer(&mut self, columns: &[([i32; 2], u64)], center: [i32; 2]) {
        if self.tiles.len() > MAX_TILES {
            let listed: Vec<_> = columns.iter().map(|(column, _)| *column).collect();
            self.tiles.retain(|column, _| listed.contains(column));
        }
        let mut changed: Vec<_> = columns
            .iter()
            .filter(|(column, revision)| {
                self.tiles
                    .get(column)
                    .is_none_or(|tile| tile.revision != *revision)
            })
            .map(|(column, _)| {
                let [x, z] = [0, 1].map(|axis| (column[axis] - center[axis]).pow(2));
                (x + z, *column)
            })
            .collect();
        changed.sort_unstable();
        self.wanted = changed.into_iter().map(|(_, column)| column).collect();
    }

    /// The column to read next, while none is being scanned.
    pub fn wanted(&self) -> Option<[i32; 2]> {
        self.scan
            .is_none()
            .then(|| self.wanted.front().copied())
            .flatten()
    }

    /// Gives up on the wanted column, which the client no longer holds.
    pub fn skip(&mut self) {
        self.wanted.pop_front();
    }

    /// Names runtime IDs of `registry`; another registry's names are dropped.
    pub fn name(&mut self, registry: u64, id: u32, identifier: Option<&str>) {
        if self.registry != Some(registry) {
            self.registry = Some(registry);
            self.hues.clear();
        }
        self.hues.insert(id, self.colors.of(identifier));
    }

    /// Whether every block of `sections` has a name.
    pub fn knows(&self, registry: u64, sections: &[Section]) -> bool {
        self.registry == Some(registry)
            && sections
                .iter()
                .flat_map(|section| &section.palette)
                .all(|id| self.hues.contains_key(id))
    }

    /// Starts scanning the wanted column from its named `sections`, listed from the bottom.
    pub fn read(&mut self, revision: u64, sections: Vec<Section>) {
        let Some(column) = self.wanted.pop_front() else {
            return;
        };
        let sections = sections
            .into_iter()
            .rev()
            .map(|section| {
                let hue = |id| self.hues.get(id).copied().unwrap_or(CLEAR);
                let hues: Vec<_> = section.palette.iter().map(hue).collect();
                (section, hues)
            })
            .filter(|(_, hues)| hues.iter().any(|hue| *hue != CLEAR))
            .collect();
        self.scan = Some(Scan {
            column,
            sections,
            tile: Tile {
                revision,
                hues: [CLEAR; EDGE * EDGE],
                heights: [i16::MIN; EDGE * EDGE],
            },
            cell: 0,
            section: 0,
            depth: 0,
        });
    }

    /// Does one frame's share of scanning, returning whether some is left.
    pub fn scan(&mut self) -> bool {
        let Some(scan) = &mut self.scan else {
            return false;
        };
        for _ in 0..SCAN_STEPS {
            if scan.cell == EDGE * EDGE {
                break;
            }
            let Some((section, hues)) = scan.sections.get(scan.section) else {
                (scan.cell, scan.section, scan.depth) = (scan.cell + 1, 0, 0);
                continue;
            };
            let y = EDGE - 1 - scan.depth;
            let entry = section.entry(scan.cell * EDGE + y);
            let hue = hues.get(entry).copied().unwrap_or(CLEAR);
            if hue != CLEAR {
                scan.tile.hues[scan.cell] = hue;
                scan.tile.heights[scan.cell] = (section.y * EDGE as i32 + y as i32) as i16;
                (scan.cell, scan.section, scan.depth) = (scan.cell + 1, 0, 0);
            } else if scan.depth == EDGE - 1 {
                (scan.section, scan.depth) = (scan.section + 1, 0);
            } else {
                scan.depth += 1;
            }
        }
        if scan.cell == EDGE * EDGE
            && let Some(scan) = self.scan.take()
        {
            self.tiles.insert(scan.column, scan.tile);
        }
        self.scan.is_some()
    }

    /// Draws some rows, first starting an image of `view` when none is under way.
    /// Returns whether the image is complete.
    pub fn draw(&mut self, view: impl FnOnce() -> View) -> bool {
        let mut drawing = self.drawing.take().unwrap_or_else(|| Drawing {
            view: view(),
            cells: Vec::with_capacity(SIDE * SIDE),
        });
        let first = drawing.cells.len() / SIDE;
        for row in first..(first + ROWS_PER_FRAME).min(SIDE) {
            self.row(&mut drawing, row);
        }
        if drawing.cells.len() < SIDE * SIDE {
            self.drawing = Some(drawing);
            return false;
        }
        self.overlay(&mut drawing);
        self.image = String::from_utf8(drawing.cells).ok();
        true
    }

    /// The last complete image, one character for each cell from the north west.
    pub fn image(&self) -> Option<&str> {
        self.image.as_deref()
    }

    fn row(&self, drawing: &mut Drawing, row: usize) {
        let View { center, zoom, .. } = drawing.view;
        let block = |axis: usize, cell: usize| {
            // Cells keep to whole multiples of the zoom, so walking does not make them shimmer.
            (center[axis].div_euclid(zoom) + cell as i32 - SIDE as i32 / 2) * zoom
        };
        let edge = EDGE as i32;
        let z = block(1, row);
        let north = z - zoom;
        let (mut column, mut tiles) = (None, [None; 2]);
        for cell in 0..SIDE {
            let x = block(0, cell);
            if column != Some(x.div_euclid(edge)) {
                column = Some(x.div_euclid(edge));
                tiles =
                    [z, north].map(|z| self.tiles.get(&[x.div_euclid(edge), z.div_euclid(edge)]));
            }
            let within = |z: i32| (x.rem_euclid(edge) * edge + z.rem_euclid(edge)) as usize;
            let symbol = tiles[0].map_or(EMPTY, |tile| {
                let (hue, height) = (tile.hues[within(z)], tile.heights[within(z)]);
                if hue == CLEAR {
                    return EMPTY;
                }
                let behind = tiles[1].map_or(height, |tile| tile.heights[within(north)]);
                let shade = match height.cmp(&behind) {
                    std::cmp::Ordering::Less => 0,
                    std::cmp::Ordering::Equal => 1,
                    std::cmp::Ordering::Greater => 2,
                };
                FIRST + hue * SHADES.len() as u8 + shade
            });
            drawing.cells.push(symbol);
        }
    }

    /// Draws the points and the player over a finished image.
    fn overlay(&self, drawing: &mut Drawing) {
        let Drawing { view, cells } = drawing;
        let mut square = |[x, y]: [i32; 2], reach: i32, overlay: usize| {
            for (x, y) in
                (y - reach..=y + reach).flat_map(|y| (x - reach..=x + reach).map(move |x| (x, y)))
            {
                let side = SIDE as i32;
                if (0..side).contains(&x) && (0..side).contains(&y) {
                    cells[(y * side + x) as usize] = self.colors.overlay(overlay);
                }
            }
        };
        let middle = SIDE as i32 / 2;
        for point in &view.points {
            let at = [0, 1].map(|axis| {
                let cell = |block: i32| block.div_euclid(view.zoom);
                cell(point.at[axis]) - cell(view.center[axis]) + middle
            });
            square(at, 2, SHADOW);
            square(at, 1, if point.death { DEATH } else { MARKER });
        }
        square([middle; 2], 2, SHADOW);
        square([middle; 2], 1, PLAYER);
        let (sine, cosine) = view.yaw.to_radians().sin_cos();
        for distance in [2.0, 3.0, 4.0] {
            let ahead = [-sine, -cosine].map(|axis| middle + (axis * distance).round() as i32);
            square(ahead, 0, PLAYER);
        }
    }
}

#[cfg(test)]
mod tests;
