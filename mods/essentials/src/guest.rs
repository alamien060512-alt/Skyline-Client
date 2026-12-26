//! The component: reads the client, runs the modules and draws the menu and HUD.
//!
//! Imports that fail leave the previous state in place, so a denied grant only switches off what
//! needs it.

mod apply;
mod blur;
mod map;
mod observe;
mod world;

use crate::config::Store;
use crate::editor::{Edit, Editor, Pointer};
use crate::hud::{Editing, Hud, Scene};
use crate::map::Map;
use crate::menu::{Menu, Outcome};
use crate::module;
use crate::modules::{Kind, MODULES};
use crate::observed::Observed;
use crate::overrides::Overrides;
use crate::replies::{Line, Replies};
use crate::tracking::Zoom;
use mod_api::player_mod::cinnabar::extension::{
    camera, gameplay, hud as host_hud, input, panel, server_policy, settings, touch,
};
use std::cell::RefCell;

/// Seconds between widget updates, and between saves while something keeps changing.
const REFRESH_SECONDS: f64 = 0.1;
const SAVE_SECONDS: f64 = 1.0;
const TOUCH_BUTTON: &str = "essentials-menu";

thread_local! {
    static APP: RefCell<App> = RefCell::new(App::default());
}

struct Essentials;

impl mod_api::PlayerMod for Essentials {
    fn init() {
        APP.with_borrow_mut(App::start);
    }

    fn frame() {
        APP.with_borrow_mut(App::frame);
    }
}

mod_api::export_player_mod!(Essentials);

/// Everything the mod keeps between frames.
#[derive(Default)]
struct App {
    store: Store,
    menu: Menu,
    hud: Hud,
    editor: Editor,
    observed: Observed,
    observer: observe::Observer,
    zoom: Zoom,
    replies: Replies,
    blur: blur::Blur,
    map: Map,
    reader: map::Reader,
    /// The session and dimension the map is of.
    map_place: Option<(u64, i32)>,
    outline: world::Outline,
    applied: Overrides,
    /// Modules the server switched off, by catalogue index, and the policy they came from.
    refused: Vec<usize>,
    policy: Option<u64>,
    now: f64,
    refresh_at: f64,
    save_at: Option<f64>,
}

impl App {
    fn start(&mut self) {
        self.store = Store::parse(&settings::load().unwrap_or_default());
        blur::register();
        self.publish_hud();
        let _ = panel::set_content(&self.menu.content(&self.store));
        let _ = touch::set_buttons(&[touch::Button {
            id: TOUCH_BUTTON.into(),
            label: "Mods".into(),
            anchor: touch::Anchor::TopRight,
            offset: touch::Point { x: 4.0, y: 56.0 },
            size: touch::Point { x: 32.0, y: 18.0 },
        }]);
        // The player's freelook key already is what the saved profile chose.
        self.applied.freelook = Overrides::of(self.store.profile(), &|_| true).freelook;
    }

    fn frame(&mut self) {
        let Ok(controls) = input::read_controls() else {
            return;
        };
        self.now += f64::from(controls.seconds);
        self.read_policy();
        let menu_changed = self.run_menu(&controls);
        let editing = controls.panel_open && self.menu.editing();
        if editing {
            self.edit(&controls);
        }
        self.observe(&controls);
        if controls.gameplay {
            self.gameplay(&controls);
        }
        self.present();
        self.update_map();
        self.apply_overrides();
        let keys_changed = self.observer.keys_changed();
        if self.now >= self.refresh_at || editing || menu_changed || keys_changed {
            self.refresh_at = self.now + REFRESH_SECONDS;
            self.draw(editing);
        }
        if self.save_at.is_some_and(|at| self.now >= at) {
            self.save();
        }
    }

    fn allowed(&self, module: usize) -> bool {
        !self.refused.contains(&module)
    }

    fn on(&self, module: usize) -> bool {
        self.store.profile().on(module) && self.allowed(module)
    }

