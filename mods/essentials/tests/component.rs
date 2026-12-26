//! The built component running in the client's own mod host.

use mod_host::{
    CallbackBudget, ControlFrame, FRAME_FUEL, GameplaySnapshot, GameplayVector3, HudTextMeasure,
    ModGrants, ModHost, ObservedChatMessage, PlayerStateEffect, PlayerStateItem, PlayerStateSlot,
    PlayerStateSnapshot, SidebarRow, SidebarSnapshot, WorldObservation,
};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, OnceLock};
use ui::mod_hud::HudViewport;
use ui::mod_panel::{Control, LabelFont, SurfaceValue};

/// Most of one frame's fuel an ordinary frame may take; the host stops the mod at all of it.
const FRAME_TARGET: u64 = FRAME_FUEL * 3 / 4;

/// Builds the component once per process, sharing its target with other test processes.
fn component() -> &'static [u8] {
    static COMPONENT: OnceLock<Vec<u8>> = OnceLock::new();
    COMPONENT.get_or_init(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("essentials");
        std::fs::create_dir_all(&target).unwrap();
        let lock = std::fs::File::create(target.join("build.lock")).unwrap();
        lock.lock().unwrap();
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let output = Command::new(cargo)
            .current_dir(root)
            .args(["build", "--locked", "--release", "--target"])
            .args(["wasm32-unknown-unknown", "-p", "essentials-mod"])
            .arg("--target-dir")
            .arg(&target)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "building the mod failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let module = target.join("wasm32-unknown-unknown/release/essentials_mod.wasm");
        wit_component::ComponentEncoder::default()
            .module(&std::fs::read(module).unwrap())
            .unwrap()
            .validate(true)
            .encode()
            .unwrap()
    })
}

struct Monospace;
impl HudTextMeasure for Monospace {
    fn width(&self, text: &str, _: LabelFont) -> Option<f32> {
        Some(text.chars().count() as f32 * 6.0)
    }
}

/// A loaded client: the host, and the most fuel one frame has taken.
struct Client {
    host: ModHost,
    dir: tempfile::TempDir,
    budget: CallbackBudget,
    peak: u64,
    frame: u64,
    /// Gives every widget something to show that keeps changing.
    busy: bool,
    chat: Vec<ObservedChatMessage>,
    yaw: f32,
}

impl Client {
    fn new() -> Self {
        Self::in_dir(tempfile::tempdir().unwrap())
    }

    fn in_dir(dir: tempfile::TempDir) -> Self {
        let path = dir.path().join("essentials.wasm");
        std::fs::write(&path, component()).unwrap();
        let grants: ModGrants = serde_json::from_str(include_str!("../grants.json")).unwrap();
        let mut host = ModHost::load_with_grants(&path, grants).unwrap();
        host.activate_settings(None);
        host.set_text_measure(Some(Arc::new(Monospace)));
        host.observe_hud(
            Some(HudViewport {
                width: 640.0,
                height: 360.0,
                scale: 2.0,
            }),
            Default::default(),
        );
        Self {
            host,
            dir,
            budget: CallbackBudget::new(0),
            peak: 0,
            frame: 0,
            busy: false,
            chat: Vec::new(),
            yaw: 0.0,
        }
    }

    /// Runs one 60 Hz frame with `edit` applied to its input.
    fn frame(&mut self, edit: impl FnOnce(&mut ControlFrame)) {
        let mut controls = mod_host::empty_controls();
        controls.seconds = 1.0 / 60.0;
        controls.focused = true;
        controls.panel_open = self.host.panel_open();
        controls.gameplay = !controls.panel_open;
        edit(&mut controls);
        self.host
            .observe_presentation(
                Some(WorldObservation {
                    session: 1,
                    world: "play.example.net:19132".into(),
                    dimension: 0,
                    position: (10.5, 64.0, -3.5),
                    alive: true,
                    runtime_id: 1,
                }),
                Some(144.0 + if self.busy { self.frame % 10 } else { 0 } as f32),
                self.busy.then(|| sidebar(self.frame)),
                self.chat.clone(),
            )
            .unwrap();
        self.frame += 1;
        let gameplay = controls.gameplay.then_some(GameplaySnapshot {
            session: 1,
            dimension: 0,
            eye: GameplayVector3 {
                x: 10.5,
                y: 65.62,
                z: -3.5,
            },
            yaw: self.yaw,
            pitch: 0.0,
            attack_held: false,
            frame_seconds: controls.seconds,
        });
        self.budget.reset(2 * FRAME_FUEL);
        self.host
            .set_frame_authority(self.budget.clone(), false, false);
        self.host
            .frame_with_player_state(
                false,
                gameplay,
                Some(player(self.busy, self.frame)),
                controls,
            )
            .unwrap();
        assert!(!self.host.is_recovering(), "a frame ran out of fuel");
        self.peak = self.peak.max(2 * FRAME_FUEL - self.budget.remaining());
    }

