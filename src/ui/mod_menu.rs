//! The Flarial-style mod menu.

use super::{UiAction, theme};
use crate::mods::fabric_loader::{ModLoader, OptionKind};
use crate::mods::flarial_suite::{CROSSHAIRS, Category, Module, Setting, Suite};
use crate::qol::keybinds::{Chord, canonical};
use egui::{Align2, Color32, CornerRadius, Rect, RichText, Sense, Stroke, StrokeKind, Ui, vec2};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    All,
    Category(Category),
    Mods,
    Profiles,
}

#[derive(Default)]
pub struct ModMenu {
    pub open: bool,
    pub tab: Tab,
    pub search: String,
    /// Module or mod whose settings drawer is open.
    pub selected: Option<String>,
    /// Module waiting for a toggle key.
    pub binding: Option<&'static str>,
    pub profile_name: String,
    pub edit_hud: bool,
    pub import: bool,
}

impl ModMenu {
    /// Feeds a key while a toggle keybind is being captured.
    pub fn capture(&mut self, key: &str, suite: &mut Suite) -> bool {
        let Some(id) = self.binding.take() else { return false };
        if let Some(m) = suite.get_mut(id) {
            m.keybind = (key != "Escape").then(|| Chord(std::iter::once(canonical(key)).collect()));
        }
        true
    }

