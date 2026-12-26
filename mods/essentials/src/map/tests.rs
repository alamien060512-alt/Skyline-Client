use super::*;

const AIR: u32 = 0;
const GRASS: u32 = 1;
const WATER: u32 = 2;
const PLANT: u32 = 3;

/// One section of 2-bit entries whose blocks `block(x, y, z)` names.
fn section(y: i32, block: impl Fn(usize, usize, usize) -> u32) -> Section {
    let mut words = vec![0_u32; 256];
    for x in 0..EDGE {
        for z in 0..EDGE {
            for y in 0..EDGE {
                let cell = (x * EDGE + z) * EDGE + y;
                words[cell / 16] |= block(x, y, z) << (cell % 16 * 2);
            }
        }
    }
    Section {
        y,
        bits: 2,
        words,
        palette: vec![AIR, GRASS, WATER, PLANT],
    }
}

fn named() -> Map {
    let mut map = Map::default();
    for (id, name) in [
        (AIR, "minecraft:air"),
        (GRASS, "minecraft:grass_block"),
        (WATER, "minecraft:water"),
        (PLANT, "minecraft:short_grass"),
    ] {
        map.name(1, id, Some(name));
    }
    map
}

fn finish(map: &mut Map) {
    while map.scan() {}
}

fn drawn(map: &mut Map, view: &View) -> Vec<u8> {
    for _ in 0..SIDE.div_ceil(ROWS_PER_FRAME) {
        map.draw(|| view.clone());
    }
    map.image().unwrap().as_bytes().to_vec()
}

#[test]
fn colors_follow_the_first_matching_word() {
    let colors = Colors::default();
    let hue = |name: &str| colors.of(Some(name));
    assert_eq!(hue("minecraft:air"), CLEAR);
    assert_eq!(hue("minecraft:short_grass"), CLEAR);
    assert_ne!(hue("minecraft:grass_block"), hue("minecraft:water"));
    assert_eq!(hue("minecraft:stone"), colors.of(None));
    assert_eq!(hue("minecraft:oak_leaves"), hue("minecraft:spruce_leaves"));
    let palette = colors.palette();
    assert!(palette.len() <= 64, "{}", palette.len());
    assert!(palette.iter().flatten().all(|c| (0.0..=1.0).contains(c)));
}

#[test]
fn a_column_shows_its_top_visible_blocks_shaded_by_height() {
    let mut map = named();
    map.offer(&[([0, 0], 7)], [0, 0]);
    assert_eq!(map.wanted(), Some([0, 0]));
    // Grass at height 3 rising to 5 from z 8 on, a plant above it, and water at x 15.
    let ground = section(0, |x, y, z| match (x, y) {
        (15, 2) => WATER,
        (15, _) => AIR,
        _ if y == if z < 8 { 3 } else { 5 } => GRASS,
        _ if y == 6 => PLANT,
        _ => AIR,
    });
    let empty = Section {
        y: 1,
        palette: vec![AIR],
        ..Section::default()
    };
    let sections = vec![ground, empty];
    assert!(map.knows(1, &sections) && !map.knows(2, &sections));
    map.read(7, sections);
    assert_eq!(map.wanted(), None);
    finish(&mut map);
    map.offer(&[([0, 0], 7)], [0, 0]);
    assert_eq!(map.wanted(), None, "an unchanged column is not read again");

    let view = View {
        center: [100, 0],
        zoom: 1,
        ..View::default()
    };
    // The column starts 100 cells west of the player, outside the image.
    assert!(
        !drawn(&mut map, &view)
            .iter()
            .any(|cell| { (FIRST..map.colors.overlay(0)).contains(cell) })
    );
    let view = View {
        center: [20, 20],
        zoom: 1,
        ..View::default()
    };
    let image = drawn(&mut map, &view);
    // Block (0, 0) is 20 cells west and north of the middle.
    let at = |x: usize, z: usize| image[(z + 12) * SIDE + x + 12];
    let grass = FIRST + map.colors.of(Some("minecraft:grass_block")) * 3;
    let water = FIRST + map.colors.of(Some("minecraft:water")) * 3;
    assert_eq!(
        [at(1, 3), at(1, 8), at(1, 9)],
        [grass + 1, grass + 2, grass + 1]
    );
    assert_eq!(at(15, 4), water + 1);
    assert_eq!(at(16, 4), EMPTY);
}

#[test]
fn the_player_and_points_are_drawn_over_the_terrain() {
    let mut map = named();
    let view = View {
        center: [1_000, -1_000],
        zoom: 2,
        yaw: 90.0,
        points: vec![
            Point {
                at: [1_020, -1_000],
                death: false,
            },
            Point {
                at: [1_000, -990],
                death: true,
            },
            Point {
                at: [9_999, 0],
                death: false,
            },
        ],
    };
    let image = drawn(&mut map, &view);
    let count = |overlay| {
        let symbol = map.colors.overlay(overlay);
        image.iter().filter(|cell| **cell == symbol).count()
    };
    assert_eq!((count(MARKER), count(DEATH)), (9, 9));
    // The arrow points west, where yaw 90 faces.
    let at = |x: usize, y: usize| image[y * SIDE + x];
    assert_eq!(at(28, 32), map.colors.overlay(PLAYER));
    assert_eq!(at(36, 32), EMPTY);
    assert_eq!(at(42, 32), map.colors.overlay(MARKER));
    assert_eq!(at(32, 37), map.colors.overlay(DEATH));
}

#[test]
fn nearer_changed_columns_come_first_and_lost_ones_are_skipped() {
    let mut map = named();
    map.offer(&[([5, 5], 1), ([1, 0], 1), ([0, 3], 1)], [0, 0]);
    let mut order = Vec::new();
    while let Some(column) = map.wanted() {
        order.push(column);
        map.skip();
    }
    assert_eq!(order, [[1, 0], [0, 3], [5, 5]]);
}
