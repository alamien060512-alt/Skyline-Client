//! Saved settings: three profiles and the waypoints, written as only what differs from defaults.

use crate::modules::{COLORS, Kind, MODULES, Module, Place};
use serde_json::{Map, Value as Json, json};
use std::hash::Hasher;

/// The saved document's version; others are ignored and replaced on the next change.
const VERSION: u64 = 1;
pub const PROFILES: usize = 3;
/// Most waypoints kept, so the document stays within the host's settings limit.
pub const MAX_WAYPOINTS: usize = 48;
/// Farthest a saved widget may sit from its anchor.
const MAX_OFFSET: f32 = 4096.0;

/// The current value of one option.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Number(f32),
    Choice(usize),
    Key(String),
    Nothing,
}

impl Value {
    fn default_of(kind: Kind) -> Self {
        match kind {
            Kind::Toggle(value) => Self::Bool(value),
            Kind::Slider { default, .. } => Self::Number(default),
            Kind::Choice { default, .. } => Self::Choice(default),
            Kind::Key(name) => Self::Key(name.into()),
            Kind::Action => Self::Nothing,
        }
    }

    /// Reads a saved value, or none when it does not fit `kind`.
    fn read(kind: Kind, json: &Json) -> Option<Self> {
        match kind {
            Kind::Toggle(_) => json.as_bool().map(Self::Bool),
            Kind::Slider { min, max, .. } => json
                .as_f64()
                .map(|value| Self::Number((value as f32).clamp(min, max))),
            Kind::Choice { names, .. } => json
                .as_u64()
                .map(|value| value as usize)
                .filter(|value| *value < names.len())
                .map(Self::Choice),
            Kind::Key(_) => json
                .as_str()
                .filter(|name| mod_api::control_key_valid(name))
                .map(|name| Self::Key(name.into())),
            Kind::Action => None,
        }
    }

    fn write(&self) -> Json {
        match self {
            Self::Bool(value) => json!(value),
            Self::Number(value) => rounded(*value),
            Self::Choice(value) => json!(value),
            Self::Key(name) => json!(name),
            Self::Nothing => Json::Null,
        }
    }
}

/// A number with at most two decimals, so saved sliders stay short.
fn rounded(value: f32) -> Json {
    json!((f64::from(value) * 100.0).round() / 100.0)
}

/// One module's saved state.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub enabled: bool,
    pub pinned: bool,
    pub place: Option<Place>,
    pub values: Vec<Value>,
}

impl State {
    fn default_of(module: &Module) -> Self {
        Self {
            enabled: module.enabled,
            pinned: false,
            place: module.place,
            values: module
                .options
                .iter()
                .map(|spec| Value::default_of(spec.kind))
                .collect(),
        }
    }
}

/// One profile: the state of every module, in catalogue order.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile(Vec<State>);

impl Default for Profile {
    fn default() -> Self {
        Self(MODULES.iter().map(State::default_of).collect())
    }
}

impl Profile {
    pub fn state(&self, module: usize) -> &State {
        &self.0[module]
    }

    pub fn state_mut(&mut self, module: usize) -> &mut State {
        &mut self.0[module]
    }

    pub fn on(&self, module: usize) -> bool {
        self.0[module].enabled
    }

    /// Whether a toggle option is on.
    pub fn flag(&self, (module, option): (usize, usize)) -> bool {
        matches!(self.0[module].values[option], Value::Bool(true))
    }

    pub fn number(&self, (module, option): (usize, usize)) -> f32 {
        match self.0[module].values[option] {
            Value::Number(value) => value,
            _ => 0.0,
        }
    }

    pub fn choice(&self, (module, option): (usize, usize)) -> usize {
        match self.0[module].values[option] {
            Value::Choice(value) => value,
            _ => 0,
        }
    }

    /// The RGB channels of a color option.
    pub fn color(&self, option: (usize, usize)) -> [f32; 3] {
        COLORS[self.choice(option)].1
    }

    pub fn key(&self, (module, option): (usize, usize)) -> &str {
        match &self.0[module].values[option] {
            Value::Key(name) => name,
            _ => "",
        }
    }

    /// The widget's drawn scale; 1 for modules without one.
    pub fn scale(&self, module: usize) -> f32 {
        MODULES[module]
            .options
            .iter()
            .position(|spec| spec.id == "scale")
            .map_or(1.0, |option| self.number((module, option)))
    }

    /// Changes a widget's scale within its option's bounds. Returns whether it changed.
    pub fn rescale(&mut self, module: usize, change: f32) -> bool {
        let options = MODULES[module].options;
        let Some(option) = options.iter().position(|spec| spec.id == "scale") else {
            return false;
        };
        let (Kind::Slider { min, max, .. }, Value::Number(scale)) =
            (options[option].kind, &mut self.0[module].values[option])
        else {
            return false;
        };
        let changed = (*scale + change).clamp(min, max);
        std::mem::replace(scale, changed) != changed
    }

