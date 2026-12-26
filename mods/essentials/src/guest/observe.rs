//! Reads the client a few values at a time.
//!
//! The host stops a mod that makes more than eight player reads in one callback, so each
//! frame reads one group and every group comes round several times a second.

use super::App;
use crate::hud::Sidebar;
use crate::module;
use crate::observed::{Item, KEY_ACTIONS, KeyState, Status, Time, World};
use crate::overrides::Overrides;
use mod_api::player_mod::cinnabar::extension::{clock, facts, input, player_state};
use std::collections::BTreeMap;

/// Seconds between groups, so fast frame rates do not read more often than needed.
const GROUP_SECONDS: f64 = 0.02;
const GROUPS: usize = 4;
const COMBAT_EVENTS: u32 = 4;
const CHAT_LINES: u32 = 4;
const BINDINGS_PER_PAGE: u32 = 16;

#[derive(Default)]
pub(super) struct Observer {
    group: usize,
    next_at: f64,
    revisions: Option<(u64, u64)>,
    /// The last combat event seen; none until events from before this session are skipped.
    combat: u64,
    caught_up: bool,
    /// The last chat line seen; lines from before the module was on are skipped.
    chat: u64,
    chat_caught_up: bool,
    textures: BTreeMap<i32, String>,
    bindings: Option<u64>,
    bindings_at: f64,
    keys_changed: bool,
}

impl Observer {
    pub(super) fn keys_changed(&self) -> bool {
        self.keys_changed
    }
}

impl App {
    pub(super) fn observe(&mut self, controls: &input::Controls) {
        self.observe_keys(controls);
        self.observe_combat();
        if self.now < self.observer.next_at {
            return;
        }
        self.observer.next_at = self.now + GROUP_SECONDS;
        self.observer.group = (self.observer.group + 1) % GROUPS;
        match self.observer.group {
            0 => self.observe_place(),
            1 => self.observe_numbers(),
            2 => self.observe_items(),
            _ => self.observe_bindings(),
        }
    }

    fn observe_keys(&mut self, controls: &input::Controls) {
        let observed = &mut self.observed;
        let has = |keys: &[String], name: &str| keys.iter().any(|key| key == name);
        let mut changed = false;
        for (key, (_, vanilla)) in observed.keys.iter_mut().zip(KEY_ACTIONS) {
            if key.name.is_empty() {
                key.name = vanilla.into();
            }
            let held = controls.gameplay && has(&controls.keys_held, &key.name);
            changed |= std::mem::replace(&mut key.held, held) != held;
        }
        self.observer.keys_changed = changed;
        let click = |name| controls.gameplay && has(&controls.keys_pressed, name);
        observed.clicks = [
            observed.left.update(self.now, click("MouseLeft")),
            observed.right.update(self.now, click("MouseRight")),
        ];
    }

    fn observe_combat(&mut self) {
        let Ok(events) = player_state::read_combat(self.observer.combat, COMBAT_EVENTS) else {
            return;
        };
        let more = events.len() == COMBAT_EVENTS as usize;
        let caught_up = self.observer.caught_up;
        self.observer.caught_up |= !more;
        for event in events {
            self.observer.combat = event.sequence;
            if !caught_up {
                continue;
            }
            match event.kind {
                player_state::CombatKind::AttackAdmitted => self.observed.combat.attacked(
                    self.now,
                    event.runtime_id,
                    event.distance.unwrap_or_default(),
                ),
                player_state::CombatKind::Hurt => {
                    self.observed
                        .combat
                        .hurt(self.now, event.runtime_id, event.local);
                }
                player_state::CombatKind::Death if event.local => {
                    let (x, y, z) = event.position;
                    let mark = self.on(module!("waypoints"))
                        && self.store.profile().flag(module!("waypoints", "deaths"));
                    if mark && self.observed.mark(&mut self.store, Some([x, y, z]), true) {
                        self.changed();
                    }
                }
                _ => {}
            }
        }
    }

    fn observe_place(&mut self) {
        let world = player_state::read_world().ok().flatten().map(|world| {
            let (x, y, z) = world.position;
            World {
                session: world.session,
                identity: world.world,
                dimension: world.dimension,
                position: [x, y, z],
            }
        });
        if self.observed.enter(world, self.now) {
            self.observer.revisions = None;
            // The host drops what a world's mod changed; only the player's key stays.
            self.applied = Overrides {
                freelook: self.applied.freelook.take(),
                ..Overrides::default()
            };
            self.observer.chat = 0;
            self.observer.chat_caught_up = false;
        }
        self.observed.biome = player_state::read_biome().ok().flatten();
        self.observe_chat();
        if let Ok(Some(motion)) = player_state::read_motion() {
            let (x, y, z) = motion.velocity;
            self.observed.velocity = [x, y, z];
            self.observed.yaw = motion.yaw;
        }
        self.observed.time = clock::read_local_time().ok().map(|time| Time {
            unix_ms: time.unix_ms,
            offset_seconds: time.utc_offset_seconds,
        });
    }

