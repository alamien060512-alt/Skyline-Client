//! Main menu: worlds, servers, packs, wardrobe, shaders, replays and settings.

use super::settings::{self, KeyCapture};
use super::{UiAction, theme};
use crate::assets::downloader::{CONSENT, EULA_URL, Progress};
use crate::config::{Config, ExternalServer};
use crate::net::service::{Featured, Friend, Target};
use crate::packs::modrinth::{Hit, ProjectType};
use crate::packs::{PackInfo, PackKind};
use crate::render::shaderpack::PackMeta;
use crate::replay::recorder::Header;
use crate::world::leveldb::WorldInfo;
use egui::{Align2, Color32, RichText, Ui, vec2};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Worlds,
    Servers,
    Packs,
    Wardrobe,
    Shaders,
    Replays,
    Settings,
    Controls,
}

impl Tab {
    pub const ALL: [(Self, &'static str); 8] = [
        (Self::Worlds, "Worlds"),
        (Self::Servers, "Servers"),
        (Self::Packs, "Packs"),
        (Self::Wardrobe, "Wardrobe"),
        (Self::Shaders, "Shaders"),
        (Self::Replays, "Replay Viewer"),
        (Self::Settings, "Settings"),
        (Self::Controls, "Controls"),
    ];
}

#[derive(Clone, Default)]
pub enum Remote<T> {
    #[default]
    Idle,
    Loading,
    Ready(T),
    Failed(String),
}

#[derive(Default)]
pub struct Menu {
    pub tab: Tab,
    pub worlds: Vec<WorldInfo>,
    pub servers: Vec<ExternalServer>,
    pub friends: Remote<Vec<Friend>>,
    pub featured: Remote<Vec<Featured>>,
    pub packs: Vec<PackInfo>,
    pub hits: Remote<Vec<Hit>>,
    pub hit_kind: Option<ProjectType>,
    pub replays: Vec<(PathBuf, Header)>,
    pub skins: Vec<String>,
    pub capes: Vec<String>,
    pub shaders: Vec<String>,
    pub profiles: Vec<String>,
    pub schematics: Vec<PathBuf>,
    pub capture: KeyCapture,
    pub shader_page: Vec<String>,
    /// Destructive action awaiting confirmation.
    pub confirm: Option<(String, UiAction)>,
    pub download: Option<Progress>,
    pub show_eula: bool,
    /// Pack preview textures by id.
    pub icons: std::collections::HashMap<String, egui::TextureHandle>,
    new_world: bool,
    world_name: String,
    seed: String,
    creative: bool,
    flat: bool,
    behavior_world: Option<PathBuf>,
    server_name: String,
    server_address: String,
    search: String,
    url: String,
    addon: std::collections::BTreeSet<String>,
}

pub struct Shared<'a> {
    pub config: &'a mut Config,
    pub logo: &'a egui::TextureHandle,
    pub gamertag: Option<&'a str>,
    pub assets_ready: bool,
    pub shader: Option<&'a PackMeta>,
    pub icons: &'a super::hud::Icons,
    pub skin: &'a crate::world::Skin,
    pub time: f64,
}

