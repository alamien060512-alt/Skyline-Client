//! Desktop key remapping uses the same physical controls as the gameplay router.

use super::{
    BindingId, SettingsOptions,
    bindings::{
        BINDINGS, EXTRA_GAMEPAD, EXTRA_KEYS, GAMEPAD_BINDINGS, KEY_BINDINGS, LATE_DEFAULTS,
    },
    chords::{decode_modifiers, encode_chord},
    control_bindings::{
        GAMEPAD_OFFSET, UNBOUND_CONTROL, decode_control, encode_control, is_gamepad,
    },
};
use semantic_input::{
    Action, ActionBinding, ControlSettings, InputChord, InputContext, PhysicalControl,
};

/// Marks a saved gamepad row; the rest of its name is the binding's own.
const GAMEPAD_KEY_PREFIX: &str = "gamepad:";

pub const DEBUG_OVERLAY_KEY: &str = BindingId::DebugOverlay.name();
pub const PLAYER_LIST_KEY: &str = BindingId::PlayerList.name();

/// Vanilla's "Open Notification" binding name.
pub const OPEN_NOTIFICATION_KEY: &str = BindingId::InteractWithToast.name();

/// Labels for client controls that have no installed language-pack entry.
pub fn custom_key_label(name: &str) -> Option<&'static str> {
    BindingId::from_name(name)?.definition().label
}

/// Whether the row saved as `name` may hold `control`. Menus act on Menu Cancel before they
/// hit-test a press, so on the left button it would leave nothing clickable.
pub(super) fn row_accepts(name: &str, control: PhysicalControl) -> bool {
    name != BindingId::MenuCancel.name() || control != PhysicalControl::MouseButton(1)
}

/// An edit to one action's keyboard and mouse row, as the Controls settings make it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyBindingChange {
    Assign(PhysicalControl),
    Unbind,
    Reset,
}

/// Why a keyboard and mouse row edit was refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyBindingRejected {
    /// The action has no remappable keyboard and mouse row.
    NoKeyboardRow,
    /// The Controls settings refuse this edit, such as a gamepad control or an invalid set.
    Refused,
}

impl SettingsOptions {
    /// Applies a keyboard and mouse row edit for a remappable action through the same rules
    /// as the Controls settings. Returns whether the saved bindings changed, so repeating an
    /// applied edit is a no-op; a refused edit leaves the bindings unchanged.
    pub fn change_action_key(
        &mut self,
        action: Action,
        change: KeyBindingChange,
    ) -> Result<bool, KeyBindingRejected> {
        let index = BindingId::from_action(action)
            .and_then(|id| id.row(false))
            .ok_or(KeyBindingRejected::NoKeyboardRow)?;
        let before = self.keys.clone();
        // Assignment always replaces the row, as a Controls remap does, so default alternatives
        // such as a second modifier key are dropped; repeating it leaves the keys unchanged.
        let accepted = match change {
            KeyBindingChange::Assign(control) => self.remap(index, control),
            KeyBindingChange::Unbind => self.unbind_key(index),
            KeyBindingChange::Reset => self.reset_key(index),
        };
        if !accepted {
            return Err(KeyBindingRejected::Refused);
        }
        Ok(self.keys != before)
    }

    /// Captures active yielding defaults before a remap can change their conflicts.
    fn active_late_defaults(&self) -> [(Action, Option<PhysicalControl>); LATE_DEFAULTS.len()] {
        LATE_DEFAULTS.map(|action| {
            let index = KEY_BINDINGS
                .iter()
                .position(|(candidate, _)| *candidate == action)
                .expect("late defaults belong to the keyboard layout");
            (action, self.key_control(index))
        })
    }

