//! A running world: simulation, interaction, camera and scene building. No windowing or UI here.

use crate::assets::terrain::Terrain;
use crate::config::Config;
use crate::mods::events::{Hook, Payload};
use crate::mods::fabric_loader::{Draw, ModLoader};
use crate::mods::flarial_suite::{Suite, chat_macro};
use crate::net::session::{BreakStage, Command, Event as NetEvent, Movement, SessionHandle};
use crate::physics::profiles::{Rules, ServerProfile};
use crate::physics::{Input, Player};
use crate::qol::chat::Chat;
use crate::qol::inventory::{HOTBAR, Inventory, ItemStack};
use crate::qol::keybinds::{Action, ChordState};
use crate::render::camera::Camera;
use crate::render::entity::{self, LOCAL_SKIN, Look, Pose, Scene};
use crate::render::renderer::Environment;
use crate::replay::recorder::Recorder;
use crate::schematics::placement::{Material, Placement, Verdict};
use crate::storage::paths::Paths;
use crate::util::{look_dir, wrap_degrees};
use crate::world::block::{BlockId, registry};
use crate::world::events::{EntityState, LOCAL_PLAYER, SkinData, WorldEvent};
use crate::world::singleplayer::{PlayerSave, Singleplayer, placement_state};
use crate::world::{ClientWorld, Skin};
use glam::{DVec3, IVec3, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const TICK: f64 = 0.05;

pub enum Backend {
    Single(Box<Singleplayer>),
    Multi(SessionHandle),
    /// Replay playback: nothing simulates, the viewer feeds the world.
    Replay,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Waypoint {
    pub name: String,
    pub pos: DVec3,
    pub color: [u8; 4],
    pub dimension: i32,
    pub death: bool,
}

struct Particle {
    pos: DVec3,
    vel: DVec3,
    color: [u8; 4],
    life: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Perspective {
    First,
    Back,
    Front,
}

/// Clicks within the last second, for the CPS counter.
#[derive(Default)]
pub struct Clicks {
    times: VecDeque<Instant>,
    pub peak: usize,
}
impl Clicks {
    fn push(&mut self) {
        self.times.push_back(Instant::now());
        self.peak = self.peak.max(self.count());
    }
    pub fn count(&mut self) -> usize {
        let cutoff = Instant::now() - Duration::from_secs(1);
        while self.times.front().is_some_and(|t| *t < cutoff) {
            self.times.pop_front();
        }
        self.times.len()
    }
}

/// Requests a frame's game logic makes of the application.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Leave(String),
    Connect { host: String, port: u16 },
    ServerPacks(Vec<PathBuf>),
    Exported(PathBuf),
}

/// Borrowed application state a tick needs.
pub struct Ctx<'a> {
    pub paths: &'a Paths,
    pub config: &'a Config,
    pub suite: &'a mut Suite,
    pub mods: &'a mut ModLoader,
    pub terrain: &'a Terrain,
    pub keys: &'a ChordState,
    /// Virtual stick and buttons from the touch overlay.
    pub touch: Option<&'a Touch>,
    /// False while a menu or the chat has the keyboard.
    pub playing: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Touch {
    pub stick: Vec2,
    pub jump: bool,
    pub sneak: bool,
    pub sprint: bool,
}

pub struct Game {
    pub world: ClientWorld,
    pub player: Player,
    pub inventory: Inventory,
    pub chat: Chat,
    pub backend: Backend,
    /// World name or server address.
    pub name: String,
    pub profile: ServerProfile,
    pub creative: bool,
    pub joined: bool,
    pub dead: bool,
    pub status: String,
    pub perspective: Perspective,
    pub freelook: Option<Vec2>,
    zoom: f32,
    zoom_scroll: f32,
    pub hud_hidden: bool,
    pub debug: bool,
    pub debug_help: bool,
    pub advanced_tooltips: bool,
    pub target: Option<(IVec3, IVec3, DVec3)>,
    pub target_entity: Option<(u64, f64)>,
    breaking: Option<(IVec3, f32)>,
    attack_held: bool,
    use_held: bool,
    /// A press since the last tick, so clicks shorter than one tick still count.
    use_queued: bool,
    attack_queued: bool,
    use_cooldown: u8,
    pub left: Clicks,
    pub right: Clicks,
    pub combo: u32,
    pub reach: f64,
    last_hit: Option<Instant>,
    particles: Vec<Particle>,
    pub title: Option<(String, Instant)>,
    pub ping: Option<u32>,
    pub waypoints: Vec<Waypoint>,
    pub placement: Option<Placement>,
    pub selection: (Option<IVec3>, Option<IVec3>),
    ghosts: Vec<(IVec3, Verdict)>,
    pub materials: Vec<Material>,
    pub recorder: Option<Recorder>,
    pub commands: Vec<String>,
    pub clock: f64,
    accumulator: f64,
    ticks: u64,
    hurt: f32,
    bob: f32,
    prev_bob: f32,
    swing: f32,
    sneak_on: bool,
    sprint_on: bool,
    last_jump: Option<Instant>,
    pub local_skin: Skin,
    runtime_id: u64,
    pub outcomes: Vec<Outcome>,
    macro_sent: Option<Instant>,
    waypoint_file: Option<PathBuf>,
    lod_flush: u64,
}

const COMMANDS: &[&str] = &["time", "tp", "gamemode", "give", "seed", "help", "weather", "clear", "spawn", "waypoint", "pos1", "pos2"];

impl Game {
    fn new(backend: Backend, name: String, profile: ServerProfile, paths: &Paths, skin: &SkinData) -> Self {
        let file = format!("waypoints_{}.json", crate::storage::paths::sanitize(&name));
        let waypoint_file = (!matches!(backend, Backend::Replay)).then(|| paths.dir("profiles").join(file));
        let waypoints = waypoint_file.as_ref().and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let mut world = ClientWorld::default();
        world.skins.insert(LOCAL_SKIN, skin.to_skin());
        world.skins_dirty = true;
        Self {
            world,
            player: Player::default(),
            inventory: Inventory::default(),
            chat: Chat::with_history(paths.dir("minecraftpe").join("chat_history.txt")),
            backend,
            name,
            profile,
            creative: false,
            joined: false,
            dead: false,
            status: "Loading...".into(),
            perspective: Perspective::First,
            freelook: None,
            zoom: 1.0,
            zoom_scroll: 0.0,
            hud_hidden: false,
            debug: false,
            debug_help: false,
            advanced_tooltips: false,
            target: None,
            target_entity: None,
            breaking: None,
            attack_held: false,
            use_held: false,
            use_queued: false,
            attack_queued: false,
            use_cooldown: 0,
            left: Clicks::default(),
            right: Clicks::default(),
            combo: 0,
            reach: 0.0,
            last_hit: None,
            particles: vec![],
            title: None,
            ping: None,
            waypoints,
            placement: None,
            selection: (None, None),
            ghosts: vec![],
            materials: vec![],
            recorder: None,
            commands: COMMANDS.iter().map(|c| c.to_string()).collect(),
            clock: 0.0,
            accumulator: 0.0,
            ticks: 0,
            hurt: 0.0,
            bob: 0.0,
            prev_bob: 0.0,
            swing: 0.0,
            sneak_on: false,
            sprint_on: false,
            last_jump: None,
            local_skin: skin.to_skin(),
            runtime_id: LOCAL_PLAYER,
            outcomes: vec![],
            macro_sent: None,
            waypoint_file,
            lod_flush: 0,
        }
    }

    pub fn singleplayer(info: crate::world::leveldb::WorldInfo, paths: &Paths, skin: &SkinData) -> anyhow::Result<Self> {
        let (name, creative, spawn) = (info.name.clone(), info.creative, info.spawn);
        let (sp, save, events) = Singleplayer::open(info)?;
        let mut g = Self::new(Backend::Single(Box::new(sp)), name, ServerProfile::Singleplayer, paths, skin);
        events.iter().for_each(|e| g.world.apply(e));
        let spawn = DVec3::new(f64::from(spawn[0]) + 0.5, f64::from(spawn[1]), f64::from(spawn[2]) + 0.5);
        g.player.teleport(save.pos.unwrap_or(spawn));
        g.player.yaw = save.yaw;
        g.player.pitch = save.pitch;
        g.player.health = save.health.unwrap_or(20.0);
        g.inventory = if save.pos.is_none() && creative { Inventory::starter() } else { save.inventory };
        g.inventory.normalize();
        g.set_creative(creative);
        g.joined = true;
        Ok(g)
    }

    pub fn multiplayer(session: SessionHandle, address: String, profile: ServerProfile, paths: &Paths, skin: &SkinData) -> Self {
        Self::new(Backend::Multi(session), address, profile, paths, skin)
    }

    pub fn replay(name: String, paths: &Paths, skin: &SkinData) -> Self {
        let mut g = Self::new(Backend::Replay, name, ServerProfile::Singleplayer, paths, skin);
        g.joined = true;
        g.player.spectator = true;
        g
    }

    pub fn rules(&self) -> Rules {
        self.profile.rules()
    }
    pub fn is_replay(&self) -> bool {
        matches!(self.backend, Backend::Replay)
    }
    pub fn is_single(&self) -> bool {
        matches!(self.backend, Backend::Single(_))
    }
    fn set_creative(&mut self, on: bool) {
        self.creative = on;
        self.player.can_fly = on;
        self.player.flying &= on;
    }

    /// Applies one event everywhere it matters.
    fn event(&mut self, e: WorldEvent, ctx: &mut Ctx<'_>) {
        if let WorldEvent::Chat { sender, message } = &e {
            if ctx.mods.dispatch(Hook::Chat, &Payload { sender: Some(sender), message: Some(message), ..Payload::default() }) {
                return;
            }
            self.chat.push(sender, message);
            self.run_macros(message, ctx);
        }
        if let WorldEvent::EntityHurt { id } = &e {
            if *id == self.runtime_id {
                self.hurt = 1.0;
                self.combo = 0;
            } else if let Some(p) = self.world.entities.get(id).map(|e| e.state.pos + DVec3::Y * f64::from(e.size().1) * 0.6) {
                let n = ctx.suite.active("particles").map_or(1.0, |m| m.f("amount"));
                self.burst(p, [200, 30, 30, 255], (6.0 * n) as usize, 0.12);
            }
        }
        if let Some(r) = &self.recorder {
            r.record(&e);
        }
        self.world.apply(&e);
    }

    fn run_macros(&mut self, message: &str, ctx: &Ctx<'_>) {
        if !self.rules().auto_chat || self.macro_sent.is_some_and(|t| t.elapsed() < Duration::from_secs(20)) {
            return;
        }
        let Some(text) = ctx.suite.active("auto_gg").and_then(|m| chat_macro(m, message)) else { return };
        if let Backend::Multi(s) = &self.backend {
            s.send(Command::Chat(text.to_string()));
            self.macro_sent = Some(Instant::now());
        }
    }

    fn burst(&mut self, at: DVec3, color: [u8; 4], count: usize, speed: f64) {
        for i in 0..count.min(400) {
            let h = crate::world::worldgen::hash3(self.ticks ^ 0xBEEF, i as i32, at.x as i32, at.z as i32);
            let r = |s: u32| f64::from((h >> s & 0xff) as u32) / 127.5 - 1.0;
            self.particles.push(Particle {
                pos: at + DVec3::new(r(0), r(8), r(16)) * 0.35,
                vel: DVec3::new(r(24), r(32).abs() + 0.4, r(40)) * speed,
                color,
                life: 0.5 + (h >> 48 & 0xff) as f32 / 400.0,
            });
        }
        let extra = self.particles.len().saturating_sub(4000);
        self.particles.drain(..extra);
    }

    // ---- input ---------------------------------------------------------------------------------

    pub fn look(&mut self, dx: f32, dy: f32, ctx: &Ctx<'_>) {
        let s = (ctx.config.sensitivity * 0.6 + 0.2).powi(3) * 8.0 * 0.15;
        let slow = if self.zoom > 1.05 && ctx.suite.active("zoom").is_some_and(|m| m.on("cinematic")) { 1.0 / self.zoom } else { 1.0 };
        let d = Vec2::new(dx, dy) * s * slow;
        if let Some(f) = &mut self.freelook {
            f.x += d.x;
            f.y = (f.y + d.y).clamp(-90.0 - self.player.pitch, 90.0 - self.player.pitch);
            return;
        }
        self.player.yaw = wrap_degrees(self.player.yaw + d.x);
        self.player.pitch = (self.player.pitch + d.y).clamp(-90.0, 90.0);
    }

    pub fn scroll(&mut self, lines: f32, keys: &ChordState) {
        if keys.is_down(Action::Zoom) {
            self.zoom_scroll = (self.zoom_scroll + lines * 0.15).clamp(-1.0, 2.0);
        } else if lines != 0.0 {
            let n = (self.inventory.selected as i32 - lines.signum() as i32).rem_euclid(HOTBAR as i32);
            self.select(n as usize);
        }
    }

    pub fn select(&mut self, slot: usize) {
        if slot != self.inventory.selected && slot < HOTBAR {
            self.inventory.selected = slot;
            if let Backend::Multi(s) = &self.backend {
                s.send(Command::Select(slot));
            }
        }
    }

    /// Reacts to key actions while playing. Returns false for actions the app handles itself.
    pub fn press(&mut self, a: Action, ctx: &mut Ctx<'_>) -> bool {
        match a {
            Action::Attack => {
                if self.is_replay() {
                    return true;
                }
                self.attack_held = true;
                self.attack_queued = true;
                self.left.push();
                if self.left.count() as u32 <= self.rules().max_cps {
                    self.attack(ctx);
                }
            }
            Action::Use => {
                self.use_held = true;
                self.use_queued = true;
                self.right.push();
                self.use_cooldown = 0;
            }
            Action::PickBlock => {
                if let Some((p, ..)) = self.target {
                    let name = registry().def(self.world.block(p)).name.to_string();
                    self.inventory.pick(&name, self.creative && self.is_single());
                }
            }
            Action::Drop | Action::DropStack if self.is_single() => {
                if let Some(s) = self.inventory.drop_held(a == Action::DropStack) {
                    self.chat.info(format!("§7Dropped {} x{}", crate::world::block::display_name(&s.name), s.count));
                }
            }
            Action::Offhand if self.is_single() => self.inventory.swap_offhand(self.inventory.selected),
            Action::Sneak if ctx.suite.active("toggle_sneak").is_some() && self.rules().toggle_sneak => self.sneak_on ^= true,
            Action::Sprint if ctx.suite.active("toggle_sprint").is_some() => self.sprint_on ^= true,
            Action::Jump if self.player.can_fly => {
                // Double tap toggles flight.
                if self.last_jump.take().is_some_and(|t| t.elapsed() < Duration::from_millis(300)) {
                    self.player.flying ^= true;
                } else {
                    self.last_jump = Some(Instant::now());
                }
            }
            Action::Freelook => {
                if ctx.suite.active("freelook").is_none() {
                } else if self.rules().freelook {
                    self.freelook = Some(Vec2::ZERO);
                } else {
                    self.chat.info("§eFreelook is off under this server's safety profile.");
                }
            }
            Action::Perspective => {
                self.perspective = match self.perspective {
                    Perspective::First => Perspective::Back,
                    Perspective::Back => Perspective::Front,
                    Perspective::Front => Perspective::First,
                }
            }
            Action::HideHud => self.hud_hidden ^= true,
            Action::Debug => self.debug ^= true,
            Action::DebugHelp => self.debug_help ^= true,
            Action::DebugHitboxes => {
                if self.rules().hitboxes {
                    ctx.suite.toggle("hitboxes");
                } else {
                    self.chat.info("§eHitboxes are off under this server's safety profile.");
                }
            }
            Action::DebugChunks => ctx.suite.toggle("chunk_borders"),
            Action::DebugTooltips => {
                self.advanced_tooltips ^= true;
                self.chat.info(format!("§7Advanced tooltips: {}", if self.advanced_tooltips { "on" } else { "off" }));
            }
            Action::DebugReload => {
                self.world.mark_all();
                self.chat.info("§7Reloading all chunks");
            }
            Action::DebugClearChat => self.chat.lines.clear(),
            Action::DebugSpectator => {
                if self.is_single() {
                    self.player.spectator ^= true;
                    self.player.flying = self.player.spectator && self.player.can_fly;
                } else {
                    self.chat.info("§eOnly available in your own worlds.");
                }
            }
            Action::ReplayToggle => self.toggle_recording(ctx.paths),
            Action::Waypoint => {
                let n = self.waypoints.len() + 1;
                self.add_waypoint(format!("Waypoint {n}"), self.player.pos, false);
            }
            Action::LayerUp | Action::LayerDown => {
                if let Some(p) = &mut self.placement {
                    p.shift_layer(if a == Action::LayerUp { 1 } else { -1 });
                }
            }
            a if (Action::Slot1..=Action::Slot9).contains(&a) => self.select(a as usize - Action::Slot1 as usize),
            _ => return false,
        }
        true
    }

    pub fn release(&mut self, a: Action) {
        match a {
            Action::Attack => {
                self.attack_held = false;
                self.stop_breaking();
            }
            Action::Use => self.use_held = false,
            Action::Freelook => self.freelook = None,
            Action::Zoom => self.zoom_scroll = 0.0,
            _ => {}
        }
    }

    pub fn add_waypoint(&mut self, name: String, pos: DVec3, death: bool) {
        let c = crate::mods::flarial_suite::hue(self.waypoints.len() as f32 * 0.382 % 1.0);
        self.chat.info(format!("§a{name} §7added at {} {} {}", pos.x.floor(), pos.y.floor(), pos.z.floor()));
        self.waypoints.push(Waypoint { name, pos, color: if death { [255, 60, 60, 255] } else { [c[0], c[1], c[2], 255] }, dimension: self.world.dimension, death });
        self.save_waypoints();
    }
    pub fn save_waypoints(&self) {
        if let Some(f) = &self.waypoint_file
            && let Ok(b) = serde_json::to_vec_pretty(&self.waypoints)
            && let Err(e) = crate::storage::paths::write_atomic(f, &b)
        {
            log::warn!("waypoints: {e}");
        }
    }

    pub fn toggle_recording(&mut self, paths: &Paths) {
        if self.is_replay() {
            return;
        }
        match self.recorder.take() {
            Some(r) => match r.finish() {
                Ok(p) => self.chat.info(format!("§aReplay saved: {}", p.file_name().unwrap_or_default().to_string_lossy())),
                Err(e) => self.chat.info(format!("§cReplay could not be saved: {e:#}")),
            },
            None => match Recorder::start(&paths.dir("replays"), &self.world, &self.name, "Player") {
                Ok(r) => {
                    r.record(&WorldEvent::PlayerInfo { uuid: LOCAL_SKIN, name: "You".into(), skin: Some(self.skin_data()) });
                    r.record(&WorldEvent::EntitySpawn(self.own_entity()));
                    self.recorder = Some(r);
                    self.chat.info("§aRecording started");
                }
                Err(e) => self.chat.info(format!("§cRecording failed: {e:#}")),
            },
        }
    }

    fn skin_data(&self) -> SkinData {
        let s = &self.local_skin;
        SkinData { width: s.width, height: s.height, rgba: s.rgba.to_vec(), slim: s.slim, cape: s.cape.as_ref().map(|(w, h, d)| (*w, *h, d.to_vec())) }
    }

    fn own_entity(&self) -> EntityState {
        let p = &self.player;
        EntityState { id: LOCAL_PLAYER, kind: "minecraft:player".into(), uuid: Some(LOCAL_SKIN), name: "You".into(), pos: p.pos, yaw: p.yaw, pitch: p.pitch, head_yaw: p.yaw }
    }

    pub fn set_skin(&mut self, s: &SkinData) {
        self.local_skin = s.to_skin();
        self.world.skins.insert(LOCAL_SKIN, s.to_skin());
        self.world.skins_dirty = true;
        if let Backend::Multi(h) = &self.backend {
            h.send(Command::Skin(Box::new(s.clone())));
        }
    }

    // ---- interaction ---------------------------------------------------------------------------

    fn attack(&mut self, ctx: &mut Ctx<'_>) {
        self.swing = 1.0;
        if let Some((id, dist)) = self.target_entity {
            if ctx.mods.dispatch(Hook::AttackEntity, &Payload { entity: Some(id), ..Payload::default() }) {
                return;
            }
            self.combo += 1;
            self.reach = dist;
            self.last_hit = Some(Instant::now());
            let dir = look_dir(self.player.yaw, self.player.pitch);
            let hit = self.player.eye(1.0) + dir.as_dvec3() * dist;
            let sprint = self.player.sprinting;
            let events = match &mut self.backend {
                Backend::Single(s) => s.attack(id, dir, 2.0, sprint),
                Backend::Multi(s) => {
                    s.send(Command::Swing);
                    s.send(Command::Attack { id, slot: self.inventory.selected, from: self.player.pos, hit });
                    vec![]
                }
                Backend::Replay => vec![],
            };
            for e in events {
                self.event(e, ctx);
            }
        } else if let Backend::Multi(s) = &self.backend {
            s.send(Command::Swing);
        }
    }

    fn stop_breaking(&mut self) {
        if let Some((pos, _)) = self.breaking.take()
            && let Backend::Multi(s) = &self.backend
        {
            s.send(Command::Break { pos, face: IVec3::Y, stage: BreakStage::Abort });
        }
    }

    /// Break progress of the targeted block, 0-1.
    pub fn break_progress(&self) -> Option<f32> {
        self.breaking.map(|b| b.1)
    }

    fn tick_breaking(&mut self, ctx: &mut Ctx<'_>) {
        let Some((pos, face, _)) = self.target.filter(|_| (self.attack_held || self.attack_queued) && self.target_entity.is_none() && !self.player.spectator) else {
            self.stop_breaking();
            return;
        };
        let props = *registry().props(self.world.block(pos));
        if props.hardness < 0.0 && !self.creative {
            return;
        }
        if self.breaking.is_none_or(|b| b.0 != pos) {
            self.stop_breaking();
            self.breaking = Some((pos, 0.0));
            if let Backend::Multi(s) = &self.backend {
                s.send(Command::Break { pos, face, stage: BreakStage::Start });
            }
        }
        self.swing = self.swing.max(0.6);
        let step = if self.creative { 1.0 } else { 1.0 / (props.hardness * 1.5 * 20.0).max(1.0) };
        let Some(b) = &mut self.breaking else { return };
        b.1 += step;
        if b.1 < 1.0 {
            return;
        }
        self.breaking = None;
        // Holding the button in creative should not strip-mine.
        if self.creative {
            self.attack_held = false;
        }
        self.finish_break(pos, face, ctx);
    }

    fn finish_break(&mut self, pos: IVec3, face: IVec3, ctx: &mut Ctx<'_>) {
        let old = self.world.block(pos);
        let color = ctx.terrain.colors.get(old.0 as usize).copied().unwrap_or([128; 3]);
        let n = ctx.suite.active("particles").map_or(1.0, |m| m.f("amount"));
        self.burst(pos.as_dvec3() + 0.5, [color[0], color[1], color[2], 255], (24.0 * n) as usize, 0.08);
        let name = registry().def(old).name.to_string();
        let air = crate::world::block::BlockRef { name: "minecraft:air".into(), states: Default::default() };
        self.event(WorldEvent::Block { pos, block: air }, ctx);
        match &mut self.backend {
            Backend::Single(s) => {
                s.block_changed(pos);
                if !self.creative {
                    let drop = match name.as_str() {
                        "minecraft:grass_block" => "minecraft:dirt",
                        "minecraft:stone" => "minecraft:cobblestone",
                        n => n,
                    };
                    self.inventory.add(drop, 1);
                }
            }
            Backend::Multi(s) => s.send(Command::Break { pos, face, stage: BreakStage::Finish }),
            Backend::Replay => {}
        }
    }

    fn use_item(&mut self, ctx: &mut Ctx<'_>) {
        let Some((block, face, hit)) = self.target else { return };
        if self.player.spectator || self.is_replay() {
            return;
        }
        if ctx.mods.dispatch(Hook::UseBlock, &Payload { pos: Some(block.to_array()), ..Payload::default() }) {
            return;
        }
        let local = (hit - block.as_dvec3()).as_vec3();
        let replaceable = |id: BlockId| {
            let reg = registry();
            let d = reg.def(id);
            d.props.is_air() || d.props.is_liquid() || matches!(d.name.as_ref(), "minecraft:short_grass" | "minecraft:tall_grass" | "minecraft:fern" | "minecraft:snow_layer" | "minecraft:deadbush" | "minecraft:vine")
        };
        let at = if replaceable(self.world.block(block)) { block } else { block + face };
        if !replaceable(self.world.block(at)) || !(crate::world::MIN_Y..crate::world::MAX_Y).contains(&at.y) {
            return;
        }
        // Easy place swaps in what the schematic wants here.
        let guided = self
            .placement
            .as_ref()
            .filter(|_| ctx.suite.active("easy_place").is_some() && self.rules().easy_place)
            .filter(|p| p.visible && p.layer_visible(at.y))
            .and_then(|p| p.expected(at))
            .filter(|b| *b != BlockId::AIR);
        let held = self.inventory.held().map(|s| s.name.clone());
        let (id, name) = match guided {
            Some(id) => {
                let name = registry().def(id).name.to_string();
                if !self.creative && !self.inventory.slots.iter().flatten().any(|s| s.name == name) {
                    self.chat.info(format!("§eYou need {}", crate::world::block::display_name(&name)));
                    return;
                }
                if !self.creative {
                    self.inventory.pick(&name, false);
                }
                (id, name)
            }
            None => {
                let Some(name) = held.filter(|n| is_block(n)) else { return };
                (placement_state(&name, face, local, self.player.yaw), name)
            }
        };
        let props = *registry().props(id);
        let feet = self.player.pos;
        let solid = props.collision().iter().any(|(lo, hi)| {
            let (lo, hi) = (at.as_dvec3() + lo.as_dvec3(), at.as_dvec3() + hi.as_dvec3());
            let (pl, ph) = (feet - DVec3::new(0.3, 0.0, 0.3), feet + DVec3::new(0.3, f64::from(self.player.height()), 0.3));
            lo.cmplt(ph - 1e-4).all() && hi.cmpgt(pl + 1e-4).all()
        });
        if solid {
            return;
        }
        self.swing = 1.0;
        let target = registry().def(self.world.block(block)).to_ref();
        let placed = registry().def(id).to_ref();
        if let Backend::Multi(s) = &self.backend {
            s.send(Command::Place { pos: block, face, hit: local, slot: self.inventory.selected, from: feet, target });
        }
        self.event(WorldEvent::Block { pos: at, block: placed }, ctx);
        if let Backend::Single(s) = &mut self.backend {
            s.block_changed(at);
            if !self.creative && self.inventory.held().is_some_and(|h| h.name == name) {
                self.inventory.consume_held();
            }
        }
    }

    // ---- simulation ----------------------------------------------------------------------------

    /// Advances wall time; runs as many 20 TPS ticks as fit.
    pub fn update(&mut self, dt: f64, ctx: &mut Ctx<'_>) {
        self.clock += dt;
        if self.is_replay() {
            self.fly_replay(dt, ctx);
            self.animate(dt as f32, ctx);
            return;
        }
        // After a long stall, skip ahead instead of fast-forwarding.
        self.accumulator = (self.accumulator + dt).min(0.5);
        while self.accumulator >= TICK {
            self.accumulator -= TICK;
            self.tick(ctx);
        }
        self.animate(dt as f32, ctx);
    }

    pub fn alpha(&self) -> f32 {
        if self.is_replay() { 1.0 } else { (self.accumulator / TICK) as f32 }
    }

    fn animate(&mut self, dt: f32, ctx: &Ctx<'_>) {
        self.hurt = (self.hurt - dt * 2.0).max(0.0);
        self.swing = (self.swing - dt * 3.5).max(0.0);
        for p in &mut self.particles {
            p.life -= dt;
            p.vel.y -= f64::from(dt) * 0.4;
            p.pos += p.vel * f64::from(dt) * 20.0;
        }
        self.particles.retain(|p| p.life > 0.0);
        let want = match ctx.suite.active("zoom") {
            Some(m) if ctx.keys.is_down(Action::Zoom) && ctx.playing => (m.f("factor") * 2f32.powf(self.zoom_scroll)).clamp(1.0, 50.0),
            _ => 1.0,
        };
        let smooth = ctx.suite.active("zoom").is_none_or(|m| m.on("smooth"));
        self.zoom = if smooth { self.zoom + (want - self.zoom) * (1.0 - (-dt * 14.0).exp()) } else { want };
        if self.last_hit.is_some_and(|t| t.elapsed() > Duration::from_secs(3)) {
            self.combo = 0;
            self.last_hit = None;
        }
    }

    fn input(&self, ctx: &Ctx<'_>) -> Input {
        if !ctx.playing || self.dead {
            return Input::default();
        }
        let k = |a| f32::from(u8::from(ctx.keys.is_down(a)));
        let mut i = Input {
            movement: Vec2::new(k(Action::Right) - k(Action::Left), k(Action::Forward) - k(Action::Back)),
            jump: ctx.keys.is_down(Action::Jump),
            sneak: if ctx.suite.active("toggle_sneak").is_some() && self.rules().toggle_sneak { self.sneak_on } else { ctx.keys.is_down(Action::Sneak) },
            sprint: ctx.keys.is_down(Action::Sprint) || (self.sprint_on && ctx.suite.active("toggle_sprint").is_some()),
        };
        // Flying down uses the raw key even with toggle sneak.
        if self.player.flying || self.player.spectator {
            i.sneak = ctx.keys.is_down(Action::Sneak);
        }
        if let Some(t) = ctx.touch {
            i.movement += t.stick;
            i.jump |= t.jump;
            i.sneak |= t.sneak;
            i.sprint |= t.sprint;
        }
        i
    }

    fn tick(&mut self, ctx: &mut Ctx<'_>) {
        self.ticks += 1;
        ctx.mods.set_player(self.player.pos.to_array());
        ctx.mods.dispatch(Hook::StartClientTick, &Payload::default());
        self.network(ctx);
        if !self.joined {
            return;
        }
        self.world.tick();
        let input = self.input(ctx);
        let feet = self.player.pos.floor().as_ivec3();
        // Hold still until the ground below has arrived.
        if self.world.is_loaded(feet) || self.player.spectator {
            let falling = self.player.fall_distance;
            self.player.tick(&self.world, input);
            if self.is_single() && !self.creative && self.player.on_ground && falling > 3.0 {
                self.damage((falling - 3.0).ceil() as f32, ctx);
            }
        } else {
            self.player.prev_pos = self.player.pos;
        }
        if self.player.pos.y < f64::from(crate::world::MIN_Y) - 40.0 && self.is_single() && !self.dead {
            self.damage(1000.0, ctx);
        }
        self.prev_bob = self.bob;
        if self.player.on_ground {
            self.bob += (self.player.pos - self.player.prev_pos).with_y(0.0).length() as f32;
        }
        self.retarget();
        if ctx.playing && !self.dead {
            self.tick_breaking(ctx);
            if self.use_held || self.use_queued {
                if self.use_cooldown == 0 {
                    self.use_item(ctx);
                    self.use_cooldown = 4;
                } else {
                    self.use_cooldown -= 1;
                }
            }
        } else {
            self.attack_held = false;
            self.use_held = false;
        }
        self.use_queued = false;
        self.attack_queued = false;
        self.send_movement(input, ctx);
        let radius = ctx.config.render_distance as i32;
        if let Backend::Single(s) = &mut self.backend {
            let (events, errors) = s.tick(&self.world, self.player.pos, radius);
            errors.iter().for_each(|e| self.chat.info(format!("§c{e}")));
            for e in events {
                self.event(e, ctx);
            }
        }
        if let Some(r) = &mut self.recorder {
            r.tick += 1;
            let p = &self.player;
            r.record(&WorldEvent::EntityMove { id: LOCAL_PLAYER, pos: p.pos, yaw: p.yaw, pitch: p.pitch, head_yaw: p.yaw, on_ground: p.on_ground });
            r.record(&WorldEvent::Camera { pos: p.eye(1.0), yaw: p.yaw, pitch: p.pitch });
        }
        self.refresh_schematic(ctx);
        self.lod_flush += 1;
        ctx.mods.dispatch(Hook::EndClientTick, &Payload::default());
        ctx.mods.take_chat().iter().for_each(|c| self.chat.info(c));
    }

    /// True about once a minute, when visited terrain should be written to the LOD cache.
    pub fn take_lod_flush(&mut self) -> bool {
        let due = self.lod_flush >= 1200;
        if due {
            self.lod_flush = 0;
        }
        due
    }

    pub fn radius_changed(&mut self, r: u32) {
        match &mut self.backend {
            Backend::Single(s) => s.invalidate_radius(),
            Backend::Multi(s) => s.send(Command::Radius(r)),
            Backend::Replay => {}
        }
    }

    fn damage(&mut self, amount: f32, ctx: &Ctx<'_>) {
        self.player.health = (self.player.health - amount).max(0.0);
        self.player.fall_distance = 0.0;
        self.hurt = 1.0;
        self.combo = 0;
        if self.player.health <= 0.0 && !self.dead {
            self.die(ctx);
        }
    }

    fn die(&mut self, ctx: &Ctx<'_>) {
        self.dead = true;
        if ctx.suite.active("waypoints").is_some_and(|m| m.on("death")) {
            self.waypoints.retain(|w| !w.death);
            self.add_waypoint("Last death".into(), self.player.pos, true);
        }
    }

    pub fn respawn(&mut self) {
        match &self.backend {
            Backend::Single(s) => {
                let p = s.info.spawn;
                self.player.teleport(DVec3::new(f64::from(p[0]) + 0.5, f64::from(p[1]) + 1.0, f64::from(p[2]) + 0.5));
                self.player.health = 20.0;
                self.dead = false;
            }
            Backend::Multi(s) => s.send(Command::Respawn),
            Backend::Replay => {}
        }
    }

    fn send_movement(&mut self, i: Input, ctx: &mut Ctx<'_>) {
        let Backend::Multi(s) = &self.backend else { return };
        if self.dead {
            return;
        }
        let p = &self.player;
        s.send(Command::Move(Movement {
            pos: p.pos,
            delta: p.pos - p.prev_pos,
            yaw: p.yaw,
            pitch: p.pitch,
            input: i.movement.clamp_length_max(1.0),
            jump: i.jump,
            sneak: i.sneak,
            sprint: p.sprinting,
            on_ground: p.on_ground,
            hit_wall: p.hit_wall,
            touch: ctx.touch.is_some(),
        }));
    }

    fn network(&mut self, ctx: &mut Ctx<'_>) {
        let events: Vec<NetEvent> = match &self.backend {
            Backend::Multi(s) => s.events.try_iter().take(4000).collect(),
            _ => return,
        };
        for e in events {
            match e {
                NetEvent::Packet(name) => {
                    ctx.mods.dispatch(Hook::PreReceive, &Payload { packet: Some(name), ..Payload::default() });
                }
                NetEvent::Status(s) => self.status = s,
                NetEvent::World(e) => self.event(e, ctx),
                NetEvent::Joined { pos, yaw, pitch, creative, name, runtime_id } => {
                    self.player.teleport(pos);
                    (self.player.yaw, self.player.pitch) = (yaw, pitch);
                    self.set_creative(creative);
                    self.runtime_id = runtime_id;
                    self.joined = true;
                    if !name.is_empty() {
                        self.chat.info(format!("§7Joined {name}"));
                    }
                }
                NetEvent::Teleport { pos, yaw, pitch } => {
                    self.player.teleport(pos);
                    self.player.yaw = yaw.unwrap_or(self.player.yaw);
                    self.player.pitch = pitch.unwrap_or(self.player.pitch);
                }
                NetEvent::Knockback(m) => self.player.knockback(m),
                NetEvent::Health(h) => {
                    if h < self.player.health {
                        self.hurt = 1.0;
                    }
                    self.player.health = h;
                    if h <= 0.0 && !self.dead {
                        self.die(ctx);
                    }
                }
                NetEvent::GameMode(c) => self.set_creative(c),
                NetEvent::Respawned => self.dead = false,
                NetEvent::Inventory { slots } => {
                    self.inventory.slots = slots;
                    self.inventory.normalize();
                }
                NetEvent::Slot { slot, item } => {
                    if let Some(s) = self.inventory.slots.get_mut(slot) {
                        *s = item;
                    }
                }
                NetEvent::Title(t) => self.title = Some((t, Instant::now())),
                NetEvent::Commands(mut c) => {
                    c.sort();
                    self.commands = c;
                }
                NetEvent::ServerPacks(p) => self.outcomes.push(Outcome::ServerPacks(p)),
                NetEvent::Ping(ms) => self.ping = Some(ms),
                NetEvent::Transfer { host, port } => self.outcomes.push(Outcome::Connect { host, port }),
                NetEvent::Closed(reason) => self.outcomes.push(Outcome::Leave(reason)),
            }
        }
    }

    fn retarget(&mut self) {
        let eye = self.player.eye(1.0);
        let dir = look_dir(self.player.yaw, self.player.pitch);
        let rules = self.rules();
        self.target = self.world.raycast(eye, dir, rules.reach.into());
        let block = self.target.map_or(f64::INFINITY, |t| t.2.distance(eye));
        self.target_entity = self.world.raycast_entity(eye, dir, rules.attack_reach.into(), self.runtime_id).filter(|e| e.1 < block);
    }

    fn refresh_schematic(&mut self, ctx: &Ctx<'_>) {
        let Some(p) = &self.placement else {
            self.ghosts.clear();
            self.materials.clear();
            return;
        };
        if self.ticks.is_multiple_of(10) {
            self.ghosts = if p.visible && ctx.suite.active("schematic").is_some() { p.mismatches(&self.world, 20_000) } else { vec![] };
        }
        if self.ticks.is_multiple_of(40) {
            self.materials = p.materials(&self.world);
        }
    }

    pub fn load_schematic(&mut self, path: &std::path::Path) -> anyhow::Result<()> {
        let s = crate::schematics::Schematic::load(path)?;
        let origin = self.target.map_or(self.player.pos.floor().as_ivec3(), |t| t.0 + t.1);
        self.chat.info(format!("§aPlaced {} ({} blocks) at {} {} {}", s.name, s.block_count(), origin.x, origin.y, origin.z));
        self.placement = Some(Placement::new(std::sync::Arc::new(s), origin));
        self.ticks = self.ticks.next_multiple_of(40) - 1; // refresh right away
        Ok(())
    }

    /// Free-camera flight in the replay viewer.
    fn fly_replay(&mut self, dt: f64, ctx: &Ctx<'_>) {
        let i = self.input(ctx);
        let speed = if ctx.keys.is_down(Action::Sprint) { 40.0 } else { 12.0 } * dt;
        let (f, r) = (look_dir(self.player.yaw, self.player.pitch), look_dir(self.player.yaw + 90.0, 0.0));
        let up = f64::from(u8::from(i.jump)) - f64::from(u8::from(i.sneak));
        self.player.pos += (f * i.movement.y + r * i.movement.x).as_dvec3() * speed + DVec3::Y * up * speed;
        self.player.prev_pos = self.player.pos;
    }

    // ---- chat commands -------------------------------------------------------------------------

    pub fn say(&mut self, text: &str, ctx: &mut Ctx<'_>) {
        if let Some(w) = text.strip_prefix("/waypoint") {
            let n = w.trim();
            let n = if n.is_empty() { format!("Waypoint {}", self.waypoints.len() + 1) } else { n.to_string() };
            self.add_waypoint(n, self.player.pos, false);
            return;
        }
        if matches!(text, "/pos1" | "/pos2") {
            let p = self.target.map_or(self.player.pos.floor().as_ivec3(), |t| t.0);
            if text == "/pos1" { self.selection.0 = Some(p) } else { self.selection.1 = Some(p) }
            self.chat.info(format!("§aSelection corner set to {} {} {}", p.x, p.y, p.z));
            return;
        }
        if ctx.mods.dispatch(Hook::PreSend, &Payload { packet: Some("Text"), message: Some(text), ..Payload::default() }) {
            return;
        }
        match &self.backend {
            Backend::Multi(s) => s.send(Command::Chat(text.into())),
            Backend::Single(_) if text.starts_with('/') => {
                if let Err(e) = self.command(text[1..].trim(), ctx) {
                    self.chat.info(format!("§c{e}"));
                }
            }
            Backend::Single(_) => {
                let e = WorldEvent::Chat { sender: ctx.config.username.clone(), message: text.into() };
                self.event(e, ctx);
            }
            Backend::Replay => {}
        }
    }

    fn command(&mut self, line: &str, ctx: &mut Ctx<'_>) -> Result<(), String> {
        let a: Vec<&str> = line.split_whitespace().collect();
        let num = |i: usize, base: f64| -> Result<f64, String> {
            let s = a.get(i).ok_or("Missing coordinate")?;
            match s.strip_prefix('~') {
                Some("") => Ok(base),
                Some(r) => r.parse::<f64>().map(|v| v + base),
                None => s.parse(),
            }
            .map_err(|_| format!("{s} is not a number"))
        };
        match a.first().copied().unwrap_or_default() {
            "time" => {
                let v = a.last().copied().unwrap_or_default();
                let day = self.world.time.div_euclid(24000) * 24000;
                let t = match (a.get(1).copied(), v) {
                    (Some("add"), n) => self.world.time + n.parse::<i64>().map_err(|_| "Usage: /time add <ticks>")?,
                    (_, "day") => day + 1000,
                    (_, "noon") => day + 6000,
                    (_, "night") => day + 13000,
                    (_, "midnight") => day + 18000,
                    (_, n) => n.parse().map_err(|_| "Usage: /time set <day|noon|night|midnight|ticks>")?,
                };
                self.event(WorldEvent::Time(t), ctx);
                self.chat.info(format!("Set the time to {t}"));
            }
            "tp" => {
                let p = self.player.pos;
                let to = DVec3::new(num(1, p.x)?, num(2, p.y)?, num(3, p.z)?);
                if !to.is_finite() || to.abs().max_element() > 3e7 {
                    return Err("That is outside the world".into());
                }
                self.player.teleport(to);
            }
            "gamemode" => {
                let c = match a.get(1).copied() {
                    Some("creative" | "c" | "1") => true,
                    Some("survival" | "s" | "0") => false,
                    _ => return Err("Usage: /gamemode <survival|creative>".into()),
                };
                self.set_creative(c);
                self.player.spectator = false;
                self.chat.info(format!("Game mode is now {}", if c { "Creative" } else { "Survival" }));
            }
            "give" => {
                let name = a.get(1).ok_or("Usage: /give <block> [count]")?;
                let name = if name.contains(':') { name.to_string() } else { format!("minecraft:{name}") };
                if !is_block(&name) {
                    return Err(format!("{name} is not a known block"));
                }
                let n = a.get(2).map_or(Ok(1), |n| n.parse::<u8>()).map_err(|_| "Count must be 1-255")?.max(1);
                let left = self.inventory.add(&name, n);
                self.chat.info(format!("Gave {} {}", n - left, crate::world::block::display_name(&name)));
            }
            "seed" => self.chat.info(format!("Seed: {}", self.world.seed as i64)),
            "weather" => {
                let rain = if a.get(1) == Some(&"clear") { 0.0 } else { 1.0 };
                self.event(WorldEvent::Weather { rain }, ctx);
            }
            "clear" => self.inventory = Inventory::default(),
            "spawn" => self.respawn(),
            "help" => self.chat.info(format!("Commands: /{}", COMMANDS.join(", /"))),
            c => return Err(format!("Unknown command: {c}")),
        }
        Ok(())
    }

    // ---- presentation --------------------------------------------------------------------------

    pub fn camera(&self, ctx: &Ctx<'_>, pose: Option<crate::replay::viewer::Pose>) -> Camera {
        if let Some(p) = pose {
            return Camera { pos: p.pos, yaw: p.yaw, pitch: p.pitch, roll: 0.0, fov: p.fov };
        }
        let a = self.alpha();
        let eye = if self.is_replay() { self.player.pos } else { self.player.eye(a) };
        let mut c = Camera { pos: eye, yaw: self.player.yaw, pitch: self.player.pitch, roll: 0.0, fov: ctx.config.fov / self.zoom };
        if self.is_replay() {
            return c;
        }
        if self.player.sprinting && self.zoom < 1.01 {
            c.fov *= 1.08;
        }
        let tilt = ctx.suite.active("no_hurt_cam").map_or(1.0, |m| m.f("strength"));
        c.roll = (self.hurt * std::f32::consts::PI).sin() * 7.0 * tilt;
        let third = self.perspective != Perspective::First || self.freelook.is_some();
        if let Some(f) = self.freelook {
            c.yaw += f.x;
            c.pitch = (c.pitch + f.y).clamp(-90.0, 90.0);
        } else if self.perspective == Perspective::Front {
            c.yaw += 180.0;
            c.pitch = -c.pitch;
        }
        if third {
            let far = ctx.suite.active("freelook").filter(|_| self.freelook.is_some()).map_or(4.0, |m| m.f("distance"));
            let back = -c.dir();
            let d = self.world.raycast(eye, back, far.into()).map_or(f64::from(far), |h| (h.2.distance(eye) - 0.3).max(0.2));
            c.pos = eye + back.as_dvec3() * d;
        } else if let Some(m) = ctx.suite.active("view_bob") {
            let phase = (self.prev_bob + (self.bob - self.prev_bob) * a) * 2.4;
            let speed = ((self.player.pos - self.player.prev_pos).with_y(0.0).length() * 4.0).min(1.0) as f32;
            let s = m.f("strength") * speed * if self.player.on_ground { 1.0 } else { 0.0 };
            c.pos += (c.right() * phase.sin() * 0.05 * s + Vec3::Y * -(phase.cos().abs()) * 0.06 * s).as_dvec3();
            c.roll += phase.sin() * 0.5 * s;
        }
        c
    }

    pub fn environment(&self, ctx: &Ctx<'_>) -> Environment {
        let s = &ctx.suite;
        let held = self.inventory.held().or(self.inventory.offhand.as_ref()).map_or(0, |i| emission(&i.name));
        let radius = ctx.config.render_distance.max(ctx.config.lod_distance);
        let mut e = Environment {
            time: s.active("time_changer").map_or_else(|| self.world.time.rem_euclid(24000) as f32, |m| m.f("time")),
            clock: self.clock as f32,
            rain: s.active("weather").map_or(self.world.rain, |m| m.f("rain")),
            fullbright: s.active("fullbright").map_or(0.0, |m| m.f("gamma")),
            held_light: s.active("dynamic_light").filter(|_| held > 0).map_or(0.0, |m| m.f("range").min(held as f32)),
            sky: s.active("custom_sky").map(|m| {
                let c = |k: &str| {
                    let c = m.color(k, self.clock);
                    [c[0], c[1], c[2]].map(|v| f32::from(v) / 255.0)
                };
                (c("top"), c("horizon"))
            }),
            view_distance: (radius * 16) as f32,
            motion_blur: s.active("motion_blur").map_or(0.0, |m| m.f("strength")),
            dimension: self.world.dimension,
            ..Environment::default()
        };
        let cam = self.player.eye(self.alpha()).floor().as_ivec3();
        let reg = registry();
        e.underwater = !self.is_replay() && reg.def(self.world.block(cam)).name.ends_with("water");
        e
    }

    /// Builds everything that is not terrain. `extra` lines come from the replay path preview.
    pub fn scene(&self, cam: &Camera, ctx: &mut Ctx<'_>, own_model: bool) -> Scene {
        let mut s = Scene::default();
        let a = self.alpha();
        let eye = cam.pos;
        let rel = |p: DVec3| (p - eye).as_vec3();
        let light = |p: DVec3| {
            let b = p.floor().as_ivec3();
            let sky = self.world.surface(b.x, b.z).is_none_or(|h| b.y + 1 >= h);
            (if sky { 255 } else { 90 }, 40)
        };
        let hurt_color = ctx.suite.active("hit_color").map_or([255, 0, 0, 110], |m| m.color("color", self.clock));
        let physics = ctx.suite.active("item_physics").map(|m| m.choice("mode") == 1);
        for e in self.world.entities.values() {
            if e.state.id == self.runtime_id && !self.is_replay() {
                continue;
            }
            let pos = e.lerp_pos(a);
            if pos.distance_squared(eye) > 128.0 * 128.0 {
                continue;
            }
            // Do not draw the head we are looking out of.
            if self.is_replay() && pos.distance_squared(eye - DVec3::Y * 1.62) < 0.3 {
                continue;
            }
            let (sky, block) = light(pos);
            let look = Look { color: [255; 4], overlay: if e.hurt_ticks > 0 { hurt_color } else { [0; 4] }, sky, block, unlit: false };
            let yaw = e.prev_yaw + wrap_degrees(e.state.yaw - e.prev_yaw) * a;
            if e.state.kind == "minecraft:item" {
                let c = self.item_color(&e.state.name, ctx.terrain);
                entity::item(&mut s, rel(pos), self.clock as f32 + (e.state.id % 7) as f32, c, physics, look);
            } else if let Some(u) = e.state.uuid.filter(|_| e.state.kind == "minecraft:player") {
                let speed = ((e.state.pos - e.prev_pos).with_y(0.0).length() * 5.0).min(1.0) as f32;
                let skin = self.world.skins.get(&u).unwrap_or(&self.local_skin);
                let key = if self.world.skins.contains_key(&u) { u } else { LOCAL_SKIN };
                let pose = Pose { walk: e.walk_phase, speed, swing: f32::from(e.swing_ticks) / 6.0, sneak: e.sneaking, body_yaw: yaw, head_yaw: e.state.head_yaw, pitch: e.state.pitch };
                entity::player(&mut s, key, skin, rel(pos), pose, look);
            } else {
                entity::mob(&mut s, e, rel(pos), yaw, look);
            }
            if let Some(m) = ctx.suite.active("hitboxes").filter(|_| self.rules().hitboxes) {
                let (w, h) = e.size();
                let c = m.color("color", self.clock);
                let p = rel(pos);
                s.wire_box(p - Vec3::new(w / 2.0, 0.0, w / 2.0), p + Vec3::new(w / 2.0, h, w / 2.0), c);
                let head = p + Vec3::Y * h * 0.85;
                s.line(head, head + look_dir(e.state.head_yaw, e.state.pitch) * 2.0, [40, 90, 255, 255]);
            }
        }
        ctx.mods.dispatch(Hook::AfterEntities, &Payload::default());
        if own_model && !self.is_replay() {
            let p = &self.player;
            let pos = p.prev_pos.lerp(p.pos, f64::from(a));
            let (sky, block) = light(pos);
            let speed = ((p.pos - p.prev_pos).with_y(0.0).length() * 5.0).min(1.0) as f32;
            let pose = Pose { walk: self.bob * 4.0, speed, swing: self.swing, sneak: p.sneaking && !p.flying, body_yaw: p.yaw, head_yaw: p.yaw, pitch: p.pitch };
            let look = Look { color: [255; 4], overlay: if self.hurt > 0.3 { hurt_color } else { [0; 4] }, sky, block, unlit: false };
            entity::player(&mut s, LOCAL_SKIN, &self.local_skin, rel(pos), pose, look);
        }
        if let Some((p, ..)) = self.target.filter(|_| !self.hud_hidden && !self.is_replay())
            && let Some(m) = ctx.suite.active("block_outline")
        {
            let props = *registry().props(self.world.block(p));
            let (line, fill) = (m.color("color", self.clock), m.color("fill", self.clock));
            for (lo, hi) in props.boxes() {
                let (lo, hi) = (rel(p.as_dvec3()) + lo - 0.002, rel(p.as_dvec3()) + hi + 0.002);
                s.wire_box(lo, hi, line);
                if fill[3] > 0 {
                    s.fill_box(lo, hi, fill);
                }
            }
            if let Some(b) = self.breaking.map(|b| b.1).filter(|b| *b > 0.02) {
                let o = rel(p.as_dvec3());
                s.fill_box(o - 0.004, o + 1.004, [0, 0, 0, (b.min(1.0) * 130.0) as u8]);
            }
        }
        self.overlays(&mut s, eye, ctx);
        let (right, up) = (cam.right(), cam.up());
        for p in &self.particles {
            s.particle(rel(p.pos), 0.1, right, up, [p.color[0], p.color[1], p.color[2], (p.life.min(0.3) / 0.3 * 255.0) as u8]);
        }
        if self.world.rain > 0.1 || ctx.suite.active("weather").is_some_and(|m| m.f("rain") > 0.1) {
            self.rain(&mut s, eye, right);
        }
        ctx.mods.dispatch(Hook::RenderLast, &Payload::default());
        s
    }

    fn rain(&self, s: &mut Scene, eye: DVec3, right: Vec3) {
        let base = eye.floor().as_ivec3();
        for i in 0..700 {
            let h = crate::world::worldgen::hash3(77, i, 0, 0);
            let (x, z) = (base.x + (h % 25) as i32 - 12, base.z + (h >> 8) as i32 % 25 - 12);
            let fall = ((self.clock * 14.0 + (h >> 16) as f64 % 20.0) % 20.0) as f32;
            let y = eye.y as f32 + 10.0 - fall;
            if self.world.surface(x, z).is_some_and(|g| y < g as f32) {
                continue;
            }
            let p = (DVec3::new(f64::from(x) + (h >> 24 & 255) as f64 / 255.0, y.into(), f64::from(z) + (h >> 32 & 255) as f64 / 255.0) - eye).as_vec3();
            s.line(p, p + Vec3::Y * 0.6 + right * 0.02, [140, 165, 220, 120]);
        }
    }

    fn overlays(&self, s: &mut Scene, eye: DVec3, ctx: &Ctx<'_>) {
        let rel = |p: DVec3| (p - eye).as_vec3();
        if let Some(m) = ctx.suite.active("chunk_borders") {
            let c = m.color("color", self.clock);
            let base = (eye / 16.0).floor() * 16.0;
            let (lo, hi) = (f64::from(crate::world::MIN_Y), f64::from(crate::world::MAX_Y));
            for i in 0..=4 {
                let o = f64::from(i) * 4.0;
                for (x, z) in [(o, 0.0), (o, 16.0), (0.0, o), (16.0, o)] {
                    let p = DVec3::new(base.x + x, 0.0, base.z + z);
                    let c = if i % 4 == 0 { c } else { [c[0], c[1], c[2], c[3] / 3] };
                    s.line(rel(p.with_y(lo)), rel(p.with_y(hi)), c);
                }
            }
            let mut y = (eye.y / 16.0).floor() * 16.0 - 32.0;
            while y <= eye.y + 48.0 {
                let p = |x: f64, z: f64| rel(DVec3::new(base.x + x, y, base.z + z));
                for (a, b) in [((0.0, 0.0), (16.0, 0.0)), ((16.0, 0.0), (16.0, 16.0)), ((16.0, 16.0), (0.0, 16.0)), ((0.0, 16.0), (0.0, 0.0))] {
                    s.line(p(a.0, a.1), p(b.0, b.1), c);
                }
                y += 16.0;
            }
        }
        if let Some(m) = ctx.suite.active("waypoints").filter(|m| m.on("beam")) {
            let _ = m;
            for w in self.waypoints.iter().filter(|w| w.dimension == self.world.dimension && w.pos.distance_squared(eye) < 4e6) {
                s.beam(w.pos, eye, w.color);
            }
        }
        if let (Some(a), Some(b)) = (self.selection.0, self.selection.1) {
            let (lo, hi) = (a.min(b).as_dvec3(), (a.max(b) + 1).as_dvec3());
            s.wire_box(rel(lo) - 0.01, rel(hi) + 0.01, [90, 220, 255, 255]);
        }
        let Some(p) = &self.placement else { return };
        if !p.visible {
            return;
        }
        s.wire_box(rel(p.origin.as_dvec3()) - 0.01, rel((p.origin + p.size()).as_dvec3()) + 0.01, [255, 160, 40, 255]);
        let Some(m) = ctx.suite.active("schematic") else { return };
        let (alpha, range, extra) = (m.f("opacity"), f64::from(m.f("range")), m.on("extra"));
        for (at, v) in &self.ghosts {
            let o = at.as_dvec3();
            if o.distance_squared(eye) > range * range || (*v == Verdict::Extra && !extra) {
                continue;
            }
            let mut c = v.color();
            if *v == Verdict::Missing {
                // Tinted by the block that belongs here.
                let id = p.expected(*at).unwrap_or_default();
                let b = ctx.terrain.colors.get(id.0 as usize).copied().unwrap_or([128; 3]);
                (0..3).for_each(|i| c[i] = c[i] * 0.45 + f32::from(b[i]) / 255.0 * 0.55);
                for (lo, hi) in registry().props(id).boxes() {
                    s.fill_box(rel(o) + lo + 0.03, rel(o) + hi - 0.03, entity::bytes([c[0], c[1], c[2], c[3] * alpha * 1.6]));
                }
            } else {
                s.fill_box(rel(o) - 0.005, rel(o) + 1.005, entity::bytes([c[0], c[1], c[2], c[3] * alpha]));
                s.wire_box(rel(o) - 0.006, rel(o) + 1.006, entity::bytes([c[0], c[1], c[2], alpha]));
            }
        }
    }

    /// Adds world-space boxes drawn by mods; returns their screen-space draws.
    pub fn mod_draws(scene: &mut Scene, eye: DVec3, draws: Vec<Draw>) -> Vec<Draw> {
        draws
            .into_iter()
            .filter(|d| {
                if let Draw::Box { min, max, color } = d {
                    let r = |p: &[f32; 3]| (Vec3::from(*p).as_dvec3() - eye).as_vec3();
                    scene.wire_box(r(min), r(max), color.to_be_bytes());
                    false
                } else {
                    true
                }
            })
            .collect()
    }

    /// First-person hand and held block, in camera space.
    pub fn view_model(&self, s: &mut Scene, cam: &Camera, terrain: &Terrain) {
        if self.is_replay() || self.player.spectator || self.zoom > 1.5 {
            return;
        }
        let (f, r, u) = (cam.dir(), cam.right(), cam.up());
        let t = (self.swing * std::f32::consts::PI).sin();
        // Placed by FOV so it keeps its spot on screen.
        let k = (cam.fov.to_radians() / 2.0).tan() / 0.7;
        let at = f * (0.62 + t * 0.12) + r * (0.42 - t * 0.2) * k + u * (-0.36 + t * 0.12) * k;
        let c = match self.inventory.held() {
            Some(i) => self.item_color(&i.name, terrain),
            None => [224, 172, 125],
        };
        let look = Look { color: [c[0], c[1], c[2], 255], overlay: [0; 4], sky: 255, block: 60, unlit: false };
        let m = glam::Mat4::from_cols(r.extend(0.0), u.extend(0.0), (-f).extend(0.0), at.extend(1.0)) * glam::Mat4::from_rotation_y(0.7) * glam::Mat4::from_rotation_x(-t * 0.9);
        let block = self.inventory.held().and_then(|i| {
            let reg = registry();
            reg.find(&i.name, &reg.default_states(&i.name)).map(|b| (b, reg.props(b).tint, reg.props(b).layer))
        });
        if let Some((b, tint, layer)) = block
            && let Some(f) = terrain.faces.get(b.0 as usize)
        {
            let faces = f.map(|l| &terrain.layers[usize::from(l)]);
            let cutout = layer != crate::world::block::Layer::Solid;
            entity::textured_block(s, m, 0.11, faces, crate::render::mesh::tint_rgb(1, tint), cutout, look);
            return;
        }
        let h = if self.inventory.held().is_some() { Vec3::splat(0.11) } else { Vec3::new(0.055, 0.055, 0.2) };
        entity::model_box(s, m, -h, h, look);
    }

    pub fn item_color(&self, name: &str, terrain: &Terrain) -> [u8; 3] {
        let id = {
            let reg = registry();
            let states = reg.default_states(name);
            reg.find(name, &states)
        };
        id.and_then(|i| terrain.colors.get(i.0 as usize).copied()).unwrap_or_else(|| {
            let h = name.bytes().fold(5u32, |h, b| h.wrapping_mul(31) ^ u32::from(b));
            [100 + (h % 120) as u8, 100 + (h / 121 % 120) as u8, 100 + (h / 14_641 % 120) as u8]
        })
    }

    /// Saves and closes. Any recording in progress is finished first.
    pub fn close(mut self, paths: &Paths) -> anyhow::Result<()> {
        if self.recorder.is_some() {
            self.toggle_recording(paths);
        }
        self.save_waypoints();
        if let Backend::Single(s) = self.backend {
            let save = PlayerSave {
                pos: (!self.dead).then_some(self.player.pos),
                yaw: self.player.yaw,
                pitch: self.player.pitch,
                inventory: self.inventory,
                health: Some(if self.dead { 20.0 } else { self.player.health }),
            };
            s.close(&self.world, &save)?;
        }
        Ok(())
    }
}

/// Whether an item can be placed as a block.
pub fn is_block(name: &str) -> bool {
    let reg = registry();
    if reg.has_vanilla() { reg.vanilla_names().any(|n| n == name) } else { true }
}

fn emission(name: &str) -> u8 {
    let reg = registry();
    let s = reg.default_states(name);
    match reg.find(name, &s) {
        Some(id) => reg.props(id).emission,
        None if name.contains("torch") || name.contains("lantern") || name == "minecraft:glowstone" => 14,
        None => 0,
    }
}

/// Ensures item stacks refer to interned blocks so icons and colours resolve.
pub fn intern_items<'a>(items: impl Iterator<Item = &'a ItemStack>) {
    for i in items {
        let missing = {
            let reg = registry();
            is_block(&i.name) && reg.find(&i.name, &reg.default_states(&i.name)).is_none()
        };
        if missing {
            crate::world::block::registry_mut().intern_name(&i.name);
        }
    }
}
