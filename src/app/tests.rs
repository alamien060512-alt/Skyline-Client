//! Drives the whole client headlessly through real frames. Needs any Vulkan driver (llvmpipe is
//! enough) and is skipped without one. `RB_SHOTS=<dir>` keeps the images.

use super::*;
use crate::world::block::registry;
use egui::{Event, Pos2, Rect, vec2};
use std::sync::{Mutex, MutexGuard};

static SERIAL: Mutex<()> = Mutex::new(());
const SIZE: (u32, u32) = (1280, 720);

struct Rig {
    app: App,
    target: wgpu::Texture,
    now: f64,
    dir: tempfile::TempDir,
    _serial: MutexGuard<'static, ()>,
}

impl Rig {
    fn new(signed_in: bool) -> Option<Self> {
        let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let gpu = Gpu::headless().map_err(|e| eprintln!("skipped: {e:#}")).ok()?;
        let dir = tempfile::tempdir().unwrap();
        // `RB_DATA` may hold a vanilla pack; it is only read.
        if let Some(d) = std::env::var_os("RB_DATA") {
            std::os::unix::fs::symlink(PathBuf::from(d).join("vanilla_cache"), dir.path().join("vanilla_cache")).unwrap();
        }
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let args = LaunchArgs { minecraft_dir: Some(dir.path().into()), ..Default::default() };
        let mut app = App::new(gpu, format, args).unwrap();
        app.config.render_distance = 4;
        app.config.lod_distance = 0;
        app.menu.show_eula = false;
        let target = app.renderer.gpu.texture_2d("test", SIZE.0, SIZE.1, format, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        // Without a cached account the service reports "signed out"; wait so it cannot undo the next step.
        std::thread::sleep(Duration::from_millis(300));
        app.poll();
        assert!(!app.launcher.passed(), "the gate must be closed without an account");
        if signed_in {
            app.launcher.event(&AccountEvent::SignedIn { gamertag: "Tester".into(), xuid: "1".into() });
        }
        Some(Self { app, target, now: 0.0, dir, _serial: serial })
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.now += 0.05;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(SIZE.0 as f32, SIZE.1 as f32))),
            time: Some(self.now),
            focused: true,
            events,
            ..Default::default()
        };
        let view = self.target.create_view(&Default::default());
        self.app.frame_dt(input, SIZE, &view, 0.05);
    }

    fn frames(&mut self, n: usize) {
        (0..n).for_each(|_| self.frame(vec![]));
    }

    fn tap(&mut self, keys: &[&str]) {
        keys.iter().for_each(|k| self.app.key(k, true));
        self.frame(vec![]);
        keys.iter().rev().for_each(|k| self.app.key(k, false));
        self.frame(vec![]);
    }

    fn wait(&mut self, what: &str, mut done: impl FnMut(&App) -> bool) {
        let t = Instant::now();
        while !done(&self.app) {
            assert!(t.elapsed() < Duration::from_secs(30), "timed out waiting for {what}");
            self.frame(vec![]);
            std::thread::sleep(Duration::from_millis(4));
        }
    }

    fn shot(&self, name: &str) -> Vec<u8> {
        let px = self.app.renderer.gpu.read_rgba(&self.target).unwrap();
        if let Some(d) = std::env::var_os("RB_SHOTS") {
            image::save_buffer(PathBuf::from(d).join(format!("{name}.png")), &px, SIZE.0, SIZE.1, image::ColorType::Rgba8).unwrap();
        }
        px
    }

    fn world(&mut self, flat: bool) {
        self.app.act(UiAction::CreateWorld { name: "Test".into(), seed: "7".into(), creative: true, flat });
        self.wait("the world", |a| a.game.as_ref().is_some_and(|g| g.joined && g.player.on_ground));
        self.frames(20);
    }

    fn game(&self) -> &Game {
        self.app.game.as_ref().expect("in a game")
    }
}

#[test]
fn gate_blocks_everything() {
    let Some(mut r) = Rig::new(false) else { return };
    r.frames(3);
    r.shot("gate");
    r.app.key("ShiftRight", true);
    r.app.key("ShiftRight", false);
    assert!(!r.app.mod_menu.open && !r.app.playing());
}

#[test]
fn every_menu_tab_renders() {
    let Some(mut r) = Rig::new(true) else { return };
    for (tab, name) in Tab::ALL {
        r.app.menu.tab = tab;
        r.frames(3);
        r.shot(&format!("menu_{}", name.replace(' ', "_").to_lowercase()));
    }
    r.app.menu.show_eula = true;
    r.frames(3);
    r.shot("menu_eula");
}