    /// Legacy layouts can suppress new defaults; interactive edits retain active actions.
    fn preserve_late_defaults(
        &mut self,
        previous: [(Action, Option<PhysicalControl>); LATE_DEFAULTS.len()],
    ) -> [Option<&'static str>; LATE_DEFAULTS.len()] {
        let mut inserted = [None; LATE_DEFAULTS.len()];
        for (index, (action, control)) in previous.into_iter().enumerate() {
            if self.default_yields(action)
                && let Some(control) = control
            {
                let (_, name) = KEY_BINDINGS
                    .iter()
                    .find(|(candidate, _)| *candidate == action)
                    .expect("late defaults belong to the keyboard layout");
                let code = encode_control(control).expect("resolved controls have persisted codes");
                self.keys.insert((*name).to_owned(), code);
                inserted[index] = Some(*name);
            }
        }
        inserted
    }

    /// Lets an untouched late default yield to a conflicting saved keyboard control.
    fn default_yields(&self, action: Action) -> bool {
        let Some((_, name)) = KEY_BINDINGS
            .iter()
            .find(|(candidate, _)| *candidate == action)
        else {
            return false;
        };
        if !LATE_DEFAULTS.contains(&action) || self.keys.contains_key(*name) {
            return false;
        }
        let defaults = ControlSettings::builtin();
        defaults
            .bindings()
            .iter()
            .find(|binding| binding.action == action)
            .is_some_and(|binding| self.saved_rows_on(binding.chord.control).next().is_some())
    }

    /// The saved rows, other than command macros, holding `control` on its own device.
    fn saved_rows_on(&self, control: PhysicalControl) -> impl Iterator<Item = (&String, u16)> {
        self.keys
            .iter()
            .filter(move |(name, code)| {
                name.starts_with(GAMEPAD_KEY_PREFIX) == is_gamepad(control)
                    && !name.starts_with(super::command_macros::MACRO_KEY_PREFIX)
                    && decode_control(**code) == Some(control)
                    && decode_modifiers(**code) == Default::default()
            })
            .map(|(name, code)| (name, *code))
    }

    /// Validates stored controls with the same device rules as interactive remapping.
    pub fn stored_bindings_valid(&self) -> bool {
        self.controls().is_ok()
            && (0..KEY_BINDINGS.len() + EXTRA_KEYS.len())
                .chain(
                    GAMEPAD_OFFSET..GAMEPAD_OFFSET + GAMEPAD_BINDINGS.len() + EXTRA_GAMEPAD.len(),
                )
                .all(|index| {
                    let Some((name, _, _)) = self.binding(index) else {
                        return true;
                    };
                    let Some(code) = self.keys.get(name) else {
                        return true;
                    };
                    *code == UNBOUND_CONTROL
                        || decode_control(*code)
                            .is_some_and(|control| is_gamepad(control) == (index >= GAMEPAD_OFFSET))
                })
    }

    /// Resolves a settings row to its persisted name and optional semantic action.
    pub(super) fn binding(
        &self,
        index: usize,
    ) -> Option<(&'static str, Option<Action>, Option<PhysicalControl>)> {
        if let Some(index) = index.checked_sub(GAMEPAD_OFFSET) {
            let name = gamepad_row_names().get(index)?.as_str();
            if let Some((action, _)) = GAMEPAD_BINDINGS.get(index) {
                return Some((name, Some(*action), None));
            }
            let (row, control) = EXTRA_GAMEPAD.get(index.checked_sub(GAMEPAD_BINDINGS.len())?)?;
            return Some((
                name,
                BindingId::from_name(row)?.definition().action,
                *control,
            ));
        }
        if let Some((action, name)) = KEY_BINDINGS.get(index) {
            return Some((name, Some(*action), None));
        }
        let (name, control) = EXTRA_KEYS.get(index.checked_sub(KEY_BINDINGS.len())?)?;
        Some((
            name,
            BindingId::from_name(name)?.definition().action,
            Some(*control),
        ))
    }

    /// Reads the persisted device binding, falling back to the gameplay router's defaults.
    pub fn key_control(&self, index: usize) -> Option<PhysicalControl> {
        let control = self.row_control(index)?;
        let gamepad = index >= GAMEPAD_OFFSET;
        // Imported layouts can bypass remapping. Never drop an item on a swap press.
        if BindingId::Drop.row(gamepad) == Some(index)
            && self.row_control(BindingId::SwapOffhand.row(gamepad)?) == Some(control)
            && self.row_modifiers(index) == self.row_modifiers(BindingId::SwapOffhand.row(gamepad)?)
        {
            return None;
        }
        Some(control)
    }

