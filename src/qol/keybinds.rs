//! Chords and shared keys.
//!
//! * An action may have several chords; a chord may be one key or many (`Ctrl+R`, `F3+B`).
//! * One key may drive several actions at once; every one of them fires.
//! * The longest satisfied chord wins, so `F3+B` never also fires a plain `B` binding.
//! * A key that is only a chord prefix (`F3`) fires its own binding on release, and only if no
//!   chord used it meanwhile.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Key names follow `winit::keyboard::KeyCode` debug names plus `MouseLeft`, `MouseRight`...
pub type Key = String;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Chord(pub BTreeSet<Key>);

impl Chord {
    pub fn new(keys: &[&str]) -> Self {
        Self(keys.iter().map(|k| canonical(k)).collect())
    }
    pub fn label(&self) -> String {
        let mut keys: Vec<&Key> = self.0.iter().collect();
        keys.sort_by_key(|k| (!is_modifier(k), k.to_string()));
        keys.iter().map(|k| pretty(k)).collect::<Vec<_>>().join(" + ")
    }
}

fn is_modifier(k: &str) -> bool {
    matches!(k, "Control" | "Alt" | "Shift" | "Super" | "F3")
}

/// Left/right modifiers are the same key for binding purposes, except Right-Shift which opens the
/// mod menu and therefore keeps its identity.
pub fn canonical(k: &str) -> Key {
    match k {
        "ControlLeft" | "ControlRight" | "Ctrl" => "Control",
        "AltLeft" | "AltRight" => "Alt",
        "ShiftLeft" => "Shift",
        "SuperLeft" | "SuperRight" => "Super",
        k => k,
    }
    .to_string()
}

pub fn pretty(k: &str) -> String {
    match k {
        "Control" => "Ctrl".into(),
        "ShiftRight" => "Right Shift".into(),
        "MouseLeft" => "LMB".into(),
        "MouseRight" => "RMB".into(),
        "MouseMiddle" => "MMB".into(),
        k => k.strip_prefix("Key").or(k.strip_prefix("Digit")).unwrap_or(k).to_string(),
    }
}

macro_rules! actions {
    ($($name:ident = $label:literal [$($chord:expr),*]),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        pub enum Action { $($name),* }
        impl Action {
            pub const ALL: &'static [Action] = &[$(Action::$name),*];
            pub fn label(self) -> &'static str { match self { $(Action::$name => $label),* } }
            fn defaults(self) -> Vec<Chord> { match self { $(Action::$name => vec![$(Chord::new(&$chord)),*]),* } }
        }
    };
}

actions! {
    Forward = "Walk forward" [["KeyW"]],
    Back = "Walk back" [["KeyS"]],
    Left = "Strafe left" [["KeyA"]],
    Right = "Strafe right" [["KeyD"]],
    Jump = "Jump" [["Space"]],
    Sneak = "Sneak" [["Shift"]],
    Sprint = "Sprint" [["Control"]],
    Attack = "Attack / break" [["MouseLeft"]],
    Use = "Use / place" [["MouseRight"]],
    PickBlock = "Pick block" [["MouseMiddle"]],
    Inventory = "Inventory" [["KeyE"]],
    Drop = "Drop item" [["KeyQ"]],
    DropStack = "Drop stack" [["Control", "KeyQ"]],
    Offhand = "Swap offhand" [["KeyF"]],
    Chat = "Open chat" [["KeyT"], ["Enter"]],
    Command = "Open command" [["Slash"]],
    PlayerList = "Player list" [["Tab"]],
    Slot1 = "Hotbar 1" [["Digit1"]],
    Slot2 = "Hotbar 2" [["Digit2"]],
    Slot3 = "Hotbar 3" [["Digit3"]],
    Slot4 = "Hotbar 4" [["Digit4"]],
    Slot5 = "Hotbar 5" [["Digit5"]],
    Slot6 = "Hotbar 6" [["Digit6"]],
    Slot7 = "Hotbar 7" [["Digit7"]],
    Slot8 = "Hotbar 8" [["Digit8"]],
    Slot9 = "Hotbar 9" [["Digit9"]],
    ModMenu = "Mod menu" [["ShiftRight"]],
    HudEditor = "HUD editor" [["ShiftRight", "KeyH"]],
    Zoom = "Zoom" [["KeyC"]],
    Freelook = "Freelook" [["Alt"]],
    Perspective = "Change perspective" [["F5"]],
    Screenshot = "Screenshot" [["F2"]],
    HideHud = "Hide HUD" [["F1"]],
    Fullscreen = "Fullscreen" [["F11"]],
    Debug = "Debug overlay" [["F3"]],
    DebugHitboxes = "Hitboxes" [["F3", "KeyB"]],
    DebugChunks = "Chunk borders" [["F3", "KeyG"]],
    DebugTooltips = "Advanced tooltips" [["F3", "KeyH"]],
    DebugReload = "Reload chunks" [["F3", "KeyA"]],
    DebugPacks = "Reload resource packs" [["F3", "KeyT"]],
    DebugSpectator = "Toggle spectator" [["F3", "KeyN"]],
    DebugClearChat = "Clear chat" [["F3", "KeyD"]],
    DebugHelp = "Debug help" [["F3", "KeyQ"]],
    ReplayToggle = "Start / stop replay recording" [["Control", "KeyR"]],
    SchematicMenu = "Litematica menu" [["KeyM"]],
    LayerUp = "Schematic layer up" [["PageUp"]],
    LayerDown = "Schematic layer down" [["PageDown"]],
    Waypoint = "Add waypoint" [["KeyB"]],
    ReloadShaders = "Reload shaders" [["KeyR"]],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "BTreeMap<String, Vec<Chord>>", into = "BTreeMap<String, Vec<Chord>>")]
