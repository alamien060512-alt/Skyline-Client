//! Remapping, resetting and naming the controls of settings rows.

use super::*;

#[test]
fn shared_defaults_and_row_names_match_their_sources() {
    assert_eq!(ControlSettings::builtin(), &ControlSettings::default());
    for (index, (_, name)) in GAMEPAD_BINDINGS.iter().enumerate() {
        assert_eq!(gamepad_row_names()[index], format!("gamepad:{name}"));
    }
    for (index, (name, _)) in EXTRA_GAMEPAD.iter().enumerate() {
        assert_eq!(
            gamepad_row_names()[GAMEPAD_BINDINGS.len() + index],
            format!("gamepad:{name}")
        );
    }
    assert_eq!(
        gamepad_row_names().len(),
        GAMEPAD_BINDINGS.len() + EXTRA_GAMEPAD.len()
    );
}

/// Bindings resolve from the saved settings on every read, so an edit applies the next frame.
#[test]
fn remaps_and_unbinds_resolve_on_the_next_read() {
    let mut settings = SettingsOptions::default();
    let pad = BindingId::PickItem.row(true).unwrap();
    let key = BindingId::PickItem.row(false).unwrap();
    assert!(settings.remap(pad, PhysicalControl::GamepadButton(9)));
    assert_eq!(
        settings.key_control(pad),
        Some(PhysicalControl::GamepadButton(9))
    );
    assert!(settings.remap(key, PhysicalControl::KeyboardUsage(0x15)));
    assert_eq!(
        settings.named_key_control(BindingId::PickItem),
        Some(PhysicalControl::KeyboardUsage(0x15))
    );
    assert!(settings.unbind_key(key));
    assert_eq!(settings.named_key_control(BindingId::PickItem), None);
    assert!(settings.reset_key(key));
    assert_eq!(
        settings.named_key_control(BindingId::PickItem),
        SettingsOptions::default().named_key_control(BindingId::PickItem)
    );
}

/// Taking Menu Cancel's control unassigns it, and it stays unassigned after the action moves on.
#[test]
fn remapping_an_action_onto_menu_cancel_unassigns_it() {
    let mut settings = SettingsOptions::default();
    let hotbar = BindingId::Hotbar4.row(false).unwrap();
    let back = settings.named_key_control(BindingId::MenuCancel).unwrap();
    assert!(settings.remap(hotbar, back));
    assert_eq!(settings.key_control(hotbar), Some(back));
    assert_eq!(settings.named_key_control(BindingId::MenuCancel), None);
    assert!(settings.remap(hotbar, PhysicalControl::KeyboardUsage(0x15)));
    assert_eq!(settings.named_key_control(BindingId::MenuCancel), None);
}

/// Menu Cancel's own control and other buttons leave the row bound.
#[test]
fn other_remaps_keep_menu_cancel() {
    let mut settings = SettingsOptions::default();
    let back = settings.named_key_control(BindingId::MenuCancel).unwrap();
    let hotbar = BindingId::Hotbar4.row(false).unwrap();
    assert!(settings.remap(hotbar, PhysicalControl::KeyboardUsage(0x15)));
    assert_eq!(
        settings.named_key_control(BindingId::MenuCancel),
        Some(back)
    );
    let cancel = BindingId::MenuCancel.row(false).unwrap();
    assert!(settings.remap(cancel, back));
    assert_eq!(
        settings.named_key_control(BindingId::MenuCancel),
        Some(back)
    );
}

/// A layout saved before Menu Cancel existed keeps its action on the button.
#[test]
fn saved_action_on_menu_cancels_default_keeps_the_button() {
    let back = SettingsOptions::default()
        .named_key_control(BindingId::MenuCancel)
        .unwrap();
    let mut settings = SettingsOptions::default();
    settings.keys.insert(
        BindingId::Hotbar4.name().to_owned(),
        encode_control(back).unwrap(),
    );
    assert_eq!(settings.named_key_control(BindingId::MenuCancel), None);
    assert_eq!(settings.named_key_control(BindingId::Hotbar4), Some(back));
}