    /// Resolves one row before checking for a shared Drop and Swap control.
    fn row_control(&self, index: usize) -> Option<PhysicalControl> {
        let (name, action, fallback) = self.binding(index)?;
        if self.keys.get(name) == Some(&UNBOUND_CONTROL) {
            return None;
        }
        if action.is_some_and(|action| self.default_yields(action)) {
            return None;
        }
        // Layouts saved before a yielding row existed can hold its default on another action.
        if row_id(name).is_some_and(|id| id.definition().yields_control())
            && !self.keys.contains_key(name)
            && fallback.is_some_and(|default| self.saved_rows_on(default).next().is_some())
        {
            return None;
        }
        self.keys
            .get(name)
            .and_then(|code| decode_control(*code))
            .filter(|control| is_gamepad(*control) == (index >= GAMEPAD_OFFSET))
            .or(fallback)
            .or_else(|| default_controls(index, action).next())
            .map(|control| self.swap_gamepad_control(control))
    }

    /// Compares the whole device row before applying global button swaps.
    pub fn key_modified(&self, index: usize) -> bool {
        let Some((name, action, fallback)) = self.binding(index) else {
            return false;
        };
        let mut defaults = default_controls(index, action);
        let primary = fallback.or_else(|| defaults.next());
        self.key_control(index) != primary.map(|control| self.swap_gamepad_control(control))
            || self.keys.contains_key(name)
                && (BindingId::from_name(name)
                    .is_some_and(|id| id.definition().secondary.is_some())
                    || defaults.any(|control| Some(control) != primary))
    }

    /// Reads a registered UI action through the settings grid's remapping table.
    ///
    /// ```compile_fail
    /// let options = launcher::menu::settings_options::SettingsOptions::default();
    /// options.named_key_control("key.inventory");
    /// ```
    pub fn named_key_control(&self, id: BindingId) -> Option<PhysicalControl> {
        self.key_control(id.row(false)?)
    }

    /// Keeps secondary defaults until an explicit remap replaces the key list.
    pub fn secondary_key_control(&self, id: BindingId) -> Option<PhysicalControl> {
        (!self.keys.contains_key(id.name()))
            .then_some(id.definition().secondary)
            .flatten()
    }

    /// Restores one device's full layout without disturbing bindings on the other device.
    ///
    /// Macro rows are keyboard and mouse only: the keyboard reset clears them
    /// while the gamepad reset keeps them.
    pub fn reset_bindings(&mut self, gamepad: bool) {
        self.keys
            .retain(|name, _| name.starts_with(GAMEPAD_KEY_PREFIX) != gamepad);
    }

    /// Saves a mapping only if the complete gameplay binding set remains valid. A control taken
    /// from a yielding row, such as Menu Cancel, leaves that row unassigned.
    pub fn remap(&mut self, index: usize, control: PhysicalControl) -> bool {
        self.remap_chord(
            index,
            InputChord {
                control,
                modifiers: Default::default(),
            },
        )
    }

    /// [`Self::remap`] to a control with modifiers, for rows that take them. A combination
    /// leaves rows on the bare control alone.
    pub fn remap_chord(&mut self, index: usize, chord: InputChord) -> bool {
        let InputChord { control, modifiers } = chord;
        let bare = modifiers == Default::default();
        if !bare && !self.row_takes_modifiers(index) {
            return false;
        }
        let Some((name, _, _)) = self.binding(index) else {
            return false;
        };
        if is_gamepad(control) != (index >= GAMEPAD_OFFSET) || !row_accepts(name, control) {
            return false;
        }
        let Some(code) = encode_chord(InputChord {
            control: self.swap_gamepad_control(control),
            modifiers,
        }) else {
            return false;
        };
        let gamepad = index >= GAMEPAD_OFFSET;
        let assigning_swap = BindingId::SwapOffhand.row(gamepad) == Some(index);
        let taken: Vec<_> = BINDINGS
            .iter()
            .filter(|definition| {
                definition.yields_control() || assigning_swap && definition.id == BindingId::Drop
            })
            .filter_map(|definition| definition.id.row(gamepad))
            .filter(|row| bare && *row != index && self.row_control(*row) == Some(control))
            .filter_map(|row| Some(self.binding(row)?.0))
            .collect();
        let active_defaults = self.active_late_defaults();
        let previous = self.keys.insert(name.to_owned(), code);
        let inserted_defaults = self.preserve_late_defaults(active_defaults);
        if self.controls().is_err() {
            for name in inserted_defaults.into_iter().flatten() {
                self.keys.remove(name);
            }
            match previous {
                Some(code) => {
                    self.keys.insert(name.to_owned(), code);
                }
                None => {
                    self.keys.remove(name);
                }
            }
            return false;
        }
        for name in taken {
            self.keys.insert(name.to_owned(), UNBOUND_CONTROL);
        }
        true
    }

