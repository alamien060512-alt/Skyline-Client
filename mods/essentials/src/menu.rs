//! The mod menu: a glass panel of module tiles with tabs, search, option pages and profiles.
//!
//! [`Menu::content`] builds the panel once; afterwards [`Menu::patch`] sends only values. Input
//! arrives through [`Menu::pressed`], [`Menu::typed`] and [`Menu::key`], which change the saved
//! [`Store`] and return what the caller must do.

mod layout;
#[cfg(test)]
mod tests;

use crate::config::{PROFILES, Profile, Store, Value};
use crate::module;
use crate::modules::{Category, Kind, MODULES};
use crate::share;
use crate::widgets::write;
use serde_json::{Map, Value as Json, json};

/// Tabs left of the grid: favorites, everything, then the categories.
const TABS: usize = 2 + Category::ALL.len();
const ALL_TAB: usize = 1;

/// What the caller does after an input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Only what the menu shows changed.
    Shown,
    /// The store changed too and must be saved.
    Changed,
    /// Start the HUD editor.
    Edit,
    /// Leave the HUD editor.
    Done,
    /// Run a module's action option.
    Run(usize, usize),
}

/// What the right side of the menu shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Grid,
    Module(usize),
    Share,
}

/// What pressing a declared control does.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    Tab(usize),
    Search,
    Edit,
    Done,
    ResetPlaces,
    Profile(usize),
    Share,
    Code,
    ResetProfile,
    Back,
    Toggle(usize),
    Pin(usize),
    Open(usize),
    Option(usize, usize),
}

/// Menu state that is not saved, and the immutable control list.
#[derive(Debug)]
pub struct Menu {
    targets: Vec<Target>,
    /// Where each module's targets start in `targets`.
    modules: Vec<usize>,
    tab: usize,
    page: Page,
    search: String,
    /// The key option waiting for a key.
    capturing: Option<(usize, usize)>,
    editing: bool,
    /// A pressed reset asks for a second press.
    confirm_reset: bool,
    /// The outcome of the last code pasted or made.
    notice: &'static str,
    /// What the host's panel was last told.
    shown: Shown,
}

/// The values the panel shows, so a patch carries only what differs.
#[derive(Clone, Debug, Default, PartialEq)]
struct Shown {
    profile: Profile,
    active: usize,
    tab: usize,
    page: Page,
    searching: bool,
    order: Vec<usize>,
    capturing: Option<(usize, usize)>,
    editing: bool,
    confirm_reset: bool,
    notice: &'static str,
}

impl Default for Menu {
    fn default() -> Self {
        let mut targets: Vec<Target> = (0..TABS).map(Target::Tab).collect();
        targets.extend([
            Target::Search,
            Target::Edit,
            Target::Done,
            Target::ResetPlaces,
            Target::Share,
            Target::Code,
            Target::ResetProfile,
            Target::Back,
        ]);
        targets.extend((0..PROFILES).map(Target::Profile));
        let mut modules = Vec::with_capacity(MODULES.len());
        for (index, module) in MODULES.iter().enumerate() {
            modules.push(targets.len());
            targets.extend([
                Target::Toggle(index),
                Target::Pin(index),
                Target::Open(index),
            ]);
            targets.extend((0..module.options.len()).map(|option| Target::Option(index, option)));
        }
        Self {
            targets,
            modules,
            tab: ALL_TAB,
            page: Page::Grid,
            search: String::new(),
            capturing: None,
            editing: false,
            confirm_reset: false,
            notice: "",
            shown: Shown::default(),
        }
    }
}

impl Menu {
    /// Whether the next key press belongs to a key option.
    pub fn capturing(&self) -> bool {
        self.capturing.is_some()
    }

    pub fn editing(&self) -> bool {
        self.editing
    }

    /// Returns to the module grid, as each opening starts.
    pub fn reset(&mut self) {
        self.page = Page::Grid;
        self.capturing = None;
        self.editing = false;
        self.confirm_reset = false;
        self.notice = "";
    }

    /// The panel index of a control.
    fn at(&self, target: &Target) -> usize {
        let start = match *target {
            Target::Toggle(module)
            | Target::Pin(module)
            | Target::Open(module)
            | Target::Option(module, _) => self.modules[module],
            _ => 0,
        };
        let found = self.targets[start..]
            .iter()
            .position(|known| known == target);
        start + found.expect("every drawn control is declared")
    }