pub fn show(ui: &mut Ui, m: &mut Menu, s: &mut Shared<'_>, out: &mut Vec<UiAction>) {
    egui::Panel::left("nav").resizable(false).exact_size(190.0).frame(egui::Frame::new().fill(theme::glass(200)).inner_margin(14.0)).show(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.add(egui::Image::new(s.logo).fit_to_exact_size(vec2(84.0, 84.0)).corner_radius(18.0));
            ui.label(RichText::new("RustBedrock").size(21.0).strong());
            theme::dim(ui, format!("Bedrock {}", bedrock_protocol::GAME_VERSION));
        });
        ui.add_space(10.0);
        for (t, label) in Tab::ALL {
            let on = m.tab == t;
            let text = RichText::new(label).size(15.0).color(if on { Color32::BLACK } else { theme::TEXT });
            if ui.add_sized([162.0, 32.0], egui::Button::new(text).fill(if on { theme::ACCENT } else { Color32::TRANSPARENT })).clicked() {
                m.tab = t;
            }
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
            if !cfg!(target_os = "android") && ui.button("Quit").clicked() {
                out.push(UiAction::Quit);
            }
            match s.gamertag {
                Some(g) => {
                    if ui.small_button("Sign out").clicked() {
                        out.push(UiAction::SignOut);
                    }
                    ui.label(RichText::new(g).color(theme::CYAN));
                }
                None => {
                    if ui.button("Sign in").clicked() {
                        out.push(UiAction::SignIn);
                    }
                }
            }
        });
    });
    egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(18.0)).show(ui, |ui| {
        assets_banner(ui, m, s, out);
        theme::card().show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt(m.tab as u8).auto_shrink([false; 2]).show(ui, |ui| match m.tab {
                Tab::Worlds => worlds(ui, m, out),
                Tab::Servers => servers(ui, m, s, out),
                Tab::Packs => packs(ui, m, s, out),
                Tab::Wardrobe => wardrobe(ui, m, s, out),
                Tab::Shaders => settings::shaders(ui, s.config, &m.shaders, s.shader, &mut m.shader_page, out),
                Tab::Replays => replays(ui, m, out),
                Tab::Settings => settings::video(ui, s.config, out),
                Tab::Controls => settings::controls(ui, s.config, &mut m.capture, out),
            });
        });
    });
    confirm(ui.ctx(), m, out);
}

pub fn confirm(ctx: &egui::Context, m: &mut Menu, out: &mut Vec<UiAction>) {
    let Some((text, action)) = m.confirm.clone() else { return };
    egui::Modal::new(egui::Id::unique("confirm")).show(ctx, |ui| {
        ui.set_width(340.0);
        ui.label(text);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if theme::danger(ui, "Delete").clicked() {
                out.push(action);
                m.confirm = None;
            }
            if ui.button("Cancel").clicked() {
                m.confirm = None;
            }
        });
    });
}

fn assets_banner(ui: &mut Ui, m: &mut Menu, s: &Shared<'_>, out: &mut Vec<UiAction>) {
    if s.assets_ready {
        return;
    }
    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        match &m.download {
            None | Some(Progress::Done) => {
                ui.horizontal(|ui| {
                    ui.colored_label(theme::WARN, "Minecraft textures are not installed; placeholder art is shown.");
                    if ui.button("Set up...").clicked() {
                        m.show_eula = true;
                    }
                });
            }
            Some(Progress::Failed(e)) => {
                ui.colored_label(theme::DANGER, format!("Download failed: {e}"));
                if ui.button("Try again").clicked() {
                    m.show_eula = true;
                }
            }
            Some(p) => {
                let (label, k) = match p {
                    Progress::Downloading { done, total } => (
                        format!("Downloading from Mojang... {} MiB", done >> 20),
                        total.map_or(0.0, |t| *done as f32 / t.max(1) as f32),
                    ),
                    Progress::Verifying => ("Verifying checksum...".into(), 1.0),
                    Progress::Unpacking { done, total } => ("Unpacking...".into(), *done as f32 / (*total).max(1) as f32),
                    _ => (String::new(), 0.0),
                };
                ui.add(egui::ProgressBar::new(k).text(label));
                if ui.small_button("Cancel").clicked() {
                    out.push(UiAction::CancelDownload);
                }
            }
        }
    });
    ui.add_space(8.0);
    if m.show_eula {
        egui::Modal::new(egui::Id::unique("eula")).show(ui.ctx(), |ui| {
            ui.set_width(460.0);
            theme::heading(ui, "Minecraft EULA");
            ui.label(CONSENT);
            if ui.link(EULA_URL).clicked() {
                out.push(UiAction::OpenUrl(EULA_URL.into()));
            }
            theme::dim(ui, "Download size: about 160 MB.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if theme::primary(ui, "Accept and download").clicked() {
                    out.push(UiAction::AcceptEula);
                    m.show_eula = false;
                }
                if ui.button("Not now").clicked() {
                    m.show_eula = false;
                }
            });
        });
    }
}