pub struct Keybinds(pub BTreeMap<Action, Vec<Chord>>);

impl Default for Keybinds {
    fn default() -> Self {
        Self(Action::ALL.iter().map(|a| (*a, a.defaults())).collect())
    }
}

/// Unknown actions from newer versions are dropped; missing ones get their defaults.
impl From<BTreeMap<String, Vec<Chord>>> for Keybinds {
    fn from(map: BTreeMap<String, Vec<Chord>>) -> Self {
        let mut out = Self::default();
        for a in Action::ALL {
            if let Some(chords) = map.get(&format!("{a:?}")) {
                out.0.insert(*a, chords.clone());
            }
        }
        out
    }
}
impl From<Keybinds> for BTreeMap<String, Vec<Chord>> {
    fn from(k: Keybinds) -> Self {
        k.0.into_iter().map(|(a, c)| (format!("{a:?}"), c)).collect()
    }
}

/// How two bindings interact; only `Shared` is worth a badge, `Shadowed` is informational.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conflict {
    /// Same chord: both fire.
    Shared,
    /// The other binding is a longer chord containing this one and takes priority when complete.
    Shadowed,
}

impl Keybinds {
    pub fn label(&self, action: Action) -> String {
        let chords = self.0.get(&action).map(Vec::as_slice).unwrap_or_default();
        if chords.is_empty() {
            "unbound".into()
        } else {
            chords.iter().map(Chord::label).collect::<Vec<_>>().join(" / ")
        }
    }

    pub fn conflicts(&self, action: Action) -> Vec<(Action, Conflict)> {
        let mut out = Vec::new();
        for mine in &self.0[&action] {
            for (other, chords) in &self.0 {
                if *other == action {
                    continue;
                }
                for c in chords {
                    if c == mine {
                        out.push((*other, Conflict::Shared));
                    } else if c.0.is_superset(&mine.0) {
                        out.push((*other, Conflict::Shadowed));
                    }
                }
            }
        }
        out
    }
}

/// Runtime state: turns raw key transitions into action transitions.
#[derive(Default)]
pub struct ChordState {
    held: BTreeSet<Key>,
    active: BTreeMap<Action, Chord>,
    /// Prefix keys whose own binding waits for release.
    pending: BTreeMap<Key, bool>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Transition {
    pub pressed: Vec<Action>,
    pub released: Vec<Action>,
}

impl ChordState {
    pub fn is_down(&self, action: Action) -> bool {
        self.active.contains_key(&action)
    }
    pub fn key_down(&self, key: &str) -> bool {
        self.held.contains(&canonical(key))
    }
    pub fn held_keys(&self) -> &BTreeSet<Key> {
        &self.held
    }

