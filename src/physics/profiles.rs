//! Per-server behaviour limits.
//!
//! These profiles only ever *remove* client conveniences. No profile spoofs, hides or evades
//! anything: the strict one turns off every feature a server could reasonably object to.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServerProfile {
    StrictSafe,
    VanillaBedrock,
    Singleplayer,
}

#[derive(Clone, Copy, Debug)]
pub struct Rules {
    pub reach: f32,
    pub attack_reach: f32,
    /// Schematic easy-place; places at most one block per click.
    pub easy_place: bool,
    pub freelook: bool,
    pub toggle_sneak: bool,
    pub hitboxes: bool,
    pub entity_waypoints: bool,
    pub auto_chat: bool,
    /// Most clicks per second forwarded to the server.
    pub max_cps: u32,
}

impl ServerProfile {
    pub const ALL: [Self; 3] = [Self::StrictSafe, Self::VanillaBedrock, Self::Singleplayer];

    pub fn label(self) -> &'static str {
        match self {
            Self::StrictSafe => "Strict Anti-Cheat Safe",
            Self::VanillaBedrock => "Vanilla Bedrock",
            Self::Singleplayer => "Singleplayer",
        }
    }
    pub fn describe(self) -> &'static str {
        match self {
            Self::StrictSafe => "Everything a server might object to is off: easy place, freelook, hitboxes, chat macros.",
            Self::VanillaBedrock => "Vanilla reach and movement; cosmetic extras allowed.",
            Self::Singleplayer => "Your own world: every feature is available.",
        }
    }
    pub fn rules(self) -> Rules {
        match self {
            Self::StrictSafe => Rules {
                reach: 5.0,
                attack_reach: 3.0,
                easy_place: false,
                freelook: false,
                toggle_sneak: false,
                hitboxes: false,
                entity_waypoints: false,
                auto_chat: false,
                max_cps: 15,
            },
            Self::VanillaBedrock => Rules {
                reach: 5.0,
                attack_reach: 3.0,
                easy_place: false,
                freelook: true,
                toggle_sneak: true,
                hitboxes: true,
                entity_waypoints: false,
                auto_chat: true,
                max_cps: 25,
            },
            Self::Singleplayer => Rules {
                reach: 7.0,
                attack_reach: 5.0,
                easy_place: true,
                freelook: true,
                toggle_sneak: true,
                hitboxes: true,
                entity_waypoints: true,
                auto_chat: true,
                max_cps: 100,
            },
        }
    }
}