/// Unix seconds as `YYYY-MM-DD`.
fn date(secs: i64) -> String {
    let (y, m, d) = crate::storage::paths::civil(secs.div_euclid(86400));
    format!("{y:04}-{m:02}-{d:02}")
}

fn worlds(ui: &mut Ui, m: &mut Menu, out: &mut Vec<UiAction>) {
    ui.horizontal(|ui| {
        theme::heading(ui, "Worlds");
        if theme::primary(ui, "Create world").clicked() {
            m.new_world ^= true;
            if m.world_name.is_empty() {
                m.world_name = "My World".into();
                m.creative = true;
            }
        }
        if ui.button("Import...").clicked() {
            out.push(UiAction::PickFiles);
        }
    });
    if m.new_world {
        theme::card().show(ui, |ui| {
            egui::Grid::new("new world").num_columns(2).show(ui, |ui| {
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut m.world_name).char_limit(60));
                ui.end_row();
                ui.label("Seed");
                ui.add(egui::TextEdit::singleline(&mut m.seed).hint_text("Random"));
                ui.end_row();
                ui.label("Mode");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut m.creative, true, "Creative");
                    ui.radio_value(&mut m.creative, false, "Survival");
                });
                ui.end_row();
                ui.label("Terrain");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut m.flat, false, "Hills and oceans");
                    ui.radio_value(&mut m.flat, true, "Flat");
                });
                ui.end_row();
            });
            if theme::primary(ui, "Create and play").clicked() && !m.world_name.trim().is_empty() {
                out.push(UiAction::CreateWorld { name: m.world_name.trim().into(), seed: m.seed.clone(), creative: m.creative, flat: m.flat });
                m.new_world = false;
            }
        });
    }
    if m.worlds.is_empty() && !m.new_world {
        ui.label("No worlds yet. Create one, or drop a .mcworld file onto the window.");
    }
    for w in &m.worlds {
        theme::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(&w.name).size(16.0).strong());
                    let own = w.generator != crate::world::worldgen::Generator::None;
                    theme::dim(ui, format!("{} · played {}{}", if w.creative { "Creative" } else { "Survival" }, date(w.last_played), if own { "" } else { " · made in Minecraft" }));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::primary(ui, "Play").clicked() {
                        out.push(UiAction::OpenWorld(Box::new(w.clone())));
                    }
                    if ui.button("Export").on_hover_text("Save as .mcworld").clicked() {
                        out.push(UiAction::ExportWorld(Box::new(w.clone())));
                    }
                    if ui.button("Behavior packs").clicked() {
                        m.behavior_world = if m.behavior_world.as_ref() == Some(&w.dir) { None } else { Some(w.dir.clone()) };
                    }
                    if theme::danger(ui, "Delete").clicked() {
                        m.confirm = Some((format!("Delete \"{}\" permanently? This cannot be undone.", w.name), UiAction::DeleteWorld(w.dir.clone())));
                    }
                });
            });
            if m.behavior_world.as_ref() == Some(&w.dir) {
                let active = crate::packs::behavior_entries(&w.dir);
                theme::dim(ui, "Applied when the world runs in Minecraft; RustBedrock itself does not execute behavior packs.");
                for p in m.packs.iter().filter(|p| p.kind == PackKind::Behavior) {
                    let mut on = active.iter().any(|e| e.get("pack_id").and_then(|i| i.as_str()) == p.uuid.as_deref());
                    ui.horizontal(|ui| {
                        if theme::switch(ui, &mut on).changed() {
                            out.push(UiAction::ToggleBehavior { world: w.dir.clone(), pack: p.id.clone(), on });
                        }
                        ui.label(&p.name);
                    });
                }
            }
        });
    }
}