    pub fn press(&mut self, key: &str, binds: &Keybinds) -> Transition {
        let key = canonical(key);
        let mut out = Transition::default();
        if !self.held.insert(key.clone()) {
            return out; // auto-repeat
        }
        let mut best = 0;
        let mut hits: Vec<(Action, Chord)> = Vec::new();
        for (action, chords) in &binds.0 {
            for c in chords {
                if c.0.contains(&key) && c.0.is_subset(&self.held) {
                    if c.0.len() > best {
                        best = c.0.len();
                        hits.clear();
                    }
                    if c.0.len() == best && !hits.iter().any(|(a, _)| a == action) {
                        hits.push((*action, c.clone()));
                    }
                }
            }
        }
        if best > 1 {
            for (_, c) in &hits {
                for k in &c.0 {
                    if let Some(used) = self.pending.get_mut(k) {
                        *used = true;
                    }
                }
            }
        }
        // F3 alone toggles on release so F3+B does not flash the overlay.
        if best == 1 && key == "F3" {
            self.pending.insert(key, false);
            return out;
        }
        for (a, c) in hits {
            if self.active.insert(a, c).is_none() {
                out.pressed.push(a);
            }
        }
        out
    }

    pub fn release(&mut self, key: &str, binds: &Keybinds) -> Transition {
        let key = canonical(key);
        let mut out = Transition::default();
        self.held.remove(&key);
        if let Some(used) = self.pending.remove(&key)
            && !used
        {
            for (a, chords) in &binds.0 {
                if chords.iter().any(|c| c.0.len() == 1 && c.0.contains(&key)) {
                    out.pressed.push(*a);
                    out.released.push(*a);
                }
            }
        }
        self.active.retain(|a, c| {
            let keep = !c.0.contains(&key);
            if !keep {
                out.released.push(*a);
            }
            keep
        });
        out
    }

    /// Ends every action but remembers which keys are down, so a chord can continue after its first
    /// key opened a menu.
    pub fn release_actions(&mut self) -> Transition {
        Transition { pressed: vec![], released: std::mem::take(&mut self.active).into_keys().collect() }
    }

    /// Called on focus loss so no key stays stuck.
    pub fn clear(&mut self) -> Transition {
        self.held.clear();
        self.pending.clear();
        Transition { pressed: vec![], released: std::mem::take(&mut self.active).into_keys().collect() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chord_beats_plain_key() {
        let b = Keybinds::default();
        let mut s = ChordState::default();
        assert_eq!(s.press("F3", &b).pressed, vec![]);
        assert_eq!(s.press("KeyB", &b).pressed, vec![Action::DebugHitboxes]); // not Waypoint
        assert_eq!(s.release("KeyB", &b).released, vec![Action::DebugHitboxes]);
        assert_eq!(s.release("F3", &b), Transition::default()); // overlay not toggled
        assert_eq!(s.press("KeyB", &b).pressed, vec![Action::Waypoint]);
    }

    #[test]
    fn lone_f3_fires_on_release() {
        let b = Keybinds::default();
        let mut s = ChordState::default();
        s.press("F3", &b);
        assert_eq!(s.release("F3", &b).pressed, vec![Action::Debug]);
    }

    #[test]
    fn one_key_many_actions() {
        let mut b = Keybinds::default();
        b.0.insert(Action::Waypoint, vec![Chord::new(&["KeyC"])]);
        let mut s = ChordState::default();
        assert_eq!(s.press("KeyC", &b).pressed, vec![Action::Zoom, Action::Waypoint]);
        assert_eq!(b.conflicts(Action::Zoom), vec![(Action::Waypoint, Conflict::Shared)]);
        assert!(b.conflicts(Action::ReloadShaders).contains(&(Action::ReplayToggle, Conflict::Shadowed)));
    }

    #[test]
    fn movement_continues_with_modifier_held() {
        let b = Keybinds::default();
        let mut s = ChordState::default();
        assert_eq!(s.press("ControlLeft", &b).pressed, vec![Action::Sprint]);
        assert_eq!(s.press("KeyW", &b).pressed, vec![Action::Forward]);
        assert!(s.is_down(Action::Sprint) && s.is_down(Action::Forward));
        assert_eq!(s.press("KeyR", &b).pressed, vec![Action::ReplayToggle]);
        assert!(s.is_down(Action::Sprint));
    }

    #[test]
    fn serde_round_trip() {
        let b = Keybinds::default();
        let s = serde_json::to_string(&b).unwrap();
        assert_eq!(serde_json::from_str::<Keybinds>(&s).unwrap(), b);
    }
}
