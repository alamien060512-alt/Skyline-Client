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
    /// How often one-shot particle bursts repeat.
    pub particles: Option<f32>,
    /// The spin of dropped items, and whether they hover and lie flat.
    pub item_pose: Option<(f32, bool, bool)>,
    /// A sky color and its strength.
    pub sky: Option<[f32; 4]>,
    /// Whether the game's figure of the player is always or never shown.
    pub paperdoll: Option<bool>,
    pub tab_list: Option<TabList>,
    /// The game's own block outline, hidden while the mod draws one.
    pub hide_outline: bool,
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

/// How the list of players looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TabList {
    pub rows: u32,
    pub height: f32,
    pub back: f32,
    pub row: f32,
    pub heads: bool,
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
        if on(module!("map")) {
            reserved.push(profile.key(module!("map", "key")).into());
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
            particles: on(module!("particles"))
                .then(|| profile.number(module!("particles", "amount"))),
            item_pose: on(module!("item_physics")).then(|| {
                (
                    profile.number(module!("item_physics", "spin")),
                    profile.flag(module!("item_physics", "hover")),
                    profile.flag(module!("item_physics", "flat")),
                )
            }),
            sky: on(module!("sky")).then(|| {
                let [r, g, b] = profile.color(module!("sky", "color"));
                [r, g, b, profile.number(module!("sky", "strength"))]
            }),
            paperdoll: on(module!("paperdoll"))
                .then(|| profile.choice(module!("paperdoll", "show")) == 0),
            tab_list: on(module!("tab_list")).then(|| TabList {
                rows: profile.number(module!("tab_list", "rows")) as u32,
                height: profile.number(module!("tab_list", "height")),
                back: profile.number(module!("tab_list", "back")),
                row: profile.number(module!("tab_list", "row")),
                heads: profile.flag(module!("tab_list", "heads")),
            }),
            hide_outline: on(module!("outline")),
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
        assert!(all.hide_outline && all.particles == Some(2.0));
        assert!(all.sky.is_some() && all.paperdoll == Some(true));
        assert_eq!(all.tab_list.map(|list| list.rows), Some(20));
        assert_eq!(all.item_pose, Some((0.0, false, true)));
        assert_eq!(all.reserved, ["KeyB", "KeyC", "KeyM", "ShiftRight"]);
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