fn servers(ui: &mut Ui, m: &mut Menu, s: &Shared<'_>, out: &mut Vec<UiAction>) {
    theme::heading(ui, "Your servers");
    theme::dim(ui, "Direct connections use NetherNet over HTTP signaling. Servers that only speak RakNet cannot be joined.");
    for (i, v) in m.servers.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.label(RichText::new(&v.name).strong());
            theme::dim(ui, format!("{}:{}", v.host, v.port));
            if ui.button("Join").clicked() {
                out.push(UiAction::Connect { target: Target::Address { host: v.host.clone(), port: v.port }, label: v.host.clone() });
            }
            if theme::danger(ui, "Remove").clicked() {
                out.push(UiAction::RemoveServer(i));
            }
        });
    }
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut m.server_name).hint_text("Name").desired_width(130.0));
        ui.add(egui::TextEdit::singleline(&mut m.server_address).hint_text("address:port").desired_width(200.0));
        if ui.add_enabled(!m.server_address.trim().is_empty(), egui::Button::new("Add")).clicked() {
            let name = if m.server_name.trim().is_empty() { m.server_address.clone() } else { m.server_name.clone() };
            out.push(UiAction::AddServer { name: name.trim().into(), address: m.server_address.trim().into() });
            m.server_name.clear();
            m.server_address.clear();
        }
    });
    ui.separator();
    ui.horizontal(|ui| {
        theme::heading(ui, "Friends");
        if s.gamertag.is_some() && ui.button("Refresh").clicked() {
            out.push(UiAction::RefreshFriends);
        }
    });
    if s.gamertag.is_none() {
        ui.label("Sign in with Microsoft to see friends' worlds and featured servers.");
        return;
    }
    remote(ui, &m.friends, "No friends found.", |ui, f| {
        ui.horizontal(|ui| {
            ui.colored_label(if f.online { theme::GOOD } else { theme::DIM }, "•");
            ui.label(RichText::new(&f.gamertag).strong());
            match &f.world {
                Some(w) => {
                    ui.label(format!("{} {}", w.name, w.members));
                    if theme::primary(ui, "Join").clicked() {
                        out.push(UiAction::Connect { target: Target::Peer(w.peer), label: f.gamertag.clone() });
                    }
                }
                None => {
                    theme::dim(ui, &f.presence);
                }
            }
        });
    });
    ui.separator();
    ui.horizontal(|ui| {
        theme::heading(ui, "Featured servers");
        if ui.button("Refresh").clicked() {
            out.push(UiAction::RefreshFeatured);
        }
    });
    remote(ui, &m.featured, "The catalog is empty.", |ui, f| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(&f.title).strong());
            if let Some(p) = f.players {
                theme::dim(ui, format!("{p} playing"));
            }
            if ui.button("Join").clicked() {
                out.push(UiAction::Connect { target: f.target.clone(), label: f.title.clone() });
            }
        });
        theme::dim(ui, f.description.chars().take(140).collect::<String>());
    });
}

fn remote<T>(ui: &mut Ui, r: &Remote<Vec<T>>, empty: &str, mut row: impl FnMut(&mut Ui, &T)) {
    match r {
        Remote::Idle => {}
        Remote::Loading => {
            ui.spinner();
        }
        Remote::Failed(e) => {
            ui.colored_label(theme::DANGER, e);
        }
        Remote::Ready(v) if v.is_empty() => {
            theme::dim(ui, empty);
        }
        Remote::Ready(v) => v.iter().for_each(|t| row(ui, t)),
    }
}

