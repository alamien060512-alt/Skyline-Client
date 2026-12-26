//! Video, controls, shader and server-profile settings.

use super::{UiAction, theme};
use crate::config::{Config, MAX_LOD_DISTANCE};
use crate::physics::profiles::ServerProfile;
use crate::qol::keybinds::{Action, Chord, Conflict};
use crate::render::shaderpack::{Item, PackMeta};
use egui::{RichText, Ui};

/// Chord being captured for `action`; `replace` is the index to overwrite.
#[derive(Default)]
pub struct KeyCapture {
    pub action: Option<Action>,
    pub replace: Option<usize>,
    pub keys: std::collections::BTreeSet<String>,
    pub search: String,
}

impl KeyCapture {
    pub fn active(&self) -> bool {
        self.action.is_some()
    }
    pub fn press(&mut self, key: &str, config: &mut Config) {
        if key == "Escape" {
            self.finish(config, true);
        } else {
            self.keys.insert(crate::qol::keybinds::canonical(key));
        }
    }
    /// The chord is complete when any of its keys is released.
    pub fn release(&mut self, config: &mut Config) {
        if !self.keys.is_empty() {
            self.finish(config, false);
        }
    }
    fn finish(&mut self, config: &mut Config, cancel: bool) {
        let chord = Chord(std::mem::take(&mut self.keys));
        let (Some(a), replace) = (self.action.take(), self.replace.take()) else { return };
        if cancel || chord.0.is_empty() {
            return;
        }
        let list = config.keybinds.0.entry(a).or_default();
        match replace.filter(|i| *i < list.len()) {
            Some(i) => list[i] = chord,
            None if !list.contains(&chord) => list.push(chord),
            None => {}
        }
        list.sort();
        list.dedup();
    }
}

/// A slider whose steps double, so 4,096 chunks stays usable.
fn lod_slider(ui: &mut Ui, v: &mut u32) -> bool {
    let mut step = if *v < 32 { 0.0 } else { (f64::from(*v) / 32.0).log2() + 1.0 };
    let r = ui.add(
        egui::Slider::new(&mut step, 0.0..=8.0)
            .step_by(1.0)
            .custom_formatter(|s, _| if s < 0.5 { "Off".into() } else { format!("{} chunks", 32 << (s.round() as u32 - 1)) })
            .text("LOD horizon"),
    );
    if r.changed() {
        *v = if step < 0.5 { 0 } else { (32u32 << (step.round() as u32 - 1)).min(MAX_LOD_DISTANCE) };
    }
    r.changed()
}

pub fn video(ui: &mut Ui, c: &mut Config, out: &mut Vec<UiAction>) {
    theme::heading(ui, "Video");
    let mut changed = ui.add(egui::Slider::new(&mut c.render_distance, 4..=64).text("Full-detail distance (chunks)")).changed();
    changed |= lod_slider(ui, &mut c.lod_distance);
    changed |= ui.add(egui::Slider::new(&mut c.fov, 30.0..=120.0).text("Field of view")).changed();
    changed |= ui.add(egui::Slider::new(&mut c.gui_scale, 0.5..=3.0).text("Interface scale")).drag_stopped();
    ui.horizontal(|ui| {
        changed |= theme::switch(ui, &mut c.vsync).changed();
        ui.label("VSync");
    });
    ui.add_space(8.0);
    #[cfg(target_os = "android")]
    {
        if ui.button("Allow access to shared Minecraft folders").clicked() {
            crate::platform::request_storage_access();
        }
        theme::dim(ui, "Optional. Takes effect the next time RustBedrock starts.");
        ui.add_space(8.0);
    }
    theme::heading(ui, "Player");
    ui.horizontal(|ui| {
        ui.label("Offline name");
        changed |= ui.add(egui::TextEdit::singleline(&mut c.username).char_limit(16).desired_width(160.0)).changed();
    });
    theme::dim(ui, "Shown on LAN and offline-mode servers. Online servers use your gamertag.");
    ui.horizontal(|ui| {
        ui.label("Cosmetic relay");
        changed |= ui.add(egui::TextEdit::singleline(&mut c.cosmetic_relay_url).hint_text("https://... (empty = off)").desired_width(260.0)).lost_focus();
    });
    theme::dim(ui, "Shares your XUID and skin with that relay so other RustBedrock players can see it.");
    ui.add_space(8.0);
    theme::heading(ui, "Default server profile");
    for p in ServerProfile::ALL.into_iter().take(2) {
        changed |= ui.radio_value(&mut c.default_profile, p, p.label()).on_hover_text(p.describe()).changed();
    }
    theme::dim(ui, c.default_profile.describe());
    if changed {
        c.clamp();
        out.push(UiAction::ConfigChanged);
    }
}

