use super::*;
use std::sync::Arc;

use nbt::{Compound, Value, write_gzip};

fn state(text: &str) -> BlockState {
    BlockState::parse(text).unwrap()
}

fn no_properties(name: &str) -> BlockState {
    state(name)
}

/// A 2x2x3 region holding a different palette entry in most cells.
fn sample() -> Schematic {
    let palette = vec![
        no_properties("minecraft:stone"),
        no_properties("minecraft:air"),
        state("minecraft:oak_stairs[facing=east,half=bottom,shape=straight]"),
        state("minecraft:oak_log[axis=x]"),
        state("minecraft:oak_door[facing=north,half=lower,hinge=left]"),
        state("minecraft:oak_door[facing=north,half=upper,hinge=left]"),
        state("minecraft:oak_slab[type=double]"),
    ];
    let blocks = vec![0, 1, 2, 3, 4, 6, 0, 1, 1, 0, 5, 1];
    Schematic {
        name: "House".into(),
        author: "Someone".into(),
        description: "A test".into(),
        regions: vec![Region::new("Main".into(), [-1, 0, 4], [2, 2, 3], palette, blocks).unwrap()],
    }
}

fn blocks_of(schematic: &Schematic) -> Vec<([i32; 3], String)> {
    let (min, size) = schematic.bounds().unwrap();
    let mut out = Vec::new();
    for y in 0..size[1] as i32 {
        for z in 0..size[2] as i32 {
            for x in 0..size[0] as i32 {
                let position = [min[0] + x, min[1] + y, min[2] + z];
                if let Some(block) = schematic.block(position) {
                    out.push((position, block.to_string()));
                }
            }
        }
    }
    out
}

#[test]
fn litematic_round_trip_keeps_every_block_and_its_place() {
    let original = sample();
    let read_back = read(&write_litematic(&original, 1_700_000_000_000).unwrap()).unwrap();
    assert_eq!(read_back.name, "House");
    assert_eq!(read_back.author, "Someone");
    assert_eq!(read_back.bounds(), original.bounds());
    assert_eq!(blocks_of(&read_back), blocks_of(&original));
    assert!(read_back.regions[0].palette()[0].is_air());
}

fn vector(values: [i32; 3]) -> Value {
    let mut out = Compound::default();
    for (axis, value) in ["x", "y", "z"].into_iter().zip(values) {
        out.insert(axis, Value::Int(value));
    }
    Value::Compound(out)
}

fn litematic_region(position: [i32; 3], size: [i32; 3], longs: Vec<i64>) -> Value {
    let palette = ["minecraft:air", "minecraft:stone", "minecraft:dirt"]
        .into_iter()
        .map(|name| {
            let mut entry = Compound::default();
            entry.insert("Name", Value::String(name.into()));
            Value::Compound(entry)
        })
        .collect();
    let mut region = Compound::default();
    region.insert("Position", vector(position));
    region.insert("Size", vector(size));
    region.insert("BlockStatePalette", Value::List(palette));
    region.insert("BlockStates", Value::Longs(longs));
    Value::Compound(region)
}

fn litematic(regions: Vec<(&str, Value)>) -> Vec<u8> {
    let mut map = Compound::default();
    for (name, region) in regions {
        map.insert(name, region);
    }
    let mut root = Compound::default();
    root.insert("Regions", Value::Compound(map));
    write_gzip(&root).unwrap()
}

#[test]
fn negative_litematic_sizes_extend_below_the_position() {
    // Two bits per block, lowest X first: stone, then dirt.
    let file = litematic(vec![
        ("a", litematic_region([5, 0, 0], [-2, 1, 1], vec![0b10_01])),
        ("b", litematic_region([10, 3, 0], [1, 1, 1], vec![0b10])),
    ]);
    let schematic = read(&file).unwrap();
    assert_eq!(
        schematic.block([4, 0, 0]).unwrap().name(),
        "minecraft:stone"
    );
    assert_eq!(schematic.block([5, 0, 0]).unwrap().name(), "minecraft:dirt");
    assert_eq!(
        schematic.block([10, 3, 0]).unwrap().name(),
        "minecraft:dirt"
    );
    assert_eq!(schematic.block([6, 0, 0]), None);
    assert_eq!(schematic.bounds(), Some(([4, 0, 0], [7, 4, 1])));
}

