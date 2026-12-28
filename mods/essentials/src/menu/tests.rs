use super::*;
use ui::mod_panel::{Control, MAX_PANEL_BYTES, MAX_PANEL_PATCH_BYTES, Panel, PanelPatch};

fn id(menu: &Menu, target: &Target) -> String {
    format!("c{}", menu.at(target))
}

fn names(menu: &Menu, store: &Store) -> Vec<&'static str> {
    menu.order(store.profile())
        .into_iter()
        .map(|index| MODULES[index].id)
        .collect()
}

/// A menu and the panel the host keeps for it.
struct Hosted {
    menu: Menu,
    store: Store,
    panel: Panel,
}

impl Hosted {
    fn new() -> Self {
        let (mut menu, store) = (Menu::default(), Store::default());
        let content = menu.content(&store);
        assert!(content.len() <= MAX_PANEL_BYTES, "{}", content.len());
        let panel: Panel = serde_json::from_str(&content).unwrap();
        panel.validate().unwrap();
        Self { menu, store, panel }
    }

    /// Applies the menu's patch, as the host would.
    fn sync(&mut self) {
        if let Some(patch) = self.menu.patch(&self.store) {
            assert!(patch.len() <= MAX_PANEL_PATCH_BYTES, "{}", patch.len());
            self.panel = PanelPatch::parse(&patch)
                .unwrap()
                .apply(&self.panel, &Default::default())
                .unwrap();
        }
        assert_eq!(self.menu.patch(&self.store), None);
    }

    /// Checks that the patches so far equal building the panel again.
    fn check(&mut self) {
        self.panel.validate().unwrap();
        let mut rebuilt: Panel = serde_json::from_str(&self.menu.content(&self.store)).unwrap();
        // The host owns a field's text while its page is open or being typed into.
        for (kept, new) in self.panel.controls.iter().zip(&mut rebuilt.controls) {
            if let (Control::Text { .. }, Control::Text { .. }) = (kept, &*new) {
                *new = kept.clone();
            }
        }
        assert_eq!(self.panel, rebuilt);
    }

    fn press(&mut self, target: &Target, value: f32) -> Outcome {
        let id = id(&self.menu, target);
        let outcome = self.menu.pressed(&id, value, &mut self.store);
        self.sync();
        outcome
    }

    fn names(&self) -> Vec<&'static str> {
        names(&self.menu, &self.store)
    }
}

#[test]
fn every_press_patches_the_panel_into_what_a_rebuild_shows() {
    let mut hosted = Hosted::new();
    // Every control twice, so each value also changes back; the second reset is confirmed.
    for press in 0..hosted.menu.targets.len() * 2 {
        let target = hosted.menu.targets[press / 2].clone();
        hosted.press(&target, (press % 2) as f32);
        // Rebuilding is slow, and a missed change stays visible until its value returns.
        if press % 40 == 0 {
            hosted.check();
        }
    }
    hosted.check();
    hosted.menu.reset();
    hosted.sync();
    hosted.check();
}

#[test]
fn options_store_their_values_and_favorites_have_a_tab() {
    let mut hosted = Hosted::new();
    let (zoom, level) = module!("zoom", "level");
    let (crosshair, style) = module!("crosshair", "style");
    assert_eq!(hosted.press(&Target::Toggle(zoom), 1.0), Outcome::Changed);
    hosted.press(&Target::Pin(zoom), 1.0);
    hosted.press(&Target::Option(zoom, level), 7.5);
    hosted.press(&Target::Option(crosshair, style), 1.0);
    hosted.press(&Target::Tab(0), 1.0);
    assert_eq!(hosted.names(), ["zoom"]);
    let profile = hosted.store.profile();
    assert!(profile.on(zoom));
    assert_eq!(profile.number((zoom, level)), 7.5);
    assert_eq!(profile.choice((crosshair, style)), 1);
}

#[test]
fn search_covers_every_tab_and_names_or_descriptions() {
    let mut hosted = Hosted::new();
    hosted.press(&Target::Tab(0), 1.0);
    assert!(hosted.names().is_empty());
    let field = id(&hosted.menu, &Target::Search);
    for (typed, found) in [(" Armor ", "armor"), ("where you died", "waypoints")] {
        hosted.menu.typed(&field, typed, false, &mut hosted.store);
        hosted.sync();
        assert_eq!(hosted.names(), [found]);
    }
}