    pub fn show(&mut self, ctx: &egui::Context, suite: &mut Suite, mods: &mut ModLoader, icon: &egui::TextureHandle, profiles: &[String], out: &mut Vec<UiAction>) {
        let screen = ctx.content_rect();
        ctx.layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::unique("dim"))).rect_filled(screen, 0.0, Color32::from_black_alpha(120));
        let size = vec2((screen.width() * 0.86).min(1080.0), (screen.height() * 0.86).min(680.0));
        egui::Window::new("mod menu")
            .title_bar(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .fixed_size(size)
            .frame(theme::card().fill(theme::glass(214)))
            .show(ctx, |ui| {
                ui.set_min_size(size - vec2(28.0, 28.0));
                ui.horizontal(|ui| {
                    ui.add(egui::Image::new(icon).fit_to_exact_size(vec2(30.0, 30.0)).corner_radius(7.0));
                    ui.label(RichText::new("RustBedrock").size(20.0).strong());
                    ui.add_space(12.0);
                    ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search modules").desired_width(200.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Close").clicked() {
                            self.open = false;
                        }
                        if theme::primary(ui, "Edit HUD layout").clicked() {
                            self.edit_hud = true;
                            self.open = false;
                        }
                    });
                });
                ui.horizontal_wrapped(|ui| {
                    let mut tab = |ui: &mut Ui, t: Tab, label: &str| {
                        let on = self.tab == t;
                        let text = RichText::new(label).color(if on { Color32::BLACK } else { theme::TEXT });
                        if ui.add(egui::Button::new(text).fill(if on { theme::ACCENT } else { Color32::from_white_alpha(14) }).corner_radius(14.0)).clicked() {
                            self.tab = t;
                            self.selected = None;
                        }
                    };
                    tab(ui, Tab::All, "All");
                    for c in Category::ALL {
                        tab(ui, Tab::Category(c), c.label());
                    }
                    tab(ui, Tab::Mods, "Fabric Mods");
                    tab(ui, Tab::Profiles, "Profiles");
                });
                ui.add_space(4.0);
                match self.tab {
                    Tab::Mods => self.mods(ui, mods, out),
                    Tab::Profiles => self.profiles(ui, profiles, out),
                    _ => self.modules(ui, suite),
                }
            });
    }

    fn modules(&mut self, ui: &mut Ui, suite: &mut Suite) {
        let q = self.search.to_lowercase();
        let mut list: Vec<usize> = (0..suite.modules.len())
            .filter(|i| {
                let m = &suite.modules[*i];
                let cat = matches!(self.tab, Tab::All) || self.tab == Tab::Category(m.category);
                cat && (q.is_empty() || m.name.to_lowercase().contains(&q) || m.description.to_lowercase().contains(&q))
            })
            .collect();
        list.sort_by_key(|i| !suite.modules[*i].favorite);
        let drawer = if self.selected.is_some() { 330.0 } else { 0.0 };
        let height = ui.available_height();
        ui.horizontal_top(|ui| {
            let grid_width = ui.available_width() - drawer;
            ui.allocate_ui(vec2(grid_width, height), |ui| {
                egui::ScrollArea::vertical().id_salt("modules").auto_shrink([false; 2]).show(ui, |ui| {
                    let columns = ((grid_width / 200.0) as usize).max(1);
                    let w = (grid_width - 14.0) / columns as f32 - 8.0;
                    egui::Grid::new("cards").num_columns(columns).spacing([8.0, 8.0]).show(ui, |ui| {
                        for (n, i) in list.iter().enumerate() {
                            self.card(ui, &mut suite.modules[*i], w);
                            if (n + 1) % columns == 0 {
                                ui.end_row();
                            }
                        }
                    });
                    if list.is_empty() {
                        theme::dim(ui, "Nothing matches your search.");
                    }
                });
            });
            if let Some(m) = self.selected.clone().and_then(|id| suite.modules.iter_mut().find(|m| m.id == id)) {
                ui.allocate_ui(vec2(drawer - 8.0, height), |ui| {
                    egui::ScrollArea::vertical().id_salt("drawer").auto_shrink([false; 2]).show(ui, |ui| self.drawer(ui, m));
                });
            }
        });
    }

    fn card(&mut self, ui: &mut Ui, m: &mut Module, w: f32) {
        let (rect, r) = ui.allocate_exact_size(vec2(w, 82.0), Sense::click());
        let selected = self.selected.as_deref() == Some(m.id);
        let p = ui.painter();
        let edge = if m.enabled { theme::ACCENT } else { Color32::from_white_alpha(if r.hovered() { 60 } else { 22 }) };
        p.rect(rect, CornerRadius::same(12), Color32::from_white_alpha(if selected { 34 } else if r.hovered() { 22 } else { 12 }), Stroke::new(1.0, edge), StrokeKind::Inside);
        p.text(rect.min + vec2(12.0, 10.0), Align2::LEFT_TOP, m.name, theme::font(15.0), theme::TEXT);
        let g = p.layout(m.description.into(), theme::font(11.0), theme::DIM, w - 24.0);
        p.with_clip_rect(Rect::from_min_size(rect.min, vec2(w, 60.0))).galley(rect.min + vec2(12.0, 30.0), g, theme::DIM);
        let star = Rect::from_min_size(rect.right_top() + vec2(-28.0, 8.0), vec2(18.0, 18.0));
        let s = ui.interact(star, ui.scope_id().with(("fav", m.id)), Sense::click());
        ui.painter().text(star.center(), Align2::CENTER_CENTER, if m.favorite { "★" } else { "☆" }, theme::font(16.0), if m.favorite { theme::ACCENT } else { theme::DIM });
        if s.clicked() {
            m.favorite ^= true;
        }
        let sw = Rect::from_min_size(rect.right_bottom() - vec2(48.0, 27.0), vec2(38.0, 20.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(sw).id_salt(m.id), |ui| theme::switch(ui, &mut m.enabled));
        ui.painter().text(rect.left_bottom() + vec2(12.0, -9.0), Align2::LEFT_BOTTOM, m.keybind.as_ref().map_or("settings".into(), Chord::label), theme::font(11.0), theme::CYAN);
        if r.clicked() {
            self.selected = if selected { None } else { Some(m.id.to_string()) };
        }
    }

    fn drawer(&mut self, ui: &mut Ui, m: &mut Module) {
        theme::heading(ui, m.name);
        theme::dim(ui, m.description);
        ui.horizontal(|ui| {
            theme::switch(ui, &mut m.enabled);
            ui.label("Enabled");
        });
        ui.horizontal(|ui| {
            ui.label("Toggle key");
            let label = if self.binding == Some(m.id) { "Press a key...".into() } else { m.keybind.as_ref().map_or("None".to_string(), Chord::label) };
            if ui.button(label).clicked() {
                self.binding = Some(m.id);
            }
        });
        ui.separator();
        for (key, label, s) in &mut m.settings {
            ui.push_id(*key, |ui| match s {
                Setting::Toggle(b) => {
                    ui.horizontal(|ui| {
                        theme::switch(ui, b);
                        ui.label(*label);
                    });
                }
                Setting::Slider { value, min, max } => {
                    ui.add(egui::Slider::new(value, *min..=*max).text(*label));
                }
                Setting::Color { rgba, chroma } => {
                    ui.horizontal(|ui| {
                        ui.color_edit_button_srgba_unmultiplied(rgba);
                        ui.label(*label);
                        ui.checkbox(chroma, "Chroma");
                    });
                }
                Setting::Choice { index, options } => {
                    ui.horizontal(|ui| {
                        ui.label(*label);
                        for (i, o) in options.iter().enumerate() {
                            ui.selectable_value(index, i, *o);
                        }
                    });
                }
                Setting::Text(t) => {
                    ui.label(*label);
                    ui.add(egui::TextEdit::singleline(t).char_limit(128).desired_width(f32::INFINITY));
                }
                Setting::Pixels(px) => pixel_editor(ui, px),
            });
        }
        ui.add_space(6.0);
        if ui.button("Reset to defaults").clicked() {
            m.reset();
        }
    }

    fn mods(&mut self, ui: &mut Ui, mods: &mut ModLoader, out: &mut Vec<UiAction>) {
        ui.horizontal(|ui| {
            theme::dim(ui, "WebAssembly mods from the mods/ folder, sandboxed. New files load on the next start.");
            if ui.button("Open folder").clicked() {
                out.push(UiAction::OpenFolder("mods"));
            }
        });
        if mods.mods.is_empty() {
            ui.label("No mods installed. Drop a .wasm or .rbmod file onto the window to add one.");
        }
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            for m in &mut mods.mods {
                theme::card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        if m.error.is_none() {
                            theme::switch(ui, &mut m.enabled);
                        }
                        ui.label(RichText::new(&m.manifest.name).size(16.0).strong());
                        theme::dim(ui, format!("{} by {}", m.manifest.version, m.manifest.author_names()));
                    });
                    if !m.manifest.description.is_empty() {
                        ui.label(&m.manifest.description);
                    }
                    if let Some(e) = &m.error {
                        ui.colored_label(theme::DANGER, e);
                    }
                    // Config screen generated from custom.modmenu.config.
                    for o in &m.options {
                        let mut v = m.config.get(&o.key).cloned().unwrap_or_default();
                        let changed = ui
                            .horizontal(|ui| match &o.kind {
                                OptionKind::Toggle => {
                                    let mut b = v.as_bool().unwrap_or(false);
                                    let c = theme::switch(ui, &mut b).changed();
                                    ui.label(&o.label);
                                    v = b.into();
                                    c
                                }
                                OptionKind::Slider { min, max } => {
                                    let mut n = v.as_f64().unwrap_or(*min);
                                    let c = ui.add(egui::Slider::new(&mut n, *min..=*max).text(&o.label)).changed();
                                    v = n.into();
                                    c
                                }
                                OptionKind::Text => {
                                    let mut t = v.as_str().unwrap_or_default().to_string();
                                    ui.label(&o.label);
                                    let c = ui.text_edit_singleline(&mut t).changed();
                                    v = t.into();
                                    c
                                }
                                OptionKind::Choice(list) => {
                                    ui.label(&o.label);
                                    let mut c = false;
                                    for x in list {
                                        if ui.selectable_label(v.as_str() == Some(x), x).clicked() {
                                            v = x.clone().into();
                                            c = true;
                                        }
                                    }
                                    c
                                }
                            })
                            .inner;
                        if changed {
                            out.push(UiAction::ModConfig { id: m.manifest.id.clone(), key: o.key.clone(), value: v });
                        }
                    }
                });
            }
        });
    }

    fn profiles(&mut self, ui: &mut Ui, profiles: &[String], out: &mut Vec<UiAction>) {
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.profile_name).hint_text("Profile name").char_limit(40));
            if ui.add_enabled(!self.profile_name.trim().is_empty(), egui::Button::new("Save current")).clicked() {
                out.push(UiAction::SaveProfile(self.profile_name.trim().into()));
            }
            if ui.button("Import...").on_hover_text(".rbprofile, or a Flarial config as .json / .zip").clicked() {
                out.push(UiAction::PickFiles);
            }
        });
        theme::dim(ui, "Profiles hold module settings, the HUD layout and keybinds.");
        for p in profiles {
            ui.horizontal(|ui| {
                ui.label(p);
                if ui.button("Load").clicked() {
                    out.push(UiAction::LoadProfile(p.clone()));
                }
                if ui.button("Export").clicked() {
                    out.push(UiAction::ExportProfile(p.clone()));
                }
            });
        }
    }
}