    fn frames(&mut self, count: usize) {
        for _ in 0..count {
            self.frame(|_| {});
        }
    }

    fn press(&mut self, key: &str) {
        self.frame(|controls| controls.keys_pressed.push(key.into()));
    }

    /// Turns modules on through the menu.
    fn enable(&mut self, names: &[&str]) {
        self.press("ShiftRight");
        for name in names {
            self.click(name, 1.0);
        }
        self.press("ShiftRight");
    }

    /// Presses the panel control labelled `label`.
    fn click(&mut self, label: &str, value: f32) {
        let id = self
            .host
            .panel()
            .unwrap()
            .controls
            .iter()
            .find(|control| control.label() == label)
            .unwrap_or_else(|| panic!("no control {label}"))
            .id()
            .to_owned();
        self.frame(|controls| {
            controls.events.push(mod_host::ControlEvent { id, value });
        });
    }

    fn hud(&self, name: &str) -> Option<SurfaceValue> {
        self.host.hud_surface()?.0.bindings.get(name).cloned()
    }

    fn hud_text(&self, name: &str) -> String {
        match self.hud(name) {
            Some(SurfaceValue::Text(text)) => text,
            other => panic!("{name}: {other:?}"),
        }
    }
}

/// A full sidebar whose scores change.
fn sidebar(frame: u64) -> SidebarSnapshot {
    SidebarSnapshot {
        title: "Skirmish".into(),
        rows: (0..15)
            .map(|row| SidebarRow {
                label: format!("Player number {row}"),
                score: (frame / 10) as i32 + row,
            })
            .collect(),
    }
}

/// A diamond helmet and an otherwise empty inventory; while `busy`, ten running effects.
fn player(busy: bool, frame: u64) -> PlayerStateSnapshot {
    let empty = || PlayerStateSlot {
        known: true,
        item: None,
    };
    let mut armor: Vec<_> = (0..4).map(|_| empty()).collect();
    armor[0].item = Some(PlayerStateItem {
        identifier: Some("minecraft:diamond_helmet".into()),
        network_id: 5,
        metadata: 0,
        count: 1,
        block: false,
        damage: Some(63),
        max_durability: Some(363),
    });
    PlayerStateSnapshot {
        session: 1,
        dimension: 0,
        selected_slot: Some(0),
        inventory: (0..36).map(|_| empty()).collect(),
        armor,
        offhand: empty(),
        effects: (1..=if busy { 10 } else { 0 })
            .map(|effect_id| PlayerStateEffect {
                effect_id,
                amplifier: 1,
                remaining_ticks: Some(6_000 - frame / 3),
                ambient: false,
                particles: true,
            })
            .collect(),
    }
}

#[test]
fn widgets_show_what_the_client_reports_within_the_frame_budget() {
    let mut client = Client::new();
    client.frames(120);
    assert_eq!(client.hud_text("#fps_0"), "144 FPS");
    assert_eq!(client.hud_text("#coordinates_0"), "XYZ 10 64 -4");
    assert_eq!(client.hud_text("#gear_0_text"), "300");
    assert_eq!(client.hud("#ping_on"), Some(SurfaceValue::Bool(false)));
    assert!(
        client
            .host
            .hidden_hud_elements()
            .contains(ui::mod_hud::VanillaElement::Position)
    );
    assert!(client.peak < FRAME_TARGET, "{}", client.peak);
}

#[test]
fn right_shift_opens_the_menu_and_its_switches_act_and_persist() {
    let mut client = Client::new();
    client.frames(4);
    assert!(
        client
            .host
            .reserved_keys()
            .iter()
            .any(|key| key == "ShiftRight")
    );
    client.press("ShiftRight");
    assert!(client.host.panel_open());
    client.click("Fullbright", 1.0);
    client.click("Weather Changer", 1.0);
    client.click("Zoom", 1.0);
    assert!(client.host.fullbright());
    assert_eq!(client.host.weather_override(), Some([0.0, 0.0]));
    client.press("ShiftRight");
    assert!(!client.host.panel_open());
    assert!(client.peak < FRAME_TARGET, "{}", client.peak);

    let saved = client.host.settings_snapshot().unwrap().to_owned();
    for id in ["fullbright", "weather", "zoom"] {
        assert!(saved.contains(id), "{saved}");
    }
    for _ in 0..60 {
        client.frame(|controls| controls.keys_held.push("KeyC".into()));
    }
    assert_eq!(client.host.camera_view_scale(), Some([0.25, 0.25]));
    client.frames(60);
    assert_eq!(client.host.camera_view_scale(), None);
    drop(client.dir);
}