#[test]
fn malformed_files_are_errors() {
    assert!(matches!(
        read(b"not gzip"),
        Err(SchematicError::Compression(_))
    ));
    // Index 3 of a three-entry palette.
    let file = litematic(vec![("a", litematic_region([0; 3], [1; 3], vec![0b11]))]);
    assert!(matches!(read(&file), Err(SchematicError::PaletteIndex)));
    let file = litematic(vec![(
        "a",
        litematic_region([0; 3], [i32::MIN, i32::MAX, i32::MAX], vec![0]),
    )]);
    assert!(read(&file).is_err());
    let file = litematic(vec![("a", litematic_region([0; 3], [100, 1, 1], vec![0]))]);
    assert!(matches!(
        read(&file),
        Err(SchematicError::Field("BlockStates"))
    ));
    let file = litematic(vec![(
        "a",
        litematic_region([i32::MAX, 0, 0], [2, 1, 1], vec![0]),
    )]);
    assert!(matches!(
        read(&file),
        Err(SchematicError::Field("region position"))
    ));
}

fn sponge(version: i32, data: Vec<u8>) -> Vec<u8> {
    let mut palette = Compound::default();
    palette.insert("minecraft:air", Value::Int(0));
    palette.insert("minecraft:oak_log[axis=z]", Value::Int(1));
    palette.insert("minecraft:stone", Value::Int(200));
    let mut body = Compound::default();
    body.insert("Version", Value::Int(version));
    for (side, value) in [("Width", 3), ("Height", 1), ("Length", 1)] {
        body.insert(side, Value::Short(value));
    }
    body.insert("Offset", Value::Ints(vec![-1, 2, 0]));
    let mut root = Compound::default();
    if version == 3 {
        let mut blocks = Compound::default();
        blocks.insert("Palette", Value::Compound(palette));
        blocks.insert("Data", Value::Bytes(data));
        body.insert("Blocks", Value::Compound(blocks));
        root.insert("Schematic", Value::Compound(body));
    } else {
        body.insert("Palette", Value::Compound(palette));
        body.insert("BlockData", Value::Bytes(data));
        root = body;
    }
    write_gzip(&root).unwrap()
}

#[test]
fn sponge_versions_two_and_three_read_alike() {
    for version in [2, 3] {
        // 200 takes two varint bytes.
        let schematic = read(&sponge(version, vec![1, 0xc8, 0x01, 0])).unwrap();
        assert_eq!(
            blocks_of(&schematic),
            [
                ([-1, 2, 0], "minecraft:oak_log[axis=z]".to_owned()),
                ([0, 2, 0], "minecraft:stone".to_owned()),
                ([1, 2, 0], "minecraft:air".to_owned()),
            ]
        );
        assert!(read(&sponge(version, vec![1, 0])).is_err());
        assert!(read(&sponge(version, vec![1, 0, 0, 0])).is_err());
    }
    assert!(matches!(
        read(&sponge(9, vec![0, 0, 0])),
        Err(SchematicError::SpongeVersion(9))
    ));
}

#[test]
fn numeric_schematics_name_the_problem() {
    let mut root = Compound::default();
    root.insert("Blocks", Value::Bytes(vec![1]));
    root.insert("Data", Value::Bytes(vec![0]));
    assert!(matches!(
        read(&write_gzip(&root).unwrap()),
        Err(SchematicError::NumericIds)
    ));
}

#[test]
fn quarter_turns_move_and_turn_blocks_together() {
    let schematic = Arc::new(sample());
    let mut placement = Placement {
        origin: [100, 64, -20],
        rotation: Rotation::None,
    };
    for _ in 0..4 {
        let (low, high) = placement.bounds(&schematic).unwrap();
        let placed = Placed::new(Arc::clone(&schematic), placement);
        let mut seen = 0;
        for x in low[0]..=high[0] {
            for y in low[1]..=high[1] {
                for z in low[2]..=high[2] {
                    let cell = placement.to_cell([x, y, z]);
                    assert_eq!(placement.to_world(cell), [x, y, z]);
                    seen += usize::from(placed.block([x, y, z]).is_some());
                }
            }
        }
        assert_eq!(seen, 12, "{:?}", placement.rotation);
        placement.rotation = placement.rotation.next();
    }
    // East of the origin turns to its south, and a block facing east then faces south.
    placement.rotation = Rotation::Clockwise90;
    assert_eq!(placement.to_world([1, 0, 0]), [100, 64, -19]);
}