#[test]
fn play_build_record_and_replay() {
    let Some(mut r) = Rig::new(true) else { return };
    r.world(false);
    r.wait("terrain", |a| a.renderer.terrain.stats.sections > 10);
    r.shot("world");

    // Record while breaking and placing a block below the player.
    r.tap(&["Control", "KeyR"]);
    assert!(r.game().recorder.is_some(), "Ctrl+R records");
    r.app.game.as_mut().unwrap().inventory.slots[0] = Some(crate::qol::inventory::ItemStack::new("minecraft:stone", 64));
    r.tap(&["Digit1"]);
    r.app.game.as_mut().unwrap().player.pitch = 80.0;
    r.frames(3);
    let (hit, ..) = r.game().target.expect("looking at the ground");
    let before = r.game().world.block(hit);
    // Down and up within one tick must still count.
    r.app.key("MouseLeft", true);
    r.app.key("MouseLeft", false);
    r.frames(4);
    assert!(registry().props(r.game().world.block(hit)).is_air(), "a short click breaks in creative");
    r.frames(4);
    r.app.key("KeyW", true);
    r.frames(12);
    r.app.key("KeyW", false);
    r.tap(&["Control", "KeyR"]);
    let _ = before;

    // Shared and chorded keys.
    r.tap(&["F3"]);
    assert!(r.game().debug);
    r.frames(2);
    r.shot("f3");
    let n = r.game().waypoints.len();
    r.tap(&["F3", "KeyB"]);
    assert_eq!(r.game().waypoints.len(), n, "F3+B must not fire plain B");
    r.tap(&["F3"]);

    r.tap(&["KeyE"]);
    assert_eq!(r.app.ingame.panel, Some(Panel::Inventory));
    r.frames(3);
    r.shot("inventory");
    r.tap(&["Escape"]);
    r.tap(&["KeyM"]);
    r.frames(3);
    r.shot("litematica");
    r.tap(&["Escape"]);
    r.tap(&["ShiftRight"]);
    assert!(r.app.mod_menu.open);
    r.frames(4);
    r.shot("mod_menu");
    r.tap(&["ShiftRight"]);
    assert!(!r.app.mod_menu.open, "the same key closes it");
    r.tap(&["ShiftRight", "KeyH"]);
    assert!(r.app.hud_edit && !r.app.mod_menu.open, "the longer chord wins");
    r.frames(3);
    r.shot("hud_editor");
    r.tap(&["Escape"]);

    r.tap(&["KeyT"]);
    assert!(r.game().chat.open);
    r.frame(vec![Event::Text("hello".into())]);
    r.frame(vec![Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
    r.frames(2);
    assert!(r.game().chat.lines.iter().any(|l| format!("{l:?}").contains("hello")), "chat echoes locally");
    r.shot("chat");
    r.tap(&["Escape"]);
    if r.app.ingame.panel != Some(Panel::Pause) {
        r.tap(&["Escape"]);
    }
    assert_eq!(r.app.ingame.panel, Some(Panel::Pause));
    r.frames(3);
    r.shot("pause");
    r.app.act(UiAction::LeaveGame);
    assert!(r.app.game.is_none());

    let (file, header) = r.app.menu.replays.first().cloned().expect("the replay is listed");
    assert!(header.ticks > 5);
    r.app.act(UiAction::OpenReplay(file));
    r.frames(10);
    r.wait("replay terrain", |a| a.renderer.terrain.stats.sections > 10);
    let p = r.game().player.pos;
    for (tick, off) in [(0.0, 0.0), (4.0, 6.0), (8.0, 9.0)] {
        r.app.viewer.as_mut().unwrap().camera.insert(crate::replay::viewer::Keyframe { tick, pos: p + glam::dvec3(-8.0 + off, 6.0, -8.0), yaw: -45.0, pitch: 30.0, fov: 70.0 });
    }
    r.frames(3);
    r.shot("replay");
    r.app.viewer.as_mut().unwrap().mode = CameraMode::Path;
    r.app.act(UiAction::RenderVideo(VideoSettings { width: 320, height: 180, fps: 30, blur: 1, ..Default::default() }));
    r.wait("the video", |a| a.export.is_none());
    let made = std::fs::read_dir(r.dir.path().join("videos")).unwrap().count();
    assert_eq!(made, 1, "one video or frame folder: {:?}", r.app.toasts.iter().map(|t| &t.text).collect::<Vec<_>>());

    // The edit survived on disk.
    r.app.act(UiAction::LeaveGame);
    let w = r.app.menu.worlds[0].clone();
    r.app.act(UiAction::OpenWorld(Box::new(w)));
    r.wait("the saved world", |a| a.game.as_ref().is_some_and(|g| g.world.is_loaded(hit)));
    assert!(registry().props(r.game().world.block(hit)).is_air(), "the broken block stays broken");
}

#[test]
fn every_module_renders_together() {
    let Some(mut r) = Rig::new(true) else { return };
    r.world(true);
    for m in &mut r.app.suite.modules {
        m.enabled = m.id != "discord";
    }
    r.frames(12);
    r.shot("all_modules");
    r.app.suspend(false);
    assert!(r.dir.path().join("profiles").join(format!("{}.json", r.app.config.profile)).exists());
}
