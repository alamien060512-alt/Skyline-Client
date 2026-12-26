//! The per-server choice of which client helpers may change what a server sees.

use serde::{Deserialize, Serialize};

/// How careful to be on one server. Only server-observable helpers are limited; what is drawn
/// never is.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SafetyProfile {
    /// Only the player's own input reaches the server.
    Strict,
    /// Helpers that stay within what a vanilla client can do.
    #[default]
    Vanilla,
    /// Every permission given to a mod counts, as in the player's own worlds.
    Singleplayer,
}

impl SafetyProfile {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Strict => "Strict anti-cheat",
            Self::Vanilla => "Vanilla Bedrock",
            Self::Singleplayer => "Singleplayer",
        }
    }

    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::Strict => "Easy Place and every mod action are off.",
            Self::Vanilla => "Mods cannot extend reach or break blocks directly.",
            Self::Singleplayer => "Mods do whatever you allowed. Use only where that is fine.",
        }
    }

    /// The profile a press on the selector moves to.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Strict => Self::Vanilla,
            Self::Vanilla => Self::Singleplayer,
            Self::Singleplayer => Self::Strict,
        }
    }

    /// Whether Easy Place may select hotbar slots.
    #[must_use]
    pub const fn allows_easy_place(self) -> bool {
        !matches!(self, Self::Strict)
    }

    /// Whether mods may attack, use, jump or mine for the player.
    #[must_use]
    pub const fn allows_mod_input(self) -> bool {
        !matches!(self, Self::Strict)
    }

    /// Whether mods may go past what a vanilla client can do.
    #[must_use]
    pub const fn allows_mod_overrides(self) -> bool {
        matches!(self, Self::Singleplayer)
    }
}

#[cfg(test)]
mod tests {
    use super::SafetyProfile;

    #[test]
    fn the_selector_visits_every_profile_and_older_saves_are_vanilla() {
        let start = SafetyProfile::default();
        assert_eq!(start, SafetyProfile::Vanilla);
        assert_eq!(start.next().next().next(), start);
        let saved: crate::menu::SavedServer =
            serde_json::from_str(r#"{"name":"a","address":"b"}"#).unwrap();
        assert_eq!(saved.safety, start);
    }
}