fn pixel_editor(ui: &mut Ui, px: &mut [u16; 15]) {
    ui.horizontal_wrapped(|ui| {
        for (n, p) in CROSSHAIRS {
            if ui.small_button(n).clicked() {
                *px = p;
            }
        }
        if ui.small_button("Clear").clicked() {
            *px = [0; 15];
        }
    });
    let k = 15.0;
    let (rect, r) = ui.allocate_exact_size(vec2(k * 15.0, k * 15.0), Sense::click_and_drag());
    if let Some(at) = r.interact_pointer_pos().filter(|p| rect.contains(*p)) {
        let c = (at - rect.min) / k;
        let (x, y) = ((c.x as usize).min(14), (c.y as usize).min(14));
        // The first cell of a stroke decides between drawing and erasing.
        let id = ui.scope_id().with("erase");
        if ui.input(|i| i.pointer.primary_pressed()) {
            ui.data_mut(|d| d.insert_temp(id, px[y] >> x & 1 == 1));
        }
        if ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false) { px[y] &= !(1 << x) } else { px[y] |= 1 << x }
    }
    let p = ui.painter();
    for y in 0..15 {
        for x in 0..15 {
            let on = px[y] >> x & 1 == 1;
            let c = if on { Color32::WHITE } else if (x + y) % 2 == 0 { Color32::from_white_alpha(10) } else { Color32::from_white_alpha(22) };
            p.rect_filled(Rect::from_min_size(rect.min + vec2(x as f32, y as f32) * k, vec2(k - 1.0, k - 1.0)), 1.0, c);
        }
    }
}
