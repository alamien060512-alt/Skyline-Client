//! What the mod last read from the client, and the widget text made from it.

use crate::config::{Profile, Store, Waypoint, world_key};
use crate::format;
use crate::hud::{Content, Effect, Gear, KEYS, MARKERS, Marker, Sidebar};
use crate::module;
use crate::tracking::{Clicks, Combat, speed};

const NETHER: i32 = 1;
/// Blocks in the Overworld for each block in the Nether.
const NETHER_SCALE: f32 = 8.0;
/// Names of the actions the keystrokes widget draws, in its key order, with vanilla's keys.
pub const KEY_ACTIONS: [(&str, &str); KEYS] = [
    ("move-forward", "KeyW"),
    ("move-left", "KeyA"),
    ("move-backward", "KeyS"),
    ("move-right", "KeyD"),
    ("attack", "MouseLeft"),
    ("use", "MouseRight"),
    ("jump", "Space"),
];

/// Where the player is.
#[derive(Clone, Debug, PartialEq)]
pub struct World {
    pub session: u64,
    pub identity: String,
    pub dimension: i32,
    pub position: [f32; 3],
}

/// One presented item with its durability, when it has any.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub identifier: String,
    pub metadata: u32,
    pub count: u16,
    pub durability: Option<(u32, u32)>,
    pub held: bool,
}

/// One active status effect.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub texture: String,
    pub amplifier: i32,
    pub ticks: Option<u64>,
}

/// Local wall-clock time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Time {
    pub unix_ms: u64,
    pub offset_seconds: i32,
}

/// Each value as last read; none until the client has it.
#[derive(Debug, Default)]
pub struct Observed {
    pub fps: Option<f32>,
    pub ping: Option<u32>,
    /// Bytes this client occupies and the device has.
    pub memory: Option<(u64, u64)>,
    pub biome: Option<String>,
    pub world: Option<World>,
    pub yaw: f32,
    pub velocity: [f32; 3],
    /// Hunger and saturation.
    pub food: Option<(f32, f32)>,
    pub items: Vec<Item>,
    pub effects: Vec<Status>,
    pub sidebar: Option<Sidebar>,
    pub time: Option<Time>,
    /// When the current session was first seen, in the caller's seconds.
    pub since: f64,
    pub keys: [KeyState; KEYS],
    pub left: Clicks,
    pub right: Clicks,
    pub clicks: [usize; 2],
    pub combat: Combat,
}

/// One drawn key's binding and whether it is held.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyState {
    pub name: String,
    pub held: bool,
}

impl Observed {
    /// Records where the player is. Returns true when a new session started.
    pub fn enter(&mut self, world: Option<World>, now: f64) -> bool {
        let session = |world: &Option<World>| world.as_ref().map(|world| world.session);
        let changed = session(&world) != session(&self.world);
        self.world = world;
        if changed {
            self.since = now;
            self.combat = Combat::default();
            self.sidebar = None;
            self.items.clear();
            self.effects.clear();
        }
        changed
    }