pub fn packs(ui: &mut Ui, m: &mut Menu, s: &mut Shared<'_>, out: &mut Vec<UiAction>) {
    ui.horizontal(|ui| {
        theme::heading(ui, "Resource packs");
        if theme::primary(ui, "Install from file").clicked() {
            out.push(UiAction::PickFiles);
        }
        if ui.button("Open folder").clicked() {
            out.push(UiAction::OpenFolder("resource_packs"));
        }
        if !m.addon.is_empty() && ui.button(format!("Export {} as .mcaddon", m.addon.len())).clicked() {
            out.push(UiAction::ExportAddon(m.addon.iter().cloned().collect()));
        }
    });
    theme::dim(ui, "Bedrock and Java packs work together. Changes apply right away; higher packs win.");
    let active = s.config.resource_packs.clone();
    let mut ordered: Vec<&PackInfo> = active.iter().filter_map(|id| m.packs.iter().find(|p| p.id == *id)).collect();
    ordered.extend(m.packs.iter().filter(|p| !active.contains(&p.id)));
    for p in ordered {
        let on = active.contains(&p.id);
        theme::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                if let Some(bytes) = &p.icon {
                    let t = m.icons.entry(p.id.clone()).or_insert_with(|| {
                        let img = image::load_from_memory(bytes).map(|i| i.thumbnail(64, 64).to_rgba8()).unwrap_or_else(|_| image::RgbaImage::new(1, 1));
                        ui.ctx().load_texture(&p.id, egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], &img), Default::default())
                    });
                    ui.add(egui::Image::new(&*t).fit_to_exact_size(vec2(44.0, 44.0)).corner_radius(6.0));
                }
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&p.name).strong());
                        let (tag, c) = match p.kind {
                            PackKind::Bedrock => ("Bedrock", theme::CYAN),
                            PackKind::Java => ("Java", theme::ACCENT),
                            PackKind::Behavior => ("Behavior", theme::GOOD),
                        };
                        ui.colored_label(c, tag);
                    });
                    theme::dim(ui, p.description.chars().take(90).collect::<String>());
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if p.kind != PackKind::Behavior {
                        let mut v = on;
                        if theme::switch(ui, &mut v).changed() {
                            out.push(UiAction::TogglePack(p.id.clone()));
                        }
                    }
                    if on {
                        if ui.small_button("Down").clicked() {
                            out.push(UiAction::MovePack(p.id.clone(), 1));
                        }
                        if ui.small_button("Up").clicked() {
                            out.push(UiAction::MovePack(p.id.clone(), -1));
                        }
                    }
                    if ui.small_button("Export").clicked() {
                        out.push(UiAction::ExportPack(p.id.clone()));
                    }
                    if p.kind != PackKind::Java {
                        let mut sel = m.addon.contains(&p.id);
                        if ui.checkbox(&mut sel, "").on_hover_text("Select for an .mcaddon bundle").changed() && !m.addon.remove(&p.id) {
                            m.addon.insert(p.id.clone());
                        }
                    }
                });
            });
        });
    }
    ui.separator();
    theme::heading(ui, "Get more");
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut m.search).hint_text("Search Modrinth").desired_width(220.0));
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui.button("Resource packs").clicked() || enter {
            out.push(UiAction::Search(m.search.clone(), ProjectType::ResourcePack));
        }
        if ui.button("Shaders").clicked() {
            out.push(UiAction::Search(m.search.clone(), ProjectType::Shader));
        }
    });
    let kind = m.hit_kind.unwrap_or(ProjectType::ResourcePack);
    remote(ui, &m.hits, "Nothing found.", |ui, h| {
        ui.horizontal(|ui| {
            if ui.button("Install").clicked() {
                out.push(UiAction::InstallProject(h.project_id.clone(), kind));
            }
            ui.label(RichText::new(&h.title).strong());
            theme::dim(ui, format!("by {} · {} downloads", h.author, h.downloads));
        });
        theme::dim(ui, h.description.chars().take(120).collect::<String>());
    });
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut m.url).hint_text("https://.../pack.zip").desired_width(300.0));
        if ui.add_enabled(m.url.starts_with("https://"), egui::Button::new("Install from URL")).clicked() {
            out.push(UiAction::InstallUrl(m.url.trim().into()));
        }
    });
}