    fn read_policy(&mut self) {
        let revision = server_policy::revision();
        if self.policy == Some(revision) {
            return;
        }
        self.policy = Some(revision);
        self.refused = server_policy::read()
            .disabled_modules
            .iter()
            .filter_map(|id| MODULES.iter().position(|module| module.id == id))
            .collect();
    }

    /// Notes a change to the store; it is saved once changes pause or a second has passed.
    fn changed(&mut self) {
        self.save_at.get_or_insert(self.now + SAVE_SECONDS);
    }

    fn save(&mut self) {
        if settings::save(&self.store.write()).is_ok() {
            self.save_at = None;
        }
    }

    /// Opens and closes the menu and applies its input. Returns whether it changed.
    fn run_menu(&mut self, controls: &input::Controls) -> bool {
        let pressed = |key: &str| controls.keys_pressed.iter().any(|name| name == key);
        let menu_key = pressed(self.store.profile().key(module!("menu", "key")));
        if !controls.panel_open {
            let tapped = touch::read_presses()
                .is_ok_and(|presses| presses.iter().any(|id| id == TOUCH_BUTTON));
            if controls.gameplay && (menu_key || tapped) {
                self.menu.reset();
                self.patch_menu();
                let _ = panel::open();
                return true;
            }
            return false;
        }
        let mut outcomes = Vec::new();
        if self.menu.capturing() {
            if let Some(key) = controls.keys_pressed.first() {
                outcomes.push(self.menu.key(key, &mut self.store));
            }
        } else if menu_key && !input::read_native_editing().unwrap_or(false) {
            let _ = panel::close();
            if self.save_at.is_some() {
                self.save();
            }
            return false;
        }
        for event in &controls.events {
            outcomes.push(self.menu.pressed(&event.id, event.value, &mut self.store));
        }
        for event in input::read_field_events().unwrap_or_default() {
            let (event, done) = match &event {
                input::FieldEvent::Change(event) => (event, false),
                input::FieldEvent::Submit(event) => (event, true),
                input::FieldEvent::Key(_) => continue,
            };
            outcomes.push(
                self.menu
                    .typed(&event.id, &event.value, done, &mut self.store),
            );
        }
        if outcomes.is_empty() {
            return false;
        }
        for outcome in outcomes {
            match outcome {
                Outcome::Shown | Outcome::Edit | Outcome::Done => {}
                Outcome::Changed => self.changed(),
                Outcome::Run(module, option) => self.run(module, option),
            }
        }
        self.patch_menu();
        true
    }

    fn patch_menu(&mut self) {
        if let Some(patch) = self.menu.patch(&self.store) {
            let _ = panel::update_content(&patch);
        }
    }

    /// Runs a module's action option.
    fn run(&mut self, module: usize, option: usize) {
        let spec = &MODULES[module].options[option];
        if module != module!("waypoints") || spec.kind != Kind::Action {
            return;
        }
        let nearby = self.observed.nearby(&self.store);
        let changed = match spec.id {
            "add" => self.observed.mark(&mut self.store, None, false),
            "remove" => {
                let nearest = nearby.first();
                self.store.waypoints.retain(|point| Some(point) != nearest);
                nearest.is_some()
            }
            _ => {
                self.store.waypoints.retain(|point| !nearby.contains(point));
                !nearby.is_empty()
            }
        };
        if changed {
            self.changed();
        }
    }

    /// Moves and scales widgets under the pointer.
    fn edit(&mut self, controls: &input::Controls) {
        let (Some(viewport), Some((x, y))) = (host_hud::read_viewport(), controls.pointer) else {
            return;
        };
        let has = |keys: &[String]| keys.iter().any(|key| key == "MouseLeft");
        let pointer = Pointer {
            at: [x, y],
            pressed: has(&controls.keys_pressed),
            held: has(&controls.keys_held),
            wheel: controls.wheel,
        };
        let screen = [viewport.width, viewport.height];
        match self.editor.update(pointer, self.hud.boxes(), screen) {
            Some(Edit::Move(module, place)) => {
                let state = self.store.profile_mut().state_mut(module);
                if state.place != Some(place) {
                    state.place = Some(place);
                    self.changed();
                }
            }
            Some(Edit::Scale(module, change))
                if self.store.profile_mut().rescale(module, change) =>
            {
                self.changed();
            }
            Some(Edit::Scale(..)) | None => {}
        }
    }