    /// Clears one action's keyboard and mouse assignments, preserving the gamepad layout.
    pub fn unbind_key(&mut self, index: usize) -> bool {
        if index >= GAMEPAD_OFFSET {
            return false;
        }
        let Some((name, _, _)) = self.binding(index) else {
            return false;
        };
        let previous_defaults = self.active_late_defaults();
        self.keys.insert(name.to_owned(), UNBOUND_CONTROL);
        for (action, control) in previous_defaults {
            if control.is_none() {
                let (_, name) = KEY_BINDINGS
                    .iter()
                    .find(|(candidate, _)| *candidate == action)
                    .expect("late defaults belong to the keyboard layout");
                self.keys
                    .entry((*name).to_owned())
                    .or_insert(UNBOUND_CONTROL);
            }
        }
        true
    }

    /// Restores one action's default control while preserving other remaps.
    pub fn reset_key(&mut self, index: usize) -> bool {
        let Some((name, action, fallback)) = self.binding(index) else {
            return false;
        };
        let mut active_defaults = self.active_late_defaults();
        if let Some((_, control)) = active_defaults
            .iter_mut()
            .find(|(candidate, _)| Some(*candidate) == action)
        {
            *control = Self::default().key_control(index);
        }
        let previous = self.keys.remove(name);
        let displaced = fallback
            .map(|default| self.unassign_saved_rows_on(name, default))
            .unwrap_or_default();
        let inserted_defaults = self.preserve_late_defaults(active_defaults);
        if self.controls().is_err() {
            for name in inserted_defaults.into_iter().flatten() {
                self.keys.remove(name);
            }
            self.keys.extend(displaced);
            if let Some(previous) = previous {
                self.keys.insert(name.to_owned(), previous);
            }
            return false;
        }
        true
    }

    /// Returns the displaced entries so a refused reset can restore them.
    fn unassign_saved_rows_on(
        &mut self,
        name: &str,
        control: PhysicalControl,
    ) -> Vec<(String, u16)> {
        let reset = row_id(name);
        let take_all = reset.is_some_and(|id| id.definition().yields_control());
        let displaced: Vec<_> = self
            .saved_rows_on(control)
            .filter(|(other, _)| {
                take_all
                    || reset == Some(BindingId::Drop)
                        && row_id(other) == Some(BindingId::SwapOffhand)
            })
            .map(|(name, code)| (name.clone(), code))
            .collect();
        for (name, _) in &displaced {
            self.keys.insert(name.clone(), UNBOUND_CONTROL);
        }
        displaced
    }