#[test]
fn block_states_turn_with_the_schematic() {
    for (before, after) in [
        (
            "oak_stairs[facing=east,half=top]",
            "oak_stairs[facing=south,half=top]",
        ),
        ("oak_log[axis=x]", "oak_log[axis=z]"),
        ("oak_log[axis=y]", "oak_log[axis=y]"),
        ("oak_sign[rotation=14]", "oak_sign[rotation=2]"),
        (
            "oak_fence[east=true,north=false,south=false,west=false]",
            "oak_fence[east=false,north=false,south=true,west=false]",
        ),
        ("rail[shape=north_south]", "rail[shape=east_west]"),
        ("rail[shape=ascending_east]", "rail[shape=ascending_south]"),
        ("rail[shape=south_east]", "rail[shape=south_west]"),
        ("rail[shape=north_east]", "rail[shape=south_east]"),
        (
            "oak_stairs[shape=inner_left]",
            "oak_stairs[shape=inner_left]",
        ),
        ("piston[facing=up]", "piston[facing=up]"),
        (
            "crafter[orientation=down_east]",
            "crafter[orientation=down_south]",
        ),
    ] {
        let turned = state(before).rotated(Rotation::Clockwise90);
        assert_eq!(turned, state(after), "{before}");
        assert_eq!(
            turned.rotated(Rotation::CounterClockwise90),
            state(before),
            "{before}"
        );
    }
}

#[test]
fn cells_compare_by_block_then_orientation() {
    let stairs = state("oak_stairs[facing=east,half=bottom,shape=straight]");
    for (found, status) in [
        ("air", CellStatus::Missing),
        ("stone", CellStatus::WrongBlock),
        (
            "oak_stairs[facing=west,half=bottom]",
            CellStatus::WrongState,
        ),
        // The shape follows from neighbouring stairs.
        (
            "oak_stairs[facing=east,half=bottom,shape=inner_left]",
            CellStatus::Correct,
        ),
    ] {
        assert_eq!(compare(&stairs, &state(found)), Some(status), "{found}");
    }
    assert_eq!(compare(&BlockState::air(), &state("cave_air")), None);
    assert_eq!(
        compare(&BlockState::air(), &stairs),
        Some(CellStatus::Obstructing)
    );
}

#[test]
fn materials_count_items_rather_than_cells() {
    let counts: Vec<_> = materials(&sample())
        .into_iter()
        .map(|material| (material.block, material.count))
        .collect();
    assert_eq!(
        counts,
        [
            ("minecraft:stone".to_owned(), 3),
            ("minecraft:oak_slab".to_owned(), 2),
            ("minecraft:oak_door".to_owned(), 1),
            ("minecraft:oak_log".to_owned(), 1),
            ("minecraft:oak_stairs".to_owned(), 1),
        ]
    );
}

#[test]
fn layer_filters_include_their_bounds() {
    let shown = |filter: LayerFilter| (0..6).filter(|y| filter.shows(*y)).collect::<Vec<_>>();
    assert_eq!(shown(LayerFilter::All).len(), 6);
    assert_eq!(shown(LayerFilter::Single(2)), [2]);
    assert_eq!(shown(LayerFilter::Below(2)), [0, 1, 2]);
    assert_eq!(shown(LayerFilter::Above(4)), [4, 5]);
    assert_eq!(shown(LayerFilter::Range(1, 3)), [1, 2, 3]);
}

#[test]
fn extensions_ignore_case() {
    assert!(is_schematic_path(Path::new("a/House.LITEMATIC")));
    assert!(is_schematic_path(Path::new("b.schem")));
    assert!(!is_schematic_path(Path::new("b.zip")));
}