    /// The waypoints of the current world and dimension with their distance, nearest first.
    fn waypoints<'a>(&self, store: &'a Store) -> Vec<(f32, &'a Waypoint)> {
        let Some(world) = &self.world else {
            return Vec::new();
        };
        let key = world_key(&world.identity);
        let mut found: Vec<_> = store
            .waypoints
            .iter()
            .filter(|point| point.world == key && point.dimension == world.dimension)
            .map(|point| {
                let square: f32 = point
                    .position
                    .iter()
                    .zip(world.position)
                    .map(|(to, from)| (*to as f32 + 0.5 - from).powi(2))
                    .sum();
                (square.sqrt(), point)
            })
            .collect();
        found.sort_by(|left, right| left.0.total_cmp(&right.0));
        found
    }

    /// The waypoints of the current world and dimension, nearest first.
    pub fn nearby(&self, store: &Store) -> Vec<Waypoint> {
        self.waypoints(store)
            .into_iter()
            .map(|(_, point)| point.clone())
            .collect()
    }

    /// Marks the player's position. A death replaces the previous one in this world.
    pub fn mark(&self, store: &mut Store, position: Option<[f32; 3]>, death: bool) -> bool {
        let Some(world) = &self.world else {
            return false;
        };
        let key = world_key(&world.identity);
        if death {
            store
                .waypoints
                .retain(|point| !(point.death && point.world == key));
        }
        let taken = |number: usize| {
            let name = format!("Waypoint {number}");
            store
                .waypoints
                .iter()
                .any(|point| point.world == key && point.name == name)
        };
        let name = if death {
            "Last death".into()
        } else {
            let number = (1..).find(|number| !taken(*number)).unwrap_or(1);
            format!("Waypoint {number}")
        };
        store.add_waypoint(Waypoint {
            world: key,
            dimension: world.dimension,
            position: position.unwrap_or(world.position).map(format::block),
            name,
            death,
        });
        true
    }

    /// Everything the widgets of enabled modules show.
    pub fn content(&self, profile: &Profile, store: &Store, now: f64) -> Content {
        let mut content = Content::default();
        let mut show = |module: usize, lines: Option<Vec<String>>| {
            if profile.on(module)
                && let Some(lines) = lines.filter(|lines| !lines.is_empty())
            {
                content.text.insert(module, lines);
            }
        };
        show(
            module!("fps"),
            self.fps.map(|fps| vec![format!("{fps:.0} FPS")]),
        );
        show(module!("cps"), Some(vec![self.clicks(profile)]));
        let combo = self.combat.combo(now);
        show(
            module!("combo"),
            (combo > 0).then(|| vec![format!("{combo} combo")]),
        );
        let hold = f64::from(profile.number(module!("reach", "hold")));
        show(
            module!("reach"),
            self.combat
                .reach(now, hold)
                .map(|blocks| vec![format!("{blocks:.2} blocks")]),
        );
        show(
            module!("memory"),
            self.memory.map(|(used, total)| {
                vec![format::memory(
                    used,
                    total,
                    profile.flag(module!("memory", "percent")),
                )]
            }),
        );
        show(
            module!("ping"),
            self.ping.map(|ping| vec![format!("{ping} ms")]),
        );
        show(
            module!("clock"),
            self.time.map(|time| {
                vec![format::clock(
                    time.unix_ms,
                    time.offset_seconds,
                    profile.flag(module!("clock", "day")),
                    profile.flag(module!("clock", "seconds")),
                )]
            }),
        );
        show(
            module!("hunger"),
            self.food
                .map(|(hunger, saturation)| vec![format!("Food {hunger:.0} + {saturation:.1}")]),
        );
        show(module!("movement"), movement(profile));
        if let Some(world) = &self.world {
            show(
                module!("coordinates"),
                Some(self.coordinates(profile, world)),
            );
            show(
                module!("server"),
                Some(vec![format::server(&world.identity).to_owned()]),
            );
            let vertical = profile.flag(module!("speed", "vertical"));
            show(
                module!("speed"),
                Some(vec![format!("{:.2} m/s", speed(self.velocity, vertical))]),
            );
            show(
                module!("session"),
                Some(vec![format!(
                    "Session {}",
                    format::duration((now - self.since).max(0.0) as u64)
                )]),
            );
        }
        content.keys = self
            .keys
            .each_ref()
            .map(|key| (key.held, format::key(&key.name)));
        if profile.on(module!("armor")) {
            content.gear = self.gear(profile);
        }
        if profile.on(module!("potions")) {
            content.effects = self
                .effects
                .iter()
                .map(|effect| Effect {
                    name: format::effect_name(&effect.texture) + &format::level(effect.amplifier),
                    time: format::effect_time(effect.ticks),
                    texture: effect.texture.clone(),
                })
                .collect();
        }
        if profile.on(module!("scoreboard")) {
            content.sidebar.clone_from(&self.sidebar);
        }
        if profile.on(module!("waypoints")) {
            content.markers = self
                .waypoints(store)
                .into_iter()
                .take(MARKERS)
                .map(|(distance, point)| Marker {
                    text: format!("{} {distance:.0}m", point.name),
                    position: [0, 1, 2].map(|axis| {
                        let raise = if axis == 1 { 1.5 } else { 0.5 };
                        point.position[axis] as f32 + raise
                    }),
                    death: point.death,
                })
                .collect();
        }
        content
    }

    fn clicks(&self, profile: &Profile) -> String {
        let [left, right] = self.clicks;
        let mut text = if profile.flag(module!("cps", "right")) {
            format!("{left} | {right} CPS")
        } else {
            format!("{left} CPS")
        };
        if profile.flag(module!("cps", "peak")) {
            text.push_str(&format!(" (peak {})", self.left.peak));
        }
        text
    }

    fn coordinates(&self, profile: &Profile, world: &World) -> Vec<String> {
        let [x, y, z] = world.position.map(format::block);
        let mut lines = vec![format!("XYZ {x} {y} {z}")];
        if profile.flag(module!("coordinates", "facing")) {
            lines.push(format::facing(self.yaw).into());
        }
        if profile.flag(module!("coordinates", "biome"))
            && let Some(biome) = &self.biome
        {
            lines.push(format::biome(biome));
        }
        let scaled = |factor: f32| {
            let [x, _, z] = world.position.map(|axis| format::block(axis * factor));
            format!("{x} {z}")
        };
        if profile.flag(module!("coordinates", "nether")) {
            if world.dimension == NETHER {
                lines.push(format!("Overworld {}", scaled(NETHER_SCALE)));
            } else if world.dimension == 0 {
                lines.push(format!("Nether {}", scaled(1.0 / NETHER_SCALE)));
            }
        }
        lines
    }

    fn gear(&self, profile: &Profile) -> Vec<Gear> {
        let held = profile.flag(module!("armor", "held"));
        let style = profile.choice(module!("armor", "style"));
        self.items
            .iter()
            .filter(|item| held || !item.held)
            .map(|item| Gear {
                identifier: item.identifier.clone(),
                metadata: item.metadata,
                text: match item.durability {
                    Some((damage, max)) => format::durability(damage, max, style),
                    None if item.count > 1 => item.count.to_string(),
                    None => String::new(),
                },
                color: item.durability.map_or([1.0; 3], |(damage, max)| {
                    format::durability_color(damage, max)
                }),
            })
            .collect()
    }
}