    /// Writes the modules that differ from the defaults.
    pub fn write(&self) -> Json {
        let defaults = Self::default();
        let mut all = Map::new();
        for ((module, state), default) in MODULES.iter().zip(&self.0).zip(&defaults.0) {
            let mut fields = Map::new();
            if state.enabled != default.enabled {
                fields.insert("on".into(), json!(state.enabled));
            }
            if state.pinned {
                fields.insert("pin".into(), json!(true));
            }
            if let Some(place) = state.place.filter(|_| state.place != default.place) {
                fields.insert(
                    "at".into(),
                    json!([
                        place.anchor[0],
                        place.anchor[1],
                        rounded(place.offset[0]),
                        rounded(place.offset[1])
                    ]),
                );
            }
            let mut values = Map::new();
            for ((spec, value), default) in module
                .options
                .iter()
                .zip(&state.values)
                .zip(&default.values)
            {
                if value != default {
                    values.insert(spec.id.into(), value.write());
                }
            }
            if !values.is_empty() {
                fields.insert("set".into(), Json::Object(values));
            }
            if !fields.is_empty() {
                all.insert(module.id.into(), Json::Object(fields));
            }
        }
        Json::Object(all)
    }

    /// Reads a saved profile, keeping the default of anything missing or malformed.
    pub fn read(json: &Json) -> Self {
        let mut profile = Self::default();
        for (module, state) in MODULES.iter().zip(&mut profile.0) {
            let saved = &json[module.id];
            if let Some(enabled) = saved["on"].as_bool() {
                state.enabled = enabled;
            }
            state.pinned = saved["pin"].as_bool().unwrap_or(false);
            if state.place.is_some()
                && let Some(place) = read_place(&saved["at"])
            {
                state.place = Some(place);
            }
            for (spec, value) in module.options.iter().zip(&mut state.values) {
                if let Some(saved) = Value::read(spec.kind, &saved["set"][spec.id]) {
                    *value = saved;
                }
            }
        }
        profile
    }
}

/// Reads `[horizontal, vertical, x, y]`.
fn read_place(json: &Json) -> Option<Place> {
    let anchor = |at: usize| {
        json[at]
            .as_u64()
            .filter(|third| *third < 3)
            .map(|v| v as u8)
    };
    let offset = |at: usize| {
        json[at]
            .as_f64()
            .map(|value| (value as f32).clamp(-MAX_OFFSET, MAX_OFFSET))
    };
    Some(Place {
        anchor: [anchor(0)?, anchor(1)?],
        offset: [offset(2)?, offset(3)?],
    })
}

/// A marked place in one world and dimension.
#[derive(Clone, Debug, PartialEq)]
pub struct Waypoint {
    /// [`world_key`] of the destination, so the server's address is not written out.
    pub world: u32,
    pub dimension: i32,
    pub position: [i32; 3],
    pub name: String,
    pub death: bool,
}

/// A short stable key for a destination identity (FNV-1a).
pub fn world_key(identity: &str) -> u32 {
    let mut hash = crate::table::Fnv::default();
    hash.write(identity.as_bytes());
    hash.finish() as u32
}

/// Everything the mod saves.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Store {
    active: usize,
    profiles: [Profile; PROFILES],
    pub waypoints: Vec<Waypoint>,
}

impl Store {
    pub fn active(&self) -> usize {
        self.active
    }

    /// Switches to another profile; out of range indexes are ignored.
    pub fn activate(&mut self, profile: usize) {
        if profile < PROFILES {
            self.active = profile;
        }
    }

    pub fn profile(&self) -> &Profile {
        &self.profiles[self.active]
    }

    pub fn profile_mut(&mut self) -> &mut Profile {
        &mut self.profiles[self.active]
    }

    /// Adds a waypoint, dropping the oldest one past the limit.
    pub fn add_waypoint(&mut self, waypoint: Waypoint) {
        if self.waypoints.len() >= MAX_WAYPOINTS {
            self.waypoints.remove(0);
        }
        self.waypoints.push(waypoint);
    }

