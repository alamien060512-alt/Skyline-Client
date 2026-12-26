//! The application without a window: launcher gate, menus, the running game and rendering. The
//! desktop and Android shells feed it input and a texture to draw into.

use crate::assets::terrain::Terrain;
use crate::assets::{downloader, icon};
use crate::cli::{LaunchArgs, split_host_port};
use crate::config::{Config, ExternalServer, load_servers, save_servers};
use crate::game::{Backend, Ctx, Game, Outcome};
use crate::launcher::{self, Launcher};
use crate::mods::fabric_loader::{Draw, ModLoader};
use crate::mods::flarial_suite::Suite;
use crate::net::service::{Event as AccountEvent, Request, Service, Target};
use crate::net::session::JoinRequest;
use crate::packs::installer::{Installed, Watcher};
use crate::packs::{PackKind, PackStack, installer, modrinth};
use crate::qol::keybinds::{Action, ChordState, Transition};
use crate::render::camera::Camera;
use crate::render::debug_overlay::DebugInfo;
use crate::render::entity::{LOCAL_SKIN, Scene};
use crate::render::gpu::Gpu;
use crate::render::lod::LodStore;
use crate::render::renderer::{Environment, Renderer};
use crate::render::shaderpack::{self, ShaderPack};
use crate::replay::exporter::{ExportJob, VideoSettings};
use crate::replay::viewer::{CameraMode, Viewer};
use crate::storage::paths::{Paths, sanitize, timestamp};
use crate::ui::hud::{HudData, Icons};
use crate::ui::ingame::{InGame, Panel};
use crate::ui::main_menu::{Menu, Remote, Shared, Tab};
use crate::ui::mod_menu::ModMenu;
use crate::ui::replay::ReplayUi;
use crate::ui::touch::TouchState;
use crate::ui::{UiAction, hud, hud_editor, theme};
use crate::world::leveldb;
use crate::world::worldgen::Generator;
use anyhow::{Context, Result};
use crossbeam_channel::{Receiver, Sender, unbounded};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Results of background work, applied on the main thread.
enum Job {
    Installed(Result<Vec<Installed>>),
    Hits(Result<Vec<modrinth::Hit>>),
    Exported(Result<PathBuf>),
    Skin(uuid::Uuid, crate::world::events::SkinData),
    Picked(Vec<PathBuf>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ToastKind {
    Info,
    Error,
}
struct Toast {
    text: String,
    kind: ToastKind,
    at: Instant,
}

/// What the shell must do after a frame.
#[derive(Default)]
pub struct Shell {
    pub grab_cursor: bool,
    pub toggle_fullscreen: bool,
    pub quit: bool,
    pub vsync: bool,
    pub show_keyboard: bool,
}

pub struct App {
    pub paths: Paths,
    pub config: Config,
    pub renderer: Renderer,
    pub ctx: egui::Context,
    egui: egui_wgpu::Renderer,
    launcher: Launcher,
    service: Service,
    gamertag: Option<String>,
    xuid: Option<String>,
    suite: Suite,
    mods: ModLoader,
    packs: PackStack,
    server_packs: Vec<PathBuf>,
    terrain: Terrain,
    menu: Menu,
    ingame: InGame,
    mod_menu: ModMenu,
    hud_edit: bool,
    icons: Icons,
    logo: egui::TextureHandle,
    minimap: Option<egui::TextureHandle>,
    minimap_at: Instant,
    game: Option<Game>,
    /// Server name while a connection is being opened.
    connecting: Option<String>,
    viewer: Option<Viewer>,
    replay_ui: ReplayUi,
    export: Option<(ExportJob, f64)>,
    keys: ChordState,
    touch: TouchState,
    download: Option<downloader::Download>,
    assets_ready: bool,
    watcher: Watcher,
    jobs: (Sender<Job>, Receiver<Job>),
    toasts: Vec<Toast>,
    pending_connect: Option<(String, u16)>,
    pending_open: Option<PathBuf>,
    /// Tab shown on top of a paused game.
    overlay_tab: Option<Tab>,
    screenshot: bool,
    fps: f32,
    last: Instant,
    dirty_config: Option<Instant>,
    shell: Shell,
    presence: Presence,
    start: Instant,
    relay_queried: std::collections::HashSet<uuid::Uuid>,
}

impl App {
    pub fn new(gpu: Gpu, format: wgpu::TextureFormat, args: LaunchArgs) -> Result<Self> {
        let paths = Paths::resolve(args.minecraft_dir.as_deref())?;
        log::info!("using {} ({:?})", paths.root.display(), paths.kind);
        let first = !paths.client_config().exists();
        let mut config = Config::load(&paths);
        if first {
            config.resource_packs = crate::packs::read_global(&paths);
        }
        if let Some(u) = args.username.as_ref().filter(|u| !u.trim().is_empty()) {
            config.username = u.trim().chars().take(16).collect();
        }
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let logo = ctx.load_texture("logo", icon::egui_image(), Default::default());
        let egui = egui_wgpu::Renderer::new(&gpu.device, format, Default::default());
        let max_layers = gpu.max_layers;
        let mut renderer = Renderer::new(gpu, format);
        let assets_ready = downloader::is_ready(&paths);
        if assets_ready && let Err(e) = downloader::load_block_states(&paths) {
            log::error!("block states: {e:#}");
        }
        let packs = PackStack::load(&paths, &config);
        let terrain = Terrain::build(&packs, max_layers);
        renderer.sync_blocks(&terrain, true);
        let mut suite = Suite::default();
        if let Some(p) = &args.profile {
            config.profile = sanitize(p);
        }
        let mut saved_mods = Default::default();
        if let Some(doc) = read_profile(&paths, &config.profile) {
            suite.load(&doc["modules"]);
            saved_mods = serde_json::from_value(doc["mods"].clone()).unwrap_or_default();
        } else if args.profile.is_some() {
            log::warn!("profile {} does not exist yet; starting from defaults", config.profile);
        }
        let mods = ModLoader::load_dir(&paths.dir("mods"), &saved_mods);
        let service = Service::start(paths.auth_cache(), config.device_id);
        service.send(Request::Restore);
        if let Some((name, host, port)) = args.add_server.clone() {
            let mut s = load_servers(&paths);
            if !s.iter().any(|s| s.host == host && s.port == port) {
                s.push(ExternalServer { name, host, port });
                save_servers(&paths, &s)?;
            }
        }
        ctx.set_zoom_factor(config.gui_scale);
        let mut app = Self {
            watcher: Watcher::new(&paths),
            launcher: Launcher::for_platform(),
            pending_connect: args.target(),
            pending_open: args.open_file.clone(),
            paths,
            config,
            renderer,
            ctx,
            egui,
            service,
            gamertag: None,
            xuid: None,
            suite,
            mods,
            packs,
            server_packs: vec![],
            terrain,
            menu: Menu::default(),
            ingame: InGame::default(),
            mod_menu: ModMenu::default(),
            hud_edit: false,
            icons: Icons::default(),
            logo,
            minimap: None,
            minimap_at: Instant::now(),
            game: None,
            connecting: None,
            viewer: None,
            replay_ui: ReplayUi::default(),
            export: None,
            keys: ChordState::default(),
            touch: TouchState::default(),
            download: None,
            assets_ready,
            jobs: unbounded(),
            toasts: vec![],
            overlay_tab: None,
            screenshot: false,
            fps: 0.0,
            last: Instant::now(),
            dirty_config: None,
            shell: Shell::default(),
            presence: Presence::default(),
            start: Instant::now(),
            relay_queried: Default::default(),
        };
        app.menu.show_eula = !app.assets_ready && !app.config.eula_accepted;
        app.refresh_lists();
        app.sync_skin();
        app.apply_shader();
        Ok(app)
    }

    fn toast(&mut self, text: impl Into<String>, kind: ToastKind) {
        let text = text.into();
        if kind == ToastKind::Error {
            log::error!("{text}");
        }
        self.toasts.push(Toast { text, kind, at: Instant::now() });
    }

    fn report<T>(&mut self, r: Result<T>, what: &str) -> Option<T> {
        r.map_err(|e| self.toast(format!("{what}: {e:#}"), ToastKind::Error)).ok()
    }

    fn refresh_lists(&mut self) {
        let m = &mut self.menu;
        m.worlds = leveldb::list_worlds(&self.paths.worlds());
        m.servers = load_servers(&self.paths);
        m.packs = crate::packs::list(&self.paths);
        m.skins = crate::wardrobe::files(&self.paths, "skins");
        m.capes = crate::wardrobe::files(&self.paths, "capes");
        m.shaders = shaderpack::list(&self.paths.shared_dirs("shaderpacks")).into_iter().map(|s| s.0).collect();
        let files = |dir: &str, ext: &[&str]| -> Vec<PathBuf> {
            let mut v: Vec<PathBuf> = std::fs::read_dir(self.paths.dir(dir))
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| ext.iter().any(|e| x.eq_ignore_ascii_case(e))))
                .collect();
            v.sort();
            v
        };
        m.schematics = files("schematics", &["litematic", "schem"]);
        m.replays = files("replays", &["mcreplay"]).into_iter().filter_map(|p| Some((p.clone(), crate::replay::recorder::read_header(&p).ok()?))).collect();
        m.replays.sort_by(|a, b| b.1.recorded_at.cmp(&a.1.recorded_at));
        m.profiles = files("profiles", &["json"])
            .into_iter()
            .filter_map(|p| Some(p.file_stem()?.to_string_lossy().into_owned()))
            .filter(|n| !n.starts_with("waypoints_"))
            .collect();
    }

