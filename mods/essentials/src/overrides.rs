//! The client settings a profile overrides, worked out in one place so only changes are sent.

use crate::config::Profile;
use crate::module;

/// Ticks in a day, and the tick at which the clock shows midnight.
const DAY: f32 = 24_000.0;
const MIDNIGHT: f32 = 18_000.0;

/// Overrides the host keeps until they are replaced.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Overrides {
    /// An index into the weather option.
    pub weather: Option<usize>,
    pub time: Option<u32>,
    pub fullbright: bool,
    /// Fog removed in air, water and lava.
    pub fog: [bool; 3],
    /// The game's crosshair, effect icons, sidebar and position line.
    pub hidden: [bool; 4],
    pub hurt_tint: Option<[f32; 4]>,
    pub nametags: Option<Nametags>,
    /// The key freelook is moved to; none is the player's own.
    pub freelook: Option<String>,
    /// Keys the mod takes from gameplay.
    pub reserved: Vec<String>,
    /// The key that turns the wheel into zoom while held.
    pub scroll: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Nametags {
    pub own: bool,
    pub scale: f32,
    pub opacity: f32,
}

impl Overrides {
    /// The overrides of the enabled modules that `allowed` admits.
    pub fn of(profile: &Profile, allowed: &dyn Fn(usize) -> bool) -> Self {
        let on = |module: usize| profile.on(module) && allowed(module);
        let when = |module: usize, option: (usize, usize)| on(module) && profile.flag(option);
        let mut reserved = vec![profile.key(module!("menu", "key")).to_owned()];
        if on(module!("zoom")) {
            reserved.push(profile.key(module!("zoom", "key")).into());
        }
        if on(module!("waypoints")) {
            reserved.push(profile.key(module!("waypoints", "key")).into());
        }
        reserved.sort();
        reserved.dedup();
        Self {
            weather: on(module!("weather")).then(|| profile.choice(module!("weather", "kind"))),
            time: on(module!("time")).then(|| ticks(profile.number(module!("time", "hour")))),
            fullbright: on(module!("fullbright")),
            fog: [
                when(module!("fog"), module!("fog", "air")),
                when(module!("fog"), module!("fog", "water")),
                when(module!("fog"), module!("fog", "lava")),
            ],
            hidden: [
                on(module!("crosshair")),
                when(module!("potions"), module!("potions", "hide")),
                on(module!("scoreboard")),
                when(module!("coordinates"), module!("coordinates", "hide")),
            ],
            hurt_tint: on(module!("hit_color")).then(|| {
                let [r, g, b] = profile.color(module!("hit_color", "color"));
                [r, g, b, profile.number(module!("hit_color", "strength"))]
            }),
            nametags: on(module!("nametags")).then(|| Nametags {
                own: profile.flag(module!("nametags", "own")),
                scale: profile.number(module!("nametags", "scale")),
                opacity: profile.number(module!("nametags", "opacity")),
            }),
            freelook: on(module!("freelook"))
                .then(|| profile.key(module!("freelook", "key")).to_owned()),
            reserved,
            scroll: when(module!("zoom"), module!("zoom", "scroll"))
                .then(|| profile.key(module!("zoom", "key")).to_owned()),
        }
    }
}

/// The world time a clock hour shows.
fn ticks(hour: f32) -> u32 {
    (hour / 24.0 * DAY + MIDNIGHT).rem_euclid(DAY) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::MODULES;

    #[test]
    fn hours_match_the_worlds_day() {
        assert_eq!(
            [6.0, 12.0, 18.0, 0.0].map(ticks),
            [0, 6_000, 12_000, 18_000]
        );
        assert_eq!(ticks(23.75), 17_750);
    }

    #[test]
    fn disabled_modules_override_nothing_but_the_menu_key() {
        let mut profile = Profile::default();
        for index in 0..MODULES.len() {
            profile.state_mut(index).enabled = true;
        }
        let all = Overrides::of(&profile, &|_| true);
        assert!(all.fullbright && all.hidden == [true; 4] && all.weather == Some(0));
        assert_eq!(all.reserved, ["KeyB", "KeyC", "ShiftRight"]);
        let none = Overrides::of(&profile, &|_| false);
        assert_eq!(
            none,
            Overrides {
                reserved: vec!["ShiftRight".into()],
                ..Default::default()
            }
        );
    }
}