    /// Control ids are their index, which also orders [`Self::targets`].
    fn target(&self, id: &str) -> Option<Target> {
        let index: usize = id.strip_prefix('c')?.parse().ok()?;
        self.targets.get(index).cloned()
    }

    /// Handles a pressed or dragged control.
    pub fn pressed(&mut self, id: &str, value: f32, store: &mut Store) -> Outcome {
        let Some(target) = self.target(id) else {
            return Outcome::Shown;
        };
        self.capturing = None;
        let confirmed = std::mem::take(&mut self.confirm_reset);
        match target {
            Target::Tab(tab) => {
                // Search results ignore the tab, so picking one ends the search.
                self.search.clear();
                self.tab = tab;
                self.page = Page::Grid;
            }
            Target::Search | Target::Code => {}
            Target::Edit => {
                self.editing = true;
                return Outcome::Edit;
            }
            Target::Done => {
                self.editing = false;
                return Outcome::Done;
            }
            Target::ResetPlaces => {
                for (index, module) in MODULES.iter().enumerate() {
                    store.profile_mut().state_mut(index).place = module.place;
                }
                return Outcome::Changed;
            }
            Target::Profile(profile) => {
                store.activate(profile);
                self.notice = "";
                return Outcome::Changed;
            }
            Target::Share => {
                self.page = Page::Share;
                self.notice = "";
            }
            Target::ResetProfile if confirmed => {
                *store.profile_mut() = Profile::default();
                self.notice = "Reset to the defaults.";
                return Outcome::Changed;
            }
            Target::ResetProfile => self.confirm_reset = true,
            Target::Back => self.page = Page::Grid,
            // The menu cannot be switched off, so its tile keeps its state.
            Target::Toggle(module) if module == module!("menu") => {}
            Target::Toggle(module) => {
                store.profile_mut().state_mut(module).enabled = value > 0.5;
                return Outcome::Changed;
            }
            Target::Pin(module) => {
                store.profile_mut().state_mut(module).pinned = value > 0.5;
                return Outcome::Changed;
            }
            Target::Open(module) => self.page = Page::Module(module),
            Target::Option(module, option) => {
                return self.option_pressed(module, option, value, store);
            }
        }
        Outcome::Shown
    }

    fn option_pressed(
        &mut self,
        module: usize,
        option: usize,
        value: f32,
        store: &mut Store,
    ) -> Outcome {
        let current = &mut store.profile_mut().state_mut(module).values[option];
        *current = match MODULES[module].options[option].kind {
            Kind::Toggle(_) => Value::Bool(value > 0.5),
            Kind::Slider { min, max, .. } => Value::Number(value.clamp(min, max)),
            Kind::Choice { names, .. } => {
                let shown = match current {
                    Value::Choice(shown) => *shown,
                    _ => 0,
                };
                Value::Choice((shown + 1) % names.len())
            }
            Kind::Key(_) => {
                self.capturing = Some((module, option));
                return Outcome::Shown;
            }
            Kind::Action => return Outcome::Run(module, option),
        };
        Outcome::Changed
    }

    /// Handles text in the search box or a pasted profile code. `done` is a submitted field.
    pub fn typed(&mut self, id: &str, value: &str, done: bool, store: &mut Store) -> Outcome {
        match self.target(id) {
            Some(Target::Search) => {
                self.search = value.trim().to_lowercase();
                self.page = Page::Grid;
                Outcome::Shown
            }
            Some(Target::Code) if done => match share::import(value) {
                Some(mut profile) => {
                    keep_keys(store.profile(), &mut profile);
                    *store.profile_mut() = profile;
                    self.notice = "Imported into this profile.";
                    Outcome::Changed
                }
                None => {
                    self.notice = "That is not a profile code.";
                    Outcome::Shown
                }
            },
            _ => Outcome::Shown,
        }
    }

    /// Gives `key` to the waiting key option; Escape keeps the old one. The left button keeps
    /// waiting, because it is also the press that started the wait.
    pub fn key(&mut self, key: &str, store: &mut Store) -> Outcome {
        if key == "MouseLeft" {
            return Outcome::Shown;
        }
        let Some((module, option)) = self.capturing.take() else {
            return Outcome::Shown;
        };
        if key == "Escape" || !mod_api::control_key_valid(key) {
            return Outcome::Shown;
        }
        store.profile_mut().state_mut(module).values[option] = Value::Key(key.into());
        Outcome::Changed
    }