    // ---- packs, shaders, skins -----------------------------------------------------------------

    /// Rebuilds the pack stack and swaps the block atlas between two frames.
    fn reload_packs(&mut self) {
        self.packs = PackStack::load(&self.paths, &self.config);
        for p in self.server_packs.clone() {
            if let Err(e) = self.packs.push_server_pack(&p) {
                log::warn!("server pack: {e:#}");
            }
        }
        self.terrain = Terrain::build(&self.packs, self.renderer.gpu.max_layers);
        self.renderer.sync_blocks(&self.terrain, true);
        self.icons.clear();
        if let Some(g) = &mut self.game {
            g.world.mark_all(); // texture layers moved
        }
        if let Err(e) = crate::packs::write_global(&self.paths, &self.config) {
            log::warn!("global_resource_packs.json: {e:#}");
        }
        self.reset_lod();
    }

    fn reset_lod(&mut self) {
        let Some(g) = &self.game else {
            self.renderer.terrain.set_lod(None);
            return;
        };
        let generator = match &g.backend {
            Backend::Single(s) => Some(s.generator.clone()),
            _ => None,
        };
        let id = crate::util::sha256_hex(format!("{}|{}|{}", g.name, g.world.seed, g.world.dimension).as_bytes());
        let dir = self.paths.dir("lod_cache").join(&id[..16]);
        self.renderer.terrain.set_lod(Some(LodStore::new(dir, generator, self.terrain.colors.clone())));
    }

    fn apply_shader(&mut self) {
        let Some(name) = self.config.shader_pack.clone() else {
            self.renderer.set_pack(None);
            return;
        };
        let found = shaderpack::list(&self.paths.shared_dirs("shaderpacks")).into_iter().find(|s| s.0 == name);
        let Some((_, path)) = found else {
            self.toast(format!("Shader pack {name} was not found"), ToastKind::Error);
            self.renderer.set_pack(None);
            return;
        };
        let chosen = self.config.shader_options.get(&name).cloned().unwrap_or_default();
        let cache = self.paths.dir("shaderpacks").join(".cache");
        let r = ShaderPack::load(&self.renderer.gpu, &path, &chosen, Some(cache));
        match self.report(r, &name) {
            Some(p) => {
                if !p.meta.problems.is_empty() {
                    self.toast(format!("{name}: {} program(s) could not be used", p.meta.problems.len()), ToastKind::Info);
                }
                self.renderer.set_pack(Some(p));
            }
            None => self.renderer.set_pack(None),
        }
    }