    /// Passes new chat lines to the replies.
    fn observe_chat(&mut self) {
        if !self.on(module!("auto_gg")) {
            self.observer.chat_caught_up = false;
            return;
        }
        let Ok(lines) = player_state::read_chat(self.observer.chat, CHAT_LINES) else {
            return;
        };
        let caught_up = self.observer.chat_caught_up;
        self.observer.chat_caught_up |= lines.len() < CHAT_LINES as usize;
        for line in lines {
            self.observer.chat = line.sequence;
            if caught_up {
                self.replies
                    .heard(self.now, &line.text, self.store.profile());
            }
        }
    }

    fn observe_numbers(&mut self) {
        self.observed.fps = player_state::read_fps().ok().flatten();
        if self.on(module!("memory")) {
            self.observed.memory = player_state::read_memory()
                .ok()
                .flatten()
                .map(|memory| (memory.used, memory.total));
        }
        if self.on(module!("ping")) {
            self.observed.ping = player_state::read_ping().ok().flatten();
        }
        if self.on(module!("hunger")) {
            self.observed.food = player_state::read_vitals()
                .ok()
                .flatten()
                .and_then(|vitals| Some((vitals.hunger?, vitals.saturation?)));
        }
        if self.on(module!("scoreboard")) {
            self.observed.sidebar =
                player_state::read_sidebar()
                    .ok()
                    .flatten()
                    .map(|sidebar| Sidebar {
                        title: sidebar.title,
                        rows: sidebar
                            .rows
                            .into_iter()
                            .map(|row| (row.label, row.score))
                            .collect(),
                    });
        }
    }

    /// Reads equipment and effects when their contents changed.
    fn observe_items(&mut self) {
        let Ok(Some(revisions)) = player_state::read_revisions() else {
            return;
        };
        let (equipment, effects) = self.observer.revisions.unwrap_or((0, 0));
        self.observer.revisions = Some((revisions.equipment, revisions.effects));
        if equipment != revisions.equipment
            && let Ok(Some(read)) = player_state::read_equipment()
        {
            let held = read
                .selected_slot
                .and_then(|slot| read.inventory.get(usize::from(slot)));
            self.observed.items = read
                .armor
                .iter()
                .map(|slot| (slot, false))
                .chain(held.map(|slot| (slot, true)))
                .filter_map(|(slot, held)| item(slot, held))
                .collect();
        }
        if effects != revisions.effects
            && let Ok(Some(read)) = player_state::read_effects()
        {
            let textures = &mut self.observer.textures;
            self.observed.effects = read
                .effects
                .iter()
                .map(|effect| Status {
                    texture: textures
                        .entry(effect.effect_id)
                        .or_insert_with(|| {
                            facts::read_effect(effect.effect_id)
                                .ok()
                                .flatten()
                                .map_or_else(String::new, |facts| facts.texture)
                        })
                        .clone(),
                    amplifier: effect.amplifier,
                    ticks: effect.remaining_ticks,
                })
                .collect();
        }
    }

    /// Follows the player's own bindings for the keystrokes widget.
    fn observe_bindings(&mut self) {
        if self.now < self.observer.bindings_at || !self.on(module!("keystrokes")) {
            return;
        }
        self.observer.bindings_at = self.now + 1.0;
        let Ok(Some(first)) = input::read_bindings(self.observer.bindings, 0, BINDINGS_PER_PAGE)
        else {
            return;
        };
        let (revision, total) = (first.revision, first.total);
        let mut rows = first.entries;
        while (rows.len() as u32) < total {
            let Ok(Some(page)) = input::read_bindings(None, rows.len() as u32, BINDINGS_PER_PAGE)
            else {
                return;
            };
            if page.revision != revision || page.entries.is_empty() {
                return;
            }
            rows.extend(page.entries);
        }
        self.observer.bindings = Some(revision);
        for (key, (action, _)) in self.observed.keys.iter_mut().zip(KEY_ACTIONS) {
            if let Some(row) = rows.iter().find(|row| row.action == action) {
                *key = KeyState {
                    name: row.key.clone(),
                    held: false,
                };
            }
        }
    }
}

/// One known, named item.
fn item(slot: &player_state::Slot, held: bool) -> Option<Item> {
    let item = slot.item.as_ref()?;
    Some(Item {
        identifier: item.identifier.clone()?,
        metadata: item.metadata,
        count: item.count,
        durability: item
            .max_durability
            .map(|max| (item.damage.unwrap_or(0), max)),
        held,
    })
}