/// Resetting Menu Cancel restores its button over the action holding it, across a reload.
#[test]
fn resetting_menu_cancel_takes_its_default_back_from_another_action() {
    let mut settings = SettingsOptions::default();
    let hotbar = BindingId::Hotbar4.row(false).unwrap();
    let cancel = BindingId::MenuCancel.row(false).unwrap();
    let back = settings.named_key_control(BindingId::MenuCancel).unwrap();
    assert!(settings.remap(hotbar, back));
    assert!(settings.reset_key(cancel));
    assert_eq!(
        settings.named_key_control(BindingId::MenuCancel),
        Some(back)
    );
    assert_eq!(settings.key_control(hotbar), None);
    let loaded = SettingsOptions::decode(&serde_json::to_vec(&settings).unwrap()).unwrap();
    assert_eq!(loaded.named_key_control(BindingId::MenuCancel), Some(back));
    assert_eq!(loaded.key_control(hotbar), None);
    assert!(loaded.stored_bindings_valid());
}

/// The off-hand swap takes vanilla's F and controller X without colliding with another row.
#[test]
fn offhand_swap_defaults_to_unshared_controls() {
    let settings = SettingsOptions::default();
    for (gamepad, control) in [
        (false, PhysicalControl::KeyboardUsage(0x09)),
        (true, PhysicalControl::GamepadButton(3)),
    ] {
        let swap = BindingId::SwapOffhand.row(gamepad).unwrap();
        assert_eq!(settings.key_control(swap), Some(control));
        let holders: Vec<_> = BINDINGS
            .iter()
            .filter_map(|binding| binding.id.row(gamepad))
            .filter(|row| settings.key_control(*row) == Some(control))
            .collect();
        assert_eq!(holders, [swap]);
    }
}

/// A saved action keeps the swap's control on its own device only.
#[test]
fn saved_action_on_the_offhand_swaps_default_keeps_the_control() {
    for gamepad in [false, true] {
        let swap = BindingId::SwapOffhand.row(gamepad).unwrap();
        let other = BindingId::SwapOffhand.row(!gamepad).unwrap();
        let inventory = BindingId::Inventory.row(gamepad).unwrap();
        let defaults = SettingsOptions::default();
        let control = defaults.key_control(swap).unwrap();
        let mut settings = SettingsOptions::default();
        assert!(settings.remap(inventory, control));
        let name = BindingId::SwapOffhand.name();
        settings.keys.remove(name);
        settings.keys.remove(&format!("{GAMEPAD_KEY_PREFIX}{name}"));
        let loaded = SettingsOptions::decode(&serde_json::to_vec(&settings).unwrap()).unwrap();
        assert_eq!(loaded.key_control(inventory), Some(control));
        assert_eq!(loaded.key_control(swap), None);
        assert_eq!(loaded.key_control(other), defaults.key_control(other));
    }
}

/// Remapping onto the swap's control unassigns it, and its reset takes the control back.
#[test]
fn remap_and_reset_move_the_offhand_swaps_control_on_each_device() {
    for gamepad in [false, true] {
        let mut settings = SettingsOptions::default();
        let swap = BindingId::SwapOffhand.row(gamepad).unwrap();
        let inventory = BindingId::Inventory.row(gamepad).unwrap();
        let control = settings.key_control(swap).unwrap();
        assert!(settings.remap(inventory, control));
        assert_eq!(settings.key_control(swap), None);
        assert!(settings.reset_key(swap));
        let loaded = SettingsOptions::decode(&serde_json::to_vec(&settings).unwrap()).unwrap();
        assert_eq!(loaded.key_control(swap), Some(control));
        assert_eq!(loaded.key_control(inventory), None);
        assert!(loaded.stored_bindings_valid());
    }
}

#[test]
fn swap_displaces_drop_until_drop_takes_its_control_back() {
    for gamepad in [false, true] {
        let swap = BindingId::SwapOffhand.row(gamepad).unwrap();
        let drop = BindingId::Drop.row(gamepad).unwrap();
        let other = BindingId::Drop.row(!gamepad).unwrap();
        let mut settings = SettingsOptions::default();
        let control = settings.key_control(drop).unwrap();
        let untouched = settings.key_control(other);
        assert!(settings.remap(swap, control));
        let mut loaded = SettingsOptions::decode(&serde_json::to_vec(&settings).unwrap()).unwrap();
        assert_eq!(loaded.key_control(swap), Some(control));
        assert_eq!(loaded.key_control(drop), None);
        assert_eq!(loaded.key_control(other), untouched);
        assert!(loaded.reset_key(swap));
        assert_eq!(loaded.key_control(drop), None);
        assert!(loaded.remap(swap, control));
        assert!(loaded.reset_key(drop));
        assert_eq!(loaded.key_control(drop), Some(control));
        assert_eq!(loaded.key_control(swap), None);
    }
}