#[test]
fn picking_a_tab_ends_a_search_on_screen_too() {
    let mut hosted = Hosted::new();
    let field = id(&hosted.menu, &Target::Search);
    hosted.menu.typed(&field, "armor", false, &mut hosted.store);
    hosted.sync();
    hosted.press(&Target::Tab(2), 1.0);
    assert!(hosted.names().len() > 1);
    let empty = hosted.panel.controls.iter().any(|control| {
        matches!(control, Control::Text { id: of, value, .. } if *of == field && value.is_empty())
    });
    assert!(empty, "the search box still shows the old text");
}

#[test]
fn every_category_tab_has_modules() {
    let mut menu = Menu::default();
    let mut store = Store::default();
    let mut seen = 0;
    for tab in 2..TABS {
        menu.pressed(&id(&menu, &Target::Tab(tab)), 1.0, &mut store);
        let shown = names(&menu, &store).len();
        assert!(shown > 0);
        seen += shown;
    }
    assert_eq!(seen, MODULES.len());
}

#[test]
fn key_options_wait_for_a_key_and_escape_keeps_the_old_one() {
    let mut menu = Menu::default();
    let mut store = Store::default();
    let (zoom, key) = module!("zoom", "key");
    let control = id(&menu, &Target::Option(zoom, key));
    assert_eq!(menu.key("KeyG", &mut store), Outcome::Shown);
    menu.pressed(&control, 1.0, &mut store);
    assert!(menu.capturing());
    assert_eq!(menu.key("MouseLeft", &mut store), Outcome::Shown);
    assert!(
        menu.capturing(),
        "the press that started the wait does not end it"
    );
    assert_eq!(menu.key("Escape", &mut store), Outcome::Shown);
    assert_eq!(store.profile().key((zoom, key)), "KeyC");
    menu.pressed(&control, 1.0, &mut store);
    assert_eq!(menu.key("KeyG", &mut store), Outcome::Changed);
    assert_eq!(store.profile().key((zoom, key)), "KeyG");
    assert!(!menu.capturing());
}

#[test]
fn a_shared_code_imports_without_taking_keys() {
    let mut menu = Menu::default();
    let mut store = Store::default();
    let (zoom, key) = module!("zoom", "key");
    store.profile_mut().state_mut(zoom).enabled = true;
    let (code, _) = share::export(store.profile()).unwrap();
    store.activate(1);
    store.profile_mut().state_mut(zoom).values[key] = Value::Key("KeyV".into());
    let field = id(&menu, &Target::Code);
    assert_eq!(menu.typed(&field, &code, false, &mut store), Outcome::Shown);
    assert_eq!(menu.typed(&field, "junk", true, &mut store), Outcome::Shown);
    assert_eq!(
        menu.typed(&field, &code, true, &mut store),
        Outcome::Changed
    );
    assert!(store.profile().on(zoom));
    assert_eq!(store.profile().key((zoom, key)), "KeyV");
}

#[test]
fn resetting_a_profile_needs_two_presses_in_a_row() {
    let mut menu = Menu::default();
    let mut store = Store::default();
    store.profile_mut().state_mut(module!("fps")).enabled = false;
    let reset = id(&menu, &Target::ResetProfile);
    assert_eq!(menu.pressed(&reset, 1.0, &mut store), Outcome::Shown);
    menu.pressed(&id(&menu, &Target::Back), 1.0, &mut store);
    assert_eq!(menu.pressed(&reset, 1.0, &mut store), Outcome::Shown);
    assert!(!store.profile().on(module!("fps")));
    assert_eq!(menu.pressed(&reset, 1.0, &mut store), Outcome::Changed);
    assert_eq!(store, Store::default());
}

#[test]
fn unknown_controls_and_the_menu_switch_change_nothing() {
    let mut menu = Menu::default();
    let mut store = Store::default();
    for control in ["", "c", "c9999", "x1"] {
        assert_eq!(menu.pressed(control, 1.0, &mut store), Outcome::Shown);
    }
    let toggle = id(&menu, &Target::Toggle(module!("menu")));
    assert_eq!(menu.pressed(&toggle, 0.0, &mut store), Outcome::Shown);
    assert_eq!(store, Store::default());
}