/// The control modes the player switched on.
fn movement(profile: &Profile) -> Option<Vec<String>> {
    if !profile.flag(module!("movement", "status")) {
        return None;
    }
    let mut parts = Vec::new();
    if profile.flag(module!("movement", "always")) {
        parts.push("Always sprint");
    } else if profile.flag(module!("movement", "sprint")) {
        parts.push("Toggle sprint");
    }
    if profile.flag(module!("movement", "sneak")) {
        parts.push("Toggle sneak");
    }
    (!parts.is_empty()).then(|| vec![parts.join(", ")])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Value;

    fn world(session: u64, identity: &str, dimension: i32) -> Option<World> {
        Some(World {
            session,
            identity: identity.into(),
            dimension,
            position: [100.7, 64.0, -20.2],
        })
    }

    #[test]
    fn coordinates_follow_their_options_and_dimension() {
        let mut profile = Profile::default();
        let (module, nether) = module!("coordinates", "nether");
        profile.state_mut(module).values[nether] = Value::Bool(true);
        let mut observed = Observed::default();
        let lines = |observed: &Observed| {
            observed.content(&profile, &Store::default(), 0.0).text[&module].clone()
        };
        observed.enter(world(1, "a:1", 0), 0.0);
        assert_eq!(lines(&observed), ["XYZ 100 64 -21", "N -Z", "Nether 12 -3"]);
        observed.enter(world(1, "a:1", NETHER), 0.0);
        assert_eq!(lines(&observed)[2], "Overworld 805 -162");
        observed.enter(world(1, "a:1", 2), 0.0);
        assert_eq!(lines(&observed).len(), 2);
    }

    #[test]
    fn waypoints_belong_to_their_world_and_dimension() {
        let mut profile = Profile::default();
        profile.state_mut(module!("waypoints")).enabled = true;
        let mut store = Store::default();
        let mut observed = Observed::default();
        assert!(!observed.mark(&mut store, None, false));
        observed.enter(world(1, "a:1", 0), 0.0);
        observed.mark(&mut store, None, false);
        observed.mark(&mut store, Some([400.0, 70.0, -20.0]), false);
        observed.mark(&mut store, Some([1.0, 2.0, 3.0]), true);
        observed.mark(&mut store, Some([100.0, 64.0, 10.0]), true);
        let markers = observed.content(&profile, &store, 0.0).markers;
        let names: Vec<_> = markers.iter().map(|marker| marker.text.as_str()).collect();
        assert_eq!(
            names,
            ["Waypoint 1 1m", "Last death 31m", "Waypoint 2 300m"]
        );
        observed.enter(world(1, "a:1", 1), 0.0);
        assert!(observed.content(&profile, &store, 0.0).markers.is_empty());
        observed.enter(world(2, "b:1", 0), 0.0);
        assert!(observed.content(&profile, &store, 0.0).markers.is_empty());
    }

    #[test]
    fn a_new_session_restarts_its_timer_and_forgets_the_old_one() {
        let mut observed = Observed::default();
        assert!(observed.enter(world(1, "a:1", 0), 10.0));
        observed.combat.attacked(10.0, 5, 3.0);
        observed.combat.hurt(10.1, 5, false);
        assert!(!observed.enter(world(1, "a:1", 1), 20.0));
        assert_eq!((observed.since, observed.combat.combo(10.2)), (10.0, 1));
        assert!(observed.enter(world(2, "a:1", 0), 30.0));
        assert_eq!((observed.since, observed.combat.combo(10.2)), (30.0, 0));
    }

    #[test]
    fn gear_shows_durability_or_a_count() {
        let mut observed = Observed::default();
        let item = |durability, count, held| Item {
            identifier: "a:b".into(),
            metadata: 0,
            count,
            durability,
            held,
        };
        observed.items = vec![item(Some((63, 363)), 1, false), item(None, 32, true)];
        let mut profile = Profile::default();
        let texts = |profile: &Profile| -> Vec<String> {
            let content = observed.content(profile, &Store::default(), 0.0);
            content.gear.into_iter().map(|gear| gear.text).collect()
        };
        assert_eq!(texts(&profile), ["300", "32"]);
        let (armor, held) = module!("armor", "held");
        profile.state_mut(armor).values[held] = Value::Bool(false);
        assert_eq!(texts(&profile), ["300"]);
    }
}