    /// Output that lasts one gameplay frame.
    fn gameplay(&mut self, controls: &input::Controls) {
        let held = |key: &str| controls.keys_held.iter().any(|name| name == key);
        let profile = self.store.profile();
        if self.on(module!("zoom")) {
            let scroll = input::read_scroll().map_or(0.0, |scroll| {
                scroll.line_y + scroll.pixel_y / PIXELS_PER_LINE
            });
            let zoom = self.zoom.update(
                controls.seconds,
                held(profile.key(module!("zoom", "key"))),
                profile.number(module!("zoom", "level")),
                scroll,
                profile.flag(module!("zoom", "smooth")),
            );
            if zoom > 1.0 {
                let _ = camera::set_view_scale(1.0 / zoom, 1.0 / zoom);
            }
        }
        if let Some(line) = self.replies.due(self.now)
            && self.allowed(module!("auto_gg"))
        {
            let _ = match line {
                Line::Chat(text) => gameplay::send_chat(text),
                Line::Tip => gameplay::request_command(TIP_COMMAND),
            };
        }
        apply::control_modes(profile, self.on(module!("movement")));
        if self.on(module!("map")) {
            let key = profile.key(module!("map", "key"));
            if controls.keys_pressed.iter().any(|name| name == key) {
                self.toggle_map();
            }
        }
        if self.on(module!("waypoints")) {
            let profile = self.store.profile();
            let key = profile.key(module!("waypoints", "key"));
            if controls.keys_pressed.iter().any(|name| name == key)
                && self.observed.mark(&mut self.store, None, false)
            {
                self.changed();
            }
        }
    }

    /// Publishes the whole HUD layer. Doing the first layout here leaves the first frame little
    /// to send.
    fn publish_hud(&mut self) {
        let content = self
            .observed
            .content(self.store.profile(), &self.store, self.now);
        let scene = Scene {
            profile: self.store.profile(),
            screen: host_hud::read_viewport()
                .map_or(USUAL_SCREEN, |viewport| [viewport.width, viewport.height]),
            editing: None,
            refused: &self.refused,
        };
        let surface = self.hud.surface(&scene, content, &mut measure);
        let _ = host_hud::set_surface(&surface);
    }

    fn draw(&mut self, editing: bool) {
        let large_map = self.large_map();
        let Some(viewport) = host_hud::read_viewport() else {
            return;
        };
        let mut content = self
            .observed
            .content(self.store.profile(), &self.store, self.now);
        if self.on(module!("map")) {
            content.map = self.map.image().map(Into::into);
            content.large_map = large_map;
        }
        let scene = Scene {
            profile: self.store.profile(),
            screen: [viewport.width, viewport.height],
            editing: editing.then_some(Editing {
                guides: self.editor.guides,
            }),
            refused: &self.refused,
        };
        if let Some(patch) = self.hud.update(&scene, content, &mut measure) {
            let _ = host_hud::update_surface(&patch);
        }
    }
}

/// Tips every player with an active booster, on the servers that have them.
const TIP_COMMAND: &str = "/tip all";

/// The width of one line of HUD text; nothing before the client has loaded its font.
fn measure(text: &str) -> f32 {
    host_hud::measure_text(text, host_hud::Font::Native).unwrap_or(0.0)
}

/// GUI units of a 720p window, until the real size is known.
const USUAL_SCREEN: [f32; 2] = [640.0, 360.0];
/// Touchpad pixels that count as one wheel line.
const PIXELS_PER_LINE: f32 = 40.0;