    /// Rebuilds and validates the gameplay bindings before handing them to the router.
    pub fn controls(&self) -> Result<ControlSettings, semantic_input::BindingError> {
        let original = ControlSettings::builtin();
        let mut bindings = original.bindings().to_vec();
        for action in LATE_DEFAULTS {
            if self.default_yields(action) {
                bindings.retain(|binding| binding.action != action);
            }
        }
        for index in (0..KEY_BINDINGS.len() + EXTRA_KEYS.len()).chain(
            (0..GAMEPAD_BINDINGS.len() + EXTRA_GAMEPAD.len()).map(|index| GAMEPAD_OFFSET + index),
        ) {
            let Some((name, Some(action), _)) = self.binding(index) else {
                continue;
            };
            let Some(code) = self.keys.get(name) else {
                continue;
            };
            let control = decode_control(*code);
            if control.is_none() && *code != UNBOUND_CONTROL {
                continue;
            }
            let mut replaced = false;
            bindings.retain_mut(|binding| {
                if !belongs_to_row(binding, index, Some(action)) {
                    return true;
                }
                let Some(control) = control else {
                    return false;
                };
                if replaced {
                    return false;
                }
                binding.chord.control = control;
                binding.chord.modifiers = decode_modifiers(*code);
                replaced = true;
                true
            });
            if !replaced && let Some(control) = control {
                bindings.push(ActionBinding {
                    action,
                    context: InputContext::Gameplay,
                    chord: InputChord {
                        control,
                        modifiers: decode_modifiers(*code),
                    },
                });
            }
        }
        for binding in &mut bindings {
            binding.chord.control = self.swap_gamepad_control(binding.chord.control);
        }
        ControlSettings::new(
            bindings,
            original.mouse_sensitivity,
            original.gamepad_look_sensitivity,
            original.touch_look_sensitivity,
            original.invert_mouse_y,
            original.invert_gamepad_y,
            original.gamepad_move_deadzone,
            original.gamepad_look_deadzone,
        )
    }
}

/// Matches only the gameplay bindings replaced by an edit of this device row.
fn belongs_to_row(binding: &ActionBinding, index: usize, action: Option<Action>) -> bool {
    binding.context == InputContext::Gameplay
        && Some(binding.action) == action
        && is_gamepad(binding.chord.control) == (index >= GAMEPAD_OFFSET)
        && !matches!(
            binding.chord.control,
            PhysicalControl::MouseAxis(_) | PhysicalControl::TouchControl(_)
        )
}

/// Yields the primary and alternate controls supplied by the input router.
fn default_controls(index: usize, action: Option<Action>) -> impl Iterator<Item = PhysicalControl> {
    ControlSettings::builtin()
        .bindings()
        .iter()
        .filter(move |binding| belongs_to_row(binding, index, action))
        .map(|binding| binding.chord.control)
}

/// Returns the common binding ID for either device's saved name.
fn row_id(name: &str) -> Option<BindingId> {
    BindingId::from_name(name.strip_prefix(GAMEPAD_KEY_PREFIX).unwrap_or(name))
}

/// Persisted names of the gamepad rows, [`GAMEPAD_KEY_PREFIX`] before each row's name, in row order.
fn gamepad_row_names() -> &'static [String] {
    static NAMES: std::sync::LazyLock<Box<[String]>> = std::sync::LazyLock::new(|| {
        GAMEPAD_BINDINGS
            .iter()
            .map(|(_, name)| *name)
            .chain(EXTRA_GAMEPAD.iter().map(|(name, _)| *name))
            .map(|name| format!("{GAMEPAD_KEY_PREFIX}{name}"))
            .collect()
    });
    &NAMES
}

impl SettingsOptions {
    /// Uses the most recently observed layout label, falling back to the physical name.
    pub fn key_name(&self, control: PhysicalControl) -> String {
        if let PhysicalControl::KeyboardUsage(usage) = control
            && let Some(label) = self.key_labels.get(&usage)
        {
            return label.clone();
        }
        key_name(control)
    }

    /// Records a printable layout character without changing any saved binding.
    pub fn set_key_label(&mut self, usage: u16, text: &str) {
        if !matches!(usage, 0x04..=0x27 | 0x2d..=0x38 | 0x64) {
            return;
        }
        let mut chars = text.chars();
        let Some(character) = chars.next() else {
            return;
        };
        if chars.next().is_some() || character.is_control() || character.is_whitespace() {
            return;
        }
        self.key_labels.insert(usage, text.to_uppercase());
    }
}