    /// Reads the saved document, falling back to defaults where it cannot be understood.
    pub fn parse(text: &str) -> Self {
        let json: Json = serde_json::from_str(text).unwrap_or(Json::Null);
        let mut store = Self::default();
        if json["version"].as_u64() != Some(VERSION) {
            return store;
        }
        store.activate(json["profile"].as_u64().unwrap_or(0) as usize);
        for (profile, saved) in store
            .profiles
            .iter_mut()
            .zip(json["profiles"].as_array().into_iter().flatten())
        {
            *profile = Profile::read(saved);
        }
        store.waypoints = json["waypoints"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(read_waypoint)
            .take(MAX_WAYPOINTS)
            .collect();
        store
    }

    pub fn write(&self) -> String {
        let waypoints: Vec<Json> = self
            .waypoints
            .iter()
            .map(|point| {
                json!([
                    point.world,
                    point.dimension,
                    point.position[0],
                    point.position[1],
                    point.position[2],
                    point.name,
                    point.death
                ])
            })
            .collect();
        json!({
            "version": VERSION,
            "profile": self.active,
            "profiles": self.profiles.iter().map(Profile::write).collect::<Vec<_>>(),
            "waypoints": waypoints,
        })
        .to_string()
    }
}

fn read_waypoint(json: &Json) -> Option<Waypoint> {
    let whole = |at: usize| {
        json[at]
            .as_i64()
            .and_then(|value| i32::try_from(value).ok())
    };
    Some(Waypoint {
        world: u32::try_from(json[0].as_u64()?).ok()?,
        dimension: whole(1)?,
        position: [whole(2)?, whole(3)?, whole(4)?],
        name: json[5]
            .as_str()?
            .chars()
            .filter(|character| !character.is_control())
            .take(24)
            .collect(),
        death: json[6].as_bool()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::module;

    fn changed() -> Store {
        let mut store = Store::default();
        store.activate(1);
        let profile = store.profile_mut();
        let fps = profile.state_mut(module!("fps"));
        fps.enabled = false;
        fps.pinned = true;
        fps.place = Some(Place {
            anchor: [2, 1],
            offset: [-10.5, 7.25],
        });
        let (zoom, level) = module!("zoom", "level");
        profile.state_mut(zoom).values[level] = Value::Number(6.5);
        let (zoom, key) = module!("zoom", "key");
        profile.state_mut(zoom).values[key] = Value::Key("KeyV".into());
        store.add_waypoint(Waypoint {
            world: world_key("play.example.net:19132"),
            dimension: 1,
            position: [-10, 64, 3000],
            name: "Waypoint 1".into(),
            death: false,
        });
        store
    }

    #[test]
    fn saved_settings_round_trip_and_defaults_stay_unwritten() {
        assert_eq!(Store::parse(&changed().write()), changed());
        assert_eq!(Profile::default().write(), json!({}));
        assert!(!changed().write().contains("example"));
    }

    #[test]
    fn malformed_and_out_of_range_values_keep_their_defaults() {
        assert_eq!(Store::parse(""), Store::default());
        assert_eq!(Store::parse("[1,2"), Store::default());
        assert_eq!(
            Store::parse(r#"{"version":9,"profile":2}"#),
            Store::default()
        );
        let store = Store::parse(
            r#"{"version":1,"profile":7,"profiles":[{"zoom":{"set":{"level":900,"key":"no way","smooth":3}},
                "crosshair":{"set":{"style":99}},"fps":{"at":[5,0,1,1]}}],"waypoints":[[1,2],"x"]}"#,
        );
        assert_eq!(store.active(), 0);
        assert!(store.waypoints.is_empty());
        let mut expected = Profile::default();
        let (zoom, level) = module!("zoom", "level");
        expected.state_mut(zoom).values[level] = Value::Number(10.0);
        assert_eq!(store.profile(), &expected);
    }

    #[test]
    fn everything_changed_still_fits_the_settings_file() {
        let mut store = Store::default();
        for profile in 0..PROFILES {
            store.activate(profile);
            for (index, module) in MODULES.iter().enumerate() {
                let state = store.profile_mut().state_mut(index);
                state.enabled = !state.enabled;
                state.pinned = true;
                state.place = state.place.map(|_| Place {
                    anchor: [1, 1],
                    offset: [-1234.56, -1234.56],
                });
                for (spec, value) in module.options.iter().zip(&mut state.values) {
                    *value = match spec.kind {
                        Kind::Toggle(value) => Value::Bool(!value),
                        Kind::Slider {
                            max, default, min, ..
                        } => Value::Number(if max == default { min } else { max }),
                        Kind::Choice { default, names } => {
                            Value::Choice((default + 1) % names.len())
                        }
                        Kind::Key(_) => Value::Key("NumpadParenRight".into()),
                        Kind::Action => Value::Nothing,
                    };
                }
            }
        }
        for _ in 0..MAX_WAYPOINTS + 5 {
            store.add_waypoint(Waypoint {
                world: u32::MAX,
                dimension: 2,
                position: [-30_000_000, -64, -30_000_000],
                name: "Waypoint 100".into(),
                death: false,
            });
        }
        assert_eq!(store.waypoints.len(), MAX_WAYPOINTS);
        let written = store.write();
        assert!(
            written.len() <= mod_api::MAX_SETTINGS_BYTES,
            "{}",
            written.len()
        );
        assert_eq!(Store::parse(&written), store);
    }
}