    fn sync_skin(&mut self) {
        let s = crate::wardrobe::local_skin(&self.paths, &self.config);
        let tex = |w: u32, h: u32, d: &[u8], n: &str| self.ctx.load_texture(n, egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], d), egui::TextureOptions::NEAREST);
        self.icons.skin = Some(tex(s.width, s.height, &s.rgba, "skin"));
        self.icons.cape = s.cape.as_ref().map(|(w, h, d)| tex(*w, *h, d, "cape"));
        if let Some(g) = &mut self.game {
            g.set_skin(&s);
        }
        self.publish_cosmetics(s);
    }

    fn relay(&self) -> Option<crate::wardrobe::relay::Relay> {
        let url = self.config.cosmetic_relay_url.trim();
        if url.is_empty() {
            return None;
        }
        crate::wardrobe::relay::Relay::new(url, self.paths.dir("vanilla_cache").join("cosmetics")).map_err(|e| log::warn!("{e:#}")).ok()
    }

    fn publish_cosmetics(&self, s: crate::world::events::SkinData) {
        let (Some(r), Some(x)) = (self.relay(), self.xuid.clone()) else { return };
        crate::net::runtime().spawn(async move {
            // The relay identifies players by XUID; it verifies ownership on its own terms.
            if let Err(e) = r.publish(&x, "", &s).await {
                log::warn!("cosmetic relay: {e:#}");
            }
        });
    }

    // ---- sessions ------------------------------------------------------------------------------

    fn enter(&mut self, g: Game) {
        self.game = Some(g);
        self.ingame = InGame::default();
        self.overlay_tab = None;
        self.mod_menu.open = false;
        self.hud_edit = false;
        self.connecting = None;
        self.minimap = None;
        self.relay_queried.clear();
        self.keys.clear();
        self.renderer.terrain.clear();
        self.reset_lod();
    }

    fn leave(&mut self, reason: Option<String>) {
        self.export = None;
        self.viewer = None;
        self.keys.clear();
        self.renderer.terrain.flush_lod();
        self.renderer.terrain.clear();
        self.renderer.terrain.set_lod(None);
        if let Some(g) = self.game.take() {
            let r = g.close(&self.paths);
            self.report(r, "The world could not be saved completely");
        }
        if !self.server_packs.is_empty() {
            self.server_packs.clear();
            self.reload_packs();
        }
        if let Some(r) = reason {
            self.toast(r, ToastKind::Info);
        }
        self.refresh_lists();
    }

    fn connect(&mut self, target: Target, label: String) {
        if self.game.is_some() {
            self.leave(None);
        }
        self.connecting = Some(label);
        self.service.send(Request::Connect(Box::new(JoinRequest {
            target,
            username: self.config.username.clone(),
            device: self.config.device_id,
            skin: crate::wardrobe::local_skin(&self.paths, &self.config),
            radius: self.config.render_distance,
            pack_dir: self.paths.dir("vanilla_cache").join("server_packs"),
        })));
    }

    fn open_world(&mut self, info: leveldb::WorldInfo) {
        // Worlds from the official game get one backup before the first edit.
        if info.generator == Generator::None {
            let backup = self.paths.dir("exports").join(format!("{} (backup).mcworld", sanitize(&info.name)));
            if !backup.exists() {
                match crate::exporter::export_world(&self.paths, &info.dir, &format!("{} (backup)", info.name)) {
                    Ok(p) => self.toast(format!("Backed up to {}", p.file_name().unwrap_or_default().to_string_lossy()), ToastKind::Info),
                    Err(e) => {
                        self.toast(format!("Not opened, because the backup failed: {e:#}"), ToastKind::Error);
                        return;
                    }
                }
            }
        }
        let skin = crate::wardrobe::local_skin(&self.paths, &self.config);
        let g = Game::singleplayer(info, &self.paths, &skin);
        if let Some(mut g) = self.report(g, "The world could not be opened") {
            if self.config.record_replays {
                g.toggle_recording(&self.paths);
            }
            self.enter(g);
        }
    }

    fn open_replay(&mut self, path: &Path) {
        let r = crate::replay::recorder::load(path);
        let Some(r) = self.report(r, "The replay could not be opened") else { return };
        let skin = crate::wardrobe::local_skin(&self.paths, &self.config);
        let mut g = Game::replay(r.header.name.clone(), &self.paths, &skin);
        let mut v = Viewer::new(r, path.into());
        v.seek(0.0, &mut g.world);
        if let Some(p) = v.pose(&g.world) {
            g.player.teleport(p.pos);
            (g.player.yaw, g.player.pitch) = (p.yaw, p.pitch);
        }
        self.enter(g);
        self.viewer = Some(v);
        self.replay_ui = ReplayUi::default();
    }

    fn save_all(&mut self) {
        let r = self.config.save(&self.paths);
        self.report(r, "Settings were not saved");
        let name = self.config.profile.clone();
        let r = self.write_profile(&name);
        self.report(r, "The profile was not saved");
        self.dirty_config = None;
    }

    fn write_profile(&self, name: &str) -> Result<()> {
        let doc = serde_json::json!({ "format": 1, "name": name, "modules": self.suite.save(), "keybinds": self.config.keybinds, "mods": self.mods.saved_config() });
        crate::storage::paths::write_atomic(&self.paths.dir("profiles").join(format!("{}.json", sanitize(name))), &serde_json::to_vec_pretty(&doc)?)?;
        Ok(())
    }

    /// Called by the shell before exit and when Android backgrounds the app.
    pub fn suspend(&mut self, quitting: bool) {
        if quitting && self.game.is_some() {
            self.leave(None);
        }
        self.save_all();
    }
    pub fn resumed(&mut self) {
        self.launcher.resumed();
        let _ = self.keys.clear();
    }

    pub fn open_uri(&mut self, uri: &str) {
        let mut a = LaunchArgs::default();
        match a.apply_uri(uri) {
            Ok(()) => {
                self.pending_connect = a.target().or(self.pending_connect.take());
                if let Some((name, host, port)) = a.add_server {
                    self.act(UiAction::AddServer { name, address: format!("{host}:{port}") });
                }
            }
            Err(e) => log::warn!("{uri}: {e}"),
        }
    }

    pub fn drop_files(&mut self, files: Vec<PathBuf>) {
        let (tx, paths) = (self.jobs.0.clone(), self.paths.clone());
        std::thread::spawn(move || {
            for f in files {
                let _ = tx.send(Job::Installed(installer::install(&paths, &f).with_context(|| f.file_name().unwrap_or_default().to_string_lossy().into_owned())));
            }
        });
    }

    // ---- input ---------------------------------------------------------------------------------

    /// True when keys and the mouse belong to the player instead of the interface.
    pub fn playing(&self) -> bool {
        let Some(g) = &self.game else { return false };
        self.launcher.passed()
            && g.joined
            && !g.dead
            && !g.chat.open
            && self.ingame.panel.is_none()
            && self.overlay_tab.is_none()
            && !self.mod_menu.open
            && !self.hud_edit
            && self.export.is_none()
            && (!g.is_replay() || self.replay_ui.hidden || self.keys.key_down("MouseRight"))
    }

    pub fn key(&mut self, key: &str, pressed: bool) {
        if !self.launcher.passed() {
            return;
        }
        // Text fields own ordinary keys; function keys and Escape still work.
        let function = key.strip_prefix('F').is_some_and(|n| n.parse::<u8>().is_ok());
        if pressed && self.typing() && !function && key != "Escape" {
            return;
        }
        if self.menu.capture.active() {
            if pressed { self.menu.capture.press(key, &mut self.config) } else { self.menu.capture.release(&mut self.config) }
            self.dirty_config = Some(Instant::now());
            return;
        }
        if pressed && self.mod_menu.open && self.mod_menu.capture(key, &mut self.suite) {
            return;
        }
        if pressed && key == "Escape" && self.escape() {
            return;
        }
        let t = if pressed { self.keys.press(key, &self.config.keybinds) } else { self.keys.release(key, &self.config.keybinds) };
        if pressed && self.playing() {
            self.module_toggles();
        }
        self.transition(t);
    }

    /// Modules can carry their own toggle chords.
    fn module_toggles(&mut self) {
        let held = self.keys.held_keys().clone();
        for m in &mut self.suite.modules {
            if m.keybind.as_ref().is_some_and(|k| k.0 == held) {
                m.enabled ^= true;
                self.toasts.push(Toast { text: format!("{} {}", m.name, if m.enabled { "on" } else { "off" }), kind: ToastKind::Info, at: Instant::now() });
            }
        }
    }

    fn escape(&mut self) -> bool {
        if self.mod_menu.open {
            self.mod_menu.open = false;
        } else if self.hud_edit {
            self.hud_edit = false;
        } else if self.overlay_tab.is_some() {
            self.overlay_tab = None;
        } else if let Some(g) = &mut self.game {
            if g.chat.open {
                g.chat.open = false;
            } else if self.ingame.panel.is_some() {
                self.ingame.panel = None;
            } else if !g.is_replay() && g.joined && !g.dead {
                self.ingame.panel = Some(Panel::Pause);
            }
        } else {
            return false;
        }
        self.release_all();
        true
    }

    fn release_all(&mut self) {
        let t = self.keys.release_actions();
        if let Some(g) = &mut self.game {
            t.released.iter().for_each(|a| g.release(*a));
        }
    }

    pub fn focus_lost(&mut self) {
        self.release_all();
        self.keys.clear();
        if self.playing() && self.viewer.is_none() {
            self.ingame.panel = Some(Panel::Pause);
        }
    }

    fn transition(&mut self, t: Transition) {
        for a in t.pressed {
            self.press(a);
        }
        if let Some(g) = &mut self.game {
            t.released.iter().for_each(|a| g.release(*a));
        }
    }

    fn press(&mut self, a: Action) {
        // Available everywhere.
        match a {
            Action::Screenshot => {
                self.screenshot = true;
                return;
            }
            Action::Fullscreen => {
                self.shell.toggle_fullscreen = true;
                return;
            }
            Action::ModMenu if !self.typing() => {
                self.toggle_mod_menu();
                return;
            }
            Action::HudEditor if !self.typing() => {
                self.mod_menu.open = false;
                self.hud_edit = self.game.is_some();
                return;
            }
            Action::HideHud if self.viewer.is_some() => {
                self.replay_ui.hidden ^= true;
                return;
            }
            Action::Jump if self.viewer.is_some() && !self.playing() => {
                if let Some(v) = &mut self.viewer {
                    v.playing ^= true;
                }
                return;
            }
            Action::Inventory if self.ingame.panel == Some(Panel::Inventory) && !self.typing() => {
                self.ingame.panel = None;
                return;
            }
            Action::SchematicMenu if self.ingame.panel == Some(Panel::Schematics) && !self.typing() => {
                self.ingame.panel = None;
                return;
            }
            _ => {}
        }
        if !self.playing() {
            return;
        }
        let Self { game: Some(g), paths, config, suite, mods, terrain, keys, .. } = self else { return };
        let mut c = Ctx { paths, config, suite, mods, terrain, keys, touch: None, playing: true };
        if g.press(a, &mut c) {
            return;
        }
        let replay = g.is_replay();
        match a {
            Action::Chat | Action::Command if !replay => {
                g.chat.open = true;
                g.chat.input = if a == Action::Command { "/".into() } else { String::new() };
                self.shell.show_keyboard = true;
                self.release_all();
            }
            Action::Inventory if !replay => {
                self.ingame.panel = Some(Panel::Inventory);
                self.release_all();
            }
            Action::SchematicMenu if !replay => {
                self.refresh_lists();
                self.ingame.panel = Some(Panel::Schematics);
                self.release_all();
            }
            Action::DebugPacks => {
                self.reload_packs();
                self.toast("Resource packs reloaded", ToastKind::Info);
            }
            Action::ReloadShaders if self.config.shader_pack.is_some() => {
                self.apply_shader();
                self.toast("Shaders reloaded", ToastKind::Info);
            }
            _ => {}
        }
    }

    fn typing(&self) -> bool {
        self.ctx.text_edit_focused()
    }

    fn toggle_mod_menu(&mut self) {
        self.mod_menu.open ^= true;
        self.hud_edit = false;
        self.release_all();
        if !self.mod_menu.open {
            self.dirty_config = Some(Instant::now());
        }
    }

    pub fn mouse_motion(&mut self, dx: f32, dy: f32) {
        if !self.playing() {
            return;
        }
        let Self { game: Some(g), paths, config, suite, mods, terrain, keys, .. } = self else { return };
        // Dragging the view takes over from whatever camera was active.
        if let Some(v) = self.viewer.as_mut().filter(|v| v.mode != CameraMode::Free) {
            if let Some(p) = v.pose(&g.world) {
                g.player.teleport(p.pos);
                (g.player.yaw, g.player.pitch) = (p.yaw, p.pitch);
            }
            v.mode = CameraMode::Free;
        }
        g.look(dx, dy, &Ctx { paths, config, suite, mods, terrain, keys, touch: None, playing: true });
    }

    pub fn scroll(&mut self, lines: f32) {
        if self.playing()
            && let Some(g) = &mut self.game
        {
            g.scroll(lines, &self.keys);
        }
    }

    // ---- frame ---------------------------------------------------------------------------------

    pub fn frame(&mut self, input: egui::RawInput, size: (u32, u32), target: &wgpu::TextureView) -> (egui::PlatformOutput, Shell) {
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f64();
        self.last = now;
        if dt > 0.0 {
            self.fps += (1.0 / dt as f32 - self.fps) * (dt as f32 * 3.0).min(1.0);
        }
        self.frame_dt(input, size, target, dt)
    }

    fn frame_dt(&mut self, input: egui::RawInput, size: (u32, u32), target: &wgpu::TextureView, dt: f64) -> (egui::PlatformOutput, Shell) {
        self.poll();
        self.touch_input();
        self.update_game(dt);
        self.update_viewer(dt);

        let (cam, env, scene, mod_draws) = self.compose(size);
        let mut actions = Vec::new();
        let ctx = self.ctx.clone();
        let mut output = ctx.run_ui(input, |ui| self.ui(ui, &cam, size, dt, &mod_draws, &mut actions));
        for a in actions {
            self.act(a);
        }

        let mut enc = self.renderer.gpu.device.create_command_encoder(&Default::default());
        self.renderer.render(&mut enc, target, size, &cam, &env, &scene);
        if std::mem::take(&mut self.screenshot) {
            self.take_screenshot(size, &cam, &env, &scene);
        }
        let prims = ctx.tessellate(output.shapes, output.pixels_per_point);
        let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: [size.0, size.1], pixels_per_point: output.pixels_per_point };
        let gpu = &self.renderer.gpu;
        for (id, d) in &output.textures_delta.set {
            for d in d {
                self.egui.update_texture(&gpu.device, &gpu.queue, *id, d);
            }
        }
        let extra = self.egui.update_buffers(&gpu.device, &gpu.queue, &mut enc, &prims, &screen);
        {
            let mut pass = enc
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("interface"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                    })],
                    ..Default::default()
                })
                .forget_lifetime();
            self.egui.render(&mut pass, &prims, &screen);
        }
        gpu.queue.submit(extra.into_iter().chain([enc.finish()]));
        for id in &output.textures_delta.free {
            self.egui.free_texture(id);
        }
        output.textures_delta.clear();
        self.render_video();
        if self.dirty_config.is_some_and(|t| t.elapsed() > Duration::from_secs(1)) {
            self.save_all();
        }
        self.presence.update(&self.suite, self.game.as_ref());
        let mut shell = std::mem::take(&mut self.shell);
        shell.grab_cursor = self.playing() && !cfg!(target_os = "android");
        shell.vsync = self.config.vsync;
        (output.platform_output, shell)
    }

    /// Keeps worlds and connections running while nothing is visible.
    pub fn tick_hidden(&mut self) {
        let dt = self.last.elapsed().as_secs_f64();
        self.last = Instant::now();
        self.poll();
        self.update_game(dt.min(1.0));
    }

    fn touch_input(&mut self) {
        if !cfg!(target_os = "android") {
            return;
        }
        let t = std::mem::take(&mut self.touch);
        if self.playing() {
            self.mouse_motion(t.look.x, t.look.y);
            for a in &t.press {
                // A tap hits a targeted entity and otherwise uses the held item.
                let hit = *a == Action::Use && self.game.as_ref().is_some_and(|g| g.target_entity.is_some());
                self.press(if hit { Action::Attack } else { *a });
                if hit && let Some(g) = &mut self.game {
                    g.release(Action::Attack);
                }
            }
            if let Some(g) = &mut self.game {
                t.release.iter().for_each(|a| g.release(*a));
            }
            if t.open_mods {
                self.toggle_mod_menu();
            }
            if t.open_menu {
                self.escape();
            }
            if t.open_chat {
                self.press(Action::Chat);
            }
            if t.open_inventory {
                self.press(Action::Inventory);
            }
        }
        self.touch = t;
        if !self.playing() {
            self.touch.reset();
        }
    }

    fn update_game(&mut self, dt: f64) {
        let playing = self.playing();
        // New block states need atlas entries before the mesher may use them.
        if let Some(g) = &self.game {
            crate::game::intern_items(g.inventory.slots.iter().flatten().chain(&g.inventory.offhand));
        }
        if self.terrain.extend(&self.packs) {
            self.renderer.sync_blocks(&self.terrain, false);
        }
        let water = {
            let reg = crate::world::block::registry();
            reg.find("minecraft:water", &reg.default_states("minecraft:water")).map(|b| self.terrain.faces[b.0 as usize][3])
        };
        crate::render::WATER_LAYER.store(water.unwrap_or(0), std::sync::atomic::Ordering::Relaxed);

        let Self { game: Some(g), paths, config, suite, mods, terrain, keys, .. } = self else { return };
        let touch = cfg!(target_os = "android").then_some(self.touch.touch);
        // The world pauses behind menus only when nobody else is in it.
        let paused = g.is_single() && self.ingame.panel == Some(Panel::Pause);
        let mut c = Ctx { paths, config, suite, mods, terrain, keys, touch: touch.as_ref(), playing };
        if !paused {
            g.update(dt, &mut c);
        }
        if g.take_lod_flush() {
            self.renderer.terrain.flush_lod();
        }
        if std::mem::take(&mut g.world.skins_dirty) {
            self.renderer.set_skins(&g.world.skins);
        }
        if g.is_replay() && g.world.skins.is_empty() {
            g.world.skins.insert(LOCAL_SKIN, g.local_skin.clone());
        }
        let outcomes = std::mem::take(&mut g.outcomes);
        for o in outcomes {
            match o {
                Outcome::Leave(r) => self.leave(Some(r)),
                Outcome::Connect { host, port } => {
                    let label = host.clone();
                    self.connect(Target::Address { host, port }, label);
                }
                Outcome::ServerPacks(p) => {
                    self.server_packs = p;
                    self.reload_packs();
                }
                Outcome::Exported(p) => self.toast(format!("Exported {}", p.display()), ToastKind::Info),
            }
        }
        self.query_relay();
    }

    /// Asks the relay about players whose own skin did not come through.
    fn query_relay(&mut self) {
        let Some(r) = self.relay() else { return };
        let Some(g) = &self.game else { return };
        let missing: Vec<uuid::Uuid> = g.world.players.keys().filter(|u| !g.world.skins.contains_key(u) && !self.relay_queried.contains(u)).copied().collect();
        if missing.is_empty() {
            return;
        }
        self.relay_queried.extend(missing.iter().copied());
        let tx = self.jobs.0.clone();
        crate::net::runtime().spawn(async move {
            // Bedrock player UUIDs embed the XUID in their low half.
            let ids: Vec<(uuid::Uuid, String)> = missing.into_iter().map(|u| (u, (u.as_u64_pair().1 & 0x0fff_ffff_ffff_ffff).to_string())).collect();
            let list: Vec<String> = ids.iter().map(|i| i.1.clone()).collect();
            let Ok(found) = r.query(&list).await else { return };
            for (u, x) in ids {
                if let Some(c) = found.get(&x)
                    && let Ok(s) = r.fetch(c).await
                {
                    let _ = tx.send(Job::Skin(u, s));
                }
            }
        });
    }

    fn update_viewer(&mut self, dt: f64) {
        let (Some(v), Some(g)) = (&mut self.viewer, &mut self.game) else { return };
        if self.export.is_some() {
            return;
        }
        let chat = match self.replay_ui.seek.take() {
            Some(t) => {
                v.seek(t, &mut g.world);
                vec![]
            }
            None => v.advance(dt, &mut g.world),
        };
        chat.iter().for_each(|(s, m)| g.chat.push(s, m));
    }

    /// Camera, environment and geometry for this frame.
    fn compose(&mut self, _size: (u32, u32)) -> (Camera, Environment, Scene, Vec<Draw>) {
        let playing = self.playing();
        let menu_open = self.mod_menu.open || self.overlay_tab.is_some() || matches!(self.ingame.panel, Some(Panel::Pause));
        let time = self.start.elapsed().as_secs_f32();
        let Self { game: Some(g), paths, config, suite, mods, terrain, keys, renderer, .. } = self else {
            // Title backdrop: open sky at golden hour.
            let cam = Camera { yaw: 70.0 + time * 1.5, pitch: -6.0, ..Camera::default() };
            return (cam, Environment { time: 11_800.0, clock: time, ..Environment::default() }, Scene::default(), vec![]);
        };
        let pose = self.viewer.as_ref().and_then(|v| v.pose(&g.world));
        let quality = if cfg!(target_os = "android") { 1.6 } else { 2.5 };
        let (radius, lod) = (config.render_distance, config.lod_distance);
        let mut c = Ctx { paths, config, suite, mods, terrain, keys, touch: None, playing };
        let cam = g.camera(&c, pose);
        renderer.terrain.update(&renderer.gpu, &mut g.world, c.terrain, cam.pos, radius, lod, quality);
        let mut env = g.environment(&c);
        if menu_open {
            env.blur = 9.0;
        }
        let third = g.perspective != crate::game::Perspective::First || g.freelook.is_some();
        let mut scene = g.scene(&cam, &mut c, third);
        if !third && !g.hud_hidden {
            g.view_model(&mut scene, &cam, c.terrain);
        }
        if let Some(v) = self.viewer.as_ref().filter(|v| v.mode != CameraMode::Path && self.export.is_none())
            && let Some(m) = c.suite.active("camera_path")
        {
            let col = m.color("color", g.clock);
            let pts = v.camera.polyline(24);
            for w in pts.windows(2) {
                scene.line((w[0] - cam.pos).as_vec3(), (w[1] - cam.pos).as_vec3(), col);
            }
            for k in &v.camera.keys {
                let p = (k.pos - cam.pos).as_vec3();
                if p.length() > 0.6 {
                    scene.wire_box(p - 0.15, p + 0.15, col);
                    scene.line(p, p + crate::util::look_dir(k.yaw, k.pitch), [255, 255, 255, 255]);
                }
            }
        }
        c.mods.dispatch(crate::mods::events::Hook::HudRender, &Default::default());
        let draws = Game::mod_draws(&mut scene, cam.pos, c.mods.take_draws());
        (cam, env, scene, draws)
    }

    fn ui(&mut self, ui: &mut egui::Ui, cam: &Camera, size: (u32, u32), dt: f64, mod_draws: &[Draw], out: &mut Vec<UiAction>) {
        let ctx = ui.ctx().clone();
        let time = self.start.elapsed().as_secs_f64();
        if self.game.is_none() {
            theme::scrim(ui);
        }
        if !self.launcher.passed() {
            for a in self.launcher.ui(ui, &self.logo) {
                out.push(match a {
                    launcher::Action::SignIn => UiAction::SignIn,
                    launcher::Action::Cancel => UiAction::CancelSignIn,
                    launcher::Action::OpenUrl(u) => UiAction::OpenUrl(u),
                    launcher::Action::CopyText(t) => UiAction::Copy(t),
                });
            }
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }
        let playing = self.playing();
        if self.game.is_none() {
            self.menu_ui(ui, time, out);
            if let Some(l) = self.connecting.clone()
                && crate::ui::main_menu::loading(&ctx, &format!("Connecting to {l}"), "Opening a NetherNet connection...")
            {
                self.connecting = None;
            }
            self.toast_ui(&ctx);
            return;
        }
        let tab = self.overlay_tab;
        let Some(g) = &mut self.game else { return };
        if !g.joined {
            if crate::ui::main_menu::loading(&ctx, &g.name, &g.status) {
                out.push(UiAction::LeaveGame);
            }
            return;
        }
        let interval = Duration::from_millis(250);
        if self.minimap_at.elapsed() > interval && self.suite.active("minimap").is_some() && !g.is_replay() {
            self.minimap_at = Instant::now();
            let span = self.suite.get("minimap").map_or(96.0, |m| m.f("zoom")) as i32;
            let img = hud::minimap_image(g, &self.terrain.colors, span);
            match &mut self.minimap {
                Some(t) => t.set(img, egui::TextureOptions::NEAREST),
                None => self.minimap = Some(ctx.load_texture("minimap", img, egui::TextureOptions::NEAREST)),
            }
        }
        let debug = g.debug;
        if !g.hud_hidden {
            let mut d = HudData { game: g, keys: &self.keys, terrain: &self.terrain, icons: &mut self.icons, minimap: self.minimap.as_ref(), fps: self.fps, time, editing: self.hud_edit };
            if self.hud_edit {
                if hud_editor::show(&ctx, &mut self.suite, &mut d) {
                    self.hud_edit = false;
                    self.dirty_config = Some(Instant::now());
                }
            } else if !self.mod_menu.open && tab.is_none() && !debug {
                hud::show(&ctx, &self.suite, &mut d, cam, mod_draws);
            }
            if !g.is_replay() || !g.chat.lines.is_empty() {
                crate::ui::chat::show(&ctx, g, out);
            }
        }
        if g.debug {
            let info = DebugInfo {
                fps: self.fps,
                frame_ms: (dt * 1000.0) as f32,
                world: &g.world,
                player: &g.player,
                stats: self.renderer.terrain.stats,
                adapter: &self.renderer.gpu.info,
                indirect: self.renderer.gpu.indirect,
                size,
                target: g.target.map(|t| t.0),
                session: if g.is_single() { "Integrated world" } else { &g.name },
                ping: g.ping,
                render_distance: self.config.render_distance,
                lod_distance: self.config.lod_distance,
                shader: self.renderer.pack.as_ref().map(|p| p.meta.name.as_str()),
            };
            hud::debug(&ctx, &info, g.debug_help, &self.logo);
        }
        if g.dead {
            crate::ui::ingame::death(&ctx, out);
        }
        match self.ingame.panel {
            Some(Panel::Pause) if tab.is_none() => crate::ui::ingame::pause(&ctx, g, out, &mut self.overlay_tab),
            Some(Panel::Inventory) => crate::ui::ingame::inventory(&ctx, g, &mut self.ingame, &mut self.icons, &self.terrain),
            Some(Panel::Schematics) => crate::ui::ingame::schematics(&ctx, g, &mut self.ingame, &self.menu.schematics, out),
            _ => {}
        }
        if let Some(v) = &mut self.viewer {
            let progress = self.export.as_ref().map(|e| e.0.progress());
            crate::ui::replay::show(&ctx, &mut self.replay_ui, v, g, self.config.fov, progress, out);
        }
        if tab.is_some() {
            self.overlay_ui(&ctx, time, out);
        }
        if self.mod_menu.open {
            let profiles = self.menu.profiles.clone();
            self.mod_menu.show(&ctx, &mut self.suite, &mut self.mods, &self.logo, &profiles, out);
            if std::mem::take(&mut self.mod_menu.edit_hud) {
                self.hud_edit = true;
            }
            if !self.mod_menu.open {
                self.dirty_config = Some(Instant::now());
            }
        }
        if cfg!(target_os = "android") && playing {
            self.touch.show(&ctx);
        }
        self.toast_ui(&ctx);
        ctx.request_repaint();
    }

    fn menu_ui(&mut self, ui: &mut egui::Ui, time: f64, out: &mut Vec<UiAction>) {
        let skin = self.preview_skin();
        let mut s = Shared {
            config: &mut self.config,
            logo: &self.logo,
            gamertag: self.gamertag.as_deref(),
            assets_ready: self.assets_ready,
            shader: self.renderer.pack.as_ref().map(|p| &p.meta),
            icons: &self.icons,
            skin: &skin,
            time,
        };
        crate::ui::main_menu::show(ui, &mut self.menu, &mut s, out);
        ui.ctx().request_repaint();
    }

    fn preview_skin(&self) -> crate::world::Skin {
        if let Some(g) = &self.game {
            return g.local_skin.clone();
        }
        // Only the arm shape and cape presence matter here; pixels come from the texture.
        crate::world::Skin { width: 64, height: 64, slim: self.config.slim_arms, cape: self.icons.cape.as_ref().map(|_| (64, 32, Default::default())), ..Default::default() }
    }

    /// Settings pages over a paused game.
    fn overlay_ui(&mut self, ctx: &egui::Context, time: f64, out: &mut Vec<UiAction>) {
        let Some(tab) = self.overlay_tab else { return };
        let skin = self.preview_skin();
        let size = ctx.content_rect().size() * 0.84;
        let mut open = true;
        let title = Tab::ALL.iter().find(|t| t.0 == tab).map_or("", |t| t.1);
        egui::Window::new(title).open(&mut open).collapsible(false).resizable(false).fixed_size(size.min(egui::vec2(980.0, 640.0))).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| match tab {
                Tab::Shaders => crate::ui::settings::shaders(ui, &self.config, &self.menu.shaders, self.renderer.pack.as_ref().map(|p| &p.meta), &mut self.menu.shader_page, out),
                Tab::Settings => crate::ui::settings::video(ui, &mut self.config, out),
                Tab::Controls => crate::ui::settings::controls(ui, &mut self.config, &mut self.menu.capture, out),
                _ => {
                    let mut s = Shared {
                        config: &mut self.config,
                        logo: &self.logo,
                        gamertag: self.gamertag.as_deref(),
                        assets_ready: self.assets_ready,
                        shader: None,
                        icons: &self.icons,
                        skin: &skin,
                        time,
                    };
                    if tab == Tab::Wardrobe { crate::ui::main_menu::wardrobe(ui, &mut self.menu, &mut s, out) } else { crate::ui::main_menu::packs(ui, &mut self.menu, &mut s, out) }
                }
            });
        });
        if !open {
            self.overlay_tab = None;
        }
    }

    fn toast_ui(&mut self, ctx: &egui::Context) {
        self.toasts.retain(|t| t.at.elapsed().as_secs() < if t.kind == ToastKind::Error { 9 } else { 5 });
        if self.toasts.is_empty() {
            return;
        }
        egui::Area::new(egui::Id::unique("toasts")).order(egui::Order::Tooltip).anchor(egui::Align2::RIGHT_BOTTOM, [-14.0, -70.0]).interactable(false).show(ctx, |ui| {
            for t in self.toasts.iter().rev().take(5) {
                theme::card().show(ui, |ui| {
                    ui.set_max_width(340.0);
                    ui.colored_label(if t.kind == ToastKind::Error { theme::DANGER } else { theme::TEXT }, &t.text);
                });
            }
        });
    }

    // ---- background results --------------------------------------------------------------------

    fn poll(&mut self) {
        let events: Vec<AccountEvent> = self.service.events.try_iter().collect();
        for e in events {
            self.launcher.event(&e);
            match e {
                AccountEvent::SignedIn { gamertag, xuid } => {
                    self.gamertag = Some(gamertag);
                    self.xuid = Some(xuid);
                    self.menu.friends = Remote::Loading;
                    self.menu.featured = Remote::Loading;
                    self.service.send(Request::Friends);
                    self.service.send(Request::Featured);
                    self.sync_skin();
                }
                AccountEvent::SignedOut(reason) => {
                    self.gamertag = None;
                    self.xuid = None;
                    self.menu.friends = Remote::Idle;
                    self.menu.featured = Remote::Idle;
                    if let Some(r) = reason.filter(|_| self.launcher.passed()) {
                        self.toast(r, ToastKind::Error);
                    }
                    if !self.launcher.passed() && self.game.is_some() {
                        self.leave(None);
                    }
                }
                // The gate shows these on desktop; on Android sign-in starts from the menu.
                AccountEvent::Code { uri, code } if self.launcher.passed() => {
                    self.ctx.copy_text(code.clone());
                    self.toast(format!("Enter {code} at {uri} (copied)"), ToastKind::Info);
                    crate::platform::open_url(&uri);
                }
                AccountEvent::ProfileNeeded(u) if self.launcher.passed() => crate::platform::open_url(&u),
                AccountEvent::Friends(r) => self.menu.friends = r.map_or_else(Remote::Failed, Remote::Ready),
                AccountEvent::Featured(r) => self.menu.featured = r.map_or_else(Remote::Failed, Remote::Ready),
                AccountEvent::Session(r) => {
                    // A cancelled attempt drops the connection it produced.
                    let Some(label) = self.connecting.take() else { continue };
                    match r {
                        Ok(s) => {
                            let skin = crate::wardrobe::local_skin(&self.paths, &self.config);
                            let profile = self.config.profile_for(&label);
                            self.enter(Game::multiplayer(s, label, profile, &self.paths, &skin));
                        }
                        Err(e) => self.toast(e, ToastKind::Error),
                    }
                }
                _ => {}
            }
        }
        if self.launcher.passed() && self.game.is_none() && self.connecting.is_none() {
            if let Some((host, port)) = self.pending_connect.take() {
                let label = host.clone();
                self.connect(Target::Address { host, port }, label);
            } else if let Some(f) = self.pending_open.take() {
                self.drop_files(vec![f]);
            }
        }
        let progress: Vec<_> = self.download.as_ref().map(|d| d.events.try_iter().collect()).unwrap_or_default();
        for p in progress {
            let end = matches!(p, downloader::Progress::Done | downloader::Progress::Failed(_));
            if matches!(p, downloader::Progress::Done) {
                self.assets_ready = true;
                let r = downloader::load_block_states(&self.paths);
                self.report(r, "Block data");
                self.reload_packs();
                self.toast("Minecraft textures installed", ToastKind::Info);
            }
            self.menu.download = Some(p);
            if end {
                self.download = None;
            }
        }
        let jobs: Vec<Job> = self.jobs.1.try_iter().collect();
        for j in jobs {
            match j {
                Job::Installed(r) => {
                    if let Some(list) = self.report(r, "Could not install") {
                        for i in list {
                            self.toast(i.message(), ToastKind::Info);
                            self.installed(i);
                        }
                        self.refresh_lists();
                    }
                }
                Job::Hits(r) => self.menu.hits = r.map_or_else(|e| Remote::Failed(format!("{e:#}")), Remote::Ready),
                Job::Exported(r) => {
                    if let Some(p) = self.report(r, "Export failed") {
                        self.toast(format!("Saved to exports/{}", p.file_name().unwrap_or_default().to_string_lossy()), ToastKind::Info);
                        crate::exporter::offer_save_as(&p);
                    }
                }
                Job::Skin(u, s) => {
                    if let Some(g) = &mut self.game {
                        g.world.skins.insert(u, s.to_skin());
                        g.world.skins_dirty = true;
                    }
                }
                Job::Picked(f) => self.drop_files(f),
            }
        }
        if self.watcher.changed(&self.paths) {
            self.refresh_lists();
        }
    }

    /// Follow-up for freshly installed content.
    fn installed(&mut self, i: Installed) {
        match i {
            Installed::ResourcePack(name) => {
                self.menu.packs = crate::packs::list(&self.paths);
                if let Some(id) = self.menu.packs.iter().find(|p| p.name == name && p.kind != PackKind::Behavior).map(|p| p.id.clone())
                    && !self.config.resource_packs.contains(&id)
                {
                    self.act(UiAction::TogglePack(id));
                }
            }
            Installed::Skin(n) => self.act(UiAction::SetSkin(Some(n))),
            Installed::Profile(p) => {
                if let Some(n) = p.file_stem() {
                    self.act(UiAction::LoadProfile(n.to_string_lossy().into_owned()));
                }
            }
            Installed::Schematic(p) if self.game.as_ref().is_some_and(|g| !g.is_replay()) => self.act(UiAction::LoadSchematic(p)),
            Installed::Replay(p) if self.game.is_none() => self.open_replay(&p),
            _ => {}
        }
    }

    fn background_export(&self, f: impl FnOnce(&Paths) -> Result<PathBuf> + Send + 'static) {
        let (tx, paths) = (self.jobs.0.clone(), self.paths.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Job::Exported(f(&paths)));
        });
    }

    fn act(&mut self, a: UiAction) {
        match a {
            UiAction::OpenWorld(w) => self.open_world(*w),
            UiAction::CreateWorld { name, seed, creative, flat } => {
                let seed = match seed.trim() {
                    "" => rand::random::<i32>().into(),
                    // Text seeds hash like Java's String.hashCode.
                    s => s.parse::<i64>().unwrap_or_else(|_| s.encode_utf16().fold(0i32, |h, c| h.wrapping_mul(31).wrapping_add(c.into())).into()),
                };
                let kind = if flat { Generator::Flat } else { Generator::Overworld };
                let r = leveldb::create_world(&self.paths.worlds(), &name, seed, creative, kind);
                if let Some(w) = self.report(r, "The world could not be created") {
                    self.open_world(w);
                }
            }
            UiAction::DeleteWorld(p) => {
                // Only ever a direct child of minecraftWorlds.
                if p.parent() == Some(&self.paths.worlds()) {
                    let r = std::fs::remove_dir_all(&p).map_err(Into::into);
                    self.report(r, "The world could not be deleted");
                }
                self.refresh_lists();
            }
            UiAction::ExportWorld(w) => self.background_export(move |p| crate::exporter::export_world(p, &w.dir, &w.name)),
            UiAction::Connect { target, label } => self.connect(target, label),
            UiAction::AddServer { name, address } => {
                let (host, port) = split_host_port(&address);
                self.menu.servers.push(ExternalServer { name, host, port });
                let r = save_servers(&self.paths, &self.menu.servers).map_err(Into::into);
                self.report(r, "external_servers.txt");
            }
            UiAction::RemoveServer(i) => {
                if i < self.menu.servers.len() {
                    self.menu.servers.remove(i);
                    let r = save_servers(&self.paths, &self.menu.servers).map_err(Into::into);
                    self.report(r, "external_servers.txt");
                }
            }
            UiAction::RefreshFriends => {
                self.menu.friends = Remote::Loading;
                self.service.send(Request::Friends);
            }
            UiAction::RefreshFeatured => {
                self.menu.featured = Remote::Loading;
                self.service.send(Request::Featured);
            }
            UiAction::SignIn => self.service.send(Request::SignIn),
            UiAction::CancelSignIn => self.service.send(Request::CancelSignIn),
            UiAction::SignOut => self.service.send(Request::SignOut),
            UiAction::PickFiles => {
                let tx = self.jobs.0.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(Job::Picked(crate::platform::pick_files()));
                });
            }
            UiAction::TogglePack(id) => {
                let l = &mut self.config.resource_packs;
                match l.iter().position(|p| *p == id) {
                    Some(i) => {
                        l.remove(i);
                    }
                    None => l.insert(0, id),
                }
                self.reload_packs();
                self.dirty_config = Some(Instant::now());
            }
            UiAction::MovePack(id, d) => {
                let l = &mut self.config.resource_packs;
                if let Some(i) = l.iter().position(|p| *p == id) {
                    let j = (i as i32 + d).clamp(0, l.len() as i32 - 1) as usize;
                    l.swap(i, j);
                    if i != j {
                        self.reload_packs();
                    }
                }
                self.dirty_config = Some(Instant::now());
            }
            UiAction::ReloadPacks => self.reload_packs(),
            UiAction::ExportPack(id) => {
                if let Some(p) = self.menu.packs.iter().find(|p| p.id == id).cloned() {
                    self.background_export(move |paths| crate::exporter::export_pack(paths, &p));
                }
            }
            UiAction::ExportAddon(ids) => {
                let list: Vec<_> = self.menu.packs.iter().filter(|p| ids.contains(&p.id)).cloned().collect();
                self.background_export(move |paths| crate::exporter::export_addon(paths, "RustBedrock addon", &list));
            }
            UiAction::ToggleBehavior { world, pack, on } => {
                if let Some(p) = self.menu.packs.iter().find(|p| p.id == pack).cloned() {
                    let r = crate::packs::toggle_behavior(&world, &p, on);
                    self.report(r, "Behavior packs");
                }
            }
            UiAction::Search(q, kind) => {
                self.menu.hits = Remote::Loading;
                self.menu.hit_kind = Some(kind);
                let tx = self.jobs.0.clone();
                crate::net::runtime().spawn(async move {
                    let _ = tx.send(Job::Hits(modrinth::search(&q, kind).await));
                });
            }
            UiAction::InstallProject(id, _) => self.fetch(move |dir| async move { modrinth::download(&id, &dir).await }),
            UiAction::InstallUrl(u) => self.fetch(move |dir| async move { modrinth::download_url(&u, &dir).await }),
            UiAction::SetShader(s) => {
                self.config.shader_pack = s;
                self.apply_shader();
                self.dirty_config = Some(Instant::now());
            }
            UiAction::ShaderOption { name, value } => {
                if let Some(p) = self.config.shader_pack.clone() {
                    self.config.shader_options.entry(p).or_default().insert(name, value);
                    self.apply_shader();
                    self.dirty_config = Some(Instant::now());
                }
            }
            UiAction::ResetShaderOptions => {
                if let Some(p) = &self.config.shader_pack {
                    self.config.shader_options.remove(p);
                }
                self.apply_shader();
                self.dirty_config = Some(Instant::now());
            }
            UiAction::OpenReplay(p) => self.open_replay(&p),
            UiAction::DeleteReplay(p) => {
                if p.parent() == Some(&self.paths.dir("replays")) {
                    let _ = std::fs::remove_file(Viewer::camera_file(&p));
                    let r = std::fs::remove_file(&p).map_err(Into::into);
                    self.report(r, "The replay could not be deleted");
                }
                self.refresh_lists();
            }
            UiAction::ExportFile(f) => self.background_export(move |p| crate::exporter::export_file(p, &f)),
            UiAction::RenderVideo(s) => self.start_video(s),
            UiAction::CancelRender => {
                if let Some((job, _)) = self.export.take() {
                    let partial = job.output.clone();
                    let video = job.is_video();
                    drop(job);
                    if video {
                        let _ = std::fs::remove_file(partial);
                    }
                    self.toast("Rendering cancelled", ToastKind::Info);
                }
            }
            UiAction::SetSkin(s) => {
                self.config.skin = s;
                self.sync_skin();
                self.dirty_config = Some(Instant::now());
            }
            UiAction::SetCape(c) => {
                self.config.cape = c;
                self.sync_skin();
                self.dirty_config = Some(Instant::now());
            }
            UiAction::SetSlim(s) => {
                self.config.slim_arms = s;
                self.sync_skin();
                self.dirty_config = Some(Instant::now());
            }
            UiAction::AcceptEula => {
                self.config.eula_accepted = true;
                self.save_all();
                self.download = Some(downloader::start(&self.paths));
                self.menu.download = Some(downloader::Progress::Downloading { done: 0, total: None });
            }
            UiAction::CancelDownload => {
                self.download = None;
                self.menu.download = None;
            }
            UiAction::SaveProfile(n) => {
                let r = self.write_profile(&n);
                if self.report(r, "Profile").is_some() {
                    self.config.profile = sanitize(&n);
                    self.toast(format!("Saved profile {n}"), ToastKind::Info);
                }
                self.refresh_lists();
            }
            UiAction::LoadProfile(n) => {
                if let Some(doc) = read_profile(&self.paths, &n) {
                    self.save_all(); // keep the profile being left
                    self.suite.load(&doc["modules"]);
                    if let Ok(k) = serde_json::from_value(doc["keybinds"].clone()) {
                        self.config.keybinds = k;
                    }
                    self.config.profile = n.clone();
                    self.toast(format!("Loaded profile {n}"), ToastKind::Info);
                    self.dirty_config = Some(Instant::now());
                }
            }
            UiAction::ExportProfile(n) => {
                let mut suite = Suite::default();
                if let Some(doc) = read_profile(&self.paths, &n) {
                    suite.load(&doc["modules"]);
                }
                let config = self.config.clone();
                self.background_export(move |p| crate::exporter::export_profile(p, &n, &suite, &config));
            }
            UiAction::ModConfig { id, key, value } => {
                self.mods.set_config(&id, &key, value);
                self.dirty_config = Some(Instant::now());
            }
            UiAction::LoadSchematic(p) => {
                if let Some(g) = &mut self.game {
                    let r = g.load_schematic(&p);
                    self.report(r, "Schematic");
                }
            }
            UiAction::SaveSelection { name, sponge } => {
                if let Some(g) = &self.game
                    && let (Some(a), Some(b)) = g.selection
                {
                    let r = crate::schematics::capture(&g.world, a, b, &name, &self.config.username);
                    if let Some(s) = self.report(r, "Schematic") {
                        self.background_export(move |p| {
                            // Keep a copy where the loader finds it.
                            let ext = if sponge { "schem" } else { "litematic" };
                            s.save(&p.dir("schematics").join(format!("{}.{ext}", sanitize(&s.name))))?;
                            crate::exporter::export_schematic(p, &s, sponge)
                        });
                    }
                }
            }
            UiAction::Resume => self.ingame.panel = None,
            UiAction::LeaveGame => self.leave(None),
            UiAction::Respawn => {
                if let Some(g) = &mut self.game {
                    g.respawn();
                }
            }
            UiAction::Say(t) => {
                let playing = false;
                let Self { game: Some(g), paths, config, suite, mods, terrain, keys, .. } = self else { return };
                g.say(&t, &mut Ctx { paths, config, suite, mods, terrain, keys, touch: None, playing });
            }
            UiAction::OpenUrl(u) => crate::platform::open_url(&u),
            UiAction::Copy(t) => {
                self.ctx.copy_text(t);
                self.toast("Copied", ToastKind::Info);
            }
            UiAction::OpenFolder(d) => crate::platform::open_folder(&self.paths.dir(d)),
            UiAction::ConfigChanged => {
                self.ctx.set_zoom_factor(self.config.gui_scale);
                if let Some(g) = &mut self.game {
                    g.radius_changed(self.config.render_distance);
                    if !g.is_single() && !g.is_replay() {
                        g.profile = self.config.profile_for(&g.name.clone());
                    }
                }
                self.dirty_config = Some(Instant::now());
            }
            UiAction::ToggleRecording => {
                if let Some(g) = &mut self.game {
                    g.toggle_recording(&self.paths);
                }
                self.ingame.panel = None;
            }
            UiAction::Quit => self.shell.quit = true,
        }
    }

    fn fetch<F>(&mut self, f: impl FnOnce(PathBuf) -> F + Send + 'static)
    where
        F: std::future::Future<Output = Result<PathBuf>> + Send + 'static,
    {
        self.toast("Downloading...", ToastKind::Info);
        let (tx, paths) = (self.jobs.0.clone(), self.paths.clone());
        let dir = paths.dir("exports").join(format!(".download_{}_{}", std::process::id(), timestamp()));
        crate::net::runtime().spawn(async move {
            let run = async {
                std::fs::create_dir_all(&dir)?;
                let file = f(dir.clone()).await?;
                tokio::task::spawn_blocking(move || installer::install(&paths, &file)).await?
            };
            let r = run.await;
            let _ = std::fs::remove_dir_all(&dir);
            let _ = tx.send(Job::Installed(r));
        });
    }

    // ---- images and video ----------------------------------------------------------------------

    /// Re-renders the view at 4K, independent of the window size.
    fn take_screenshot(&mut self, size: (u32, u32), cam: &Camera, env: &Environment, scene: &Scene) {
        let max = self.renderer.gpu.device.limits().max_texture_dimension_2d;
        let k = (3840.0 / size.0.max(1) as f32).max(1.0).min(max as f32 / size.0.max(size.1).max(1) as f32);
        let big = ((size.0 as f32 * k) as u32, (size.1 as f32 * k) as u32);
        let env = Environment { blur: 0.0, motion_blur: 0.0, ..env.clone() };
        match self.renderer.capture(big, cam, &env, scene) {
            Ok(px) => {
                match crate::exporter::save_screenshot(&self.paths, big.0, big.1, &px) {
                    Ok(p) => self.toast(format!("Screenshot saved: {}", p.file_name().unwrap_or_default().to_string_lossy()), ToastKind::Info),
                    Err(e) => self.toast(format!("Screenshot failed: {e:#}"), ToastKind::Error),
                }
            }
            Err(e) => self.toast(format!("Screenshot failed: {e:#}"), ToastKind::Error),
        }
    }

    fn start_video(&mut self, s: VideoSettings) {
        let Some(v) = &mut self.viewer else { return };
        let (start, end) = match (v.mode, v.camera.range()) {
            (CameraMode::Path, Some(r)) => (r.0, r.1.min(v.duration())),
            _ => (0.0, v.duration()),
        };
        v.playing = false;
        let out = self.paths.dir("videos").join(format!("{}.mp4", sanitize(&format!("{} {}", v.header.source, timestamp()))));
        let speed = v.speed;
        let job = ExportJob::new(&out, s, start, end, speed);
        if let Some(j) = self.report(job, "Video export") {
            self.export = Some((j, speed));
        }
    }

    /// Renders video frames for a slice of time each UI frame so progress stays visible.
    fn render_video(&mut self) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(80) {
            let Some((job, speed)) = &self.export else { return };
            let Some(tick) = job.next_tick(*speed) else {
                let (job, _) = self.export.take().expect("checked");
                let video = job.is_video();
                match job.finish() {
                    Ok(p) => {
                        self.toast(format!("Video saved to videos/{}", p.file_name().unwrap_or_default().to_string_lossy()), ToastKind::Info);
                        if video {
                            crate::exporter::offer_save_as(&p);
                        }
                    }
                    Err(e) => self.toast(format!("Video export failed: {e:#}"), ToastKind::Error),
                }
                return;
            };
            let size = (job.settings.width, job.settings.height);
            if let (Some(v), Some(g)) = (&mut self.viewer, &mut self.game) {
                v.seek(tick, &mut g.world);
                g.clock = tick / 20.0;
            }
            let (cam, mut env, scene, _) = self.compose(size);
            env.motion_blur = 0.0;
            env.blur = 0.0;
            // Offline frames never show missing terrain.
            if let Some(g) = &mut self.game {
                self.renderer.settle(&mut g.world, &self.terrain, cam.pos, self.config.render_distance, self.config.lod_distance, 2.5);
            }
            let r = self.renderer.capture(size, &cam, &env, &scene);
            let r = r.and_then(|px| self.export.as_mut().expect("still exporting").0.push(&px));
            if let Err(e) = r {
                self.export = None;
                self.toast(format!("Video export failed: {e:#}"), ToastKind::Error);
            }
        }
    }
}