pub fn wardrobe(ui: &mut Ui, m: &mut Menu, s: &mut Shared<'_>, out: &mut Vec<UiAction>) {
    ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(200.0, 340.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 12.0, Color32::from_white_alpha(10));
        let pose = crate::render::entity::Pose { walk: s.time as f32 * 5.0, speed: 0.35, ..Default::default() };
        s.icons.paperdoll(ui.painter(), rect.shrink(14.0), s.skin, pose, (s.time * 40.0) as f32 % 360.0);
        ui.ctx().request_repaint();
        ui.vertical(|ui| {
            theme::heading(ui, "Skin");
            ui.horizontal_wrapped(|ui| {
                if ui.selectable_label(s.config.skin.is_none(), "Default").clicked() {
                    out.push(UiAction::SetSkin(None));
                }
                for n in &m.skins {
                    if ui.selectable_label(s.config.skin.as_ref() == Some(n), n.trim_end_matches(".png")).clicked() {
                        out.push(UiAction::SetSkin(Some(n.clone())));
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label("Arms");
                for (v, l) in [(false, "Classic"), (true, "Slim")] {
                    if ui.radio(s.config.slim_arms == v, l).clicked() {
                        out.push(UiAction::SetSlim(v));
                    }
                }
            });
            ui.add_space(8.0);
            theme::heading(ui, "Cape");
            ui.horizontal_wrapped(|ui| {
                if ui.selectable_label(s.config.cape.is_none(), "None").clicked() {
                    out.push(UiAction::SetCape(None));
                }
                for n in &m.capes {
                    if ui.selectable_label(s.config.cape.as_ref() == Some(n), n.trim_end_matches(".png")).clicked() {
                        out.push(UiAction::SetCape(Some(n.clone())));
                    }
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Add skin...").clicked() {
                    out.push(UiAction::PickFiles);
                }
                if ui.button("Skins folder").clicked() {
                    out.push(UiAction::OpenFolder("skins"));
                }
                if ui.button("Capes folder").clicked() {
                    out.push(UiAction::OpenFolder("capes"));
                }
            });
            theme::dim(ui, "Skins: 64x32, 64x64 or 128x128 PNG. Capes: 64x32 or 128x64; stack frames vertically to animate.");
        });
    });
}

fn replays(ui: &mut Ui, m: &mut Menu, out: &mut Vec<UiAction>) {
    ui.horizontal(|ui| {
        theme::heading(ui, "Replay Viewer");
        if ui.button("Import...").clicked() {
            out.push(UiAction::PickFiles);
        }
        if ui.button("Videos folder").clicked() {
            out.push(UiAction::OpenFolder("videos"));
        }
    });
    if m.replays.is_empty() {
        ui.label("No replays yet. Press Ctrl + R in a world to start and stop recording.");
    }
    for (p, h) in &m.replays {
        theme::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(&h.source).strong());
                    let s = h.ticks / 20;
                    theme::dim(ui, format!("{} · {}:{:02}", h.recorded_at.replace('_', " "), s / 60, s % 60));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::primary(ui, "Watch").clicked() {
                        out.push(UiAction::OpenReplay(p.clone()));
                    }
                    if ui.button("Export").clicked() {
                        out.push(UiAction::ExportFile(p.clone()));
                    }
                    if theme::danger(ui, "Delete").clicked() {
                        m.confirm = Some((format!("Delete the replay \"{}\" permanently?", h.name), UiAction::DeleteReplay(p.clone())));
                    }
                });
            });
        });
    }
}

/// Full-screen status while connecting or loading.
pub fn loading(ctx: &egui::Context, title: &str, status: &str) -> bool {
    let mut cancel = false;
    egui::Area::new(egui::Id::unique("loading")).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        theme::card().show(ui, |ui| {
            ui.set_width(320.0);
            ui.vertical_centered(|ui| {
                theme::heading(ui, title);
                ui.spinner();
                theme::dim(ui, status);
                cancel = ui.button("Cancel").clicked();
            });
        });
    });
    cancel
}