#[test]
fn saved_duplicate_drop_and_swap_bindings_only_swap() {
    let mut settings = SettingsOptions::default();
    let mouse = PhysicalControl::MouseButton(5);
    for id in [BindingId::Drop, BindingId::SwapOffhand] {
        settings
            .keys
            .insert(id.name().into(), encode_control(mouse).unwrap());
    }
    let mut loaded = SettingsOptions::decode(&serde_json::to_vec(&settings).unwrap()).unwrap();
    assert_eq!(
        loaded.named_key_control(BindingId::SwapOffhand),
        Some(mouse)
    );
    assert_eq!(loaded.named_key_control(BindingId::Drop), None);
    assert!(loaded.remap(BindingId::Drop.row(false).unwrap(), mouse));
    assert_eq!(loaded.named_key_control(BindingId::Drop), Some(mouse));
    assert_eq!(loaded.named_key_control(BindingId::SwapOffhand), None);
}

/// Resetting another action leaves a Menu Cancel the player already gave up unassigned.
#[test]
fn resetting_an_action_keeps_menu_cancel_unassigned() {
    let mut settings = SettingsOptions::default();
    let hotbar = BindingId::Hotbar4.row(false).unwrap();
    let back = settings.named_key_control(BindingId::MenuCancel).unwrap();
    assert!(settings.remap(hotbar, back));
    assert!(settings.reset_key(hotbar));
    assert_eq!(settings.named_key_control(BindingId::MenuCancel), None);
}

#[test]
fn controller_pick_remap_creates_a_semantic_binding() {
    let mut settings = SettingsOptions::default();
    let row = BindingId::PickItem.row(true).unwrap();
    for button in [9, 14] {
        assert!(settings.remap(row, PhysicalControl::GamepadButton(button)));
        let controls = settings.controls().unwrap();
        let picks: Vec<_> = controls
            .bindings()
            .iter()
            .filter(|binding| {
                binding.context == InputContext::Gameplay
                    && binding.action == Action::PickItem
                    && is_gamepad(binding.chord.control)
            })
            .collect();
        assert_eq!(picks.len(), 1);
        assert_eq!(
            picks[0].chord.control,
            PhysicalControl::GamepadButton(button)
        );
        assert!(controls.bindings().iter().any(|binding| {
            binding.action == Action::PickItem
                && binding.chord.control == PhysicalControl::MouseButton(3)
        }));
        let mut router = semantic_input::SemanticInputRouter::default();
        router.replace_bindings(controls).unwrap();
        for (index, pressed) in [false, true, true, false, true].into_iter().enumerate() {
            let activity_sequence = index as u64 + 1;
            router
                .route(semantic_input::DeviceFrame {
                    keyboard_mouse: Some(semantic_input::KeyboardMouseFrame {
                        activity_sequence: 1,
                        ..Default::default()
                    }),
                    desktop_events: Some(Default::default()),
                    controllers: vec![semantic_input::ControllerFrame {
                        device_id: 1,
                        activity_sequence,
                        buttons: if pressed { vec![button] } else { vec![] },
                        ..Default::default()
                    }],
                    ..Default::default()
                })
                .unwrap();
            let snapshot = router.finalize().unwrap();
            let phase = snapshot.phases[Action::PickItem as usize];
            assert_eq!(phase.pressed, pressed && index != 2);
            assert!(!phase.held);
            if pressed {
                assert_eq!(snapshot.input_mode, semantic_input::InputMode::GamePad);
                assert!(snapshot.ordered.is_none());
            }
        }
    }
    assert!(settings.reset_key(row));
    assert!(
        !settings
            .controls()
            .unwrap()
            .bindings()
            .iter()
            .any(|binding| {
                binding.action == Action::PickItem && is_gamepad(binding.chord.control)
            })
    );
}

