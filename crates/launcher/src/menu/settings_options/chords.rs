//! Keyboard and mouse rows that need held modifier keys, and rows that share a control.

use super::{
    SettingsOptions,
    bindings::{EXTRA_KEYS, KEY_BINDINGS},
    control_bindings::{GAMEPAD_OFFSET, decode_control, encode_control, is_gamepad},
};
use semantic_input::{InputChord, ModifierChord, PhysicalControl};

/// The bits of a saved keyboard or mouse code that name a held modifier key.
const SHIFT: u16 = 0x1000;
const CONTROL: u16 = 0x2000;
const ALT: u16 = 0x4000;
const SUPER: u16 = 0x8000;
pub(super) const MODIFIER_BITS: u16 = SHIFT | CONTROL | ALT | SUPER;

/// The modifiers a saved code needs held besides its control.
pub(super) fn decode_modifiers(code: u16) -> ModifierChord {
    ModifierChord {
        shift: code & SHIFT != 0,
        control: code & CONTROL != 0,
        alt: code & ALT != 0,
        super_key: code & SUPER != 0,
    }
}

/// The saved code of `chord`; gamepad controls take no modifiers.
pub(super) fn encode_chord(chord: InputChord) -> Option<u16> {
    let ModifierChord {
        shift,
        control,
        alt,
        super_key,
    } = chord.modifiers;
    let bits = [
        (shift, SHIFT),
        (control, CONTROL),
        (alt, ALT),
        (super_key, SUPER),
    ]
    .into_iter()
    .filter(|(held, _)| *held)
    .fold(0, |bits, (_, bit)| bits | bit);
    (bits == 0 || !is_gamepad(chord.control))
        .then(|| encode_control(chord.control))?
        .map(|code| code | bits)
}

/// The modifier a key stands for while another key is pressed with it.
pub fn modifier_of(control: PhysicalControl) -> Option<ModifierChord> {
    let PhysicalControl::KeyboardUsage(usage @ 0xe0..=0xe7) = control else {
        return None;
    };
    Some(ModifierChord {
        control: usage % 4 == 0,
        shift: usage % 4 == 1,
        alt: usage % 4 == 2,
        super_key: usage % 4 == 3,
    })
}

impl SettingsOptions {
    /// Whether this row's action honours modifiers: only the gameplay router matches them.
    pub fn row_takes_modifiers(&self, index: usize) -> bool {
        index < GAMEPAD_OFFSET
            && self
                .binding(index)
                .is_some_and(|(_, action, _)| action.is_some())
    }

    /// The modifiers saved with row `index`'s control.
    pub(super) fn row_modifiers(&self, index: usize) -> ModifierChord {
        self.binding(index)
            .and_then(|(name, _, _)| self.keys.get(name))
            .filter(|code| decode_control(**code).is_some())
            .map(|code| decode_modifiers(*code))
            .unwrap_or_default()
    }

    /// Everything that must be held for this row's action.
    pub fn key_chord(&self, index: usize) -> Option<InputChord> {
        Some(InputChord {
            control: self.key_control(index)?,
            modifiers: self.row_modifiers(index),
        })
    }

    /// The row's control with its modifiers, such as `Ctrl + R`.
    pub fn chord_name(&self, chord: InputChord) -> String {
        let ModifierChord {
            shift,
            control,
            alt,
            super_key,
        } = chord.modifiers;
        let mut name = String::new();
        for (held, label) in [
            (control, "Ctrl + "),
            (alt, "Alt + "),
            (shift, "Shift + "),
            (super_key, "Super + "),
        ] {
            if held {
                name.push_str(label);
            }
        }
        name + &self.key_name(chord.control)
    }

    /// Names of the keyboard and mouse rows that act on the same press as row `index`. Rows
    /// that share by default are left out until the player changes one of them.
    pub fn rows_sharing_chord(&self, index: usize) -> Vec<&'static str> {
        if index >= GAMEPAD_OFFSET {
            return Vec::new();
        }
        let Some(chord) = self.key_chord(index) else {
            return Vec::new();
        };
        let modified = self.key_modified(index);
        (0..KEY_BINDINGS.len() + EXTRA_KEYS.len())
            .filter(|other| {
                *other != index
                    && self.key_chord(*other) == Some(chord)
                    && (modified || self.key_modified(*other))
            })
            .filter_map(|other| Some(self.binding(other)?.0))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menu::settings_options::BindingId;
    use semantic_input::Action;

    const R: PhysicalControl = PhysicalControl::KeyboardUsage(0x15);
    const CTRL: ModifierChord = ModifierChord {
        shift: false,
        control: true,
        alt: false,
        super_key: false,
    };

    fn row(action: Action) -> usize {
        BindingId::from_action(action).unwrap().row(false).unwrap()
    }

    #[test]
    fn a_combination_survives_saving_and_reaches_the_router() {
        let mut settings = SettingsOptions::default();
        let jump = row(Action::Jump);
        let chord = InputChord {
            control: R,
            modifiers: CTRL,
        };
        assert!(settings.remap_chord(jump, chord));
        let loaded = SettingsOptions::decode(&serde_json::to_vec(&settings).unwrap()).unwrap();
        assert_eq!(loaded.key_chord(jump), Some(chord));
        assert_eq!(loaded.chord_name(chord), "Ctrl + R");
        assert!(
            loaded
                .controls()
                .unwrap()
                .bindings()
                .iter()
                .any(|binding| binding.action == Action::Jump && binding.chord == chord)
        );
        assert!(settings.remap(jump, R));
        assert_eq!(
            settings.key_chord(jump).unwrap().modifiers,
            Default::default()
        );
    }

    #[test]
    fn menu_and_gamepad_rows_take_no_modifiers() {
        let mut settings = SettingsOptions::default();
        let menu = BindingId::MenuCancel.row(false).unwrap();
        let chord = InputChord {
            control: R,
            modifiers: CTRL,
        };
        assert!(!settings.remap_chord(menu, chord));
        let pad = InputChord {
            control: PhysicalControl::GamepadButton(1),
            modifiers: CTRL,
        };
        assert!(!settings.remap_chord(GAMEPAD_OFFSET, pad));
        assert_eq!(settings, SettingsOptions::default());
    }

    #[test]
    fn rows_share_one_control_and_name_each_other() {
        // F13, which nothing uses by default.
        const FREE: PhysicalControl = PhysicalControl::KeyboardUsage(0x68);
        let mut settings = SettingsOptions::default();
        let rows = 0..KEY_BINDINGS.len() + EXTRA_KEYS.len();
        for index in rows {
            assert!(settings.rows_sharing_chord(index).is_empty(), "row {index}");
        }
        let (jump, sneak) = (row(Action::Jump), row(Action::Sneak));
        assert!(settings.remap(jump, FREE) && settings.remap(sneak, FREE));
        assert_eq!(
            settings.key_control(jump),
            Some(FREE),
            "neither row is unbound"
        );
        assert_eq!(settings.rows_sharing_chord(jump), [BindingId::Sneak.name()]);
        assert_eq!(settings.rows_sharing_chord(sneak), [BindingId::Jump.name()]);
        let held = InputChord {
            control: FREE,
            modifiers: CTRL,
        };
        assert!(settings.remap_chord(sneak, held));
        assert!(settings.rows_sharing_chord(jump).is_empty());
    }
}