fn read_profile(paths: &Paths, name: &str) -> Option<serde_json::Value> {
    let f = paths.dir("profiles").join(format!("{}.json", sanitize(name)));
    let b = std::fs::read(&f).ok()?;
    serde_json::from_slice(&b).map_err(|e| log::warn!("{}: {e}", f.display())).ok()
}

/// Discord Rich Presence. Needs the user's own Discord application ID; off by default.
#[derive(Default)]
struct Presence {
    #[cfg(windows)]
    worker: Option<(String, Sender<String>)>,
    #[cfg(windows)]
    last: String,
}

impl Presence {
    #[cfg(not(windows))]
    fn update(&mut self, _: &Suite, _: Option<&Game>) {}

    #[cfg(windows)]
    fn update(&mut self, suite: &Suite, game: Option<&Game>) {
        let Some(m) = suite.active("discord").filter(|m| !m.text("app_id").is_empty()) else {
            self.worker = None;
            return;
        };
        let id = m.text("app_id").to_string();
        if self.worker.as_ref().is_none_or(|w| w.0 != id) {
            let (tx, rx) = unbounded::<String>();
            let app = id.clone();
            std::thread::spawn(move || {
                use discord_rich_presence::{DiscordIpc, DiscordIpcClient, activity};
                let mut c = DiscordIpcClient::new(&app);
                if let Err(e) = c.connect() {
                    log::info!("Discord is not available: {e}");
                    return;
                }
                for state in rx {
                    if c.set_activity(activity::Activity::new().details("Playing RustBedrock").state(state)).is_err() {
                        break;
                    }
                }
                let _ = c.close();
            });
            self.worker = Some((id, tx));
            self.last.clear();
        }
        let state = match game {
            None => "In the menus".to_string(),
            Some(g) if g.is_single() => "In a local world".into(),
            Some(g) if g.is_replay() => "Editing a replay".into(),
            Some(g) if m.on("server") => format!("On {}", g.name),
            Some(_) => "On a server".into(),
        };
        if state != self.last
            && let Some((_, tx)) = &self.worker
        {
            let _ = tx.send(state.clone());
            self.last = state;
        }
    }
}

#[cfg(test)]
mod tests;
