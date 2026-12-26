//! Writes the menu's pages and the HUD as panel documents for `ui-snapshot --panel`.
//!
//! `cargo run -p essentials-mod --example documents -- OUT_DIR`

use essentials_mod::config::Store;
use essentials_mod::hud::{Content, Editing, Hud, Scene};
use essentials_mod::map::{Map, Point, Section, View};
use essentials_mod::menu::Menu;
use essentials_mod::modules::MODULES;
use serde_json::{Value, json};
use std::path::Path;

fn main() -> std::io::Result<()> {
    let out = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let out = Path::new(&out);
    std::fs::create_dir_all(out)?;
    let mut store = Store::default();
    let content = Menu::default().content(&store);
    std::fs::write(out.join("grid.json"), &content)?;
    let panel: Value = serde_json::from_str(&content)?;
    let pages = ["zoom", "crosshair", "waypoints", "menu"];
    for page in pages.into_iter().chain(["share", "editor"]) {
        let mut menu = Menu::default();
        let label = MODULES.iter().find(|module| module.id == page);
        let index = panel["controls"].as_array().and_then(|controls| {
            controls
                .iter()
                .position(|control| control["label"].as_str() == label.map(|module| module.name))
        });
        // A module's page opens from the control after its switch and pin.
        let id = match (page, index) {
            ("editor", _) => "c8".into(),
            ("share", _) => "c11".into(),
            (_, index) => format!("c{}", index.unwrap_or_default() + 2),
        };
        menu.pressed(&id, 1.0, &mut store);
        std::fs::write(out.join(format!("{page}.json")), menu.content(&store))?;
    }

    for index in 0..MODULES.len() {
        store.profile_mut().state_mut(index).enabled = true;
    }
    let scene = Scene {
        profile: store.profile(),
        screen: [640.0, 360.0],
        editing: Some(Editing {
            guides: [Some(320.0), None],
        }),
        refused: &[],
    };
    let mut width = |text: &str| text.chars().count() as f32 * 6.0;
    let mut content = Content::default();
    let keys = ["W", "A", "S", "D", "LMB", "RMB", "Space"];
    for (index, (key, name)) in content.keys.iter_mut().zip(keys).enumerate() {
        *key = (index == 0, name.into());
    }
    content.map = Some(island());
    for (name, large) in [("hud", false), ("large_map", true)] {
        let mut content = content.clone();
        content.large_map = large;
        let surface = Hud::default().surface(&scene, content, &mut width);
        let surface: Value = serde_json::from_str(&surface)?;
        let hud = json!({"controls": [], "surface": surface});
        std::fs::write(out.join(format!("{name}.json")), hud.to_string())?;
    }
    Ok(())
}

/// A made-up island as the map draws it.
fn island() -> String {
    let mut map = Map::default();
    let blocks = [
        "water",
        "sand",
        "grass_block",
        "oak_leaves",
        "stone",
        "snow",
    ];
    for (id, name) in (0..).zip(blocks) {
        map.name(1, id, Some(name));
    }
    let columns: Vec<_> = (-2..2)
        .flat_map(|x| (-2..2).map(move |z| ([x, z], 1)))
        .collect();
    map.offer(&columns, [0, 0]);
    while let Some([x, z]) = map.wanted() {
        let mut words = vec![0_u32; 512];
        let mut palette = vec![u32::MAX];
        palette.extend(0..blocks.len() as u32);
        let origin = [x * 16, z * 16];
        for i in 0..16 {
            for j in 0..16 {
                let (x, z) = ((origin[0] + i) as f32, (origin[1] + j) as f32);
                let wave = (x * 0.35).sin() * 2.0 + (z * 0.27).cos() * 3.0;
                let height = (15.0 - x.hypot(z) * 0.55 + wave).clamp(0.0, 15.0) as usize;
                let block = [0, 1, 1, 2, 2, 2, 2, 3, 3, 3, 4, 4, 4, 5, 5, 5][height];
                let cell = (i as usize * 16 + j as usize) * 16 + height;
                words[cell / 8] |= (block + 1) << (cell % 8 * 4);
            }
        }
        map.read(
            1,
            vec![Section {
                y: 4,
                bits: 4,
                words,
                palette,
            }],
        );
        while map.scan() {}
    }
    let view = || View {
        zoom: 1,
        yaw: 40.0,
        points: vec![Point {
            at: [14, -12],
            death: false,
        }],
        ..View::default()
    };
    while !map.draw(view) {}
    map.image().unwrap_or_default().into()
}
