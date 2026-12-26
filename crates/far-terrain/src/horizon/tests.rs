use std::fs;

use super::{DistantView, FINEST_DRAWN, pyramid::Pyramid, select, worker::Builder};
use crate::{
    ColumnPos, ColumnSummary, FACE_UP, FarQuad, MaterialId, REGION_SIDE, RegionPos, SurfacePalette,
    TileKey, Versioned, config::MAX_DISTANT_CHUNKS, encode_region, region_index,
};

const GROUND: MaterialId = MaterialId::from_network_hash(7);
const RGB: [u8; 3] = [90, 140, 60];
const REACH: i32 = MAX_DISTANT_CHUNKS as i32 * 16;

fn view(directory: &std::path::Path) -> DistantView {
    DistantView {
        directory: directory.to_owned(),
        palette: SurfacePalette::fixed([(GROUND, RGB)]),
        centre: [0; 2],
        inner_blocks: 4096,
        reach_blocks: REACH,
    }
}

/// Writes a region of flat ground at `height`.
fn write(directory: &std::path::Path, region: RegionPos, height: i16) {
    let summary = ColumnSummary::flat(height, GROUND).encode();
    let columns: Vec<_> = (0..(REGION_SIDE * REGION_SIDE) as u16)
        .map(|index| {
            assert_eq!(region_index(region.column(index)), index);
            let column = Versioned {
                version: 1,
                summary: summary.clone(),
            };
            (index, column)
        })
        .collect();
    fs::write(directory.join(region.file_name()), encode_region(&columns)).unwrap();
}

/// Every point of the ring is in exactly one tile, none finer than the detailed tiles' level.
#[test]
fn the_selection_covers_the_ring_once_with_few_tiles() {
    let tiles = select(&view(std::path::Path::new("")));
    assert!(tiles.len() < 300, "{} tiles", tiles.len());
    assert!(tiles.iter().all(|tile| tile.level >= FINEST_DRAWN));
    for (x, z) in [
        (4200, 0),
        (-9000, 100),
        (0, 20_000),
        (-40_000, -40_000),
        (REACH - 1, 0),
    ] {
        let holding = tiles
            .iter()
            .filter(|tile| **tile == TileKey::containing(tile.level, x, z))
            .count();
        assert_eq!(holding, 1, "{x} {z}");
    }
}

#[test]
fn explored_ground_far_away_is_drawn_after_its_region_files_are_gone() {
    let world = tempfile::tempdir().unwrap();
    // 40,000 blocks east, far past what the detailed tiles draw.
    let near_x = 40_000 / 512;
    for (x, z) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let region = RegionPos {
            x: (near_x & !1) + x,
            z,
        };
        write(world.path(), region, 71);
    }
    let mut builder = Builder::new(view(world.path()));
    while builder.read_regions(1) {}
    let tiles = builder.rebuild().unwrap();
    let tops: Vec<_> = tiles
        .iter()
        .flat_map(|mesh| mesh.quads.iter().map(|quad| FarQuad::unpack(*quad)))
        .filter(|quad| quad.face == FACE_UP)
        .collect();
    assert!(!tops.is_empty());
    let step = 1 << (tiles[0].key.level - 4);
    assert!(tops.iter().all(|quad| quad.top == 71 / step * step));
    assert!(
        tiles
            .iter()
            .any(|mesh| mesh.colours.chunks(4).any(|texel| texel[..3] == RGB))
    );
    assert!(builder.rebuild().is_none(), "nothing changed since");

    for entry in fs::read_dir(world.path()).unwrap().flatten() {
        if entry.path().is_file() {
            fs::remove_file(entry.path()).unwrap();
        }
    }
    let mut reopened = Builder::new(view(world.path()));
    assert!(!reopened.read_regions(1), "no region file is left to read");
    let again = reopened.rebuild().unwrap();
    assert_eq!(
        again.iter().map(|mesh| &mesh.quads).collect::<Vec<_>>(),
        tiles.iter().map(|mesh| &mesh.quads).collect::<Vec<_>>()
    );
}

#[test]
fn a_changed_column_reaches_every_level_and_one_alone_does_not_spread() {
    let world = tempfile::tempdir().unwrap();
    let mut pyramid = Pyramid::open(world.path());
    let cell = |height| super::pyramid::Cell::of(&ColumnSummary::flat(height, GROUND));
    let region = RegionPos { x: 0, z: 0 };
    let square = |height| (0..64).map(move |at| (ColumnPos::new(at % 8, at / 8), cell(height)));
    pyramid.admit(region, 1, square(63));
    assert_eq!(pyramid.cell(7, [0, 0]).height, 63);
    assert!(
        !pyramid.cell(8, [0, 0]).is_known(),
        "one known cell of four"
    );
    let changed = pyramid.admit(region, 2, square(99));
    assert_eq!(pyramid.cell(7, [0, 0]).height, 99);
    assert!(changed.contains(&TileKey {
        level: 7,
        x: 0,
        z: 0
    }));
    assert!(pyramid.admit(region, 3, square(99)).is_empty());
}

#[test]
fn a_damaged_file_reads_as_unknown() {
    let world = tempfile::tempdir().unwrap();
    let region = RegionPos { x: 0, z: 0 };
    let mut pyramid = Pyramid::open(world.path());
    let cell = super::pyramid::Cell::of(&ColumnSummary::flat(63, GROUND));
    pyramid.admit(region, 1, [(ColumnPos::new(0, 0), cell)]);
    pyramid.save().unwrap();
    assert!(Pyramid::open(world.path()).cell(4, [0, 0]).is_known());
    assert!(!Pyramid::open(world.path()).is_new(region, 1));
    for entry in fs::read_dir(world.path().join("distant"))
        .unwrap()
        .flatten()
    {
        let mut bytes = fs::read(entry.path()).unwrap();
        bytes[12] ^= 1;
        fs::write(entry.path(), bytes).unwrap();
    }
    let mut damaged = Pyramid::open(world.path());
    assert!(!damaged.cell(4, [0, 0]).is_known());
    assert!(damaged.is_new(region, 1), "its region file is read again");
}

/// Detailed tiles draw inside the inner distance, so no distant top may lie wholly in it.
#[test]
fn cells_inside_the_detailed_distance_are_left_out() {
    let world = tempfile::tempdir().unwrap();
    for x in -3..3 {
        for z in -3..3 {
            write(world.path(), RegionPos { x, z }, 71);
        }
    }
    let view = DistantView {
        inner_blocks: 700,
        ..view(world.path())
    };
    let mut builder = Builder::new(view);
    while builder.read_regions(64) {}
    let tiles = builder.rebuild().unwrap();
    let mut area = 0;
    for mesh in tiles.iter() {
        for quad in mesh.quads.iter().map(|quad| FarQuad::unpack(*quad)) {
            if quad.face != FACE_UP {
                continue;
            }
            let cell = mesh.key.cell_blocks();
            area += (quad.width * quad.length) as i32 * cell * cell;
            let [x, z] = mesh.key.origin();
            let far = |low: i32, at: u32, run: u32| {
                let start = low + at as i32 * cell;
                start.abs().max((start + run as i32 * cell).abs())
            };
            let corner = [far(x, quad.x, quad.width), far(z, quad.z, quad.length)];
            assert!(f64::from(corner[0]).hypot(f64::from(corner[1])) >= 700.0);
        }
    }
    let explored = (6 * 512) * (6 * 512);
    assert!(area > explored / 2 && area < explored - 1_000_000, "{area}");
}