pub fn controls(ui: &mut Ui, c: &mut Config, cap: &mut KeyCapture, out: &mut Vec<UiAction>) {
    theme::heading(ui, "Controls");
    if ui.add(egui::Slider::new(&mut c.sensitivity, 0.0..=1.0).text("Mouse sensitivity")).changed() {
        out.push(UiAction::ConfigChanged);
    }
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut cap.search).hint_text("Search actions or keys").desired_width(220.0));
        if ui.button("Reset all").clicked() {
            c.keybinds = Default::default();
            out.push(UiAction::ConfigChanged);
        }
    });
    theme::dim(ui, "Click + and hold up to any number of keys, e.g. Ctrl + R. One key may drive several actions; the longest chord wins.");
    let q = cap.search.to_lowercase();
    let mut edit: Option<(Action, Option<usize>, bool)> = None;
    egui::Grid::new("binds").num_columns(3).striped(true).spacing([18.0, 6.0]).show(ui, |ui| {
        for a in Action::ALL {
            if !q.is_empty() && !a.label().to_lowercase().contains(&q) && !c.keybinds.label(*a).to_lowercase().contains(&q) {
                continue;
            }
            ui.label(a.label());
            ui.horizontal(|ui| {
                for (i, chord) in c.keybinds.0.get(a).into_iter().flatten().enumerate() {
                    let r = ui.button(RichText::new(chord.label()).monospace()).on_hover_text("Click to rebind, right-click to remove");
                    if r.clicked() {
                        edit = Some((*a, Some(i), false));
                    } else if r.secondary_clicked() {
                        edit = Some((*a, Some(i), true));
                    }
                }
                if cap.action == Some(*a) {
                    let held = Chord(cap.keys.clone()).label();
                    ui.colored_label(theme::ACCENT, if held.is_empty() { "Press keys... (Esc cancels)".into() } else { held });
                } else if ui.small_button("+").on_hover_text("Add another binding").clicked() {
                    edit = Some((*a, None, false));
                }
            });
            ui.horizontal(|ui| {
                let conflicts = c.keybinds.conflicts(*a);
                let names = |k: Conflict| conflicts.iter().filter(|x| x.1 == k).map(|x| x.0.label()).collect::<Vec<_>>().join(", ");
                let (shared, longer) = (names(Conflict::Shared), names(Conflict::Shadowed));
                if !shared.is_empty() {
                    ui.colored_label(theme::WARN, "shared").on_hover_text(format!("Also triggers: {shared}"));
                }
                if !longer.is_empty() {
                    ui.colored_label(theme::CYAN, "chord").on_hover_text(format!("Yields to the longer chord of: {longer}"));
                }
            });
            ui.end_row();
        }
    });
    match edit {
        Some((a, Some(i), true)) => {
            if let Some(l) = c.keybinds.0.get_mut(&a) {
                l.remove(i);
            }
            out.push(UiAction::ConfigChanged);
        }
        Some((a, replace, _)) => *cap = KeyCapture { action: Some(a), replace, search: std::mem::take(&mut cap.search), ..Default::default() },
        None => {}
    }
}

pub fn shaders(ui: &mut Ui, c: &Config, installed: &[String], meta: Option<&PackMeta>, page: &mut Vec<String>, out: &mut Vec<UiAction>) {
    theme::heading(ui, "Shader packs");
    theme::dim(ui, "OptiFine and Iris packs from shaderpacks/. Packs that need geometry or compute shaders run without those parts.");
    if ui.radio(c.shader_pack.is_none(), "Off").clicked() {
        out.push(UiAction::SetShader(None));
    }
    for n in installed {
        if ui.radio(c.shader_pack.as_ref() == Some(n), n).clicked() {
            page.clear();
            out.push(UiAction::SetShader(Some(n.clone())));
        }
    }
    if ui.button("Open folder").clicked() {
        out.push(UiAction::OpenFolder("shaderpacks"));
    }
    let Some(m) = meta else { return };
    if !m.problems.is_empty() {
        ui.collapsing(RichText::new(format!("{} program(s) skipped", m.problems.len())).color(theme::WARN), |ui| {
            for p in &m.problems {
                theme::dim(ui, p);
            }
        });
    }
    if m.options.is_empty() {
        return;
    }
    ui.separator();
    ui.horizontal(|ui| {
        if !page.is_empty() && ui.button("< Back").clicked() {
            page.pop();
        }
        ui.label(RichText::new(page.last().map_or("Pack options".to_string(), |p| m.screen_label(p))).strong());
        if ui.button("Reset").clicked() {
            out.push(UiAction::ResetShaderOptions);
        }
    });
    let chosen = c.shader_pack.as_ref().and_then(|p| c.shader_options.get(p));
    let key = page.last().cloned().unwrap_or_default();
    for item in m.screens.get(&key).into_iter().flatten() {
        match item {
            Item::Empty => {}
            Item::Screen(s) => {
                if ui.button(format!("{}  >", m.screen_label(s))).clicked() {
                    page.push(s.clone());
                }
            }
            Item::Option(name) => {
                let Some(o) = m.options.iter().find(|o| o.name == *name) else { continue };
                let current = chosen.and_then(|c| c.get(name)).unwrap_or(&o.default).clone();
                ui.horizontal(|ui| {
                    if o.is_toggle() {
                        let mut on = current == "true";
                        if theme::switch(ui, &mut on).changed() {
                            out.push(UiAction::ShaderOption { name: name.clone(), value: on.to_string() });
                        }
                    } else {
                        egui::ComboBox::from_id_salt(name).selected_text(m.value_label(name, &current)).show_ui(ui, |ui| {
                            for v in &o.values {
                                if ui.selectable_label(*v == current, m.value_label(name, v)).clicked() {
                                    out.push(UiAction::ShaderOption { name: name.clone(), value: v.clone() });
                                }
                            }
                        });
                    }
                    let r = ui.label(m.option_label(name));
                    if !o.comment.is_empty() {
                        r.on_hover_text(&o.comment);
                    }
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_chords() {
        let mut c = Config::default();
        let mut k = KeyCapture { action: Some(Action::Waypoint), ..Default::default() };
        k.press("AltLeft", &mut c);
        k.press("KeyB", &mut c);
        k.release(&mut c);
        assert!(!k.active());
        assert!(c.keybinds.0[&Action::Waypoint].contains(&Chord::new(&["Alt", "KeyB"])));
        assert_eq!(c.keybinds.0[&Action::Waypoint].len(), 2, "the old binding stays");
        let mut k = KeyCapture { action: Some(Action::Waypoint), ..Default::default() };
        k.press("KeyZ", &mut c);
        k.press("Escape", &mut c);
        assert_eq!(c.keybinds.0[&Action::Waypoint].len(), 2);
    }
}