    /// The modules the grid shows, in order. A search looks through every tab.
    fn order(&self, profile: &Profile) -> Vec<usize> {
        MODULES
            .iter()
            .enumerate()
            .filter(|(index, module)| {
                if !self.search.is_empty() {
                    return [module.name, module.description]
                        .into_iter()
                        .any(|text| text.to_lowercase().contains(&self.search));
                }
                match self.tab {
                    0 => profile.state(*index).pinned,
                    ALL_TAB => true,
                    tab => module.category == Category::ALL[tab - 2],
                }
            })
            .map(|(index, _)| index)
            .collect()
    }

    fn showing(&self, store: &Store) -> Shown {
        Shown {
            profile: store.profile().clone(),
            active: store.active(),
            tab: self.tab,
            page: self.page,
            searching: !self.search.is_empty(),
            order: self.order(store.profile()),
            capturing: self.capturing,
            editing: self.editing,
            confirm_reset: self.confirm_reset,
            notice: self.notice,
        }
    }

    /// The whole panel as `panel.set-content` takes it.
    pub fn content(&mut self, store: &Store) -> String {
        self.shown = self.showing(store);
        write(&layout::panel(self, store))
    }

    /// What changed since the last content or patch, as `panel.update-content` takes it.
    pub fn patch(&mut self, store: &Store) -> Option<String> {
        let now = self.showing(store);
        let before = std::mem::replace(&mut self.shown, now);
        let now = &self.shown;
        if before == *now {
            return None;
        }
        let mut patch = json!({
            "control_values": [],
            "controls": [],
            "binding_changes": bindings(now, Some(&before)),
            "capture_key": now.capturing.is_some(),
            "show_gameplay_hud": now.editing,
        });
        for (index, target) in self.changed(&before) {
            let control = self.control(index, &target, store);
            let (list, change) = match control["kind"].as_str() {
                Some("button") => (
                    "controls",
                    json!({"id":control["id"],"label":control["label"]}),
                ),
                Some("keybind") => (
                    "controls",
                    json!({"id":control["id"],"key":control["key"],
                        "capturing":control["capturing"]}),
                ),
                _ => ("control_values", json!([index, control["value"]])),
            };
            if let Some(list) = patch[list].as_array_mut() {
                list.push(change);
            }
        }
        if before.order != now.order {
            patch["collection_order"] = json!({"modules": now.order});
        }
        Some(write(&patch))
    }

    /// The controls whose drawn value differs from `before`, with their indexes.
    fn changed(&self, before: &Shown) -> Vec<(usize, Target)> {
        let now = &self.shown;
        let mut found = Vec::new();
        let mut add = |target: Target| found.push((self.at(&target), target));
        if before.confirm_reset != now.confirm_reset {
            add(Target::ResetProfile);
        }
        // The box keeps what was typed, so an ended search has to empty it.
        if before.searching && !now.searching {
            add(Target::Search);
        }
        if now.page == Page::Share && (before.page != now.page || before.profile != now.profile) {
            add(Target::Code);
        }
        for module in 0..MODULES.len() {
            let (old, new) = (before.profile.state(module), now.profile.state(module));
            if old.enabled != new.enabled {
                add(Target::Toggle(module));
            }
            if old.pinned != new.pinned {
                add(Target::Pin(module));
            }
            for option in 0..new.values.len() {
                let waiting = |shown: &Shown| shown.capturing == Some((module, option));
                if old.values[option] != new.values[option] || waiting(before) != waiting(now) {
                    add(Target::Option(module, option));
                }
            }
        }
        found
    }