/// Displays a physical keyboard, mouse or gamepad control without a layout label.
pub fn key_name(control: PhysicalControl) -> String {
    match control {
        PhysicalControl::KeyboardUsage(code @ 0x04..=0x1d) => {
            char::from(b'A' + (code - 4) as u8).to_string()
        }
        PhysicalControl::KeyboardUsage(code @ 0x1e..=0x26) => (code - 0x1d).to_string(),
        PhysicalControl::KeyboardUsage(0x27) => "0".to_owned(),
        PhysicalControl::KeyboardUsage(0x2b) => "Tab".to_owned(),
        PhysicalControl::KeyboardUsage(0x2c) => "Space".to_owned(),
        PhysicalControl::KeyboardUsage(0xe0) => "Left Control".to_owned(),
        PhysicalControl::KeyboardUsage(0xe1) => "Left Shift".to_owned(),
        PhysicalControl::KeyboardUsage(code @ 0x3a..=0x45) => format!("F{}", code - 0x39),
        PhysicalControl::KeyboardUsage(0x39) => "Caps Lock".to_owned(),
        PhysicalControl::KeyboardUsage(0x46) => "Print Screen".to_owned(),
        PhysicalControl::KeyboardUsage(0x47) => "Scroll Lock".to_owned(),
        PhysicalControl::KeyboardUsage(0x48) => "Pause".to_owned(),
        PhysicalControl::KeyboardUsage(0x53) => "Num Lock".to_owned(),
        PhysicalControl::KeyboardUsage(0x54) => "Numpad /".to_owned(),
        PhysicalControl::KeyboardUsage(0x55) => "Numpad *".to_owned(),
        PhysicalControl::KeyboardUsage(0x56) => "Numpad -".to_owned(),
        PhysicalControl::KeyboardUsage(0x57) => "Numpad +".to_owned(),
        PhysicalControl::KeyboardUsage(0x58) => "Numpad Enter".to_owned(),
        PhysicalControl::KeyboardUsage(0x62) => "Numpad 0".to_owned(),
        PhysicalControl::KeyboardUsage(0x63) => "Numpad .".to_owned(),
        PhysicalControl::KeyboardUsage(0x64) => "Intl Backslash".to_owned(),
        PhysicalControl::KeyboardUsage(0x65) => "Context Menu".to_owned(),
        PhysicalControl::KeyboardUsage(0x67) => "Numpad =".to_owned(),
        PhysicalControl::KeyboardUsage(0x85) => "Numpad ,".to_owned(),
        PhysicalControl::KeyboardUsage(code @ 0x59..=0x61) => format!("Numpad {}", code - 0x58),
        PhysicalControl::KeyboardUsage(code @ 0x68..=0x73) => format!("F{}", code - 0x5b),
        PhysicalControl::MouseButton(button) => format!("Mouse {button}"),
        PhysicalControl::KeyboardUsage(code) => format!("Key {code:02X}"),
        PhysicalControl::GamepadButton(0) => "A".to_owned(),
        PhysicalControl::GamepadButton(1) => "B".to_owned(),
        PhysicalControl::GamepadButton(2) => "Y".to_owned(),
        PhysicalControl::GamepadButton(3) => "X".to_owned(),
        PhysicalControl::GamepadButton(4) => "LB".to_owned(),
        PhysicalControl::GamepadButton(5) => "RB".to_owned(),
        PhysicalControl::GamepadButton(8) => "LS".to_owned(),
        PhysicalControl::GamepadButton(9) => "RS".to_owned(),
        PhysicalControl::GamepadButton(11) => "D-pad Up".to_owned(),
        PhysicalControl::GamepadButton(12) => "D-pad Down".to_owned(),
        PhysicalControl::GamepadButton(13) => "D-pad Left".to_owned(),
        PhysicalControl::GamepadButton(14) => "D-pad Right".to_owned(),
        PhysicalControl::GamepadAxis { axis: 4, .. } => "LT".to_owned(),
        PhysicalControl::GamepadAxis { axis: 5, .. } => "RT".to_owned(),
        _ => String::new(),
    }
}

#[cfg(test)]
#[path = "overlay_binding_tests.rs"]
mod overlay_binding_tests;

#[cfg(test)]
#[path = "unbound_tests.rs"]
mod unbound_tests;

#[cfg(test)]
mod tests;
