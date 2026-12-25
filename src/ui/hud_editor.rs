//! Drag-and-drop HUD layout.

use super::hud::{HudData, widget};
use super::theme;
use crate::mods::flarial_suite::{Setting, Suite};
use egui::{Align2, Color32, Id, Sense, Stroke, StrokeKind};

/// Returns true when the user is done.
pub fn show(ctx: &egui::Context, suite: &mut Suite, d: &mut HudData<'_>) -> bool {
    let screen = ctx.content_rect();
    let mut done = false;
    egui::Area::new(egui::Id::unique("hud editor")).order(egui::Order::Middle).fixed_pos(screen.min).show(ctx, |ui| {
        ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(90));
        for i in 0..suite.modules.len() {
            if !suite.modules[i].hud || !suite.modules[i].enabled {
                continue;
            }
            let Some(r) = widget(ui.painter(), screen, &suite.modules[i], d) else { continue };
            let resp = ui.interact(r, Id::unique(("hud", suite.modules[i].id)), Sense::drag());
            let hot = resp.hovered() || resp.dragged();
            ui.painter().rect_stroke(r.expand(2.0), 4.0, Stroke::new(if hot { 2.0 } else { 1.0 }, if hot { theme::ACCENT } else { Color32::from_white_alpha(70) }), StrokeKind::Outside);
            if hot {
                ui.painter().text(r.center_top() - egui::vec2(0.0, 6.0), Align2::CENTER_BOTTOM, suite.modules[i].name, theme::font(12.0), theme::ACCENT);
                let zoom = ui.input(|i| i.smooth_scroll_delta.y) * 0.002;
                if zoom != 0.0
                    && let Some(Setting::Slider { value, min, max }) = suite.modules[i].setting_mut("scale")
                {
                    *value = (*value + zoom).clamp(*min, *max);
                }
            }
            if resp.dragged() {
                let mut at = (r.min + resp.drag_delta() - screen.min) / screen.size();
                // Snap to the edges and the centre lines.
                let size = r.size() / screen.size();
                if ui.input(|i| !i.modifiers.shift) && resp.drag_delta().length() < 1.5 {
                    for (v, s) in [(&mut at.x, size.x), (&mut at.y, size.y)] {
                        for snap in [0.005, 0.5 - s / 2.0, 0.995 - s] {
                            if (*v - snap).abs() < 0.004 {
                                *v = snap;
                            }
                        }
                    }
                }
                for (k, v) in [("x", at.x), ("y", at.y)] {
                    if let Some(Setting::Slider { value, .. }) = suite.modules[i].setting_mut(k) {
                        *value = v.clamp(0.0, 1.0);
                    }
                }
            }
        }
    });
    egui::Window::new("HUD editor").anchor(Align2::CENTER_BOTTOM, [0.0, -70.0]).title_bar(false).resizable(false).show(ctx, |ui| {
        ui.horizontal(|ui| {
            theme::dim(ui, "Drag widgets to move them, scroll to resize.");
            if theme::primary(ui, "Done").clicked() {
                done = true;
            }
        });
    });
    done || ctx.input(|i| i.key_pressed(egui::Key::Escape))
}
