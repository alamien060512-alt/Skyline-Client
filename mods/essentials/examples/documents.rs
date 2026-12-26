//! Writes the menu's pages and the HUD as panel documents for `ui-snapshot --panel`.
//!
//! `cargo run -p essentials-mod --example documents -- OUT_DIR`

use essentials_mod::config::Store;
use essentials_mod::hud::{Content, Editing, Hud, Scene};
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
    let surface = Hud::default().surface(&scene, content, &mut width);
    let surface: Value = serde_json::from_str(&surface)?;
    let hud = json!({"controls": [], "surface": surface});
    std::fs::write(out.join("hud.json"), hud.to_string())
}