#[test]
fn the_editor_drags_widgets_and_keeps_the_hud_drawn() {
    let mut client = Client::new();
    client.frames(20);
    client.press("ShiftRight");
    let edit = |control: &Control| matches!(control, Control::Button { .. });
    assert!(client.host.panel().unwrap().controls.iter().any(edit));
    let bindings = |client: &Client| client.host.panel().unwrap().surface.bindings.clone();
    // "Edit HUD" is the first control after the tabs and the search box.
    client.frame(|controls| {
        controls.events.push(mod_host::ControlEvent {
            id: "c8".into(),
            value: 1.0,
        });
    });
    assert_eq!(bindings(&client)["#editor_on"], SurfaceValue::Bool(true));
    assert!(client.host.panel().unwrap().show_gameplay_hud);
    client.frame(|_| {});
    assert_eq!(client.hud("#ping_on"), Some(SurfaceValue::Bool(false)));
    let before = client.hud("#fps_at").unwrap();
    client.frame(|controls| {
        controls.pointer = Some((8.0, 8.0));
        controls.keys_pressed.push("MouseLeft".into());
        controls.keys_held.push("MouseLeft".into());
    });
    client.frame(|controls| {
        controls.pointer = Some((208.0, 158.0));
        controls.keys_held.push("MouseLeft".into());
    });
    client.frame(|_| {});
    assert_ne!(client.hud("#fps_at").unwrap(), before);
    assert!(client.peak < FRAME_TARGET, "{}", client.peak);
}

#[test]
fn a_finished_game_is_answered_in_chat() {
    let mut client = Client::new();
    let line = |sequence, text: &str| ObservedChatMessage {
        sequence,
        text: text.into(),
    };
    client.frames(4);
    client.chat.push(line(1, "Game over!"));
    client.enable(&["Auto GG"]);
    let mut sent = Vec::new();
    for frame in 0..180 {
        if frame == 60 {
            client.chat.push(line(2, "\u{a7}aBlue has won the game!"));
        }
        client.frames(1);
        sent.extend(client.host.take_chat());
        assert!(frame > 60 || sent.is_empty(), "an older line was answered");
    }
    assert_eq!(sent, ["gg"]);
}

#[test]
fn view_modules_reach_the_host_and_blur_follows_the_camera() {
    let mut client = Client::new();
    client.frames(4);
    client.enable(&[
        "Particle Multiplier",
        "Block Outline",
        "Motion Blur",
        "Sky Color",
        "Paperdoll",
        "Tab List",
    ]);
    client.frames(2);
    let presentation = client.host.presentation();
    assert_eq!(presentation.paper_doll, Some(true));
    assert_eq!(presentation.player_list.map(|list| list.max_rows), Some(20));
    assert_eq!(
        client.host.view_changes(),
        mod_host::ViewChanges {
            particle_density: Some(2.0),
            hide_block_outline: true,
            sky_tint: Some([1.0, 0.45, 0.8, 0.6]),
        }
    );
    let blurring = |client: &Client| {
        let (output, _) = client.host.render();
        output.passes.iter().any(|pass| pass.enabled)
    };
    assert!(!blurring(&client), "the view is still");
    client.yaw = 0.05;
    client.frames(1);
    assert!(blurring(&client));
    client.frames(1);
    assert!(!blurring(&client));
}

#[test]
fn every_module_at_once_stays_within_the_frame_budget() {
    let mut client = Client::new();
    client.busy = true;
    client.frames(20);
    client.press("ShiftRight");
    for module in essentials_mod::modules::MODULES {
        client.click(module.name, 1.0);
    }
    client.press("ShiftRight");
    for _ in 0..4 {
        client.press("KeyB");
    }
    client.peak = 0;
    client.frames(150);
    assert_eq!(client.hud("#marker_3_on"), Some(SurfaceValue::Bool(true)));
    assert_eq!(client.hud_text("#sidebar_14"), "Player number 14");
    assert_eq!(client.hud("#effect_9_on"), Some(SurfaceValue::Bool(true)));
    assert!(client.peak < FRAME_TARGET, "{}", client.peak);
}