    /// One control with its current value.
    fn control(&self, index: usize, target: &Target, store: &Store) -> Json {
        let id = format!("c{index}");
        let profile = store.profile();
        let toggle = |label: &str, value: bool| json!({"kind":"toggle","id":&id,"label":label,"value":value});
        let button = |label: &str| json!({"kind":"button","id":&id,"label":label});
        match *target {
            Target::Search => json!({"kind":"text","id":&id,"label":"Search",
                "value":self.search,"max_chars":32,"live":true}),
            Target::Code => {
                // The code is worked out only while its page shows it.
                let code = (self.page == Page::Share)
                    .then(|| share::export(profile))
                    .flatten()
                    .map_or(String::new(), |(code, _)| code);
                json!({"kind":"text","id":&id,"label":"Profile code","value":code,
                    "max_chars":share::MAX_CHARS})
            }
            Target::ResetProfile => button(if self.confirm_reset {
                "Press again to reset"
            } else {
                "Reset this profile"
            }),
            Target::Toggle(module) => toggle(
                MODULES[module].name,
                profile.on(module) || module == module!("menu"),
            ),
            Target::Pin(module) => toggle("Favorite", profile.state(module).pinned),
            Target::Option(module, option) => {
                let spec = MODULES[module].options[option];
                match (spec.kind, &profile.state(module).values[option]) {
                    (Kind::Toggle(_), Value::Bool(value)) => toggle(spec.name, *value),
                    (Kind::Slider { min, max, step, .. }, Value::Number(value)) => {
                        json!({"kind":"slider","id":&id,"label":spec.name,"value":value,
                            "min":min,"max":max,"step":step})
                    }
                    (Kind::Choice { names, .. }, Value::Choice(value)) => button(names[*value]),
                    (Kind::Key(_), Value::Key(key)) => {
                        json!({"kind":"keybind","id":&id,"label":spec.name,"key":key,
                            "capturing":self.capturing == Some((module, option))})
                    }
                    _ => button(spec.name),
                }
            }
            _ => button("Open"),
        }
    }
}

/// The bindings the panel document reads: all of them, or those that differ from `before`.
fn bindings(now: &Shown, before: Option<&Shown>) -> Map<String, Json> {
    let mut all = Map::new();
    let differs = |same: fn(&Shown, &Shown) -> bool| before.is_none_or(|old| !same(old, now));
    if differs(|old, now| {
        let accent = module!("menu", "accent");
        old.profile.choice(accent) == now.profile.choice(accent)
    }) {
        let [r, g, b] = now.profile.color(module!("menu", "accent"));
        all.insert("#accent".into(), json!([r, g, b, 1.0]));
        all.insert("#accent_soft".into(), json!([r, g, b, 0.22]));
    }
    let blur = module!("menu", "blur");
    if before.is_none_or(|old| {
        old.editing != now.editing || old.profile.number(blur) != now.profile.number(blur)
    }) {
        let radius = if now.editing {
            0.0
        } else {
            now.profile.number(blur)
        };
        all.insert("#world_blur".into(), json!(radius));
    }
    if differs(|old, now| old.editing == now.editing) {
        all.insert("#menu_on".into(), json!(!now.editing));
        all.insert("#editor_on".into(), json!(now.editing));
    }
    if differs(|old, now| old.notice == now.notice) {
        all.insert("#notice".into(), json!(now.notice));
    }
    if differs(|old, now| old.searching == now.searching) {
        all.insert("#search_empty".into(), json!(!now.searching));
    }
    if differs(|old, now| old.page == now.page && old.order.is_empty() == now.order.is_empty()) {
        let grid = now.page == Page::Grid;
        all.insert("#grid_on".into(), json!(grid));
        all.insert("#share_on".into(), json!(now.page == Page::Share));
        all.insert("#none_found".into(), json!(grid && now.order.is_empty()));
    }
    // Each of these groups shows one entry, so a change touches at most two.
    let mut one_of = |count: usize, name: &dyn Fn(usize) -> String, chosen: Chosen| {
        for index in 0..count {
            let shown = chosen(now) == Some(index);
            if before.is_none_or(|old| (chosen(old) == Some(index)) != shown) {
                all.insert(name(index), json!(shown));
            }
        }
    };
    one_of(TABS, &|tab| format!("#tab_{tab}"), |shown| {
        (!shown.searching).then_some(shown.tab)
    });
    one_of(PROFILES, &|index| format!("#profile_{index}"), |shown| {
        Some(shown.active)
    });
    one_of(
        MODULES.len(),
        &|module| format!("#page_{}", MODULES[module].id),
        |shown| match shown.page {
            Page::Module(module) => Some(module),
            _ => None,
        },
    );
    all
}

/// The entry of a one-of group that is shown.
type Chosen = fn(&Shown) -> Option<usize>;

/// Codes carry no keys, so an import keeps the ones already chosen.
fn keep_keys(current: &Profile, imported: &mut Profile) {
    for (index, module) in MODULES.iter().enumerate() {
        for (option, spec) in module.options.iter().enumerate() {
            if matches!(spec.kind, Kind::Key(_)) {
                imported.state_mut(index).values[option] =
                    current.state(index).values[option].clone();
            }
        }
    }
}