#[test]
fn fake_azerty_layout_labels_preserve_saved_bindings() {
    let mut settings = SettingsOptions::default();
    let row = KEY_BINDINGS
        .iter()
        .position(|(action, _)| *action == semantic_input::Action::Hotbar1)
        .unwrap();
    assert!(settings.remap(row, PhysicalControl::KeyboardUsage(0x14)));
    let saved = serde_json::to_value(&settings).unwrap();
    for (usage, character, expected) in [
        (0x14, "a", "A"),
        (0x04, "q", "Q"),
        (0x1a, "z", "Z"),
        (0x1d, "w", "W"),
        (0x1f, "é", "É"),
        (0x1e, "&", "&"),
        (0x33, "m", "M"),
    ] {
        settings.set_key_label(usage, character);
        assert_eq!(
            settings.key_name(PhysicalControl::KeyboardUsage(usage)),
            expected
        );
    }
    assert_eq!(serde_json::to_value(&settings).unwrap(), saved);
    let loaded: SettingsOptions = serde_json::from_value(saved).unwrap();
    assert_eq!(loaded.key_control(row), settings.key_control(row));
    assert_eq!(loaded.controls().unwrap(), settings.controls().unwrap());
    assert_eq!(loaded.key_name(PhysicalControl::KeyboardUsage(0x14)), "Q");
}

#[test]
fn layout_labels_update_and_leave_named_controls_unchanged() {
    let mut settings = SettingsOptions::default();
    let q = PhysicalControl::KeyboardUsage(0x14);
    assert_eq!(settings.key_name(q), "Q");
    settings.set_key_label(0x14, "a");
    assert_eq!(settings.key_name(q), "A");
    settings.set_key_label(0x14, "q");
    assert_eq!(settings.key_name(q), "Q");
    for text in ["", "\n", " ", "ab"] {
        settings.set_key_label(0x14, text);
        assert_eq!(settings.key_name(q), "Q");
    }
    for (usage, text, expected) in [
        (0x2c, " ", "Space"),
        (0x59, "1", "Numpad 1"),
        (0xe1, "a", "Left Shift"),
    ] {
        settings.set_key_label(usage, text);
        assert_eq!(
            settings.key_name(PhysicalControl::KeyboardUsage(usage)),
            expected
        );
    }
    assert_eq!(
        settings.key_name(PhysicalControl::MouseButton(1)),
        "Mouse 1"
    );
    assert_eq!(
        settings.key_name(PhysicalControl::KeyboardUsage(0xff)),
        "Key FF"
    );
}

#[test]
fn additional_keyboard_usages_have_readable_names() {
    for (usage, expected) in [
        (0x2b, "Tab"),
        (0x39, "Caps Lock"),
        (0x46, "Print Screen"),
        (0x47, "Scroll Lock"),
        (0x48, "Pause"),
        (0x53, "Num Lock"),
        (0x54, "Numpad /"),
        (0x55, "Numpad *"),
        (0x56, "Numpad -"),
        (0x57, "Numpad +"),
        (0x58, "Numpad Enter"),
        (0x59, "Numpad 1"),
        (0x5a, "Numpad 2"),
        (0x5b, "Numpad 3"),
        (0x5c, "Numpad 4"),
        (0x5d, "Numpad 5"),
        (0x5e, "Numpad 6"),
        (0x5f, "Numpad 7"),
        (0x60, "Numpad 8"),
        (0x61, "Numpad 9"),
        (0x62, "Numpad 0"),
        (0x63, "Numpad ."),
        (0x64, "Intl Backslash"),
        (0x65, "Context Menu"),
        (0x67, "Numpad ="),
        (0x68, "F13"),
        (0x69, "F14"),
        (0x6a, "F15"),
        (0x6b, "F16"),
        (0x6c, "F17"),
        (0x6d, "F18"),
        (0x6e, "F19"),
        (0x6f, "F20"),
        (0x70, "F21"),
        (0x71, "F22"),
        (0x72, "F23"),
        (0x73, "F24"),
        (0x85, "Numpad ,"),
    ] {
        assert_eq!(key_name(PhysicalControl::KeyboardUsage(usage)), expected);
    }
}
